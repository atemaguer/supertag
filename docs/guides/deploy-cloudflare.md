# Deploy the Control Plane on Cloudflare

A **Tag** is a persistent, proactive, multiplayer AI actor with its own identity, responsibilities, permissions, and work history. The **Control
Plane** is the service that stores a SuperTag organization and schedules its work; it is the one
public endpoint for operators, **Worker Hosts** (the machines that run the work), and the
optional **Gateway**, which connects **collaboration surfaces** such as Slack. This guide runs the
Control Plane in a Cloudflare Container behind a Worker, with external PostgreSQL. See the
[glossary](../reference/glossary.md) for other terms.

A Worker forwards only HTTP to a Container, so the Control Plane carries its gRPC API inside a
WebSocket, the **tunnel**. Cloudflare's edge ends TLS with its public certificate, and the
services hold none of their own (`SUPERTAG_TLS_MODE=platform`). Clients use an `https://` URL,
where each connection opens the tunnel, and need no CA file.

```text
operators, Worker Hosts ── https:// ──> Worker ──> Durable Object ──> Container, port 8080
                                                                     Control Plane
                                                                     Gateway (optional), at /gateway
                                                                       │
                                                       external PostgreSQL
```

[`deploy/cloudflare`](../../deploy/cloudflare/README.md) holds:

| File | Role |
| --- | --- |
| [`wrangler.json`](../../deploy/cloudflare/wrangler.json) | One Container instance (`max_instances: 1`), its Durable Object, a cron trigger every minute, `SUPERTAG_GATEWAY` (`off` or `on`), and `SUPERTAG_GATEWAY_FLAGS` |
| [`src/routing.ts`](../../deploy/cloudflare/src/routing.ts) | What the Worker forwards (WebSocket upgrades and `GET /healthz`), the container commands, and the settings passed into the container |
| [`src/index.ts`](../../deploy/cloudflare/src/index.ts) | The Worker and the Container class |
| [`Dockerfile`](../../deploy/cloudflare/Dockerfile) | The Container image: the hosted image tagged `supertag-hosted:local` |

Cloudflare gives containers no network to each other, so the Gateway, when on, runs in the same
container as the Control Plane and reaches its loopback listener on `http://127.0.0.1:3434`.
Clients reach the Gateway at the same URL plus `/gateway`: the Control Plane passes that path's
connections, unopened, to the Gateway's own tunnel listener. The Gateway is not given the
database URL or the operator token, and the Control Plane is not given the surface settings or
surface credentials. Both run as one user in one container, though, so either could read the
other's files: they share one trust boundary. When either exits, the container stops, and the
next request or cron run starts it again.

## Before you start

- The `supertag` CLI, from the release you deploy (`supertag --version`). See
  [Install SuperTag](../operations/install.md).
