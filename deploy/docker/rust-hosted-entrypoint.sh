#!/bin/sh
# Entrypoint of the hosted service image (target "hosted" in rust-service.Dockerfile) for
# platforms that mount root-owned volumes and end public TLS at their own edge (Cloudflare
# and Modal).
#
# As root, it gives the persistent state mount /var/lib/supertag to the service user, then runs
# `supertag "$@"` as UID 10001 with no capabilities and no new privileges, in
# SUPERTAG_TLS_MODE=platform: the platform's TLS ends at its edge, the services hold no
# certificate, and their tunnels run gRPC directly (supertag.plain).
#
# `pair TUNNEL_ADDRESS [GATEWAY_FLAG...]` instead runs supertag-hosted-pair, which starts the
# Control Plane and a Gateway side by side in this one container (Cloudflare and Modal; see that
# script).
#
# Some platforms' start commands replace the image entrypoint and others only its command, so
# definitions name this entrypoint; when the platform also runs the entrypoint, that leading
# path is skipped.
set -eu

if [ "${1:-}" = /usr/local/bin/supertag-hosted-entrypoint ]; then
  shift
fi
program=/usr/local/bin/supertag
if [ "${1:-}" = pair ]; then
  shift
  program=/usr/local/bin/supertag-hosted-pair
fi

state=/var/lib/supertag

if [ "$(id -u)" != 0 ]; then
  echo "supertag-hosted-entrypoint must start as root to prepare $state" >&2
  exit 1
fi

mkdir -p "$state"
chown 10001:10001 "$state"
chmod 0700 "$state"

export SUPERTAG_TLS_MODE=platform
cd "$state"
export HOME="$state"
# tini -s also reaps orphans where it is not PID 1, such as under the Modal function.
exec setpriv --reuid=10001 --regid=10001 --clear-groups --inh-caps=-all --bounding-set=-all \
  --no-new-privs /usr/bin/tini -s -- "$program" "$@"
