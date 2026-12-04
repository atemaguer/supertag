# Give a Tag a mailbox

Give a **Tag**, a persistent, proactive, multiplayer AI actor with its own identity,
responsibilities, permissions, and work history, its own email address. People you allow write to
that address, and the Tag answers in the same email thread.

A **collaboration surface** links SuperTag to an external work tool. The **Gateway** is the
SuperTag service that carries collaboration surface traffic. For email, it reads one mailbox over
IMAP and sends over SMTP. It dials both servers itself, so it works on a laptop with no public
URL. See the [glossary](../reference/glossary.md) for other terms.

Email is a first, small version of this surface. Read [What it does not do](#what-it-does-not-do)
before you rely on it.

## Who can reach the Tag

A message becomes work for the Tag only when all of these hold:

1. **The sender is on the allow-list.** The message has exactly one `From` address, and it matches
   an `allowed-senders` entry: a whole address, or `@DOMAIN` for everyone at exactly that domain.
2. **The mailbox provider vouches for the sender's domain.** A `From` address is only a claim, and
   anyone can write any address there. Your provider checks the claim when the message arrives
   and records the outcome in an `Authentication-Results` header under its own name, such as
   `mx.google.com`. SuperTag reads only the headers that start with exactly the name you
   configure. At least one must report a DMARC result, and every DMARC result must be
   `dmarc=pass` for the `From` address's exact domain. The setting is required. No mode trusts
   `From` on its own.
3. **It does not say it is automatic.** SuperTag ignores mail with any `Auto-Submitted` value
   other than `no`; `Precedence: bulk`, `list`, `junk` or `auto_reply`; a `List-Id`,
   `X-Autoreply` or `X-Autorespond` header; an empty `Return-Path`; a sender named
   `mailer-daemon`, `postmaster`, `noreply`, `no-reply`, `donotreply` or `do-not-reply`; and
   anything the mailbox sent itself. The log line names the rule that applied.
4. **It is under the hourly limits.** One conversation gets at most 10 turns an hour, one sender
   at most 30 over all conversations, and the whole mailbox at most 300. The limits are fixed.
5. **It is small enough.** SuperTag ignores a message over 8 MiB, or with more than about 256 KiB
   of text.
6. **Its deciding headers are plain.** SuperTag ignores a message when one of the headers named
   in this list is not valid text, or has its name written loosely, for example with a space
   before the colon.

SuperTag ignores every other message. It marks the message read, writes one line with the reason
to the Gateway log, and sends nothing back, because an answer to a forged sender would reach
someone who never wrote.

The authentication rule rests on one assumption: **your provider removes any incoming
`Authentication-Results` header that already carries its own name.** The standard (RFC 8601)
requires that. If your provider does not, a sender could forge the header along with the address.
A header that almost carries the name, for example in quotes or followed by an unusual space,
makes SuperTag ignore the message. A sender's domain must also publish DMARC, or the provider
reports `dmarc=none` and SuperTag ignores the message.

DMARC vouches for the domain, not for the part before the `@`. A whole-address entry such as
`alice@example.com` is therefore only as strong as `example.com`'s own controls: if that domain
lets one of its users send as another, SuperTag cannot tell.

Automatic mail that does not mark itself in one of the ways above is not detected. The hourly
limits bound it. An autoresponder that answers inside the thread gets 10 answers an hour. One
that starts a new thread with each answer gets 30 an hour, the limit for one sender. All senders
together get 300 an hour. Mail over a limit is ignored, not kept for later, so with a whole-domain
entry one sender writing from many addresses can use up the mailbox's hour for everyone.

## What the Tag reads and sends

The Tag reads the message's text parts in order, or a plain rendering of the HTML where there is
no plain-text part. It also sees the sender's address, the subject, the other `To` and `Cc`
addresses, and how many attachments were left out. Mail is text from an allowed person and nothing
more: no header selects a Tag or changes a SuperTag setting. SuperTag tells the Tag how long the
sender's text is and that an external person wrote it, so text that imitates SuperTag's own lines
stays what it is.

Each admitted message is one **Task**, one turn of the Tag's work. One sender's messages in one
email thread continue one **Session**, the Tag's thread of work, so the Tag remembers the
conversation. A thread with two allowed senders is two separate conversations: each sender has
their own Session and gets only the answers to their own messages.

The Tag never sends as a person. Every reply:

- comes from the mailbox's own address, with the Tag's ID as the display name;
- goes only to the sender it answers, never to the other `To` or `Cc` addresses;
- is plain text, in the same thread, with the subject `Re:` and the original subject;
- is marked `Auto-Submitted: auto-replied` and `X-Auto-Response-Suppress: All`, which ask
  autoresponders not to answer it;
- ends with this line: "Written by an AI agent (a SuperTag Tag) on behalf of the organization
  that runs this mailbox."

## Before you start

- A mailbox for the Tag alone, with IMAP and SMTP access and a password. Many providers issue an
  app password for this.
- The name your provider writes `Authentication-Results` headers under. Open any message the
  mailbox received, view its source, and find the `Authentication-Results:` header. It must start
  with a name followed by `;`, as in `mx.example.net; dmarc=pass ...`. That name is the value to
  configure. A provider whose header starts with a result instead, with no name, cannot be used
  in this version: SuperTag never admits its mail.
- The `supertag` CLI installed, and a Tag. `supertag init` creates one.

## 1. Connect the mailbox

```sh
supertag setup surface email \
  --tag lead \
  --address lead@agents.example \
  --imap imap.example.net:993 \
  --smtp smtp.example.net:465 \
  --authentication-results mx.example.net \
  --allowed-sender alice@example.com \
  --allowed-sender @partner.example
```

Setup asks for the password without showing it. It logs in to both servers, stores the password
in the credential vault, and records the mailbox in `supertag.yaml`. For non-interactive setup,
provide `EMAIL_PASSWORD`. The mailbox address is also the user name on both servers.

Both connections require TLS and check the server's certificate. IMAP uses TLS from the first
byte, usually on port 993. SMTP uses TLS from the first byte on port 465, and STARTTLS on any
other port, usually 587.

## 2. Restart the local services

Stop `supertag up` and start it again. The Gateway then reads the mailbox every 30 seconds.

## The entry in supertag.yaml

Setup writes this entry. You can edit everything in it by hand. It never holds the password,
which stays in the credential vault at `surface/email/NAME`:

```yaml
surfaces:
  email:
    provider: email
    account: lead@agents.example
    tag: lead
    imap: imap.example.net:993
    smtp: smtp.example.net:465
    authentication-results: mx.example.net
    allowed-senders:
      - alice@example.com
      - "@partner.example"
```

## A Gateway you run yourself

`supertag up` starts the connector from the entry above. A Gateway started with
`supertag gateway` reads the mailbox when it has `--email-state-directory DIR`, a private directory
for thread records and reply receipts, and these variables:

| Variable | Value |
| --- | --- |
| `SUPERTAG_EMAIL_ACCOUNT_ID` | The surface's name. The connector account is `email/NAME` |
| `SUPERTAG_EMAIL_TAG_ID` | The Tag the mailbox belongs to |
| `SUPERTAG_EMAIL_ADDRESS` | The mailbox's address |
| `SUPERTAG_EMAIL_IMAP`, `SUPERTAG_EMAIL_SMTP` | Each server as `HOST:PORT` |
| `SUPERTAG_EMAIL_AUTHENTICATION_RESULTS` | The name your provider writes `Authentication-Results` under |
| `SUPERTAG_EMAIL_ALLOWED_SENDERS` | Comma-separated addresses and `@DOMAIN` entries |
| `SUPERTAG_EMAIL_PASSWORD` | The password. Without it, the Gateway reads `password` from the credential vault at `surface/email/NAME`, or at `SUPERTAG_EMAIL_CREDENTIAL_ID` |
| `SUPERTAG_EMAIL_POLL_SECONDS` | Optional. How often to read the mailbox; 30 by default |

That Gateway must be enrolled with `--all-tags`, as the
[connector contract](../reference/connector-contract.md#credentials) describes.

## Check that it worked

Send a message to the mailbox from an allowed address. Within a minute the message shows as read
in the mailbox, and when the Tag finishes, its reply arrives in the same thread.

## What it does not do

- **Attachments.** The Tag is told how many there were and sees none of them.
- **Reply to all.** Only the sender gets the reply.
- **Start a thread.** The Tag answers mail. It cannot write to someone first.
- **Several Tags on one mailbox.** One mailbox belongs to one Tag, and the local Gateway serves
  one mailbox.
- **Join a running turn.** A message that arrives while the Tag works on the thread waits and
  runs as its own turn.
- **Per-sender policy.** A mailbox is not a Surface Account, so it has no surface locations, and
  `supertag tag update --add-location` does not apply. Everyone on the allow-list reaches the
  same Tag with the same permissions.
- **Several Gateways reading at once.** Gateways that share the mailbox take turns: only the one
  that holds the account's delivery ownership reads and sends. Each needs its own state
  directory.
- **Addresses outside ASCII**, and sign-in with OAuth instead of a password.

## Rules

- The mailbox password stays with the Gateway. See
  [credential storage](../reference/credential-storage.md).
- SuperTag marks a message read only after the Control Plane, the service that stores your
  organization and accepts work, accepted it, or after SuperTag ignored it for good. If the
  Gateway stops in between, it reads the message again, and the Control Plane recognizes it by the
  mailbox's `UIDVALIDITY` and the message's `UID`. The Tag still gets one turn.
- The Gateway keeps each thread's sender, subject, and message IDs in its state directory, and
  writes them before it offers the message to the Control Plane. A reply whose thread record is
  missing fails, and so does one whose recipient is no longer on the allow-list. SuperTag never
  guesses a recipient.
- If the SMTP server cannot be reached, the reply waits and is tried again. If the server refuses
  the message for now (a 4xx answer), SuperTag tries again once a minute for an hour, and later
  replies wait behind it; then the reply fails. If the server refuses the message for good, the
  reply fails at once. If the connection breaks while the message is being sent, the reply is
  recorded as uncertain and is not sent a second time.
- Reading an older message again never changes which message a conversation's next reply
  answers.
- Marking a message unread makes SuperTag read it again. It does not start a second turn.

## If something goes wrong

- **No reply.** Read the Gateway log. Each ignored message has a line that starts with
  `email/NAME: ignored message` and gives the reason.
- **"the provider reported no DMARC result".** The `authentication-results` value does not match
  the name in the header, the header carries no name, or the sender's domain publishes no DMARC
  policy.
- **"its conversation, its sender, or the mailbox reached the hourly limit".** Wait an hour, and check whether an
  automatic sender is answering the Tag.
- **"its sender is not on allowed-senders".** Add the address, or its `@DOMAIN`, and restart.
- **"reading the mailbox failed".** Check the IMAP host, port, and password. Run setup again to
  store a new password.
- **The Tag never runs.** Follow the [first-reply checklist](../guides/troubleshooting.md).

## Next

- [Connector contract](../reference/connector-contract.md) for the calls this surface uses
- [collaboration surface guides](README.md)
