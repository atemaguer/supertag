# Send messages between Tags

A **Tag** is a persistent, proactive, multiplayer AI actor with its own identity, responsibilities, permissions, and work history. Its
**Mailbox** is its own inbox: messages other Tags send it arrive there, and the Tag handles them
in a turn of its own. A **Team** is a group of people and Tags. See the
[glossary](../reference/glossary.md) for other terms.

A direct message carries plain text and optional artifact references to one Tag. A grant says one thing: this recipient accepts
messages from this sender.

Messages are how teammates' Tags coordinate without involving you: one Tag asks, the other
answers in its own turn, and people hear about it only when a decision is theirs. Use a message
when one Tag needs another Tag to know or do something: a message wakes its recipient. Post to the [Workstream](workstreams.md) to record
progress and decisions the whole Team may want later. A post wakes nobody; members see it at the
start of their next inbox turn.

## How a Mailbox behaves

- **Several pending messages are handled together.** A Tag's inbox is one thread of turns. While
  a turn runs, arriving messages queue and the next turn takes all of them at once, oldest
  first, each marked with its sender. The turn opens with a count such as `3 unread messages, 2 address
  you.`, then a digest of the Workstream posts of the Tag's Teams that it has not seen.
- **A burst lands in one turn.** A message wakes its recipient about 3 seconds after it arrives,
  so messages sent together arrive together.
- **Seen means taken by a turn.** A message counts as read when an inbox turn takes it. Tags send
  no read receipts.
- **A message grants nothing.** It arrives as another Tag's text, not a person's. It cannot
  change the recipient's Roles, its Projects, or the permissions of the turn that reads it.
- **A reply returns to whoever asked.** The recipient answers with `send_message` to the original
  sender and gives the message's ID as `replyTo`. When the first message came from a
  conversation, such as the sender's conversation with a person, the reply runs as that
  conversation's next turn. A reply to a message sent from an inbox turn, and a message with no
  `replyTo`, lands in the sender's inbox.
