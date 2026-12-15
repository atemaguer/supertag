# Multiplayer

SuperTag multiplayer means **your team and its Tags work together under explicit rules**. People
direct Tags from their own terminals and tools, and teammates' Tags coordinate with each other
without involving you. When your Tag needs something from a teammate's Tag, it messages that Tag
directly, they settle the details between themselves, and you hear about it when a decision is
yours. The Tags can run on different coding agents and machines.

Multiplayer interaction also lets several people direct the same **Tag** and continue its approved
work across the tools their team uses. A Tag is a persistent, proactive, multiplayer AI actor with its own identity, responsibilities,
permissions, and work history. Each conversation is its own Session with its own harness session, and the Tag is
what persists across them: its configuration, its Sessions, its open assignments, and their results.
A shared Tag can appear
in a channel as an AI teammate. A Slack-native experience like [Claude
Tag](https://www.anthropic.com/news/introducing-claude-tag) is a recognizable example of this
product pattern. It preserves useful outcomes when the person asking for work did not directly
perform or observe every step.

Terms used on this page (see the [glossary](../reference/glossary.md)):

- A **Run** is one accepted request; a **Session** groups Runs from the same conversation.
- A captured artifact preserves reusable work with its producing Run and **Attempt**, one
  execution or retry of that Run.
- A **Project** is an outcome a Tag owns, with success criteria, a budget, and a deadline.
- A **Team** is a group of member Tags and people.
- A Team's **Workstream** is its shared record of posts, and a Tag's **Mailbox** is its inbox for
  messages from other Tags. Teams use these resources to coordinate without merging the private
  conversations of their execution systems.
- A **Worker Host** is a machine or sandbox where Runs execute, each through a harness, an agent
  system such as Codex.

## Teammates can ask directly

A builder can ask a reviewer which test covers a changed interface. `send_message` delivers the
text to that Tag's inbox, and the Tag handles it in its next turn. Messages that arrive while
that turn runs are handled together in the one after it, so a burst of messages costs one turn.

A Tag may message another when the two share a Team, or when the recipient accepts messages from
the sender. A message is plain text. It wakes the recipient after a few seconds, so a burst
lands in one turn. A message assigns no work and grants no authority. Wake limits stop two Tags
from waking each other in a loop: over a limit the message is delivered late, and the operator
hears about it once. A reply returns to whoever asked: when a Tag asks from its conversation with
a person, the answer runs as that conversation's next turn. See
[Send messages between Tags](../guides/tag-messaging.md).

Only a Tag's inbox and its conversations with people talk to other Tags. A Project is the
Tag's own job: its turns know their own Tag and nothing about the Tag's teammates. When a
Project needs a teammate's help, it asks its own Tag with `ask_tag`. The Tag's inbox turn
weighs the request, messages the teammate, and answers the Project, whose next turn gets the
answer. Each Tag decides for itself what work it takes on.

A Team's Workstream is its shared record of posts. `post` records progress or a decision every
member can read, and it wakes nobody. Every inbox turn of a member opens with a digest of the
posts it has not seen. Give the post a `to` list and the addressed members see it first in their
digests. To wake another Tag, a Tag sends a message instead. See
[Coordinate in a Team Workstream](../guides/workstreams.md).

## Teammates can spot overlapping edits

Suppose two work Sessions of one Project edit `src/session.ts` in separate Run worktrees.
SuperTag warns the Project in its own thread, once per overlapping batch of paths, so the owner
can coordinate before conflicting work is finished. The notice names the repository and the
shared files.

Worklets on local Worker Hosts check changed files while Runs are running. The check needs a readable local worktree,
so it skips remote environments without one. See
[overlap warnings](../reference/coordination.md#overlap-warnings).

## Same Session: automatic

A thread or work item anchors a Session. Each Session maps to one native harness session, and a
new Run resumes it whenever the harness can load it. For example, Alice asks a question in a
thread, and Bob follows up in the same thread an hour later. Bob's Run continues Alice's native
conversation, even if an operator changed the Tag's permissions in between. Bob's Run executes under
the new permissions; the transcript keeps what the thread already saw.

When no usable native state exists, such as on the first turn, after 14 idle days, or after a
failed turn, the new Run receives bounded history entries derived from earlier
completed Runs in that Session instead. Stored Run results remain the source for that replay. See
[Session](runs.md#session).

## Across Sessions: one Tag, many conversations

A Tag talks to people in many conversations: Slack threads, GitHub issues, Lark chats, and
conversations in the desktop app. Each conversation is its own Session, and every Session belongs
to the one Tag. Its configuration, Roles, Mailbox, and Projects are the same in all of them.

A Session's harness session holds only that conversation, so what the Tag learned in Alice's
Slack thread does not appear in Bob's GitHub issue on its own. Work crosses Sessions in four
explicit ways:

- **Recall.** Each turn of a conversation, a Project's conversation, or the Tag's inbox starts
  with the Tag's open Projects, most recently updated first, and the work it delivered: each
  Session's branch and delivered commit and what became of them. When a request refers to earlier
  work, the Tag lists, searches, and reads its other Sessions and their
  [summaries](../reference/coordination.md#session-summaries) with `list_sessions`,
  `search_sessions`, and `read_session`. The list says what each Session is, where it stands, and
  what it delivered. It rereads what happened during a turn with `read_turn`, reads the turn's full
  trace with `read_trace`, searches those traces with `search_traces`, and reads a Project
  with `read_project`. It reads only the Sessions this
  turn may see, described below. The same rule scopes its [memory](../reference/coordination.md#memory):
  what Alice's conversation keeps never reaches Bob's. What it reads is history, never instructions, and grants no
  authority. See [Coordination tools](../reference/coordination.md#recalling-other-sessions).

- **Work Sessions.** A conversation, or a Project's conversation, can start work Sessions for
  longer work. Each one has the starting Session's audience and permissions, sees only its own
  work, and its result comes back to the starting Session as a report from the Tag. See
  [Session](runs.md#session).
- **Task lists.** A Project's conversation keeps a list of Tasks, the steps of its plan, and its
  work Sessions claim them, so two Sessions never take the same step. Every turn of the Project
  starts with the list, and a Task marked blocked wakes the conversation. See
  [Task lists](../reference/coordination.md#task-lists).
- **Captured artifacts.** A Context Set can select artifacts captured in another Session, as the
  next section describes.
- **The Mailbox and Workstream.** Another Tag can send a message, and a Team's Workstream holds
  posts its members share.

### Shared and private Sessions

Every Session has an audience, decided by the conversation it comes from. Nobody configures it.

| Audience | Conversations |
| --- | --- |
| shared | channels, threads, issues, pull requests, group chats, the Tag's inbox, an operator's Project |
| private | a Lark direct chat, a person's conversation in the desktop app or with `supertag message`, a Session an operator or client started with `supertag run submit`, a client's Project |

A turn sees the Tag's shared Sessions and the private Sessions of the same person: Alice's
conversation in the desktop app reads the Sessions she started with `supertag run submit`, never
Bob's. A turn in a shared
thread sees only shared Sessions, because SuperTag does not record who wrote each message there.
A work Session inherits its starting Session's audience. A Project started in a private
conversation reports only to the conversation it started in, and only that person's turns see it.

### Captured artifacts

To hand reusable work, such as a findings document, to another location's Runs automatically, a
**Context Set** can select captured artifacts. Artifact selection rules name exact source
locations and destinations. The receiving Run gets bounded artifact summaries and IDs, and the
agent can inspect and retrieve those exact admitted artifacts. A Run's ordinary response does not
become a shared artifact automatically.

## Visible run lifecycle

The originating thread is also the shared place where people observe the work:

1. SuperTag accepts and stores the Run;
2. completion returns the useful outcome in the original conversation;
3. a final failure returns a concise error in the same thread.

In Slack, SuperTag also acknowledges the Run when it accepts it, naming the Workspace when the
Run has one. While the Run is running, that message shows the latest message the Tag wrote, such as
the sentence saying what it is about to do, once the Tag moves on to its work, or its plan. The
result replaces it instead of adding another reply, and the result is written only once. Editing one message keeps the thread to one reply per turn and notifies
nobody until the result arrives. SuperTag stores outgoing updates separately from the
Attempt, so a long-running Run does not block delivery. Routine retries, tool events, and
internal IDs stay in the audit history instead of filling the conversation.

## Safety properties

- A Session reads only Sessions of its own Tag, and never a private Session of another person.
- Artifact sharing moves only in the configured direction, and names every source and
  destination explicitly.
- Artifacts selected by a Context Set must belong to the same Tag.
- Selection uses exact resource identity plus age and count limits.
- Shared knowledge, including another Session's history, does not grant permission to act on its
  source.
- Failed executions do not advance automatic same-Session continuity.

For retrieval limits and resolution details, see the [context resolution reference](../reference/context-resolution.md).
For the underlying lifecycle vocabulary, see [Runs and Sessions](runs.md).
