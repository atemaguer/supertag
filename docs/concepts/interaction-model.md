# How you direct your Tags

A **Tag** is a persistent, proactive, multiplayer AI actor. You can ask it a question,
schedule a follow-up, or give it a longer outcome to track. A **Session** is a thread
of conversation or work. Each turn is a **Run**.

A **Project** records a desired outcome and how success will be checked. The Tag that
owns it can work alone or coordinate with a **Team**, a group of people and Tags.

For example, ask a Tag to move the product to usage-based billing, with a passing
reconciliation suite and an independent review. A Project is useful when delivery needs several
pieces of work, reviews, or execution environments. A short question or a small edit can stay in a
conversation with the Tag.

## Talk to a Tag

A conversation with a Tag is a Session of its own. It can happen in the SuperTag desktop app,
in a Slack thread, or on a GitHub issue. A quick question gets an answer. For longer work the Tag
starts a work Session, tells you, and reports the result back in the same conversation. When the
work needs you, the question or approval appears there too, and your next message continues the
conversation. A Project's progress is in its own conversation and in `supertag describe
project`. See [Talk to a Tag](../guides/talk-to-a-tag.md).

## Declare an outcome, then steer the work

In a chat-and-run loop, you choose the next piece of work, read its result, and prompt again.
That gives you close control when you are exploring a problem. A declarative Project instead
states the desired result, evidence for completion, constraints, budget, and deadline. You can
describe a Project in plain language; declarative does not mean you must write configuration.

For the billing example, specify which plans must reconcile, what must remain compatible, and
whether a person must approve the result. The owning Tag plans the work, starts work Sessions for it,
and reviews what they report. When it needs another Tag, it asks its own Tag's inbox, which
messages that Tag. You
inspect progress, answer questions, and redirect the owner in the Project's thread when the
requirements change. You do not need to supply every next step.

Completion records an assessment and its evidence. SuperTag does not independently prove that
the assessment is true. Request a separate reviewer and human approval in the outcome when
those checks matter. The owner reports its assessment, and a person completes the Project, or
approves the assessment when the owner submitted it for review. A Project that asks you a question
waits for your answer: its turn ends, and the answer starts the next one. The question appears in
the operator inbox and in the Project overview.

The **Control Plane** stores the organization and schedules work. A **Worker Host** is a machine
or sandbox supplying execution capacity. Each Attempt runs there in a **Worker**, which
drives a **harness**, an agent system such as Codex or Claude Code. Work can span hosts and harness sessions while the Project
and its results remain recorded. See [Define and complete a Project](../guides/projects.md).

## Or use an operator thread

An operator thread is a coding-agent session, in Claude Code, Codex, or Cursor, given SuperTag's
skill instructions. It drives SuperTag through the CLI: it helps you turn a conversation into a
Project, inspect progress, and relay your decisions. It is a way to operate SuperTag, rather than
another organizational resource. Unlike a conversation with a Tag, nothing brings results back
into that thread on its own; it checks the inbox when you ask.

For example, use the thread to refine the billing acceptance criteria before starting work. Later,
ask it which results await review or why delivery has stopped. The session uses the SuperTag
access you configured; reading a skill does not grant additional permissions.

The operator session and the owning Tag have different responsibilities. The session helps
you direct the organization. The owning Tag coordinates the accepted Project. Closing the
operator thread does not delete the Project, although execution still needs a running
Control Plane and available Worker Hosts.

See [Run SuperTag from your coding agent](../guides/coding-agent-operator.md) for setup
and the working loop.
