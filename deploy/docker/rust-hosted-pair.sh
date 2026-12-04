#!/bin/sh
# Runs the Control Plane and a Gateway side by side in one container, for platforms that give
# containers no network between them (Cloudflare Containers, a Modal app). Started by
# `supertag-hosted-entrypoint pair TUNNEL_ADDRESS [GATEWAY_FLAG...]`, already as UID 10001 under
# tini. Each GATEWAY_FLAG is passed to the Gateway, which runs no connector without one. The
# platforms route no surface webhooks to it, so only outbound connectors work here, such as
# `--lark-state-directory /var/lib/supertag/lark`, `--slack-socket-mode --slack-state-directory
# /var/lib/supertag/slack`, and `--notify webhook:HTTPS_URL`.
#
# The Control Plane accepts the platform's WebSocket tunnel on TUNNEL_ADDRESS (whose plain
# GET /healthz serves the platform health check) and native gRPC on loopback only. It relays
# tunnels on the path /gateway, byte for byte, to the Gateway's own tunnel listener on
# 127.0.0.1:3437, so clients reach the Gateway at the endpoint's URL plus /gateway. The Gateway
# serves the Control Plane's certificate, which names the public host, and its TLS runs end to
# end inside that tunnel. The Gateway dials the Control Plane's loopback listener as
# gateway:local with its enrolled credential (and a client certificate when the Control Plane
# requires one), so that certificate must also name IP 127.0.0.1. Each process is given only its
# own role's settings: the Gateway is not given the database URL, the operator token, the
# bootstrap credentials, the Control Plane's client CA, or its credential document, and the
# Control Plane is not given the Gateway's credential, surface settings, or credential document.
# Both run as the same user in one container, so they share one trust boundary: either could
# read the other's files, including the TLS key.
#
# When either process exits, the other is stopped and this script exits non-zero; the caller
# (tini on Cloudflare, the Modal function's supervisor) then ends the container so the platform
# restarts it. SIGTERM and SIGINT stop both and exit 0.
set -eu

if [ "$#" -lt 1 ]; then
  echo "usage: supertag-hosted-pair TUNNEL_ADDRESS [GATEWAY_FLAG...]" >&2
  exit 2
fi
tunnel=$1
shift
supertag=/usr/local/bin/supertag
control=
gateway=
stopping=0
stop() {
  stopping=1
  for pid in $control $gateway; do
    kill -TERM "$pid" 2>/dev/null || true
  done
}
trap stop TERM INT

# With SUPERTAG_CREDENTIAL_VAULT=env each service reads its own credential document from its
# environment: one variable, or `parts:N` and numbered parts. The Gateway's holds collaboration
# surface secrets; the Control Plane's holds Workspace and Volume credentials.
gateway_documents=$(env | sed -n \
  -e 's/^\(SUPERTAG_GATEWAY_CREDENTIALS\)=.*/-u \1/p' \
  -e 's/^\(SUPERTAG_GATEWAY_CREDENTIALS_[0-9]*\)=.*/-u \1/p')
control_plane_documents=$(env | sed -n \
  -e 's/^\(SUPERTAG_CONTROL_PLANE_CREDENTIALS\)=.*/-u \1/p' \
  -e 's/^\(SUPERTAG_CONTROL_PLANE_CREDENTIALS_[0-9]*\)=.*/-u \1/p')
# The Gateway's view: none of the Control Plane's credentials, and its server certificate without
# the client CA, so clients need no client certificate to reach the Gateway. A plain
# command (not a function), so a background Gateway's PID is the Gateway itself.
as_gateway="env -u SUPERTAG_DATABASE_URL -u SUPERTAG_OPERATOR_TOKEN
  -u SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL -u SUPERTAG_BOOTSTRAP_HOST_TOKEN
  -u SUPERTAG_TLS_CLIENT_CA_FILE $control_plane_documents"
# The Control Plane's view: no client identity, no Gateway credential, and no surface settings
# or surface credential document, which only the Gateway reads. A line inside a multi-line value that looks like such a setting only adds an `-u` for a
# name that is not set, which changes nothing.
surface_settings=$(env | sed -n \
  -e 's/^\(SUPERTAG_SLACK_[A-Z0-9_]*\)=.*/-u \1/p' \
  -e 's/^\(SUPERTAG_GITHUB_[A-Z0-9_]*\)=.*/-u \1/p' \
  -e 's/^\(SUPERTAG_LARK_[A-Z0-9_]*\)=.*/-u \1/p' \
  -e 's/^\(SUPERTAG_LINEAR_[A-Z0-9_]*\)=.*/-u \1/p' \
  -e 's/^\(SUPERTAG_MICROSOFT_TEAMS_[A-Z0-9_]*\)=.*/-u \1/p' \
  -e 's/^\(SUPERTAG_NOTIFY_SECRET_[A-Z0-9_]*\)=.*/-u \1/p')
# Sleeps in the background so a signal interrupts the wait at once.
pause() {
  sleep 1 &
  wait $! || true
}

# shellcheck disable=SC2086 # each -u NAME is two words
env -u SUPERTAG_CLIENT_CERT_FILE -u SUPERTAG_CLIENT_KEY_FILE -u SUPERTAG_SERVER_CA_FILE \
  -u SUPERTAG_GATEWAY_CREDENTIAL $surface_settings $gateway_documents \
  "$supertag" control-plane --listen 127.0.0.1:3434 --websocket-listen "$tunnel" \
  --websocket-forward /gateway=127.0.0.1:3437 &
control=$!

# A Gateway exits when it cannot reach the Control Plane at startup, so wait until the Control
# Plane (which migrates its database first) answers health checks over the Gateway's own TLS.
deadline=$(($(date +%s) + 300))
until [ "$stopping" = 1 ] || $as_gateway "$supertag" health --endpoint https://127.0.0.1:3434 \
  >/dev/null 2>&1; do
  if ! kill -0 "$control" 2>/dev/null; then
    echo "supertag-hosted-pair: the Control Plane exited during startup" >&2
    wait "$control" || true
    exit 1
  fi
  if [ "$(date +%s)" -ge "$deadline" ]; then
    echo "supertag-hosted-pair: the Control Plane was not healthy after 300 seconds" >&2
    stop
    wait "$control" || true
    exit 1
  fi
  pause
done
if [ "$stopping" = 0 ]; then
  $as_gateway "$supertag" gateway --listen 127.0.0.1:3436 --websocket-listen 127.0.0.1:3437 \
    --control-plane https://127.0.0.1:3434 "$@" &
  gateway=$!
fi

# POSIX sh has no `wait -n`: poll both until one exits or a signal arrives.
while [ "$stopping" = 0 ] && kill -0 "$control" 2>/dev/null && kill -0 "$gateway" 2>/dev/null; do
  pause
done
if [ "$stopping" = 0 ]; then
  echo "supertag-hosted-pair: a service exited; stopping the other" >&2
  stop
  stopping=0
fi
for pid in $control $gateway; do
  wait "$pid" 2>/dev/null || true
done
[ "$stopping" = 1 ]
