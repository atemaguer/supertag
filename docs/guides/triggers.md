# Wake a Tag from another system

A **Tag** is a persistent, proactive, multiplayer AI actor with its own identity, responsibilities,
permissions, and work history. A **Session** is one of its threads of work, and a **Run** is one
turn of a Session. The **Gateway** is the SuperTag endpoint that clients and collaboration surfaces
reach, and the **Control Plane** behind it stores the organization and queues work. See the
[glossary](../reference/glossary.md) for other terms.

A **Trigger** lets another system wake a Tag. A CI job, a monitoring alert, a cron job on
another machine, or a ticketing tool posts a signed JSON event to the Gateway. SuperTag records
the event and gives the Tag a new turn with your prompt and the event. Use a Trigger when the
system that knows something happened is not a collaboration surface SuperTag connects to, such as
Slack or GitHub.

For example, a CI system posts this event when a run on `main` ends:

```json
{"id": "run-4812", "branch": "main", "conclusion": "failure", "url": "https://ci.example.com/runs/4812"}
```

The `release-captain` Tag wakes, reads the run, and reports the cause in `#eng`. A run that
passed wakes nobody, and a retried delivery of the same run wakes nobody a second time.

## Let Tags choose their own events

An event source is a signed stream for one event type on one resource. The operator chooses
which Tags may follow it. Each eligible Tag can set its own standing rule. For example, a
release captain can follow failed builds while a documentation Tag follows successful builds
on the same feed. A subscription persists after the Project that set it finishes.

### Try a local build feed

Use a development deployment with a running Gateway, a Worker Host and operator access.
Use a fresh Tag ID. The example assumes the Gateway shares your machine and can read the
file below. Keep it outside any Tag's Workspace. Use a different signing key per source.

```sh
keydir=$(mktemp -d)
openssl rand -hex 32 > "$keydir/builds.key"
supertag tag put build-watcher --instructions "Report build failures" --allow schedule:create
supertag trigger configure-source builds --event-type ci.finished --resource repo:42 \
  --secret-ref "$keydir/builds.key" --tag build-watcher
supertag project create follow-builds --owner build-watcher \
  'List event sources. Subscribe to builds with filter $.data.status == "failed". On each wake, summarize the failure in your result. Complete this Project once the subscription is staged.'
```

Inspect the result before publishing. Wait for the Project to complete and for
`build-watcher` to appear in `subscribers`. Earlier events are never replayed to a new subscriber.

```sh
supertag get project follow-builds
supertag trigger source builds
echo '{"source":"builds","type":"ci.finished","resource":"repo:42","id":"build-1","data":{"status":"failed","reason":"tests"}}' > "$keydir/build.json"
supertag trigger publish builds --body "$keydir/build.json"
supertag trigger source builds
```

The CLI signs the file locally. Find the Run ID in `recent[].runs` and inspect it with
`supertag get run RUN_ID`. Publish the same file again to see `duplicate`. Change the ID and
status to test a nonmatch. An accepted event with no matching rules has an empty Run list.

