# Work in a repository with Workspaces

Let Tags change a repository without touching your checkout. A **Tag** is a persistent, proactive, multiplayer AI actor
with its own identity, responsibilities, permissions, and work history. A **Workspace** is a named repository its Runs
work in. Each **Attempt**, one execution of a Run, runs in its own checkout pinned to an
exact commit, on a **Worker Host**, the machine that runs the work. Its changes come back as a
branch you review. See the [glossary](../reference/glossary.md) for other terms.

## How it works

```text
Tag lead ── Workspace app (base commit 4f2c…) ── Run ── Worker Host
                                                         │ pinned checkout, harness runs
                                                         │ commits, verifies, bundles
                                                         v
your repository  <──  branch supertag/session/HASH  <── delivery
```

1. A Worker Host maps the Workspace to a source: a local Git repository, or a **remote
   Workspace**, a repository on any git server that each host's **Worklet** reads with a
   credential the Control Plane grants.
2. A Tag is bound to the Workspace.
3. Each Attempt gets a separate checkout at the pinned commit. Later Runs of the same
   Session continue on the Session's own branch, on top of the earlier ones.
4. After the harness finishes, the Worklet commits the changes, verifies them, and delivers a Git
   bundle and a patch. When the harness committed its whole change itself, the delivered commit
   keeps the harness's message. Otherwise a work Session's commit is titled after the work
   Session, with the Run's result as its body, and any other commit's message is the first
   sentence of the Run's result. Every delivered commit ends with a `SuperTag-Run: RUN`
   trailer, so `supertag describe run RUN` and `supertag run trace RUN` show the turn that
   made it. New files your `.gitignore` matches, and untracked caches such as
   `__pycache__/` and `node_modules/`, are left out; see
   [Worker Host reference](../reference/worker.md#workspaces).
5. The delivery **lands**: the Worklet writes it into the repository its host maps as the branch
   `supertag/session/HASH`, one branch per Session, or pushes it to the Workspace's git server. `HASH` is a SHA-256
   digest of the Tag and Session IDs, and the Session's report names the branch.

## Before you start

- SuperTag running from `supertag init`, which maps the repository it ran in as a Workspace of
  this machine's host and binds the `lead` Tag to it, following the branch checked out when `init`
  ran (or pinned to the checked-out commit when HEAD was detached).
- A Git repository with at least one commit.

## 1. Map the repository on a Worker Host

On a machine set up with `supertag init`, add a repository as a Workspace of the local host with
its folder:

```sh
supertag workspace add ~/code/app
```

It checks that the folder is in a Git repository with a commit, names the Workspace after the
folder (`--name` picks another name), and restarts the changed services. In the desktop app,
choose **Choose a folder…** as the Workspace of a new Tag to do the same.

The command writes `~/.supertag/supertag.yaml`, where a host service maps Workspace names to
repositories. You can also edit it, then run `supertag up`:

```yaml
services:
  studio:
    type: host
    harnesses: [codex]
    workspaces:
      app: ~/code/app
      api: { path: ~/code/api, land: patch, setup: npm ci }
```

A host without `supertag.yaml` uses `--workspace app --workspace-source /srv/app`, repeated for
each Workspace. Several hosts may map the same Workspace name to their own clones.

## 2. Bind a Tag to the Workspace

```sh
supertag tag put builder --instructions "Implement bounded changes with tests." \
  --workspace app --workspace-base "$(git -C ~/code/app rev-parse HEAD)" \
  --allow files:write --allow commands:execute
```

Or in a Tag manifest:

```yaml
apiVersion: supertag/v1
kind: Tag
metadata: { name: builder }
spec:
  roles: [builder]
  workspace: { id: app, baseCommit: 4f2c0d1e9b8a7c6d5e4f3a2b1c0d9e8f7a6b5c4d }
```

A local Workspace needs a full base commit or a branch to follow. With a base commit, new Sessions
start from it; move the Tag to a newer commit by putting the binding again. The Tag's Runs execute
only on hosts that map the Workspace.

`--workspace` also takes a folder, such as `.` or `~/code/app`: the local services add its
repository as a Workspace first when they don't map it yet, as `supertag workspace add` does, and
the Tag follows the branch checked out there unless `--workspace-ref` or `--workspace-base` says
otherwise. A folder works only with this machine's local services, not over `--gateway`.

### Attach, change, or detach a Tag's Workspace

The Tag's `workspace` field is its attachment. To attach a Workspace to an existing Tag, change it,
or detach it, put the Tag again with `supertag apply` of its manifest, with or without
`workspace`. In the desktop app, an operator does the same from the Workspace field in the Tag's
details panel, which can also add a folder of this machine on the spot; the New Tag form has the
same picker.

Detaching changes only the Tag: the Workspace, its Sessions' branches, and anything they landed
stay. `supertag delete workspace NAME` refuses a Workspace a Tag still uses and names those Tags;
detach it from them first.

A Codex Tag on a code-mode-only model, such as gpt-6-sol, also needs `web:fetch` to run commands;
with only `files:read` it reads the Workspace and its references without either; see [Codex commands and models](../operations/requirements.md#codex-commands-and-models).

### Follow a branch instead of a commit

To start each new Session from wherever a local branch points, name the branch instead of a
commit:

```sh
supertag tag put builder --workspace app --workspace-ref main
```

Or in the manifest: `workspace: { id: app, ref: main }`. A Tag sets `baseCommit` or `ref`, not
both, and only a Workspace with a local checkout can follow a branch; a remote Workspace names
its branch itself. `ref` is a short branch name such as `main` or `release/2.1`, not `refs/heads/main`, a
tag, or a remote-tracking branch.

The Worklet that starts a Session's first Run looks the branch up in its host's checkout of the
Workspace and records the commit it names. Once the Session has delivered a commit, every later
Run of it works from that same commit and its own branch, even after the branch moves. Until
then, each Run looks the branch up again, so a long-lived conversation or Project that only
directs work sees where the branch is now. The next new Session looks the branch up again too. A Work
Session a turn starts is a new Session too: it starts from the branch's current commit, not from
the commit its parent's Session recorded.
`supertag get run ID` shows the branch as `ref` and the recorded commit as `base_commit`, which
stays empty until the Worklet has looked it up. When the host's checkout has no such branch, the
Run fails before the harness starts, with `Workspace branch BRANCH does not name a commit on
this Worker Host`; if Git itself fails during the lookup, it fails with `Workspace branch BRANCH
could not be resolved on this Worker Host`. A Worklet that stops during the lookup leaves the Run
for recovery instead. SuperTag never fetches: update the host's checkout to move the branch.

### Prepare each checkout with setup

`setup` runs a shell command, such as `npm ci`, in each new checkout before the harness starts. It
runs on the host, outside any harness sandbox, with a 10-minute limit, and receives no provider
credentials. A failed setup fails the Attempt with the command's output. When a Session's
next turn reuses its previous checkout on the same host, the setup outputs stay as the previous
turn left them, and setup does not run again. Only that Session's own turns share them.

### Shallow clones and submodules

A local Workspace may be a shallow clone, such as `git clone --depth 1` makes. The Worklet copies
the history the clone holds and stops where the clone stops. Each Session branch lands in the
clone on top of that history. Deepen the clone, or run `git fetch --unshallow`, whenever you like:
Sessions already under way keep working.

A repository with submodules works in a limited way:

- Each submodule is an empty directory in a Run's checkout. SuperTag never fetches a submodule
  and never contacts its URL.
- A delivery keeps every submodule at the commit the repository pins. A Run cannot move, add, or
  remove one.
- What a Run writes inside a submodule's directory is left out of its delivery, and the Run's
  result says so.
- `.gitmodules` is a tracked file like any other, and a Run can edit it.

To change a submodule's code, map the submodule's own repository as another Workspace.

## 3. See the branches appear

With `land: local`, the default, the Worklet writes each delivered Run into the mapped
repository as it delivers:

```sh
git -C ~/code/app branch --list 'supertag/session/*'
git -C ~/code/app diff main...supertag/session/HASH
```

Your checkout stays on its own branch; SuperTag never switches it or changes its files. A branch
someone moved outside SuperTag is left as it is. With `land: patch`, the Worklet writes no branch. A
Run with no commits delivers nothing. The Control Plane stores no delivery: the branch comes from
the Worker Host that ran the Run, which maps the repository. Fetch it into another clone with
`git fetch ~/code/app supertag/session/HASH`.

## Build on earlier work in the same Session

Every Run of a Session continues the Session's branch. Ask for a revision in the same
conversation, and the next Run starts from the earlier commits. A remote Workspace's Session
continues on any host, which reads the Session's branch from the git server; a local Workspace's
Session continues only on the host that holds its commits. Submit
independent work in a new Session with `supertag run submit --session NAME`; it gets its own
branch.

A new Session starts from the Workspace's ref, not from another Session's branch. Delivery
replaces the commits a Tag makes in its checkout with one new commit, so the Tag finds its earlier
work from what SuperTag recorded: each turn lists the branches and commits it delivered and what
became of them; see [Delivered work](../reference/coordination.md#delivered-work).

### Push or merge from your machine

`land` can also push Session branches to one of the repository's own remotes, or merge finished
Sessions into a branch of yours. `supertag up` does it with your machine's git configuration:

```yaml
workspaces:
  app: { path: ~/code/app, land: { push: origin } }                # push each Session branch
  docs: { path: ~/code/docs, land: { merge: agents } }             # merge into local agents
  notes: { path: ~/code/notes, land: { merge: agents, push: origin } }
```

A Session merges once its work is reported done: its Tag or an operator closes its
[Work Session](../reference/coordination.md#open-work-sessions), or its Project closes. A Work
Session closed with `supertag session close ID --discard`, or by its Tag with `discard`, never
merges. `supertag up` also looks for closed Work Sessions it has not merged when it starts and
about once a minute, so a Session still lands if `supertag up` was stopped or lost its connection
when the Work Session closed. SuperTag
records a merge commit authored by the Tag, never rebases, and never force-pushes. With `push`, it
first fetches the remote's branch and fast-forwards yours when others pushed there, so the Session
merges with their commits and the push goes through; a branch that diverged from the remote's
waits until you merge the two yourself. It also catches your branch up about once a minute when
nothing waits to merge, so new Sessions start from what others pushed. When a follow-up Run fails,
such as when the provider's usage limit is reached, the merge runs again and gives the Session a
new one; after three failed follow-ups it waits for you. It refuses to
move a branch you have checked out, so merge into a branch you are not working on. A conflict is
never resolved for you: the Session gets a follow-up Run that starts with the merge in its
checkout and the conflicting files marked, and it merges again once that Run succeeds.

### Check a merge before it lands

A Workspace that merges can name a check, a command that must pass on the merged result before
your branch moves:

```yaml
workspaces:
  app:
    path: ~/code/app
    setup: npm ci
    land: { merge: agents }
    check: { command: npm test, timeout-seconds: 1800 }
```

`supertag up` writes the merge commit, checks it out in a scratch directory, and runs `setup` and
then the check there. Your branch moves only to the exact commit that passed. If the branch moved
while the check ran, the Session is merged and checked again. Checks of one Workspace run one at a
time, in order.

When the check fails, nothing moves. The Session gets a follow-up Run that starts with your
branch merged into its checkout and the end of the check's output in its prompt. Once that Run
succeeds, the Session is merged and checked again by itself: the Tag does not close it again. After three such follow-ups in a row, the
Session gets no fourth: `supertag logs` says the merge waits for a person. Continue the Work
Session with instructions, and its next delivery starts the count again.

When the Session is a Work Session for a **Project** (a goal its Tag works toward until it is
met), the Project's owner hears how its landing ended: once the Session merges, and when it
stops and waits for a person. The news starts the owner's next turn, also when it reported
itself blocked waiting for the merge. A follow-up that fixes a conflict or a failed check sends
the owner no report of its own. Discarding the Work Session cancels its follow-up and merges
nothing. `read_project` shows each Work Session's close and landing after its title, such as
`[closed to land; landing: landed at commit SHA]`.

Like `setup`, the check runs on your machine outside any harness sandbox, with only `PATH`,
`HOME`, `USER`, `LOGNAME`, `SHELL`, and the locale variables from your environment. It runs the
Session's code, so only give a check to a Workspace whose Tags you trust to run code on your
machine. `timeout-seconds` is 1 through 14400; the default is 1800.

The check also gets six variables that say what it judges. `setup` does not get them.

| Variable | Holds |
| --- | --- |
| `SUPERTAG_TAG_ID` | The ID of the Tag whose Session is being merged |
| `SUPERTAG_SESSION_ID` | The ID of the Session being merged, which is unique only within its Tag |
| `SUPERTAG_SESSION_KEY` | `TAG_ID/SESSION_ID`, which names the Session among every Tag's |
| `SUPERTAG_TARGET_BRANCH` | The branch it merges into, such as `agents` |
| `SUPERTAG_SESSION_COMMIT` | The Session's delivered commit, the head of its Session branch |
| `SUPERTAG_CANDIDATE_COMMIT` | The commit the check runs on, which the branch moves to if it passes |

`supertag.yaml` replaces `$VAR` itself when it reads the file, so write `$$` for a variable the
check's shell should read:

```yaml
    check: { command: 'echo "checking $$SUPERTAG_SESSION_KEY" && npm test' }
```

### Warn Tags about each other's changes

Sessions that work in one repository at the same time can change the same code. mascc is a
separate tool that records what each agent reads and changes in a repository and warns an
agent when another's work touches its own. SuperTag's release ships it beside `supertag`. Turn it
on for a local Workspace and SuperTag connects each Session's checkout to it:

```yaml
workspaces:
  app:
    path: ~/code/app
    mascc: true
```

`true` uses the mascc installed with SuperTag. To use another, give the absolute path of its
executable instead.

With it set, a Tag sees mascc's warnings while it works, on Claude Code, Codex, and Cursor. A
warning is a few lines of text beside a tool call, such as "reviewer changed `charge()` in
`src/billing.rs`, which you are editing". The Tag reads it and adjusts its own work. OpenCode
shows SuperTag a tool call only once it has ended and takes nothing in while it works, so an
OpenCode Tag reads mascc's warnings at the start of each turn. The
[`workspaces` reference](../reference/supertag-yaml.md#workspaces) says what each harness
reports.

When mascc says two Sessions' changes conflict, such as both changing the same lines, the
warned Tag also gets one more tool for that turn: it may message the other Session directly,
and that Session may answer. No other Session and no Tag becomes reachable this way.
[Conflict warnings](../reference/coordination.md#conflict-warnings) has the rules.

A Session that is not running hears of a conflict too. `supertag up` asks mascc about once a
minute for the warnings it holds for idle Sessions, and wakes a Session once for each conflict:
the turn is told where the conflict is and which Session it may message, and mascc tells it the
rest as it works. A Session that waits on a person, for an approval or an answer, stays in
mascc as paused, with its locks, so others read that it is waiting and not gone.

`supertag up` also keeps mascc current with the branch your Sessions merge into. Each time it
moves that branch, by merging a Session or by catching up with the branch's remote, it has
mascc check every open Session's work against the new branch.

Your [check](#check-a-merge-before-it-lands) can ask mascc too, for example with `mascc prepare
--task "$$SUPERTAG_SESSION_KEY"`. A check that fails on what mascc finds is an ordinary check
failure: the Session gets the same follow-up Run, with the end of the check's output, and the
same limit of three follow-ups in a row applies.

mascc only adds text to what the Tag sees. It cannot allow or deny a tool call or stop a turn:
the Tag's permissions decide every call before mascc hears of it. If mascc fails or takes
longer than 10 seconds, the Tag works on without the warning. The
[`workspaces` reference](../reference/supertag-yaml.md#workspaces) lists every call SuperTag
makes to mascc.

## Use a repository on a git server

A **remote Workspace** keeps its repository on a git server: GitHub, GitLab, Gitea or Forgejo,
Bitbucket, any server you reach over SSH or HTTPS, or a bare repository on the Control Plane's
machine. The Worklet on each Worker Host that serves it reads the Session's source from the server itself, so it
needs no clone and stores no credential: the Control Plane grants a credential for each read or push,
and the Worklet keeps it only in memory, never in a harness or sandbox. A GitHub App credential is
narrowed to a token for the one repository, which expires within an hour; an HTTPS token or SSH
key is handed over as it is. A credential helper runs only on the Control Plane's machine, so a
Workspace whose read credential is a helper can't run Runs. A `file://` remote is a path on the
Control Plane's machine, so only hosts that share that filesystem can read it. The Worklet that
ran each Run pushes the Session's changes back the same way, with the push credential, granted
only while it holds the landing. Hosts enrolled with `--work-sessions-of` receive only minted
GitHub App tokens, never a stored HTTPS token or SSH key, so use a GitHub App Workspace Credential
for remote Workspaces those hosts run.

1. Store a **Workspace Credential**: what git delivery presents to the server. Run this on the
   machine that runs the Control Plane, because the secret stays in that machine's credential vault
   and the Control Plane's database keeps only its name and a non-secret identifier. For a hosted
   Control Plane that reads credentials from its environment, store it in the deployment
   directory instead and export it; see
   [Store credentials](deployment-setup.md#store-credentials):

   ```sh
   supertag workspace credential add handbook-rw --ssh-key ~/.ssh/handbook_deploy
   supertag workspace credential add gitlab --https-token --username supertag
   supertag workspace credential add internal --credential-helper '!/usr/local/bin/mint-token'
   supertag workspace credential add acme-github --github-app --app-id 12345 --installation-id 67890 --private-key ~/acme-app.pem
   ```

   `--https-token` reads the token from `SUPERTAG_WORKSPACE_TOKEN` or a hidden prompt.
   `--ssh-key` takes a key without a passphrase; add `--known-hosts FILE` to pin the server's host
   key; without it, the Control Plane and each Worklet trust the first key they see and
   remember it. `--credential-helper` names a git
   [credential helper](https://git-scm.com/docs/gitcredentials), which may mint short-lived tokens;
   it runs only on the Control Plane's machine, so Worklets can't read with it. `--github-app` stores a GitHub App's private key: for each read or push, git delivery
   mints a token for that one repository with only `contents: read` or `contents: write`.

2. Declare the Workspace: its remote, the branch Sessions start from, its credentials, and where
   changes land:

   ```sh
   supertag workspace put handbook --remote ssh://git@git.acme.internal/handbook.git      --ref main --credential handbook-rw --land merge --target drafts
   ```

   Or as a manifest:

   ```yaml
   apiVersion: supertag/v1
   kind: Workspace
   metadata: { name: handbook }
   spec:
     remote: ssh://git@git.acme.internal/handbook.git
     ref: main
     credentials: { read: handbook-ro, push: handbook-rw }   # or credential: NAME for both
     land: { merge: drafts }                                   # optional: or { review: ... }
   ```

3. Check the whole path. It reads the branch and checks pushing without changing anything:

   ```sh
   supertag workspace check handbook
   ```

   Each step reports a status and what it found, and never claims more than the server proves:

   ```json
   {"workspace_id": "handbook", "steps": [
     {"step": "read", "status": "ok", "detail": "SSH key handbook-rw; main is at 4f2c0d1e9b8a"},
     {"step": "push", "status": "ok", "detail": "SSH key handbook-rw"},
     {"step": "scope", "status": "warning", "detail": "broad: the credential can push any branch; protect your default branch on the server. ..."},
     {"step": "land", "status": "ok", "detail": "finished Sessions merge into drafts"},
     {"step": "review", "status": "not_applicable", "detail": "plain git remote: branch and merge only"},
     {"step": "ci", "status": "unknown", "detail": "not a forge SuperTag can inspect"}]}
   ```

4. Serve it on Worker Hosts: in `supertag.yaml`, `workspaces: { handbook: { remote: true } }` in
   a host service, or `supertag worklet --remote-workspace handbook`. Bind a Tag with
   `--workspace handbook` and no base commit or branch.

Each new Session starts from the commit `ref` names when the Session begins, and keeps that commit.
Without `ref`, it follows the server's default branch.

| `land` | What happens |
| --- | --- |
| omitted | Each delivered Run updates the Session's branch `supertag/session/HASH` on the server |
| `merge` | The Session's branch too, and once the Session's work is reported done it is merged into the target branch with a merge commit, which is pushed |
| `review` | The Session's branch too, and its draft pull request against `base` is opened or updated (GitHub) |

The Worklet that ran the Run pushes from its own copy of the commits; the Control Plane opens
review pull requests. SuperTag pushes only `supertag/session/...` branches and the Workspace's merge target, and
only fast-forward. A branch someone changed outside SuperTag is never overwritten: its landing is
held with the reason. Merge commits name the Tag as their author with a SuperTag no-reply address,
and the person who asked as a co-author. A merge conflict gives the Session a follow-up Run, as
for a local Workspace. Validating the content is your server's job: run CI on `supertag/**` and
on the merge target, and protect your default branch.

`supertag get landings --session-id SESSION` shows where each Session's changes went: `queued`,
`landed` with the commit, `conflict` with the follow-up Run, or `held` with the reason. A Run
succeeds whether or not its changes landed. The Control Plane keeps no copy of a result, so
landing reads it from the Worklet that ran the Run; while that host is away, the landing
waits and retries once the host reports Ready again.

### Review changes in GitHub pull requests

With `review`, people review a Session's work as a draft pull request, as they would a
colleague's. Each delivered Run pushes the Session's branch and then opens the Session's draft
pull request against `base`, or updates its title and description. One Session has one pull
request; its title is the Work Session's title, and its description is the latest Run's result.

```sh
supertag workspace put app --remote https://github.com/acme/app.git --ref main \
  --credential acme-github --land review --base main
```

In a manifest, `land: { review: { base: main } }`. A github.com remote is GitHub; for GitHub
Enterprise Server add `--forge github` (`forge: github`), and SuperTag calls the API at `/api/v3/`
on the remote's host. A plain git server has no review, so `workspace put` refuses it.

The pull request is opened through GitHub's API with the Workspace's push credential: a GitHub
App, whose token for this is narrowed to `pull_requests: write` on the one repository, or an HTTPS
token. Install the App with **Contents** and **Pull requests** read and write. A token authors the
pull request as its person, who then cannot approve it.

SuperTag never merges, closes, or marks a pull request ready, and never reopens one: if someone
closes it, or opens another from the same branch, the landing is held with the reason. When the
pull request is merged, the Work Session that opened it closes, provided the
[GitHub surface](../surfaces/github.md) receives the repository's `pull_request` webhooks.
`supertag get landings` shows the pull request of each landed review.

## Attach data outside the repository

A **Volume** registers a host directory or an S3 bucket and prefix of data. A Run receives it as
a fresh copy beside its checkout, never as a live mount. Three parties agree on each copy:

1. The operator registers the Volume. An `s3://` source names a credential label, never a secret:

   ```sh
   supertag workspace-volume put datasets --source file:///srv/data/datasets
   supertag workspace-volume put reports --source s3://acme-data/reports --credential team-data
   ```

2. Each Worker Host owner maps the Volume in a file passed to
   `supertag worklet --workspace-mount-mappings FILE`. For `s3://`, only the host owner picks
   the endpoint, region, and the variables that hold the keys:

   ```json
   [
     { "volumeId": "datasets", "source": "file:///srv/data/datasets",
       "destinationRoot": "/srv/supertag-mounts" },
     { "volumeId": "reports", "source": "s3://acme-data/reports", "credential": "team-data",
       "endpoint": "https://s3.eu-west-2.amazonaws.com", "region": "eu-west-2",
       "credentialEnvPrefix": "REPORTS", "destinationRoot": "/srv/supertag-mounts" }
   ]
   ```

   The host reads `REPORTS_ACCESS_KEY_ID`, `REPORTS_SECRET_ACCESS_KEY`, and optionally
   `REPORTS_SESSION_TOKEN` from its own environment. `destinationRoot` must be an existing,
   owner-only directory.

3. The Tag declares its copies in a file passed to `supertag tag put TAG --workspace-mounts FILE`:

   ```json
   [
     { "volumeId": "datasets", "destination": "/srv/supertag-mounts/datasets" },
     { "volumeId": "reports", "destination": "/srv/supertag-mounts/reports",
       "maxBytes": 5368709120, "access": "read-write" }
   ]
   ```

Each destination sits directly in a mapped `destinationRoot`. `maxBytes` defaults to 1 GiB and may
be at most 20 GiB. Copies require the Tag's `files:read` action, and a `read-write` copy also needs
`files:write`. A Tag with copies may not run commands or fetch from the web. Codex, Claude Code,
Cursor, and OpenCode Runs take copies. The Control Plane freezes each Volume's revision when it
accepts the Run; `supertag get workspace-volume datasets` shows the source and revision.

The Attempt's [Worker](../reference/glossary.md#worker), the process that runs it, makes each copy after the checkout and `setup`, so prepared images and
snapshots never contain the data. The Volume credential never leaves the Worker's process. A copy is
refused when it passes its `maxBytes`, when one Attempt's copies together pass 20 GiB, or when
it holds more than 10,000 files, symbolic links, or files with another hard link. A Cursor Run in
a Modal Workspace receives only the files, uploaded to `volumes/<digest>/<name>` inside
its checkout; the sandbox image needs `python3`.

After a successful Attempt, its Worker writes a read-write copy's changed and created
files back to the Volume, never deletions or links. A failed or cancelled Attempt writes
nothing. `supertag describe run ID` shows what was written: `complete`, `partial`, or `refused`.
A Workspace Volume must stay outside artifact storage. See [Worker Host reference](../reference/worker.md#workspace-volumes).

## Read other repositories

A Tag works in one Workspace, but a change often needs another repository to read: the API a web
app calls, or shared protocol definitions. Without a monorepo, give the Tag **Workspace
references**: up to eight other Workspaces it reads. Each Attempt gets a read-only copy of
each one beside its checkout.

```sh
supertag tag put web-dev --workspace web --workspace-reference api --workspace-reference protos
```

In a Tag manifest, a reference can also name the branch it reads and the directory it appears as:

```yaml
spec:
  workspace:
    id: web
    ref: main
    references:
      - workspace: api
        ref: main
      - workspace: protos
        path: proto
```

- Each reference is a Workspace already: one a Worker Host maps in `supertag.yaml`, or a remote
  Workspace on a git server.
- A local reference is read at the commit its `ref` names on the Worker Host, or without one at
  the branch its repository has checked out. A remote reference is read at the commit its Session
  pinned when the Session began, so every Run of a Session reads the same files.
- The Run's instructions name where each one is: a directory named after its `path`, or its
  Workspace ID. It holds the files only, with no `.git`. It is read-only and never delivered, so
  the Run changes only its own Workspace.
- The Tag's Runs execute on Worker Hosts that map every local reference and can read remote
  Workspaces. `supertag placement explain RUN` names a reference no host offers.
- One reference holds at most 2 GiB, and one Attempt's references 4 GiB together.
- Only an operator adds or changes a Tag's references. A remote Workspace stays until no Tag
  references it.

## Select repository Skills and MCP servers

A Context Set can select **Skills**, reusable instruction packages, including the repository's
own: those in `.claude/skills` and `.agents/skills` at the commit the Run starts from. A Context
Set item with `reference: "*"` loads every Skill the host has; see
[Skills](../reference/context-resolution.md#skills). A Workspace's own `.mcp.json` servers run
only when the Tag lists them:

```sh
supertag tag put builder --instructions "Implement bounded changes with tests." \
  --workspace app --workspace-base COMMIT --workspace-mcp docs-search
```

The Worker reads `.mcp.json` from the Run's base commit, not from a Run's changes.

## Run in Modal sandboxes

A host can keep Cursor and Claude Code Runs' checkouts in a Modal sandbox while the
harness stays on the host. A repository's `.devcontainer` settings choose the sandbox's image and setup. See
[Run a harness in a sandbox](workers.md#run-a-harness-in-a-sandbox).

If a sandbox stops in the middle of a turn, for example because the provider evicted it, the Worker
replaces it with a new sandbox that starts from the turn's starting files, and the tool call
that found it stopped tells the harness that its changes from earlier in the turn are gone. A turn
gets at most two replacements; after a third stop, the turn fails.

## Where files live

| What | Where |
| --- | --- |
| Your checkout | Untouched. Deliveries arrive only as `supertag/session/...` branches |
| Run checkouts | The Worker Host's state directory, one per Attempt |
| Workspace references | The Worker Host's state directory, read-only, one copy per Attempt, removed when it ends |
| Deliveries | Bundles and patches, kept on the Worker Host that ran the Run. The Control Plane relays none of them |
| Landed changes | A remote Workspace's server, on `supertag/session/...` branches and the merge target |
| Workspace Credentials | The credential vault of the machine that runs the Control Plane. A Worklet holds one only in memory, for a read the Control Plane granted; never in a harness or sandbox |
| Captured artifacts | The Worker Host that captured them; see [Artifacts](../reference/artifacts.md) |

## Capture work in progress

A Git Workspace can hold survey data, reports, and design documents as well as code.
For example, a Work Session might finish a CSV before it starts a report. An external
controller can ask the Worklet to capture both files while that Session is running.

This opt-in interface requires a directly launched `supertag worklet` with a local
checkout. `supertag up` does not forward these settings. Choose a transport according
to the scope you want to capture.

### Send the Git changes over the network

For a dedicated Worker Host, set `SUPERTAG_CAPTURE_URL` to the receiver's exact
HTTPS endpoint and inject a private, random per-host `SUPERTAG_CAPTURE_TOKEN`
(at least 32 printable ASCII characters without spaces). Only literal
`http://127.0.0.1` is permitted for plaintext tests. The Worklet bypasses proxies
and refuses redirects. Keep the token out of the repository and the harness.

This opts **all eligible Work Sessions on that Worklet** into sending their
changes to that receiver. Use it only for workspaces the receiver is authorized
to store. Newly created, unignored files may contain secrets. Use the selected
file interface below if you need narrower collection.

Each authenticated POST carries a complete difference from the checkout's
starting commit. The JSON fields are `version` (2), `run`, `session`, `attempt`,
`base`, `seq`, and `files`. Each changed path maps to a Git mode (`100644` or
`100755`) and base64 `data`, or to `null` for deletion. Renaming a file deletes
the old path and adds the new one. An empty difference can supersede earlier
edits. The snapshot captures the current file contents. It does not preserve
a separate Git staging area or a running process.

The receiver should validate host and Attempt identity, persist the latest
sequence atomically, tolerate identical retries, and respond with HTTP 204
only after persistence. Recovery must freeze the chosen snapshot and verify
the original base before using it. A later edit may still be lost.

By default, the Worklet limits a difference to 256 paths, 1 MiB per file and
4 MiB in total. It skips an unsafe or oversized capture as a whole. Use regular files
and directories. Links and submodules are unsupported.

#### Incremental transfer

Set `SUPERTAG_CAPTURE_INCREMENTAL=1` only after enabling support on the
receiver. This raises the limits to 2,048 paths, 16 MiB per file, 32 MiB
of raw content and 56 MiB per encoded frame. Size checks apply to the
full snapshot even when most files can be reused.

The path list stays complete. For an unchanged file, the Worklet can send
`{"reuse":7}` in place of its mode and bytes when sequence 7 was acknowledged.
Resolve this entry from the same path in the previous durable snapshot of the
same host, Run, Attempt, Session and base. Reject missing or stale references.
If the acknowledgement is lost, accept a full retry of the same sequence
when its resolved contents match. Keep deletion entries explicit.

### Request selected files through a directory

Give each Worklet its own
absolute, operator-owned directory (mode `0700`) outside the checkouts and set
`SUPERTAG_WORKSPACE_CAPTURE_DIR` on the Worklet process. Keep the directory private
from harnesses. Its files contain workspace data.

The controller writes `<key>.request.json`, where the key is the lowercase SHA-256
hex digest of the compact JSON array `[run_id,attempt_id]`. The request includes
`version` (1), `run`, `session`, `attempt`, `base` (the checkout's starting commit)
and `paths` (selected relative paths). The Worklet checks the assignment and replaces
`<key>.snapshot.json` atomically. In its `files` map a string holds base64 bytes,
`null` means absent, and a missing key means the file could not be captured safely.
Never interpret a missing key as a deletion.

The snapshot is temporary. The controller must verify it, persist it independently,
and handle recovery. Edits made after the last durable snapshot can be lost.
Normal Git delivery still happens when the harness finishes.

## Current limits

- A local Workspace follows a branch only as far as each host's checkout: SuperTag never fetches,
  so update the checkout, or put a newer `baseCommit`, to move new Sessions forward.
- The Worklet's own Git commands ignore repository hooks, filters, and configuration, and an
  Attempt fails when the repository's Git configuration changes while it runs.
- Workspace Volumes arrive as copies only; a Tag with copies may not run commands or fetch from
  the web.
- A Run reads its Workspace references but cannot change them: one Run delivers to one
  repository. Runs with references do not run in a Modal sandbox or a command sandbox yet.
- Git LFS is refused with a clear error: keep large files in a Volume.
- A submodule is an empty directory in a Run's checkout, and no delivery changes the commit it
  pins. `setup` cannot fill one: the Run's checkout starts with it empty again.
- A Run in a Modal sandbox needs a repository with its whole history and no submodules.
  So does a remote Workspace's git server, for the history.
- `merge` lands only a Work Session, when its work is reported done; a conversation's own Session
  never merges, so use `branch` for it.
- `review` opens pull requests on GitHub only, not GitLab. Review comments and mentions on the
  pull request do not continue its Session yet, and drafts are not marked ready for you.
- A message naming a repository does not choose a Workspace: a Tag works in the Workspace it is
  bound to.
- `supertag workspace credential add --github-app` stores an App you created; it does not create
  the App for you.

## Next

- [Run Worker Hosts](workers.md)
- [Worker Host reference](../reference/worker.md#workspaces)