- The Workers Paid plan, which Containers require, and Wrangler authenticated with your account.
- Docker, and the `hosted` service image for `linux/amd64` (see
  [Build the hosted image](../../deploy/native/README.md#build-the-hosted-image)), tagged locally:
  `docker tag IMAGE@sha256:DIGEST supertag-hosted:local`.
- A PostgreSQL database reachable from the internet with TLS.

## 1. TLS

Cloudflare's edge holds the certificate for `supertag.YOUR-SUBDOMAIN.workers.dev` (or your
custom domain) and renews it. You issue none, and clients and Worker Hosts need no CA file.

The Gateway signs in as `gateway:local` with the credential setup put in `gateway.env`; the
Control Plane accepts it because `control-plane.env` holds the same value as
`SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL`.

## 2. Prepare the configuration

```sh
export SUPERTAG_DATABASE_URL='postgresql://...?sslmode=require'
supertag setup deployment cloudflare --output supertag-deployment
supertag check deployment cloudflare --directory supertag-deployment
```

Setup writes `control-plane.env`, `gateway.env`, and `operator.env`, each readable only by you,
and generates the Gateway's credential and the operator token.

The services read the credentials of collaboration surfaces, remote Workspaces, and S3 Volumes
from Worker secrets: the two service files carry them. A Container's disk does not survive a
restart, so setup refuses `--credential-vault file`. To keep credentials in HashiCorp Vault
instead, export `VAULT_ADDR` and `VAULT_TOKEN` and add `--credential-vault vault`; see
[Credential vault backends](../reference/credential-storage.md#credential-vault-backends).

## 3. Upload secrets and deploy

From `deploy/cloudflare`:

```sh
npm ci
npx wrangler secret bulk ../../supertag-deployment/control-plane.env
npx wrangler deploy
```

With the Gateway on, set `"SUPERTAG_GATEWAY": "on"` and `SUPERTAG_GATEWAY_FLAGS` in
`wrangler.json` (see [Collaboration surfaces](#collaboration-surfaces)), and also upload
`gateway.env` and the connector settings with `wrangler secret bulk`. The Worker passes only the
deployment settings, the credential variables, and settings named `SUPERTAG_LARK_*`,
`SUPERTAG_SLACK_*`, or `SUPERTAG_NOTIFY_SECRET_*` into the container; the image entrypoint runs
the services as an unprivileged user.

Earlier releases took the Control Plane's certificate as `SUPERTAG_TLS_CERT_PEM` and
`SUPERTAG_TLS_KEY_PEM` secrets. The Worker no longer passes them on; remove them with
`npx wrangler secret delete NAME`, and remove `control-plane-ca` from each Worker Host.

### Change a credential

Store the credential in the deployment directory and export it, as
[Store credentials](deployment-setup.md#store-credentials) shows. Then upload both service files
and deploy again, from `deploy/cloudflare`:

```sh
supertag gateway credential export --directory ../../supertag-deployment
npx wrangler secret bulk ../../supertag-deployment/control-plane.env
npx wrangler secret bulk ../../supertag-deployment/gateway.env
npx wrangler deploy
```

A Worker variable holds 5 KB, so export splits a longer set of credentials across numbered
variables. Anyone with access to the Worker's secrets can read these credentials.

`wrangler deploy` builds the image from `supertag-hosted:local` and pushes it to Cloudflare's
registry. The Worker forwards WebSocket upgrades on any path and `GET /healthz` unchanged,
including any `Origin` header, which the Control Plane refuses. It answers every other request
with `426` and removes any request header that would choose another container port.

## 4. Verify

```sh
curl --fail https://supertag.YOUR-SUBDOMAIN.workers.dev/healthz
supertag verify deployment https://supertag.YOUR-SUBDOMAIN.workers.dev \
  --env-file supertag-deployment/operator.env
```

Readiness reads `not ready` until a Worker Host connects.

## 5. Connect a Worker Host

Create an **Auth Key** (a one-time enrollment secret) for the host, then start the host on the
machine that owns the **harness** (the coding agent that does the work, such as Codex):

```sh
supertag auth-key create build-1 --role host --tag engineering \
  --gateway https://supertag.YOUR-SUBDOMAIN.workers.dev
```

Save the printed key as `build-1.key` (mode 0600) on the Worker Host. There, write a `supertag.yaml` in the same directory and run `supertag up`:

```yaml
services:
  build-1:
    type: host
    control-plane: https://supertag.YOUR-SUBDOMAIN.workers.dev
    auth-key: join
    harnesses: [codex]
secrets:
  join: { file: ./build-1.key }
```

The host trusts Cloudflare's public certificate through its system roots. Operator commands read the operator token from `SUPERTAG_OPERATOR_TOKEN`. The Worker Host
connects outbound and needs no inbound port.

## Collaboration surfaces

The Worker forwards only WebSocket tunnels, so the Gateway can serve only connectors that connect
outbound. Name them in `SUPERTAG_GATEWAY_FLAGS`, separated by spaces; the Worker refuses to
start the Gateway without one.

- **Lark or Feishu**, over its outbound long connection:
  `--lark-state-directory /var/lib/supertag/lark`, with `SUPERTAG_LARK_ACCOUNT_ID`,
  `SUPERTAG_LARK_DOMAIN` (`lark` or `feishu`), `SUPERTAG_LARK_APP_ID`, `SUPERTAG_LARK_TENANT_KEY`,
  `SUPERTAG_LARK_BOT_OPEN_ID`, `SUPERTAG_LARK_CHAT_ID`, `SUPERTAG_LARK_TAG_ID`, and
  `SUPERTAG_LARK_ALLOWED_USERS` (comma-separated) as Worker secrets. The app secret comes from the
  credential vault, where [`supertag setup surface lark`](../surfaces/lark.md) stores it (see
  [Change a credential](#change-a-credential)), or from `SUPERTAG_LARK_APP_SECRET`. The container's disk does not survive a restart, so the
  reply receipts in the state directory do not either.
- **Slack**, over Socket Mode: `--slack-socket-mode --slack-state-directory
  /var/lib/supertag/slack`, with `SUPERTAG_SLACK_ACCOUNT_ID`, `SUPERTAG_SLACK_TEAM_ID`,
  `SUPERTAG_SLACK_CHANNEL_ID`, `SUPERTAG_SLACK_TAG_ID`, and `SUPERTAG_SLACK_ALLOWED_USERS`
  (comma-separated) as Worker secrets. The bot token and app-level token come from the credential vault,
  where [`supertag setup surface slack`](../surfaces/slack.md) stores them (see
  [Change a credential](#change-a-credential)), or from `SUPERTAG_SLACK_BOT_TOKEN` and
  `SUPERTAG_SLACK_APP_TOKEN`.
- **Operator notifications to a webhook**: `--notify webhook:HTTPS_URL#NAME`, with the bearer
  secret in `SUPERTAG_NOTIFY_SECRET_NAME` (the name uppercased, `-` as `_`).

GitHub, Linear, Microsoft Teams, and Slack HTTP events need inbound webhooks, which this
deployment cannot receive. For them, run a Gateway on a host that can receive webhooks (see
[service deployment definitions](../../deploy/native/README.md)), enrolled with a gateway Auth Key (`supertag gateway enroll NAME`); it dials this Control Plane's `https://`
URL with its own credential.

```json
"vars": {
  "SUPERTAG_GATEWAY": "on",
  "SUPERTAG_GATEWAY_FLAGS": "--lark-state-directory /var/lib/supertag/lark"
}
```

## Check that it worked

```sh
supertag verify deployment https://supertag.YOUR-SUBDOMAIN.workers.dev \
  --env-file supertag-deployment/operator.env --require-ready
```

With the Gateway connected to Lark, mention the Tag in the Lark chat and confirm that it replies.

## Cold starts and restarts

- The container starts on the first request or the next cron run, whichever comes first. The
  first start pulls the image and migrates the database; opening a tunnel waits up to 30 seconds,
  and each host's Worklet retries after that.
- Open tunnels keep the container awake, and the cron trigger renews it every minute, so the
  Control Plane's controllers keep running with no client connected. The container sleeps after
  ten minutes only if the cron trigger stops.
- Cloudflare restarts containers on deploys and host maintenance. Tunnels drop, and Worklets
  and the Gateway reconnect.
- Both ends of a tunnel ping every 20 seconds, within Cloudflare's 100-second idle limit.

## Limits

- One container. Every Control Plane runs the controllers, so do not raise `max_instances`.
- Session checkpoints, artifacts, and Workspace deliveries stay on the Worker Hosts that produced
  them, so a container restart loses none of them.
- Native gRPC does not reach this deployment; clients reach the tunnel at the `https://` URL.
- The services hold no certificate, so they cannot require client certificates. Callers
  authenticate with their credentials alone.
- The Worker forwards no webhook routes, so the Gateway here serves clients at `/gateway`, Lark,
  Slack Socket Mode, and webhook notifications only. GitHub, Linear, Microsoft Teams, and Slack HTTP events need a
  Gateway on another host.
- `wrangler dev` runs this Worker locally only where Docker supports Wrangler's egress proxy
  container.

## Remove the deployment

```sh
npx wrangler delete
npx wrangler containers list   # confirm the instances are gone
npx wrangler containers images list   # then delete the pushed image
```

Then delete the database if it was dedicated to this deployment, and the deployment directory,
which holds the credentials.

## If something goes wrong

- **`/healthz` returns `500 Failed to start container`.** Check the container logs in the
  Cloudflare dashboard. A missing secret or an unreachable database stops the Control Plane.
- **Verification cannot reach the Control Plane.** Check that the `https://` URL names the
  Worker's host, and that no `SUPERTAG_SERVER_CA_FILE` from an earlier private CA is still set:
  a client with a CA file refuses a Control Plane that holds no certificate.
- **The container restarts repeatedly with the Gateway on.** The container exits when either
  service exits; check the Gateway's credential (`SUPERTAG_GATEWAY_CREDENTIAL` must match
  `SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL`) and its connector settings.

## Next

- [Service deployment definitions](../../deploy/native/README.md) for the role contract
- [Control Plane operations](../operations/control-plane.md)