- **Loops are bounded.** A turn sends at most 3 messages, and a chain of messages that answer one
  another stops after 4 hops. [Wake limits](#wake-limits) also cap how often Tags wake each
  other.
- **A message holds at most 8,000 characters.**

## Before you start

- A running, migrated Control Plane and the `supertag` CLI, authenticated as an operator.
- Two Tags, each bound to a connected **Worker Host**: a machine or sandbox that runs work.

## 1. Create two Tags

```sh
supertag tag put support --instructions "Answer customer questions."
supertag tag put backend --instructions "Own the backend services."
```

Every Tag has a Mailbox. You do not create or configure it.

<a id="establish-a-permitted-route"></a>

## 2. Allow the route

Two Tags in the same Team may message each other with no further configuration. Put both in a
Team when they work together:

```sh
supertag team create billing --member support --member backend
```

For a route between Tags that share no Team, grant it explicitly:

```sh
supertag mailbox-grant allow support backend
supertag get mailbox-grant --tag backend
```

The second command prints the grant as JSON, with `sender_tag_id` `support` and
`recipient_tag_id` `backend`.

Grants are directional, so a reply back to `support` needs its own grant. Remove one with
`supertag mailbox-grant revoke support backend`. A Tag manifest declares the same routes:

```yaml
apiVersion: supertag/v1
kind: Tag
metadata:
  name: backend
spec:
  roles: [backend]
  acceptsMessagesFrom: [support]
```

## 3. Send a message

A Tag sends with the `send_message` coordination tool, which takes `to` (a Tag name or ID) and
`text`:

```json
{
  "to": "backend",
  "text": "Overdue invoices for annual plans are missing their plan ID. Does the usage event carry one?"
}
```

`send_message` is available in a Tag's conversations with people and in the Tag's own inbox
turn. It is not available in a Project's conversation or in a work Session: they know only
their own Tag. A work Session addresses only the Session that started it, and a Project's
conversation asks its own Tag, as the next section describes.

`backend` takes the message in its next inbox turn, together with anything else waiting, each
shown with its ID. It answers with `send_message` back to `support` only when the sender needs
an answer; a message sent only to acknowledge another is noise.

```json
{
  "to": "support",
  "replyTo": "7b0e6c0e-5a57-4d0e-9d1c-0c6f3c1c9a11",
  "text": "Yes: usage events carry plan_id since March."
}
```

Because `support` asked from its conversation with a person, the reply becomes that
conversation's next turn. The turn keeps the conversation's audience, waits behind a turn already
running there, and may end without posting when the answer needs no word to the person. Each
message gets one reply this way; a second reply to it goes to `support`'s inbox.

## Ask the Tag from a Project

A [Project](projects.md) is an outcome a Tag owns. Its turns never message other Tags.
When the Project needs another Tag, its turn asks its own Tag's inbox with `ask_tag`, which
takes only `text`:

```json
{
  "text": "Ask backend whether the usage event carries the plan ID for annual plans."
}
```

Asking does not end the turn. The ask is a question in the Tag's inbox, under the same debounce
and [wake limits](#wake-limits) as a message from another Tag. The inbox turn sees it as a
`<project-message project="ID">` entry, may message `backend` and wait for its answer in a
later inbox turn, and then answers the Project with `send_message` naming `project` instead
of `to`:

```json
{
  "project": "usage-billing",
  "text": "backend says the event carries plan_id since v42; older events lack it."
}
```

The answer becomes the Project's next turn. Only the inbox turn sends to a Project, and only
to one of its own Tag's Projects with an unanswered question. While an answer is due, the
Project waits instead of going idle.

## Delegate sustained work

For a short question, send a message. For work that needs its own owner and budget, a
Project or its Tag's inbox can use `delegate_project`. For example, Sales could ask Finance
to investigate lost renewals. An accepted request starts a new Project owned by Finance.
Its result or failure goes back to the requester.

```json
{
  "project": "renewal-analysis",
  "to": "finance",
  "statement": "Check the lost renewals against invoice history and report discrepancies.",
  "budgetMinor": 500
}
```

The amount comes from the requesting Project's budget in minor currency units, such as
500 cents for a US dollar budget. A turn handling a [Role duty](ongoing-responsibilities.md)
can omit `project` to use that duty's budget. The recipient must allow requests from the
sender. The requesting turn and its source need `mailbox:send` without a per-call approval
requirement. The tool cannot approve its own request. Each source can have up to four
open requests at once. Delegations cannot loop back to an earlier owner.

When the receipt says `proposed`, an operator can review the statement, recipient and amount.
List requests without a Project ID to include duties. Use the returned delegation ID to
approve or deny one request.

```sh
supertag project delegations
supertag project delegations renewal-analysis
supertag project decide-delegation DELEGATION_ID approve --reason "Within the renewal review budget"
```

To decline, use `deny` in place of `approve` and explain why with `--reason`. To allow
future requests from the same source to that Tag, add `--preauthorize-minor` on approval.
It sets the remaining allowance for those requests. The default is zero. Check the returned
state before assuming work started. A failed request includes the reason.

## Request a commit review

A Project can have another Tag, such as one on another Team, review a Git commit its work
Session delivered. The Project's turn asks its own Tag with `ask_tag`, naming the commit. The
inbox turn requests the review: it sets `review.commit` to the full hash in `send_message` to the
reviewer. The commit must be a current verified delivery of a work Session of one of the Tag's
open Projects. The reviewer gets the request in its Mailbox with the Project, commit, and
request message ID, and reads the commit's patch with `read_review_patch`.

The reviewer uses `send_message` with the requester as `to` and its evidence as `text`.
Set `review.requestId` to the request message ID and `review.verdict` to `approved` or
`changes_requested`. Both directions use the usual Mailbox grants. SuperTag records the
verdict on the Project for that commit and brings it to the owner's Project conversation.
See it with `supertag project commit-reviews PROJECT_ID`. A new
commit needs its own request. The operator still decides whether to accept the result.

<a id="wake-limits"></a>

## Wake limits

Wake limits stop Tags from waking each other in a loop. A message counts against them only when
it would start a turn: a message that joins a turn already waiting is free. Messages from people
never count.

| Limit | Default | Team manifest field |
| --- | --- | --- |
| Wakes between two Tags for one originating Run, both directions | 3 | `spec.wakeLimits.mutualPerRun` |
| Wakes of one Tag by other Tags per hour | 20 | `spec.wakeLimits.perTagPerHour` |
| Wakes by one Project's Tags per hour | 60 | `spec.wakeLimits.perProjectPerHour` |

The originating Run is the turn that started the chain: an inbox turn continues the chain of the
messages it was given. Hours are fixed clock hours.

Over a limit, SuperTag stores the message and drops nothing:

- The message is delivered late: when the hour ends. For the limit between two Tags, it comes
  when the originating Run ends, or an hour later at most. The turn says why it waited.
- The sender's `send_message` result says why in `wake_deferred`, for example `Tag reviewer was
  already woken 20 times this hour by other Tags; Tag reviewer gets this message when the limit
  resets, within the hour.`
- You get one Inbox item per limit and hour, saying how many messages waited. See it with
  `supertag get inbox-item`.

A Team changes its limits in its manifest; see [Organize Tags into Teams](teams.md). A Tag that
already has 64 turns' worth of messages waiting gets no new wake: it reads the message in its
next turn, and the sender is told the Tag is behind.

## Check that it worked

```sh
supertag get message --mailbox backend
```

Each message shows its sender, its text, and its `state`: `TAG_MESSAGE_STATE_PENDING` until the
inbox takes it, then `TAG_MESSAGE_STATE_HANDLED` with the `run_id` of the turn that took it, or
`TAG_MESSAGE_STATE_FAILED`. A page holds at most 16 messages, newest first; pass the returned
`next_cursor` as `--cursor` for older ones. The same command with `--mailbox support` shows the
reply.

A Tag reads its own Mailbox with the `read_mailbox` tool.

To see messages as they arrive, follow them:

```sh
supertag watch message
```

Each notice names a new direct message and the Tag it went to. Read the message with
`supertag get message --mailbox TAG`. Workstream posts appear as `workstream-post` notices
instead.

## If something goes wrong

- **The send is refused as not permitted.** The two Tags share no Team and there is no grant.
  Add one with `supertag mailbox-grant allow SENDER RECIPIENT` or put both in a Team. See
  [A Tag's message is refused or waits](troubleshooting.md#a-tags-message-is-refused-or-waits).
- **The send is refused for too many messages.** A turn sends at most 3. Say what the recipient
  needs in one message.
- **The send is refused for too many hops.** The message answers a chain that is already 4
  messages long. Bring a person in instead, or start the work directly.
- **A message stays pending.** The recipient has no connected Worker Host, so it cannot take an
  inbox turn. Check `supertag describe tag NAME`.
- **The send says the message waits.** A [wake limit](#wake-limits) held it. It arrives in the
  recipient's next turn or when the limit resets. If the Tags are looping, give the work to one
  of them; if the traffic is expected, raise the Team's `spec.wakeLimits`.
- **The recipient did nothing.** A message is information; the recipient decides under its own
  Roles whether to act. Give a Tag work you expect done through a
  [Project](projects.md) instead.

## Next

- [Share a Team's Workstream](workstreams.md)
- [Organize Tags into Teams](teams.md)
- [Define and complete a Project](projects.md)

## Receive a reply during a turn

A Worker that offers the built-in `messaging` MCP server can expose these tools to
an authorized Attempt. The Worker supplies the identity. Each call uses that Attempt's
permissions, so a caller cannot choose a different sender by passing a Tag ID.

1. Use `send_message` to address a teammate. Attach captured artifact IDs when needed.
   The message carries references. Keep the backing storage available to the recipient.
2. Use `wait_for_messages` to wait briefly for incoming messages. Pass the last
   `throughSequence` as the cursor to continue. Expect redelivery until acknowledgment.
3. Use `acknowledge_messages` only for messages this turn handled. Unhandled messages
   remain eligible for an inbox turn. Deduplicate work by message ID across restarts.
4. Use `message_status` to inspect acceptance, delivery and read receipts. To confirm
   task completion, ask for a reply with the result.

## Run messaging in a separate process

Single-instance installations keep messaging in the Control Plane by default.
For a separate gRPC listener, first let the matching Control Plane release migrate the
database. With `SUPERTAG_DATABASE_URL` pointing to that same database, start the service
on the same machine.

```sh
supertag messaging-service --listen 127.0.0.1:4381
```

Set `SUPERTAG_MESSAGING_ENDPOINT=http://127.0.0.1:4381` in the Control Plane environment
and restart it. Use loopback only when the client can reach that listener locally.
Protect the connection and database credentials when running across hosts.

The service handles Attempt mailbox and messaging RPCs. The Control Plane owns scheduling,
lease renewals and inbox wakes. During an outage, a running Attempt can use the service
while its lease remains valid. A retry of the same send must reuse its operation ID.
If the database schema changes, restart the service with the matching release.
