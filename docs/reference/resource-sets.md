# Resource Sets

A **Resource Set** is a shared limit on work. For example, two [Tags](glossary.md#tag),
the AI actors that do the work, can share three execution slots and a daily token budget.
Use one when separate [Tasks](glossary.md#task), each a single turn of work, compete for
the same capacity.

The [Control Plane](glossary.md#control-plane) schedules work. It checks every applicable limit
before granting a [Task Attempt](glossary.md#task-attempt), one execution or retry of a Task.
It can enforce how many attempts it grants. **Spend and token limits control new starts based
on reservations and reports. An external provider can still bill more.**

## Share a pool

Save this as `limits.yaml`. The two Tags belong to a [Team](glossary.md#team), a group of
Tags and people. Together they can hold three slots. The extra limit on `reviewer` lets
it hold only one of those slots.

```yaml
apiVersion: supertag/v1
kind: ResourceSet
metadata: {name: engineering}
spec:
  resources:
    - {resource: execution.concurrent, unit: count, limit: 3}
    - {resource: execution.starts, unit: count, limit: 40, period: hourly}
    - {resource: tokens.total, unit: tokens, limit: 100000, period: daily, reserve: 10000}
---
apiVersion: supertag/v1
kind: ResourceSet
metadata: {name: review}
spec:
  resources:
    - {resource: execution.concurrent, unit: count, limit: 1}
---
apiVersion: supertag/v1
kind: Tag
metadata: {name: builder}
spec: {instructions: Build the release.}
---
apiVersion: supertag/v1
kind: Tag
metadata: {name: reviewer}
spec: {instructions: Review the release., resourceSets: [review]}
---
apiVersion: supertag/v1
kind: Team
metadata: {name: release}
spec: {members: [builder, reviewer], resourceSets: [engineering]}
```

Preview the changes, apply them, then check the balance as an operator.

```sh
supertag diff -f limits.yaml
supertag apply -f limits.yaml
supertag get resource-set
supertag describe resource-set engineering
supertag resource-set usage engineering
supertag placement explain TASK_ID
```

A Task waits in the queue if any limit lacks room. The placement explanation names the
blocking set, how much is available and how much the next claim needs. For example, if
a 15-cent pool has spent 6 cents, a Task that needs 10 cents waits even though 9 cents
remain. Other eligible work can still start.
A slot becomes available on release. A budget needs enough room for a whole reservation.
Wait for settlement or a reset, or raise the limit and apply the manifest again.

## Which limits apply

- Set `spec.organization: true` on a Resource Set to cover every Tag on this Control Plane,
  including future Tags. The default is `false`.
- List set IDs in `spec.resourceSets` on a Tag, [Role](glossary.md#role) or Team. A Role
  describes a job. All its active holders share the pool. A Team's limits cover every member
  Tag and every Team beneath it, including memberships outside a Tag's home Team.
- Every distinct set must have room. Multiple paths to the same set count once. Use separate
  IDs for independent budgets. A smaller pool caps a group's use and gives it no priority
  over others. No slot or budget share is guaranteed in advance.
- Omit `resourceSets` to keep a holder's bindings. Use `resourceSets: []` to clear its own list.
  Each holder can name up to 64 sets. Operators can also use `--resource-set` on
  `supertag tag put`, `supertag team create` and `supertag team update`. Repeat the flag to
  replace the list or pass `none` to clear it.
- The scheduler uses the current sets for each new claim, including retries and work already
  queued. The claim keeps the rules and revision it took. Editing membership never moves old
  charges. A newly attached set covers subsequent claims. Accepted permissions stay unchanged.
- A person's request also counts and must fit. The Tag's [start rate](scheduling-and-recovery.md#start-rates),
  [Project](glossary.md#project) budget and individual Task limits still apply independently.

## Limits and units

Each set holds 1 to 32 entries in `spec.resources`. Each pair of `resource` and `unit` may
appear once. Use positive integers through 9,007,199,254,740,991 for `limit` and any required
`reserve`. An unknown meter or incompatible unit fails validation.

| Resource | Unit | What counts | Enforcement |
| --- | --- | --- | --- |
| `execution.concurrent` | `count` | One slot per outstanding claim, including cleanup and uncertain execution | Strict at claim. Omit `period` and `reserve` |
| `execution.starts` | `count` | One per claim, even if it expires before execution | Strict at claim. Omit `reserve` |
| `tokens.input` | `tokens` | Reported input, including cached input | Reservation and reported usage |
| `tokens.output` | `tokens` | Reported output | Reservation and reported usage |
| `tokens.total` | `tokens` | Reported total or input plus output | Reservation and reported usage |
| `inference.spend` | Three uppercase currency letters | Reported or estimated cost in minor units of that currency | Reservation and reported usage |

For example, this entry allows a daily budget of 100 US dollars. Each claim reserves 5 dollars.

```yaml
- {resource: inference.spend, unit: USD, limit: 10000, period: daily, reserve: 500}
```

Set `period` to `hourly` or `daily` for fixed windows starting on the UTC hour or at
midnight UTC. Omit it for a cumulative budget. Usage belongs to the window when the claim
was granted, even if the work finishes later. The full budget becomes available at the
next boundary. A burst can span two windows. A concurrent slot stays occupied across resets.

## Reservations and settlement

The scheduler reserves all required amounts together. For tokens and spend, choose a
conservative `reserve` per attempt, at most the limit. With a 10,000-token reservation,
a report of 6,000 shows 6,000 used and 4,000 held. A normal finish returns the 4,000.
A report of 12,000 counts in full. The scheduler will withhold new claims that no longer fit.

For example, two attempts can each reserve 2 cents from a 5-cent pool. If both report
3 cents, the pool records 6 cents used. Further claims wait until the pool has room again.

- Repeating a claim or usage report with its original operation or sequence counts once.
  Later cumulative reports replace earlier evidence. Different currencies stay separate.
- An expired claim that never started returns its slot and its estimates. A running attempt
  that loses its lease retains its slot until SuperTag resolves the outcome. Cancellation
  also waits for cleanup. See [interrupted execution](scheduling-and-recovery.md).
- A started attempt without matching evidence costs its reservation on settlement.
  Interrupted work keeps at least the reservation. The ledger distinguishes a missing
  observation from a reported zero and marks estimated charges.
- The [harness](glossary.md#harness) runs the model. Reports may arrive late or never arrive.
  The scheduler does not stop an active run when a report crosses a limit. Direct API calls,
  subprocesses and outside credentials can escape observation. These settings do not limit
  machine memory, GPU use, external requests or the number of physical processes.

## Operator API

Use the [Control Plane API](control-plane-api.md) with the `resource-sets` capability.
Upgrade every Control Plane replica and [Gateway](glossary.md#gateway), the endpoint clients
connect to, before enabling these limits. Check that `ListResourceSets` succeeds through
that endpoint before sending bindings. Older endpoints can ignore new fields on existing calls.
`PolicyCatalog` provides `PutResourceSet`, `GetResourceSet`, `ListResourceSets`,
`DeleteResourceSet` and `GetResourceUsage`. Writes use an operation ID for retries.
Supply `expected_revision` when replacing or deleting a set. The CLI accepts the JSON
contents of `spec` plus `setId` with `supertag resource-set put FILE`.

Use `PutTagRequest.resource_sets`, `Role.resource_sets` and `UpdateTeamRequest.resource_sets`
with an `ids` list, or `CreateTeamRequest.resource_set_ids` when creating a Team.
`GetResourceUsage` accepts a stable `set_id`, `limit` and `cursor`. It returns current
`balances` and a page of `entries` newest first. Each entry records the rule,
revision, Tag, Task and time (`recorded_at_ms`). A successful claim names its Task Attempt.
The first time a rule revision blocks a Task, `blocked_by` records the balance that held
it back. Repeated polls add no more entries for that wait. A wait consumes nothing.
Use `next_cursor` with `supertag resource-set usage SET_ID --cursor CURSOR` to continue.

Add `used` and `held` to see what counts against a limit. Check `observed` and `estimated`
for the evidence behind a charge. For example, to read a pool with the Python SDK, use
the Gateway URL and operator token from your environment.

```python
import os
from supertag.gateway_client import GatewayClientSync, policy

with GatewayClientSync(
    os.environ["SUPERTAG_GATEWAY_URL"], os.environ["SUPERTAG_OPERATOR_TOKEN"]
) as client:
    usage = client.policy.GetResourceUsage(
        policy.GetResourceUsageRequest(set_id="engineering"), timeout=5
    )
    for balance in usage.balances:
        rule = balance.rule
        unit = rule.unit
        if rule.resource == "inference.spend":
            unit = "US cents" if unit == "USD" else f"{unit} minor units"
        print(rule.resource, balance.used + balance.held, "of", rule.limit, unit)
```

With the TypeScript SDK, call `client.policy.getResourceUsage({ setId: "engineering" })`
on a connected Gateway client. Its 64-bit amounts are `bigint` values.

Detach the set everywhere and turn off `organization` before deleting it. Preview with
`supertag delete resource-set SET_ID --expected-revision REVISION --dry-run`.
History remains available by ID. Changing a limit or restoring the same ID keeps prior
charges for that meter and unit within the selected window.