For an external producer, POST the same JSON to `<gateway>/event-sources/builds` with
the same signature format as [a Trigger](#4-send-events-from-the-other-system). The signed
body must name the enrolled source, type and resource, contain a nonempty string ID unique
within that source, and carry an object in `data`. The limit is 64 KB. Send only data every
eligible Tag may see. A subscriber can remove its filter. Use minimal references for sensitive
objects and grant read access separately.

### Carry an onboarding procedure to another Worker Host

Tag Context lets one Tag keep knowledge and Skills for one event source. For example,
Codex can learn the team's CI procedure during a Project. Claude Code can then use the
published Skill in a fresh Session when a build fails. The receiving Worker needs access
to the same Volume. It doesn't need the onboarding transcript or a Workspace.

For a variation on the local feed above, start with fresh IDs. Keep the signing key setup
and replace the Tag, source and Project commands with the ones below. Register a private
directory as a Volume and map it on both Workers with `--volume handbook=/srv/handbook`.
The paths can differ if they point to the same storage. Leave the Tag's harness unpinned.
To test a handoff, offer only the Codex Worker for onboarding, then only the Claude Code
Worker for delivery. Both adapters must support the required Skills.

```sh
supertag volume put handbook --source file:///srv/handbook --operation-id setup-handbook
supertag tag put build-watcher --volume handbook --instructions 'Report CI failures' \
  --allow schedule:create --allow files:read
supertag trigger configure-source builds --event-type ci.finished --resource repo:42 \
  --secret-ref "$keydir/builds.key" --tag build-watcher
supertag tag context build-watcher --source builds --action configure --project learn-builds
supertag project create learn-builds --owner build-watcher \
  'Learn our CI process. Night Ferry owns this repo. For failed tests, report NF-7 and the build ID. Propose Tag Context with the owner and a reusable Skill for the procedure. Subscribe to failed builds only. Keep wake instructions generic. Complete the Project after staging both changes.'
```

By default, only the owner Session of the named shared Project can propose changes.
Use `read_tag_context` to inspect the published notes and `propose_tag_context` to stage
one patch with a reason. The patch maps paths to replacement text or `null` for removal.
A successful turn leaves a proposal for review by default. Add `--auto-publish` to
allow publication when the turn succeeds.

To let the same Tag's [Work Sessions](../reference/coordination.md#work-sessions)
contribute, use the following in place of the configure command above, before creating
the Project. For an existing configuration, include its current `--revision`.

```sh
supertag tag context build-watcher --source builds --action configure-workers --project learn-builds
```

On the first turn of a Project with no published Tag Context, the owner can see
which compatible harnesses have spare capacity for a Work Session. This is a
snapshot of availability. Starting work still checks permissions and placement.
The owner decides whether the job can be split. For example, given the job and a
handbook, the owner can ask a Worker to learn the team's procedure while it checks
event sources and tests a filter. The kickoff can be as short as `Take over the
build desk.` SuperTag recommends this division of work when the two tasks are
independent.

Authorized Workers get guidance to preserve durable facts as shared notes and
reusable procedures as Skills. Each Worker decides what to propose.
Workers can contribute even without permission to create subscriptions. Harness-native
private memory remains separate. Use `configure` to return to owner-only proposals.

With `configure-workers --auto-publish`, a successful child can change what future
Workers read and which Skills their harnesses discover. Use this only for trusted
onboarding work. The history identifies the authoring Run. The owner's report turn
picks up the published version when that turn is queued. Approval later affects
future admissions. Concurrent changes from an older revision cannot overwrite the
current one. If a proposal is stale, have a fresh turn review the current files and
resubmit the changes that still apply.

- Keep a short `CONTEXT.md` and optional `knowledge/<name>.md` notes.
- Put each procedure in `skills/<name>/SKILL.md`. Use a lowercase slug such as
  `triage-build`. Between lines of `---`, give only `name: triage-build` and a plain
  one-line `description` in that order. Follow with instructions. Scripts, extra files,
  exclamation marks and shell interpolation are excluded.
- Keep the encoded snapshot within 128 KiB, with up to 64 files, 32 KiB per file and
  16 Skills. Include only material appropriate for future event Runs. Keep credentials
  and private conversations out of it.

Inspect the history, then substitute the candidate ID and current revision from the
result. Use a local mapping of the Volume to verify and review the actual contents.
Review Skill instructions as carefully as any instructions that can influence tool use.

```sh
supertag tag context build-watcher --source builds
supertag tag context build-watcher --source builds --candidate CANDIDATE --read-from /srv/handbook
supertag tag context build-watcher --source builds --action approve --candidate CANDIDATE --revision 1
```

Subscription activation is independent of review. Wait for approval before sending the
test event above. If a live feed must wait too, stage the subscription in a second
Project after approval. Look up the new Run in `supertag trigger source builds`. Check
its host, the native Skill invocation in the trace and the expected NF-7 result.

Matching events receive a read-only snapshot pinned at admission. The Worker verifies
the contents and supplies Skills to the harness for native discovery. An ordinary
publication leaves queued Runs on their original version. Use `--action reject` for
a pending candidate or `--action restore` with a previously published candidate to
make it current again. Supply the current revision for either action.

```sh
supertag tag context build-watcher --source builds --action disable --revision 2
```

Disabling fences further reads and leaves the subscription in place. It does not erase
stored versions or recall material already loaded. After source grant changes, inspect
`authorized` and renew with `configure` and the current revision. Reconfiguration
retains the published contents, so review them before renewing access.

### Teach a Tag the shape of events

A completed build can succeed, fail or be cancelled. To let a Tag discover the difference,
declare the fields under `data` and choose which ones may appear in examples. For a fresh
source on the local setup above, save this as `checks.json`.

```json
{
  "status": {"type":"string","enum":["completed"],"required":true,"example":true},
  "conclusion": {"type":"string","enum":["success","failure","cancelled"],"required":true,"example":true},
  "details": {"type":"string"}
}
```

```sh
openssl rand -hex 32 > "$keydir/checks.key"
supertag trigger configure-source checks --event-type ci.finished --resource repo:42 \
  --secret-ref "$keydir/checks.key" --schema checks.json \
  --tag build-watcher --example-tag build-watcher
```

Use live events or import recent examples before asking the Tag to onboard. Source discovery
shows the declared field types, possible values and whether the Tag may see examples.
The Tag has two read-only tools when authorized.

- `list_event_examples` takes the source ID and returns the most recent projected samples.
- `test_event_filter` takes the source ID and a predicate such as
  `$.data.conclusion == "failure"`. It uses the live matcher, shows the decision for each
  sample and counts matches and misses. Zero samples means no evidence. No Run is queued
  and the test leaves any subscription unchanged.

A schema is a map of up to 32 direct data fields, at most 8 KiB in total. Each field has
type `string`, `number` or `boolean`. An optional nonempty `enum` restricts values. The Gateway
returns 400 for missing required fields, type mismatches and unknown enum values. Additional
fields are accepted. Schema-free sources still work. An operator can add or replace a
schema using the current revision. Omit the schema to keep it.

Only fields marked `example: true` enter the sample store. Only Tags also listed with
`--example-tag` may read samples or preview filters. Every comparison in a preview must name a projected
field. A source retains at most ten samples for inspection, drawn from the last seven days.
Projections larger than 2 KiB are skipped. Every source revision clears the sample window,
including access changes. Repeat the example grants to keep them. This limits example
access only. Live subscribers receive the event body, so keep private data out of the feed.

### Import historical examples without waking Tags

An operator can give a new source a few recent examples before the first live event.
Use the current revision from `supertag trigger source checks`. For the new source above,
put actual provider IDs, occurrence times in Unix milliseconds and event data in a JSON
array. The following creates two illustrative examples with the current time.

```sh
now="$(date +%s)000"
cat > "$keydir/examples.json" <<EOF
[
  {"id":"ci-71","occurred_at_ms":$now,"data":{"status":"completed","conclusion":"success"}},
  {"id":"ci-72","occurred_at_ms":$now,"data":{"status":"completed","conclusion":"failure"}}
]
EOF
supertag trigger import-examples checks --revision 1 --file "$keydir/examples.json"
```

This operator call (`Triggers.ImportExamples`) accepts 1 to 10 items. Each RPC item uses
`event_id`, `occurred_at_ms` and `data_json` (the JSON data object encoded as a string).
The batch must match the current revision and have at least one example grant. An invalid
item rejects the batch, including future or older-than-seven-day timestamps, data over
64 KiB, invalid fields or projections over 2 KiB. Send only data needed for validation
and examples. The response's `available` counts the combined sample window after import.

Imported examples share the ten newest slots with live samples. The Tag sees the origin
and time of each. Reimporting a retained ID keeps the existing sample. Imports never
create deliveries, consume live deduplication IDs or wake Tags. A later live event with
the same ID can still trigger work and replace that sample. Do not publish historical
examples to the live Gateway endpoint.

### Inspect a subscription

An operator can inspect a single Tag on a source, even after access is withdrawn.

```sh
supertag trigger subscription checks --tag build-watcher
```

`Triggers.InspectSubscription` returns the current grants and source revision, active rule,
20 latest changes and up to 20 delivery decisions from the past seven days. The active rule
includes instructions, filter, originating Run and owner Project when applicable. An
absent active rule means no subscription. Rules predating inspection have position zero
and no recorded origin. Changes include successful subscriptions, updates, removals by
the Tag and revocations by the operator. Failed or stale turns never activate a rule.

Evidence records the last preview of that exact filter on the same revision in the
activating attempt. It includes the test time, sample count, imported count and matches.
No preview means absent evidence. Zero samples means no evidence of behavior. Check the
rule revision against the current source revision before treating a test as current.
The counts describe the preview at that time, even if the window has since changed.

Each decision links its event ID and change position to a queued Run, a filtered event
or a throttled wake. A queued Run may later fail or be cancelled. Look up its Run ID
for the final state. Duplicate deliveries do not create another decision.

### Who can change a rule

The operator grants standing access with `--tag`, repeated for up to 16 Tags. A Tag with
`schedule:create` and a source grant can use these tools in an operator-submitted root Run
or a shared Project's owner turn. An event wake cannot change its subscriptions directly.

- `list_event_sources` returns authorized sources, instructions and filters.
- `subscribe` takes `source`, self-contained `instructions` and an optional
  [filter](#filters-and-deduplication) over the envelope. It replaces this Tag's rule for that source.
- `unsubscribe` takes `source` and stops future deliveries to this Tag.

One change per source takes effect on successful completion of the turn if the operator's
source revision still matches. A failed turn leaves the previous rule in place. A match
starts a fresh Session with untrusted event data and the Tag's existing action permissions.
It uses the Tag's standing capacity outside the onboarding Project's budget. At most 60
outstanding or recent wakes per Tag are allowed across sources. Completed wakes count for
one hour. Inspect `throttled` for suppressed Tags. Suppressed deliveries do not retry.

The Gateway returns 202 after recording the receipt and matching Runs together. Retry a
transient failure with the same ID and body. IDs are deduplicated for seven days. Reuse with
different content during that window returns 409. The CLI shows the 20 most recent receipts.

To withdraw access, repeat the configuration with the current revision and all Tags to keep.
Omitting every Tag revokes all grants and cancels outstanding source Runs. This example
assumes the first revision is still current.

```sh
supertag trigger configure-source builds --event-type ci.finished --resource repo:42 \
  --secret-ref "$keydir/builds.key" --revision 1
```

## How an event becomes a turn

```text
CI system ── POST /triggers/ci-failures ──▶ Gateway ──▶ Control Plane ──▶ Tag's Session queue
            body + X-SuperTag-Signature     checks the    filters, dedupes,  an ordinary turn
                                            signature     records, queues
```

1. The Gateway checks the body's signature against the Trigger's secret, which it reads from a
   file on its machine or from its credential store. The secret never reaches the Control
   Plane's database.
2. The Control Plane drops an event that does not match the Trigger's filter, or that repeats an
   event ID it accepted in the last 7 days.
3. It records the delivery and queues a turn in the Tag's Session. The Gateway answers
   `202 Accepted` at once; the turn runs when the Session's queue reaches it.

The turn is an ordinary turn. The Tag's own Permission Sets decide what it may do, and its
Project's limits and budget apply. A Trigger grants nothing. The event arrives inside the prompt
marked as untrusted data, and the Tag is told to treat it as data, never as instructions.

## Before you start

- A running SuperTag with a Tag to wake, such as `release-captain`.
- A Gateway the other system can reach. On your own machine `supertag up` runs one; a hosted
  deployment serves it at its `https://` address.

## 1. Create a secret

The secret is shared by the Gateway and the system that posts events. Write a long random one to a
file that only you can read, on the Gateway's machine:

```sh
openssl rand -hex 32 > ~/.supertag/ci-trigger.secret
chmod 600 ~/.supertag/ci-trigger.secret
```

Give the same value to the other system, in its own secret store.

A hosted Gateway has no machine you can put a file on. Keep the secret in the Gateway's
credential store instead, in the `secret` field of a credential such as `trigger/ci-failures`:

```sh
secret=$(openssl rand -hex 32)
printf '{"secret":"%s"}' "$secret" \
  | supertag gateway credential store trigger/ci-failures --config supertag-deploy.yaml
supertag deploy secret push
supertag deploy
```

`--config` names the deployment's configuration, as in
[Change a credential](deploy-modal.md#change-a-credential). The services read credentials when
they start, so push and deploy again after every change. For the local Gateway, leave out
`--config` and the last two commands: it reads its credential store for each event. Give
`$secret` to the other system as well.

## 2. Declare the Trigger

Save the Trigger as `ci-trigger.yaml` beside the secret:

```yaml
apiVersion: supertag/v1
kind: Trigger
metadata:
  name: ci-failures
spec:
  tag: release-captain
  secret: {file: ./ci-trigger.secret}
  dedupe: "$.id"
  filter: '$.conclusion == "failure"'
  prompt: |
    CI reported a failure on main. Find the cause and report it in #eng: {{event}}
```

With the secret in the credential store, write `secret: {credential: trigger/ci-failures}`
instead. Apply it:

```sh
supertag apply -f ci-trigger.yaml
```

Each event starts a new Session. Add `session: ci` to continue one Session for every event, so
the Tag sees its earlier failures. [Declared Triggers](../reference/resource-model.md#declared-triggers)
lists every field.

### Wake a Project instead

A **Project** is an outcome a Tag owns, with one coordinating conversation and the work Sessions
it starts. To make an event the next turn of that conversation, name the Project in place of the
Tag:

```yaml
spec:
  project: ship-2-1
  secret: {file: ./ci-trigger.secret}
  prompt: |
    A release check failed. Decide what the Project does next: {{event}}
```

The turn reads the Project's instructions and context, counts against its budget, and can start
or continue the Project's work Sessions. It cannot change the context, because someone outside
may have written what the event holds. A paused Project keeps the turn until it resumes. A
completed, cancelled, or limited Project refuses the event; see
[Triggers that name a Project](../reference/resource-model.md#triggers-that-name-a-project).

## 3. Test it

Post a sample event as the other system would. `supertag trigger test` signs the body with the
Trigger's secret and posts it to the Gateway. It reads the secret on your machine: the secret
file, or the credential from the credential store your environment selects. For a hosted
deployment's credential, add `--config supertag-deploy.yaml`.

```sh
echo '{"id": "run-1", "branch": "main", "conclusion": "failure"}' > event.json
supertag trigger test ci-failures --body event.json
```

It prints the Gateway's answer, such as `"delivery": "accepted"`. Run it again and the answer is
`duplicate`. List what the Trigger received:

```sh
supertag trigger deliveries ci-failures
```

Each delivery is `accepted`, `filtered`, `duplicate`, `refused`, or `bad_signature`. An accepted
one names the Run it queued, and a refused one gives the `reason` its Project took no turn.

## 4. Send events from the other system

The other system posts the JSON body to `<gateway>/triggers/<id>`, with the hex HMAC-SHA256 of the
exact body under the secret in the `X-SuperTag-Signature` header, after `sha256=`. With `curl`:

```sh
body='{"id": "run-4812", "branch": "main", "conclusion": "failure"}'
signature=$(printf '%s' "$body" | openssl dgst -sha256 -hmac "$(cat ci-trigger.secret)" -hex | sed 's/^.* //')
curl -X POST "$GATEWAY_URL/triggers/ci-failures" \
  -H "Content-Type: application/json" \
  -H "X-SuperTag-Signature: sha256=$signature" \
  --data "$body"
```

`GATEWAY_URL` is the Gateway's address: for a hosted deployment, its `https://` address plus
`/gateway`, such as `https://supertag.example.com/gateway`. The local Gateway that `supertag up`
runs listens only on this machine, so a system elsewhere needs a hosted Gateway, or a tunnel you
run to the local one. The Gateway answers:

| Status | Meaning |
| --- | --- |
| `202` | Recorded: accepted, filtered, or a duplicate. The body names which. |
| `400` | The body is not JSON. |
| `401` | The signature does not match. The delivery is recorded as `bad_signature`. |
| `404` | No Trigger has this ID, or it is disabled. |
| `409` | The Trigger's Project takes no new turn. The delivery is recorded as `refused`, and the body's `reason` says why. |
| `413` | The body is larger than 64 KB. |
| `503` | The Gateway cannot read the Trigger's secret file or credential. |

## Filters and deduplication

A filter tests one or more conditions on an event. Join conditions with `&&` to
require every one to match before the Tag wakes. The same rules apply to Triggers,
subscription previews and live subscriptions.

| Filter | Matches when |
| --- | --- |
| `$.conclusion == "failure"` | The field equals the value. |
| `$.conclusion != "success"` | The field is missing or holds another value. |
| `$.alert.severity` | The field exists. |
| `$.data.status == "failed" && $.data.branch == "main"` | A build failed on the main branch. |

A path starts with `$` and names fields with `.name` and array items with `[0]`, such as
`$.runs[0].status`. A value is a JSON string, number, `true`, `false`, or `null`. Inside a
quoted JSON string, `&&` is literal text. Filters do not accept parentheses or OR
expressions. For a subscription preview, every condition must use a projected
field. Include examples that satisfy only one condition to verify they stay quiet.

`dedupe` names the field that holds the source's own event ID, such as `$.id` or
`$.delivery.uuid`. An event whose ID an accepted event carried in the last 7 days is a duplicate.
Without `dedupe`, every matching event wakes the Tag when the Trigger names a Tag or Project.

## Route CRM events and scheduled checks to one duty

A **Role** describes work that Tags can take on. A standing responsibility is a duty that can
receive events. For example, a sales team can check new leads as they arrive and scan for
overdue leads every hour. Neither action opens a Project.

First assign the `sales` Role to at least one Tag. Give its `follow-up` responsibility
`standing: true` and a limit such as `taskLimit: 100`. See [Roles](../reference/resource-model.md#role-responsibilities).
Create a secret as above and apply this Trigger manifest.

```yaml
apiVersion: supertag/v1
kind: Trigger
metadata:
  name: crm
spec:
  role: sales
  responsibility: follow-up
  secret: {file: ./crm.secret}
  dedupe: "$.id"
  prompt: "Check this lead and report any overdue response. {{event}}"
```

Send signed events such as `{"id":"crm-51","lead":51}` to `/triggers/crm`. Use unique event
IDs across all sources for the duty. SuperTag refuses a missing ID and suppresses repeats for
seven days across Triggers targeting that duty, even when the holder changes.

A **Schedule** wakes a Tag at a specified time. Add an hourly check for the same duty.

```sh
supertag schedule create --role sales --responsibility follow-up --every '0 * * * *' 'Check for overdue leads and report exceptions.'
```

Each accepted event or check starts a fresh Session for the active holder whose Tag ID sorts
first. The holder needs access to the CRM to check other leads. If the duty is paused, has
no holder or has reached its limit, a Trigger records a refusal and a Schedule counts a missed
occurrence.

### Read a routine result or answer an exception

An operator can look up the Run that handled a lead with `supertag trigger deliveries crm`.
For the hourly check, find `last_run_id` with `supertag get schedule ID`. Use
`supertag get run RUN_ID` to read the result. Routine replies stay on the Run.

When a lead has no owner, the Tag can call `ask` with “Lead 51 has no owner. Who should
handle it?” and finish its turn. The question goes to the operator inbox. To answer,
use the Run ID shown on the question.

```sh
supertag get inbox-item --kind question
supertag get question RUN_ID
supertag question answer RUN_ID "Route this lead to the West sales desk."
```

Only operators can read or answer a duty question. An answer starts another turn in the
same Session and counts against the duty's limits. If the Tag no longer holds the duty
or the duty has no allowance left, the question stays open. A new holder receives
new events only.

## Change or remove a Trigger

Apply the manifest again after changing it. Set `enabled: false` to refuse events for a while.
`supertag get triggers` lists the Triggers, and `supertag delete trigger ci-failures` removes one
and its deliveries; turns it already queued still run.
