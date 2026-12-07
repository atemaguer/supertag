# supertag-deploy.yaml

`supertag-deploy.yaml` says what `supertag deploy` deploys and where: the hosted **Control
Plane**, the service that stores a SuperTag organization and schedules its work, and the optional
**Gateway**, the service that connects collaboration surfaces such as Slack. The file holds no
secret, so it is committed with the repository, and a laptop and a CI job deploy the same thing
from it. [Deploy on Modal](../guides/deploy-modal.md) walks through a deployment.

It is a different file from [`supertag.yaml`](supertag-yaml.md), which lists the services
`supertag up` runs on one machine.

| File | Written by | Holds |
| --- | --- | --- |
| `supertag-deploy.yaml` | `supertag deploy init TARGET`, then you | The settings below. No secret |

`supertag deploy` reads the file from the current directory; `--config FILE` names another.
Relative paths in the file resolve against the file's directory. An unknown key is an error.

## Commands that read it

| Command | Does |
| --- | --- |
| `supertag deploy init TARGET` | Writes a starting file |
| `supertag deploy check` | Checks that this machine can deploy: the target's tooling and sign-in, the configuration, and each secret. Changes nothing |
| `supertag deploy --dry-run` | Prints what a deploy would do: the image by digest, the endpoint, each secret it would create or keep, what happens to the certificate, and what rolls out. Changes nothing |
| `supertag deploy` | Runs the check, prints the plan, creates what is missing, rolls out, waits for health, and verifies |
| `supertag deploy status` | Asks the target and the running Control Plane what is deployed, and reports its `tls_mode` |
| `supertag deploy secret set`, `list`, `unset`, `push` | Manage the deployment's secrets in the target's secret store |
| `supertag deploy down` | Stops the deployment and removes the Gateway deploy saved for this CLI. With `--delete-data`, also deletes the secrets, the volume, and this machine's private files. `--dry-run` changes nothing |
| `supertag gateway credential store ID --config FILE` | Stores a credential in this deployment's `credentials.json`, which `secret push` uploads |

## Example

```yaml
target: modal

gateway:
  flags: [--slack-socket-mode, --slack-state-directory, /var/lib/supertag/slack]
env:
  SUPERTAG_SLACK_ACCOUNT_ID: acme
  SUPERTAG_SLACK_TEAM_ID: T0123456789

modal:
  app: supertag
  workspace: acme
```

## Settings for every target

These mean the same wherever the deployment runs.

