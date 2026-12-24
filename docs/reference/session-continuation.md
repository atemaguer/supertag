# Session continuation

Configure each Worker Host with its own harness credentials, typically a provider API key.
The Control Plane handles placement. It never needs a list of provider accounts to continue a Session.

An operator can start a new Run in an existing Work Session or a Session used for direct Run submission.
Use this when a different eligible host should take the next turn and keep subsequent turns.

```sh
supertag session route start --operation-id move-42 --session work/EXAMPLE \
  --expected-run LAST_RUN_ID --target-host worker-b --new-conversation \
  -- "Continue from the verified workspace and run the tests."
supertag session route get move-42
```

Check the target's access to the Tag, harness, workspace and prior context first.
A local delivery held only on the original host prevents a move. Publish through a remote
workspace or continue on the holder. An uncertain Attempt needs resolution before moving.
The latest Run must be settled. Omitting the prompt repeats a failed request, so verify
that replay is safe. External side effects may already have happened.

The Run keeps the Session ID, bounded recap, Project context, permissions and verified workspace.
The new conversation starts without the previous native checkpoint or shared native memory.
The receipt describes the context carried across. Later Runs inherit `target_host` and
can resume the new native conversation. A missing target leaves work waiting.

Repeat the same request with the same operation ID to retrieve the receipt. A conflicting
request is refused. If a response is lost, `session route get move-42 --fence` either returns
the started Run or permanently prevents a late start with that ID. Without a fence an
unknown result is inconclusive. The operator RPCs are advertised as `session-continuation`.

## Upgrading from the experimental profile build

Drain routed work and reconcile outstanding operations before upgrade. Back up the database
and upgrade all components together. Schema 181 reserves the old wire fields and marks legacy
bindings as `:unassigned:`. This prevents a matching account alias from selecting a host.
Explicitly route affected Sessions to an authorized host before submitting more work.