| Key | Default | Meaning |
| --- | --- | --- |
| `target` | Required | Where the deployment runs. It names the block of target settings below. Today: `modal` |
| `version` | The release of the CLI that deploys | The SuperTag release to run. Deploy resolves it to the release's published image, pinned by digest |
| `image` | None | An image reference pinned by digest (`NAME@sha256:DIGEST`), instead of `version`. Use it for your own build of the hosted image |
| `credential-vault` | What the target supports best: `env` on Modal | Where the services read the credentials of collaboration surfaces, remote Workspaces, and S3 Volumes: `env`, `vault`, or `file`. See [Credential vault backends](credential-storage.md#credential-vault-backends) |
| `gateway` | Off | The Gateway beside the Control Plane |
| `gateway.flags` | None | The Gateway's connector flags, one argument per item. With none, the Gateway serves only clients, at the deployment's URL plus `/gateway`. The deployment sets `--listen`, `--websocket-listen`, and `--control-plane` itself and refuses them here |
| `gateway.enabled` | `true` | `false` turns the Gateway off and keeps its flags in the file |
| `env` | None | Settings the services read from their environment that are not secret, such as a connector's account IDs, `SUPERTAG_OPERATOR_PRINCIPAL`, or `VAULT_ADDR` |
| `tls` | `mode: platform` on a hosted target | Where the public TLS ends; see [TLS](#tls) |

Set `version` or `image`, not both. A release's image reference is the release asset
`supertag-hosted-image.txt`; deploy checks it against the release's `SHA256SUMS` and accepts only
the official repository, by digest.

`env` refuses a key that looks like a secret, because the file is not private. Store a secret
with `supertag deploy secret set NAME` instead. It also refuses the keys other settings own:
`SUPERTAG_CREDENTIAL_VAULT`, `SUPERTAG_STATE_DIR`, `SUPERTAG_TLS_MODE`, and the TLS file
variables.

### TLS

On a hosted target, such as Modal, the platform's edge ends TLS with its own public certificate.
The services run with `SUPERTAG_TLS_MODE=platform` and hold no certificate. Clients and Worker
Hosts, the machines that run the work, use the deployment's `https://` URL and need no CA file.

| Key | Meaning |
| --- | --- |
| `tls.mode: platform` | The only mode on a hosted target, and its default. Set no other `tls` key |
| `tls.mode: generated` | Deploy issues a certificate authority and one certificate for the endpoint, and writes the authority's public certificate to `tls.ca-file`. Self-hosted targets only; a hosted target refuses it |
| `tls.mode: provided` | You issue the certificate, in `tls.cert-file` and `tls.key-file`. Self-hosted targets only; a hosted target refuses it |

Every target `supertag deploy` has today is hosted, so `tls.mode` is always `platform`.

A deployment that an earlier release ran with a generated certificate moves on its next
`supertag deploy`. Deploy deletes the stored certificate and key, and names the old
`supertag-deploy-ca.pem` if it is still beside the configuration. Remove that file, and the
`control-plane-ca` or `--server-ca-file` that names it on each Worker Host and client. Run
`supertag connect URL --name NAME --keep-credential` to save the Control Plane again without it,
keeping its saved credential.
`--renew-certificate` is refused in `platform` mode: the platform renews its own certificate.

## Settings for the Modal target

| Key | Default | Meaning |
| --- | --- | --- |
| `modal.app` | `supertag` | The Modal app's name. It also names the state Volume (`APP-state`) and prefixes the Modal secrets (`APP-operator-token`) |
| `modal.label` | The app's name | The web endpoint's label: the endpoint is `https://WORKSPACE--LABEL.modal.run` |
| `modal.workspace` | The workspace the Modal CLI is signed in to | The Modal workspace to deploy to. Deploy refuses when the Modal CLI is signed in to another |
| `modal.environment` | The workspace's default | A Modal environment. The endpoint's host then also carries its name |
| `modal.region` | Anywhere Modal chooses | The [Modal region](https://modal.com/docs/guide/region-selection) the container runs in, such as `us-east`. Set it near the database: every write holds the Control Plane's write lock across its database round trips, so a container on another continent slows every write. Modal charges more for a pinned region |
| `modal.registry-secret` | None | A Modal secret with `REGISTRY_USERNAME` and `REGISTRY_PASSWORD`, to pull `image` from a private registry |

`app`, `label`, `workspace`, `environment`, and `region` are each 1 to 40 lowercase letters,
digits, and hyphens.

## Secrets

No secret is in the file. The target's secret store holds them, and deploy creates the ones that
are missing and never replaces one:

| Secret | Set by |
| --- | --- |
| The admin Operator Token, which signs in the deployment's first operator | Generated by the first deploy. The machine that ran it keeps a copy in a private file outside the repository |
| The Gateway's credential | Generated by the first deploy |
| `SUPERTAG_DATABASE_URL` | You: in the environment or at the prompt of the first deploy, or with `supertag deploy secret set SUPERTAG_DATABASE_URL` |
| Collaboration surface, Workspace, and Volume credentials, with `credential-vault: env` | `supertag deploy secret push` |
| Any other secret variable, such as `VAULT_TOKEN` | `supertag deploy secret set NAME` |

The services read secrets when they start, so a change takes effect at the next
`supertag deploy`.

## What a deploy reads from the environment

| Variable | Use |
| --- | --- |
| `SUPERTAG_DATABASE_URL` | The PostgreSQL URL, on a deploy that finds none stored |
| `SUPERTAG_OPERATOR_TOKEN` | The Operator Token verification signs in with, as in CI. Deploy never stores it: to choose the admin token, use `supertag deploy secret set SUPERTAG_OPERATOR_TOKEN` |
| `SUPERTAG_CREDENTIAL_FILE` | The credential file `supertag deploy secret push` uploads |
| `MODAL_TOKEN_ID`, `MODAL_TOKEN_SECRET` | The Modal CLI's own credentials, in place of `modal setup` |

## This machine's private files

Deploy keeps what must not be in a repository in a private directory per deployment, named after
the Modal app and its environment: `~/.config/supertag/deployments/NAME` on Linux, and
`~/Library/Application Support/supertag/deployments/NAME` on macOS.

| File | Holds |
| --- | --- |
| `operator.env` | The admin Operator Token, on the machine that ran the first deploy or set the token |
| `credentials.json` | The credentials `supertag deploy secret push` uploads, when `SUPERTAG_CREDENTIAL_FILE` names this file or `supertag gateway credential store --config` wrote them |
