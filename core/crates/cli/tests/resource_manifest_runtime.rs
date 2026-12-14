#[path = "support/children.rs"]
mod children;
use children::reaped;
#[path = "../../../test-support/prerequisites.rs"]
mod prerequisites;
#[path = "support/protocol.rs"]
mod protocol;
#[macro_use]
#[path = "support/database.rs"]
mod database;

use std::{path::Path, process::Stdio, time::Duration};

use anyhow::{Context, Result, ensure};
use serde_json::Value;
use supertag_protocol::{
    authenticated_request,
    v2::{
        ApplySetDeclaration, GetTagRequest, GetTaskRequest, ProvisionTag, ProvisionTagsRequest,
        PutTagRequest, ReconcileApplySetRequest,
        manifest_relationships_client::ManifestRelationshipsClient,
        operator_client::OperatorClient,
    },
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

const CLI: &str = env!("CARGO_BIN_EXE_supertag");
const OPERATOR: &str = "fixture-operator-token";
const GATEWAY: &str = "stcr_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn cli(args: &[&str]) -> Command {
    let mut command = reaped(Command::new(CLI));
    command
        .args(args)
        .env_clear()
        .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", GATEWAY)
        .env("SUPERTAG_GATEWAY_CREDENTIAL", GATEWAY)
        .env("SUPERTAG_OPERATOR_TOKEN", OPERATOR)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn bind(mut command: Command) -> Result<(Child, String)> {
    let mut child = command.stdout(Stdio::piped()).spawn()?;
    let mut output = BufReader::new(child.stdout.take().context("missing endpoint")?);
    let mut endpoint = String::new();
    // A fresh PostgreSQL database runs every migration before the service binds.
    timeout(Duration::from_secs(30), output.read_line(&mut endpoint)).await??;
    ensure!(endpoint.starts_with("127.0.0.1:"));
    Ok((child, format!("http://{}", endpoint.trim())))
}

async fn command(gateway: &str, args: &[&str], success: bool) -> Result<String> {
    let (first, rest) = args.split_first().context("missing command")?;
    let output = timeout(
        Duration::from_secs(12),
        cli(&[first, "--gateway", gateway]).args(rest).output(),
    )
    .await??;
    let stderr = String::from_utf8(output.stderr)?;
    ensure!(output.status.success() == success, "{args:?}: {stderr}");
    Ok(if success {
        String::from_utf8(output.stdout)?
    } else {
        stderr
    })
}

async fn exercise(root: &Path, database_url: &str) -> Result<()> {
    let (mut plane, gateway) = bind({
        let mut command = cli(&["control-plane"]);
        command.env("SUPERTAG_DATABASE_URL", database_url);
        command
    })
    .await?;
    let input = root.join("organization");
    std::fs::create_dir(&input)?;
    let yaml = input.join("z-resources.yaml");
    std::fs::write(
        &yaml,
        r#"
apiVersion: supertag/v1
kind: Project
metadata: {name: release}
spec: {ownerTagId: builder, outcome: "Prepare a release."}
---
apiVersion: supertag/v1
kind: Tag
metadata: {name: builder}
spec:
  roles: [engineer]
  acceptsMessagesFrom: [reviewer]
  instructions: "Build the release."
---
apiVersion: supertag/v1
kind: Tag
metadata: {name: reviewer}
spec: {instructions: "Review the release."}
---
apiVersion: supertag/v1
kind: Role
metadata: {name: engineer}
spec:
  displayName: Release Engineer
  purpose: Ship verified releases.
  permissionSets: [engineering-read]
  contextSets: [release-practice]
---
apiVersion: supertag/v1
kind: ContextSet
metadata: {name: release-practice}
spec:
  items:
    - itemKey: "skill:release"
      type: supertag/skill
      version: 1
      config: {reference: release-skill}
---
apiVersion: supertag/v1
kind: PermissionSet
metadata: {name: engineering-read}
spec:
  permissions:
    - {target: runtime, action: "files:read"}
"#,
    )?;
    std::fs::write(
        input.join("a-team.json"),
        r#"[
      {"apiVersion":"supertag/v1","kind":"Team","metadata":{"name":"engineering"},
       "spec":{"members":["builder","reviewer"],
               "wakeLimits":{"mutualPerTask":5}}}
    ]"#,
    )?;
    std::fs::write(
        input.join("b-volumes.yaml"),
        r#"
apiVersion: supertag/v1
kind: Volume
metadata: {name: shared}
spec: {source: "s3://fixture-bucket/release"}
---
apiVersion: supertag/v1
kind: Volume
metadata: {name: archive}
spec: {source: "file:///var/lib/supertag/archive"}
"#,
    )?;
    let path = input.to_str().context("manifest directory path")?;
    let unknown = root.join("invalid.yaml");
    std::fs::write(
        &unknown,
        "apiVersion: supertag/v1\nkind: Role\nmetadata: {name: invalid}\nspec: {purpose: Verify, permissionSets: [missing]}\n",
    )?;
    let error = command(
        &gateway,
        &["apply", "-f", path, "-f", unknown.to_str().unwrap()],
        false,
    )
    .await?;
    assert!(error.contains("missing PermissionSet/missing"), "{error}");
    command(&gateway, &["get", "tag", "builder"], false).await?;
    command(
        &gateway,
        &["get", "permission-set", "engineering-read"],
        false,
    )
    .await?;

    let preview = command(&gateway, &["diff", "-f", path], true).await?;
    for expected in [
        "create Volume/shared",
        "create Volume/archive",
        "create ContextSet/release-practice",
        "create PermissionSet/engineering-read",
        "create Role/engineer",
        "create Tag/builder",
        "create Team/engineering",
        "assign Role/engineer to Tag/builder",
        "grant Mailbox access from Tag/reviewer to Tag/builder",
        "create Project/release",
    ] {
        assert!(preview.contains(expected), "{preview}");
    }
    command(&gateway, &["get", "tag", "builder"], false).await?;
    command(&gateway, &["apply", "-f", path], true).await?;
    // metadata.name is the Role's ID; spec.displayName is the name clients show, and reads
    // accept either.
    for reference in ["engineer", "Release Engineer"] {
        let role: Value =
            serde_json::from_str(&command(&gateway, &["get", "role", reference], true).await?)?;
        assert_eq!(role["role_id"], "engineer", "{role}");
        assert_eq!(role["name"], "Release Engineer", "{role}");
    }
    let spaced = root.join("spaced.yaml");
    for (kind, name) in [("Role", "Security Reviewer"), ("Tag", "Release_Bot")] {
        std::fs::write(
            &spaced,
            format!(
                "apiVersion: supertag/v1\nkind: {kind}\nmetadata: {{name: {name}}}\nspec: {{purpose: Review.}}\n"
            ),
        )?;
        let refused = command(
            &gateway,
            &["apply", "-f", spaced.to_str().context("manifest path")?],
            false,
        )
        .await?;
        assert!(
            refused.contains(
                "metadata.name must be 1–63 lowercase letters, digits, and hyphens, starting and ending with a letter or digit"
            ),
            "{refused}"
        );
    }
    let team: Value =
        serde_json::from_str(&command(&gateway, &["get", "team", "engineering"], true).await?)?;
    assert_eq!(team["wake_limits"]["mutual_per_task"], 5, "{team}");
    assert!(team["wake_limits"]["per_tag_per_hour"].is_null(), "{team}");
    let project: Value =
        serde_json::from_str(&command(&gateway, &["get", "project", "release"], true).await?)?;
    assert_eq!(project["owner_tag_id"], "builder");
    let task_id = project["starting_task_id"]
        .as_str()
        .context("missing starting Task")?;
    let task = OperatorClient::new(protocol::dial(gateway.clone()).await?)
        .get_task(authenticated_request(
            GetTaskRequest {
                task_id: task_id.into(),
            },
            OPERATOR,
            None,
        )?)
        .await?
        .into_inner();
    assert!(
        task.allowed_actions
            .iter()
            .any(|action| action == "files:read"),
        "{task:?}"
    );
    assert_eq!(
        command(&gateway, &["diff", "-f", path], true).await?.trim(),
        "No changes."
    );
    assert_eq!(
        command(&gateway, &["apply", "-f", path], true)
            .await?
            .trim(),
        "No changes."
    );
    let revised = std::fs::read_to_string(&yaml)?
        .replace("Build the release.", "Verify release artifacts.")
        .replace(
            "outcome: \"Prepare a release.\"}",
            "outcome: \"Prepare a release.\", budgetLimitMinor: 150, budgetCurrency: USD}",
        );
    std::fs::write(&yaml, revised)?;
    assert_eq!(
        command(&gateway, &["diff", "-f", path], true).await?.trim(),
        "update Tag/builder\nupdate Project/release"
    );
    command(&gateway, &["apply", "-f", path], true).await?;
    assert_eq!(
        command(&gateway, &["diff", "-f", path], true).await?.trim(),
        "No changes."
    );
    // A Project names no Team, and a Team caps no Project turns.
    let named = root.join("named-team.yaml");
    for (kind, manifest) in [
        (
            "Project",
            "apiVersion: supertag/v1\nkind: Project\nmetadata: {name: teamed}\nspec: {ownerTagId: builder, outcome: \"Teamed.\", team: engineering}\n",
        ),
        (
            "Team",
            "apiVersion: supertag/v1\nkind: Team\nmetadata: {name: capped}\nspec: {members: [builder], maxConcurrency: 2}\n",
        ),
    ] {
        std::fs::write(&named, manifest)?;
        let refused = command(
            &gateway,
            &["diff", "-f", named.to_str().context("manifest path")?],
            false,
        )
        .await?;
        assert!(
            refused.contains(&format!("invalid {kind} spec")),
            "{refused}"
        );
    }

    let mut operator = OperatorClient::new(protocol::dial(gateway.clone()).await?);
    let before = operator
        .get_tag(authenticated_request(
            GetTagRequest {
                tag_id: "builder".into(),
            },
            OPERATOR,
            None,
        )?)
        .await?
        .into_inner();
    let stale = operator
        .put_tag(authenticated_request(
            PutTagRequest {
                tag_id: before.tag_id.clone(),
                instructions: "A stale preview would overwrite these instructions.".into(),
                expected_revision: Some(before.revision - 1),
                ..Default::default()
            },
            OPERATOR,
            None,
        )?)
        .await
        .unwrap_err();
    assert_eq!(stale.code(), tonic::Code::AlreadyExists);
    let after = operator
        .get_tag(authenticated_request(
            GetTagRequest {
                tag_id: before.tag_id.clone(),
            },
            OPERATOR,
            None,
        )?)
        .await?
        .into_inner();
    assert_eq!(before, after);

    let external = root.join("external.yaml");
    std::fs::write(
        &external,
        r#"
apiVersion: supertag/v1
kind: Tag
metadata: {name: observer}
spec: {}
---
apiVersion: supertag/v1
kind: Role
metadata: {name: observer}
spec: {purpose: Observe releases.}
"#,
    )?;
    command(&gateway, &["apply", "-f", external.to_str().unwrap()], true).await?;
    lead_tag(root, &gateway).await?;
    declared_schedules(root, &gateway).await?;
    command(
        &gateway,
        &["mailbox-grant", "allow", "observer", "builder"],
        true,
    )
    .await?;
    command(
        &gateway,
        &["role-assignment", "create", "observer", "builder"],
        true,
    )
    .await?;

    let empty = root.join("relationships.yaml");
    std::fs::write(
        &empty,
        "apiVersion: supertag/v1\nkind: Tag\nmetadata: {name: builder}\nspec: {}\n",
    )?;
    let empty = empty.to_str().unwrap();
    assert_eq!(
        command(&gateway, &["diff", "-f", empty, "--set", "other"], true)
            .await?
            .trim(),
        "No changes."
    );
    let preview = command(&gateway, &["diff", "-f", empty], true).await?;
    assert!(preview.contains("remove Role/"), "{preview}");
    assert!(
        preview.contains("revoke Mailbox access from Tag/reviewer to Tag/builder"),
        "{preview}"
    );
    command(&gateway, &["apply", "-f", empty], true).await?;
    assert_eq!(
        command(&gateway, &["diff", "-f", empty], true)
            .await?
            .trim(),
        "No changes."
    );
    let assignments: Value = serde_json::from_str(
        &command(
            &gateway,
            &["get", "role-assignments", "--tag", "builder", "--active"],
            true,
        )
        .await?,
    )?;
    assert_eq!(assignments["assignments"].as_array().unwrap().len(), 1);
    let observer: Value =
        serde_json::from_str(&command(&gateway, &["get", "role", "observer"], true).await?)?;
    // A Role without spec.displayName shows its ID.
    assert_eq!(observer["name"], "observer", "{observer}");
    assert_eq!(
        assignments["assignments"][0]["role_id"],
        observer["role_id"]
    );
    let grants: Value = serde_json::from_str(
        &command(
            &gateway,
            &["get", "mailbox-grants", "--tag", "builder"],
            true,
        )
        .await?,
    )?;
    assert_eq!(grants["grants"].as_array().unwrap().len(), 1);
    assert_eq!(grants["grants"][0]["sender_tag_id"], "observer");

    let managed = root.join("managed.yaml");
    std::fs::write(
        &managed,
        "apiVersion: supertag/v1\nkind: Tag\nmetadata: {name: builder}\nspec: {acceptsMessagesFrom: [reviewer]}\n",
    )?;
    let managed = managed.to_str().unwrap();
    command(&gateway, &["apply", "-f", managed, "--set", "team-a"], true).await?;
    let adoption = command(&gateway, &["diff", "-f", managed, "--set", "team-b"], true).await?;
    assert!(
        adoption.contains("manage Tag/builder spec.acceptsMessagesFrom[reviewer]"),
        "{adoption}"
    );
    command(&gateway, &["apply", "-f", managed, "--set", "team-b"], true).await?;
    assert_eq!(
        command(&gateway, &["diff", "-f", empty, "--set", "team-a"], true)
            .await?
            .trim(),
        "No changes."
    );
    command(
        &gateway,
        &["mailbox-grant", "revoke", "reviewer", "builder"],
        true,
    )
    .await?;
    command(
        &gateway,
        &["mailbox-grant", "allow", "reviewer", "builder"],
        true,
    )
    .await?;
    assert_eq!(
        command(&gateway, &["diff", "-f", empty, "--set", "team-b"], true)
            .await?
            .trim(),
        "No changes."
    );

    let mut relationship_client =
        ManifestRelationshipsClient::new(protocol::dial(gateway.clone()).await?);
    let tags = |sender: &str| {
        vec![
            ProvisionTag {
                tag: Some(PutTagRequest {
                    tag_id: "bootstrap-a".into(),
                    ..Default::default()
                }),
                mailbox_senders: vec![sender.into()],
                ..Default::default()
            },
            ProvisionTag {
                tag: Some(PutTagRequest {
                    tag_id: "bootstrap-b".into(),
                    ..Default::default()
                }),
                mailbox_senders: vec!["bootstrap-a".into()],
                ..Default::default()
            },
        ]
    };
    let rejected = relationship_client
        .provision_tags(authenticated_request(
            ProvisionTagsRequest {
                tags: tags("missing"),
            },
            OPERATOR,
            None,
        )?)
        .await
        .unwrap_err();
    assert_eq!(rejected.code(), tonic::Code::NotFound);
    command(&gateway, &["get", "tag", "bootstrap-a"], false).await?;
    command(&gateway, &["get", "tag", "bootstrap-b"], false).await?;
    relationship_client
        .provision_tags(authenticated_request(
            ProvisionTagsRequest {
                tags: tags("bootstrap-b"),
            },
            OPERATOR,
            None,
        )?)
        .await?;
    let grants: Value = serde_json::from_str(
        &command(
            &gateway,
            &["get", "mailbox-grants", "--tag", "bootstrap-a"],
            true,
        )
        .await?,
    )?;
    assert_eq!(grants["grants"].as_array().unwrap().len(), 2);

    prune_apply_set(root, &gateway).await?;
    field_managers(root, &gateway).await?;
    role_composition(root, &gateway).await?;
    resume_apply_set(root, &gateway).await?;
    project_settings(root, &gateway).await?;
    resource_sets(root, &gateway).await?;
    plane.kill().await?;
    Ok(())
}

async fn resource_sets(root: &Path, gateway: &str) -> Result<()> {
    let file = root.join("limits.yaml");
    let path = file.to_str().unwrap();
    let yaml = r#"apiVersion: supertag/v1
kind: Team
metadata: {name: testers}
spec: {members: [tester], resourceSets: [checks]}
---
apiVersion: supertag/v1
kind: Tag
metadata: {name: tester}
spec: {instructions: Test, roles: [testing], resourceSets: [checks]}
---
apiVersion: supertag/v1
kind: Role
metadata: {name: testing}
spec: {purpose: Test, resourceSets: [checks]}
---
apiVersion: supertag/v1
kind: ResourceSet
metadata: {name: checks}
spec:
  resources:
    - {resource: execution.concurrent, unit: count, limit: 2}
    - {resource: tokens.total, unit: tokens, period: daily, limit: 1000, reserve: 100}
"#;
    std::fs::write(&file, yaml.replace("reserve: 100", "reserve: 0"))?;
    assert!(
        command(gateway, &["diff", "-f", path], false)
            .await?
            .contains("reserve")
    );
    std::fs::write(&file, yaml)?;
    let preview = command(gateway, &["diff", "-f", path], true).await?;
    assert!(preview.contains("create ResourceSet/checks"), "{preview}");
    command(gateway, &["get", "resource-set", "checks"], false).await?;
    command(gateway, &["apply", "-f", path], true).await?;
    let noop = command(gateway, &["diff", "-f", path], true).await?;
    assert!(noop.contains("No changes."), "{noop}");
    for (kind, id) in [("tag", "tester"), ("role", "testing"), ("team", "testers")] {
        let object: Value =
            serde_json::from_str(&command(gateway, &["get", kind, id], true).await?)?;
        assert_eq!(object["resource_set_ids"][0], "checks", "{object}");
    }
    let list: Value =
        serde_json::from_str(&command(gateway, &["get", "resource-sets"], true).await?)?;
    assert_eq!(list["resource_sets"][0]["revision"], 1);
    let report: Value = serde_json::from_str(
        &command(
            gateway,
            &["resource-set", "usage", "checks", "--limit", "1"],
            true,
        )
        .await?,
    )?;
    assert_eq!(report["balances"][0]["held"], 0);
    let delete = [
        "delete",
        "resource-set",
        "checks",
        "--expected-revision",
        "1",
    ];
    assert!(
        command(gateway, &delete, false)
            .await?
            .contains("still attached")
    );
    std::fs::write(
        &file,
        yaml.replace("resourceSets: [checks]", "resourceSets: []"),
    )?;
    command(gateway, &["apply", "-f", path], true).await?;
    command(gateway, &delete, true).await?;
    command(gateway, &["get", "resource-set", "checks"], false).await?;

    // The imperative path must round-trip bindings too, including omission and clearing.
    let json = root.join("pool.json");
    std::fs::write(
        &json,
        r#"{"setId":"checks","resources":[{"resource":"execution.starts","unit":"count","limit":5,"period":"daily"}]}"#,
    )?;
    let created: Value = serde_json::from_str(
        &command(
            gateway,
            &["resource-set", "put", json.to_str().unwrap()],
            true,
        )
        .await?,
    )?;
    assert_eq!(created["revision"], 2);
    let team = ["team", "create", "builds", "--resource-set", "checks"];
    let tag = [
        "tag",
        "put",
        "runner",
        "--instructions",
        "Run",
        "--resource-set",
        "checks",
    ];
    for args in [
        team.as_slice(),
        tag.as_slice(),
        &["team", "update", "builds", "--name", "Builders"],
        &tag[..5],
    ] {
        let result: Value = serde_json::from_str(&command(gateway, args, true).await?)?;
        assert_eq!(result["resource_set_ids"][0], "checks", "{result}");
    }
    for args in [
        ["team", "update", "builds", "--resource-set", "none"].as_slice(),
        &[
            "tag",
            "put",
            "runner",
            "--instructions",
            "Run",
            "--resource-set",
            "none",
        ],
    ] {
        let result: Value = serde_json::from_str(&command(gateway, args, true).await?)?;
        assert_eq!(
            result["resource_set_ids"],
            serde_json::json!([]),
            "{result}"
        );
    }
    command(
        gateway,
        &[
            "delete",
            "resource-set",
            "checks",
            "--expected-revision",
            "2",
        ],
        true,
    )
    .await?;
    Ok(())
}

/// A manifest sets a Project's instructions and changes them; the CLI does too. Its Workspace is
/// named when it is created, and only one a Worker Host bound to its owner serves.
async fn project_settings(root: &Path, gateway: &str) -> Result<()> {
    let path = root.join("styled.yaml");
    let file = path.to_str().context("manifest path")?;
    let manifest = |extra: &str| {
        format!(
            "apiVersion: supertag/v1\nkind: Project\nmetadata: {{name: styled}}\n\
             spec: {{ownerTagId: builder, outcome: \"Write the guide.\"{extra}}}\n"
        )
    };
    let read = || async {
        anyhow::Ok(serde_json::from_str::<Value>(
            &command(gateway, &["get", "project", "styled"], true).await?,
        )?)
    };
    std::fs::write(&path, manifest(", instructions: \"Use British spelling.\""))?;
    command(gateway, &["apply", "-f", file], true).await?;
    let created = read().await?;
    assert_eq!(created["instructions"], "Use British spelling.");
    assert_eq!(created["workspace"], Value::Null);

    // A changed manifest replaces them; one that omits them keeps them.
    std::fs::write(
        &path,
        manifest(", instructions: \"Use American spelling.\""),
    )?;
    assert_eq!(
        command(gateway, &["diff", "-f", file], true).await?.trim(),
        "update Project/styled"
    );
    command(gateway, &["apply", "-f", file], true).await?;
    assert_eq!(read().await?["instructions"], "Use American spelling.");
    std::fs::write(&path, manifest(""))?;
    assert_eq!(
        command(gateway, &["diff", "-f", file], true).await?.trim(),
        "No changes."
    );

    let set = command(
        gateway,
        &[
            "project",
            "set-instructions",
            "styled",
            "--instructions",
            "Cite sources.",
        ],
        true,
    )
    .await?;
    let set: Value = serde_json::from_str(&set)?;
    assert_eq!(set["instructions"], "Cite sources.");
    let notes = root.join("instructions.md");
    std::fs::write(&notes, "Cite sources.\nKeep pages short.\n")?;
    command(
        gateway,
        &[
            "project",
            "set-instructions",
            "styled",
            "--instructions-file",
            notes.to_str().context("instructions path")?,
        ],
        true,
    )
    .await?;
    assert_eq!(
        read().await?["instructions"],
        "Cite sources.\nKeep pages short."
    );
    command(
        gateway,
        &["project", "set-instructions", "styled", "--clear"],
        true,
    )
    .await?;
    assert_eq!(read().await?["instructions"], "");
    command(gateway, &["project", "set-instructions", "styled"], false).await?;

    // An existing Project keeps the Workspace it was created with: here, its owner Tag's.
    std::fs::write(&path, manifest(", workspace: {id: docs, ref: main}"))?;
    let refused = command(gateway, &["diff", "-f", file], false).await?;
    assert!(refused.contains("Workspace cannot change"), "{refused}");
    // No Worker Host bound to the owner serves the Workspace a new Project names.
    let refused = command(
        gateway,
        &[
            "project",
            "create",
            "unserved",
            "--owner",
            "builder",
            "--workspace",
            "docs",
            "--workspace-ref",
            "main",
            "Write the guide.",
        ],
        false,
    )
    .await?;
    assert!(
        refused.contains("no Worker Host bound to Tag builder serves Workspace docs"),
        "{refused}"
    );
    Ok(())
}

/// A manifest makes a Tag the lead; a second lead is refused, naming the first, and `tag put`
/// keeps the lead unless told otherwise.
async fn lead_tag(root: &Path, gateway: &str) -> Result<()> {
    let manifest = |name: &str| {
        let path = root.join(format!("lead-{name}.yaml"));
        std::fs::write(
            &path,
            format!("apiVersion: supertag/v1\nkind: Tag\nmetadata: {{name: {name}}}\nspec: {{lead: true}}\n"),
        )
        .map(|()| path)
    };
    let observer = manifest("observer")?;
    command(gateway, &["apply", "-f", observer.to_str().unwrap()], true).await?;
    let tag: Value =
        serde_json::from_str(&command(gateway, &["get", "tag", "observer"], true).await?)?;
    ensure!(tag["lead"] == true, "{tag}");
    let tags: Value = serde_json::from_str(&command(gateway, &["get", "tags"], true).await?)?;
    let leads: Vec<_> = tags["tags"]
        .as_array()
        .context("tags")?
        .iter()
        .filter(|tag| tag["lead"] == true)
        .map(|tag| tag["tag_id"].clone())
        .collect();
    ensure!(leads == ["observer"], "{tags}");
    let reviewer = manifest("reviewer")?;
    let refused = command(gateway, &["apply", "-f", reviewer.to_str().unwrap()], false).await?;
    ensure!(
        refused.contains("Tag observer is already the lead Tag"),
        "{refused}"
    );
    let put = command(
        gateway,
        &[
            "tag",
            "put",
            "observer",
            "--instructions",
            "Observe releases.",
        ],
        true,
    )
    .await?;
    ensure!(put.contains("\"lead\":true"), "{put}");
    command(
        gateway,
        &[
            "tag",
            "put",
            "observer",
            "--instructions",
            "Observe releases.",
            "--lead",
            "false",
        ],
        true,
    )
    .await?;
    command(gateway, &["apply", "-f", reviewer.to_str().unwrap()], true).await?;
    command(
        gateway,
        &[
            "tag",
            "put",
            "reviewer",
            "--instructions",
            "Review the release.",
            "--lead=false",
        ],
        true,
    )
    .await?;
    Ok(())
}

/// A `kind: Schedule` manifest declares a recurring Schedule in the operator's conversation with a
/// Tag: applying it again changes nothing, a changed note updates it, and pruning cancels it.
async fn declared_schedules(root: &Path, gateway: &str) -> Result<()> {
    let manifest = |file: &str, note: &str| {
        let path = root.join(file);
        std::fs::write(
            &path,
            format!(
                "apiVersion: supertag/v1\nkind: Schedule\nmetadata: {{name: weekly-summary}}\nspec:\n  tag: observer\n  every: \"0 9 * * MON\"\n  timeZone: Europe/Berlin\n  note: {note}\n"
            ),
        )
        .map(|()| path)
    };
    let first = manifest("schedule.yaml", "Summarize open work")?;
    let first = first.to_str().unwrap();
    let preview = command(gateway, &["diff", "-f", first, "--set", "schedules"], true).await?;
    ensure!(
        preview.contains("create Schedule/weekly-summary"),
        "{preview}"
    );
    command(gateway, &["apply", "-f", first, "--set", "schedules"], true).await?;
    let read: Value = serde_json::from_str(
        &command(gateway, &["get", "schedule", "weekly-summary"], true).await?,
    )?;
    ensure!(
        read["state"] == "SCHEDULE_STATE_ACTIVE"
            && read["tag_id"] == "observer"
            && read["every"]["time_zone"] == "Europe/Berlin",
        "{read}"
    );
    ensure!(
        command(gateway, &["diff", "-f", first, "--set", "schedules"], true)
            .await?
            .trim()
            == "No changes."
    );
    let changed = manifest("schedule-changed.yaml", "Summarize the week")?;
    let changed = changed.to_str().unwrap();
    let preview = command(
        gateway,
        &["diff", "-f", changed, "--set", "schedules"],
        true,
    )
    .await?;
    ensure!(
        preview.contains("update Schedule/weekly-summary"),
        "{preview}"
    );
    command(
        gateway,
        &["apply", "-f", changed, "--set", "schedules"],
        true,
    )
    .await?;
    let read: Value = serde_json::from_str(
        &command(gateway, &["get", "schedule", "weekly-summary"], true).await?,
    )?;
    ensure!(read["note"] == "Summarize the week", "{read}");
    // Applying the set without it prunes it: the Schedule is cancelled.
    let without = root.join("schedule-none.yaml");
    std::fs::write(
        &without,
        "apiVersion: supertag/v1\nkind: Tag\nmetadata: {name: observer}\nspec: {}\n",
    )?;
    let without = without.to_str().unwrap();
    let pruned = command(
        gateway,
        &["apply", "-f", without, "--set", "schedules", "--prune"],
        true,
    )
    .await?;
    ensure!(
        pruned.contains("deleted Schedule/weekly-summary"),
        "{pruned}"
    );
    let read: Value = serde_json::from_str(
        &command(gateway, &["get", "schedule", "weekly-summary"], true).await?,
    )?;
    ensure!(read["state"] == "SCHEDULE_STATE_CANCELLED", "{read}");
    Ok(())
}

async fn volume_exists(gateway: &str, id: &str) -> Result<bool> {
    let output = timeout(
        Duration::from_secs(12),
        cli(&["get", "--gateway", gateway, "volume", id]).output(),
    )
    .await??;
    Ok(output.status.success())
}

/// An apply set still owns what a failed or interrupted apply created, and
/// rerunning the same apply finishes it.
async fn resume_apply_set(root: &Path, gateway: &str) -> Result<()> {
    let set = root.join("resume-set");
    std::fs::create_dir(&set)?;
    let path = set.to_str().context("resume set path")?;
    let resources = set.join("resources.yaml");
    // Only the Control Plane refuses to lower a Project's budget, and a
    // Project is written last: an apply that lowers it fails after creating
    // every other resource.
    let goal = |budget: u64| {
        format!(
            "apiVersion: supertag/v1\nkind: Project\nmetadata: {{name: resume-goal}}\n\
             spec: {{ownerTagId: builder, outcome: \"Finish.\", budgetLimitMinor: {budget}, budgetCurrency: USD}}\n"
        )
    };
    let existing = root.join("resume-goal.yaml");
    std::fs::write(&existing, goal(200))?;
    command(gateway, &["apply", "-f", existing.to_str().unwrap()], true).await?;
    let manifest = |budget: u64| {
        format!(
            r#"
apiVersion: supertag/v1
kind: Volume
metadata: {{name: resume-a}}
spec: {{source: "file:///srv/resume-a"}}
---
apiVersion: supertag/v1
kind: Volume
metadata: {{name: resume-crashed}}
spec: {{source: "file:///srv/resume-crashed"}}
---
apiVersion: supertag/v1
kind: ContextSet
metadata: {{name: resume-context}}
spec: {{items: []}}
---
apiVersion: supertag/v1
kind: Tag
metadata: {{name: resume-worker}}
spec: {{instructions: "Finish the work."}}
---
apiVersion: supertag/v1
kind: Team
metadata: {{name: resume-crew}}
spec: {{members: [resume-worker]}}
---
{}"#,
            goal(budget)
        )
    };

    // A previous run was interrupted after creating a Volume and before it
    // recorded membership: it had claimed the Volume first.
    let mut client = ManifestRelationshipsClient::new(protocol::dial(gateway.to_owned()).await?);
    client
        .reconcile_apply_set(authenticated_request(
            ReconcileApplySetRequest {
                apply_set: "resume".into(),
                declared: vec![ApplySetDeclaration {
                    kind: "Volume".into(),
                    name: "resume-crashed".into(),
                    revision: 0,
                    created: true,
                }],
                prune: false,
                preview: false,
            },
            OPERATOR,
            None,
        )?)
        .await?;
    command(
        gateway,
        &[
            "volume",
            "put",
            "resume-crashed",
            "--source",
            "file:///srv/resume-crashed",
            "--operation-id",
            "resume-crashed",
        ],
        true,
    )
    .await?;

    // This run creates every prunable resource, then fails.
    std::fs::write(&resources, manifest(100))?;
    let error = command(gateway, &["apply", "-f", path, "--set", "resume"], false).await?;
    assert!(error.contains("Project/resume-goal"), "{error}");
    assert!(volume_exists(gateway, "resume-a").await?, "{error}");
    // It pruned nothing and still owns what it created.
    let partial = command(
        gateway,
        &["diff", "-f", path, "--set", "resume", "--prune"],
        true,
    )
    .await?;
    assert!(!partial.contains("delete "), "{partial}");

    // Rerunning the corrected input finishes the apply.
    std::fs::write(&resources, manifest(200))?;
    command(gateway, &["apply", "-f", path, "--set", "resume"], true).await?;

    // Every resource either run created belongs to the set.
    std::fs::write(
        &resources,
        "apiVersion: supertag/v1\nkind: Volume\nmetadata: {name: resume-keep}\nspec: {source: \"file:///srv/resume-keep\"}\n",
    )?;
    let expected = "delete Team/resume-crew\n\
         retire Tag/resume-worker\n\
         delete ContextSet/resume-context\n\
         delete Volume/resume-a\n\
         delete Volume/resume-crashed";
    let preview = command(
        gateway,
        &["diff", "-f", path, "--set", "resume", "--prune"],
        true,
    )
    .await?;
    assert_eq!(
        preview.trim(),
        format!("create Volume/resume-keep\n{expected}"),
        "{preview}"
    );
    let applied = command(
        gateway,
        &["apply", "-f", path, "--set", "resume", "--prune"],
        true,
    )
    .await?;
    assert_eq!(
        applied.trim(),
        format!(
            "configured Volume/resume-keep\n{}",
            expected
                .replace("delete ", "deleted ")
                .replace("retire ", "retired ")
        ),
        "{applied}"
    );
    for removed in ["resume-a", "resume-crashed"] {
        assert!(!volume_exists(gateway, removed).await?, "{removed}");
    }
    Ok(())
}

/// Roles that set one execution field differently are refused on a Tag that does not set it;
/// describe shows what grants each permission; apply and assignment say what a Tag gains.
async fn role_composition(root: &Path, gateway: &str) -> Result<()> {
    let manifest = |name: &str, body: &str| -> Result<String> {
        let path = root.join(name);
        std::fs::write(&path, body)?;
        Ok(path.to_str().context("manifest path")?.to_owned())
    };
    let roles = |reviewer_efforts: &str, tag_execution: &str| {
        format!(
            "apiVersion: supertag/v1\nkind: PermissionSet\nmetadata: {{name: compose-read}}\nspec: {{permissions: [{{target: runtime, action: \"files:read\"}}]}}\n---\n\
             apiVersion: supertag/v1\nkind: PermissionSet\nmetadata: {{name: compose-write}}\nspec: {{permissions: [{{target: runtime, action: \"files:write\"}}]}}\n---\n\
             apiVersion: supertag/v1\nkind: Role\nmetadata: {{name: compose-builder}}\nspec: {{purpose: Build., permissionSets: [compose-read], execution: {{efforts: [high]}}}}\n---\n\
             apiVersion: supertag/v1\nkind: Role\nmetadata: {{name: compose-reviewer}}\nspec: {{purpose: Review., permissionSets: [compose-read, compose-write], execution: {{efforts: [{reviewer_efforts}]}}}}\n---\n\
             apiVersion: supertag/v1\nkind: Tag\nmetadata: {{name: composer}}\nspec: {{roles: [compose-builder]{tag_execution}}}\n"
        )
    };
    let conflict = "Tag composer gets execution.efforts from Roles compose-builder, compose-reviewer with different values; set execution.efforts on the Tag, or give the Roles the same value";

    // The Tag holds one Role, so the other Role's effort conflicts with nothing yet.
    let first = manifest("compose-a.yaml", &roles("low", ""))?;
    command(gateway, &["apply", "-f", &first], true).await?;
    // Assigning a Role with another effort is refused on every path, diff included.
    let both = roles("low", "").replace("[compose-builder]", "[compose-builder, compose-reviewer]");
    let both = manifest("compose-b.yaml", &both)?;
    for verb in ["diff", "apply"] {
        let refused = command(gateway, &[verb, "-f", &both], false).await?;
        assert!(refused.contains(conflict), "{verb}: {refused}");
    }
    let refused = command(
        gateway,
        &["role-assignment", "create", "compose-reviewer", "composer"],
        false,
    )
    .await?;
    assert!(refused.contains(conflict), "{refused}");
    // Equal values agree, and the apply says what the Tag gains through the new Role.
    let equal =
        roles("high", "").replace("[compose-builder]", "[compose-builder, compose-reviewer]");
    let equal = manifest("compose-c.yaml", &equal)?;
    let preview = command(gateway, &["diff", "-f", &equal], true).await?;
    let gain =
        "Tag/composer gains files:write (Role/compose-reviewer via PermissionSet/compose-write)";
    assert!(preview.contains(gain), "{preview}");
    assert!(!preview.contains("gains files:read"), "{preview}");
    let applied = command(gateway, &["apply", "-f", &equal], true).await?;
    assert!(applied.contains(gain), "{applied}");
    // Nothing new: the apply stays quiet about gains.
    assert_eq!(
        command(gateway, &["apply", "-f", &equal], true)
            .await?
            .trim(),
        "No changes."
    );
    // A Role change that would conflict on a Tag that holds it is refused.
    let changed =
        roles("low", "").replace("[compose-builder]", "[compose-builder, compose-reviewer]");
    let changed = manifest("compose-d.yaml", &changed)?;
    let refused = command(gateway, &["apply", "-f", &changed], false).await?;
    assert!(refused.contains(conflict), "{refused}");
    // The Tag's own setting resolves it.
    let overridden = roles("low", ", execution: {efforts: [medium]}")
        .replace("[compose-builder]", "[compose-builder, compose-reviewer]");
    let overridden = manifest("compose-e.yaml", &overridden)?;
    command(gateway, &["apply", "-f", &overridden], true).await?;

    // describe shows each permission with what grants it, and the composed execution.
    let described: Value = serde_json::from_str(
        &command(
            gateway,
            &["describe", "tag", "composer", "--output", "json"],
            true,
        )
        .await?,
    )?;
    let read = described["permissions"]
        .as_array()
        .context("permissions")?
        .iter()
        .find(|entry| entry["permission"] == "files:read")
        .context("files:read")?;
    assert_eq!(
        read["granted_by"],
        serde_json::json!([
            "Role/compose-builder via PermissionSet/compose-read",
            "Role/compose-reviewer via PermissionSet/compose-read"
        ]),
        "{described}"
    );
    assert_eq!(
        described["execution"]["efforts"],
        serde_json::json!(["medium"])
    );

    // A Permission Set the Tag holds itself grants as a Role's does, outside any Role.
    let own = format!(
        "apiVersion: supertag/v1\nkind: PermissionSet\nmetadata: {{name: compose-search}}\nspec: {{permissions: [{{target: runtime, action: \"web:search\"}}]}}\n---\n{}",
        roles(
            "low",
            ", execution: {efforts: [medium]}, permissionSets: [compose-search]"
        )
        .replace("[compose-builder]", "[compose-builder, compose-reviewer]")
    );
    let own = manifest("compose-f.yaml", &own)?;
    let applied = command(gateway, &["apply", "-f", &own], true).await?;
    assert!(
        applied.contains("Tag/composer gains web:search (Tag via PermissionSet/compose-search)"),
        "{applied}"
    );
    let described: Value = serde_json::from_str(
        &command(
            gateway,
            &["describe", "tag", "composer", "--output", "json"],
            true,
        )
        .await?,
    )?;
    assert_eq!(
        described["permission_set_ids"],
        serde_json::json!(["compose-search"]),
        "{described}"
    );
    // While the Tag holds it, the Set cannot be deleted.
    let refused = command(
        gateway,
        &[
            "delete",
            "permission-set",
            "compose-search",
            "--expected-revision",
            "1",
            "--dry-run",
        ],
        false,
    )
    .await?;
    assert!(
        refused.contains("policy Set is still held by Tag composer"),
        "{refused}"
    );
    // `tag put` names the Tag's own Sets; omitted keeps them, and none removes them.
    let put = |sets: &'static [&'static str]| {
        let mut args = vec!["tag", "put", "searcher", "--instructions", "Search."];
        args.extend(sets);
        async move {
            let output = command(gateway, &args, true).await?;
            anyhow::Ok(serde_json::from_str::<Value>(&output)?["permission_set_ids"].clone())
        }
    };
    let held = serde_json::json!(["compose-search"]);
    assert_eq!(put(&["--permission-set", "compose-search"]).await?, held);
    assert_eq!(put(&[]).await?, held);
    assert_eq!(
        put(&["--permission-set", "none"]).await?,
        serde_json::json!([])
    );
    Ok(())
}

/// Each field a manifest sets belongs to the manager that applied it; another
/// manager's value, or one changed outside apply, conflicts until forced.
async fn field_managers(root: &Path, gateway: &str) -> Result<()> {
    let write = |name: &str, purpose: &str, instructions: &str| -> Result<String> {
        let path = root.join(name);
        std::fs::write(
            &path,
            format!(
                "apiVersion: supertag/v1\nkind: Role\nmetadata: {{name: owner}}\nspec: {{purpose: \"{purpose}\"}}\n---\napiVersion: supertag/v1\nkind: Tag\nmetadata: {{name: field-tag}}\nspec: {{instructions: \"{instructions}\"}}\n"
            ),
        )?;
        Ok(path.to_str().context("manifest path")?.to_owned())
    };
    let first = write("fields-a.yaml", "Ship reviewed changes.", "One.")?;
    command(gateway, &["apply", "-f", &first, "--set", "team-a"], true).await?;

    // Two sets that disagree about a Role conflict on the field, naming the owning set.
    let quick = write("fields-b.yaml", "Ship quickly.", "One.")?;
    let preview = command(gateway, &["diff", "-f", &quick, "--set", "team-b"], true).await?;
    assert_eq!(
        preview.trim(),
        "update Role/owner\nconflict Role/owner: spec.purpose is owned by team-a  (use --force-conflicts)"
    );
    let refused = command(gateway, &["apply", "-f", &quick, "--set", "team-b"], false).await?;
    assert!(
        refused.contains("Nothing was applied. Role/owner: spec.purpose is owned by team-a"),
        "{refused}"
    );
    assert_eq!(
        command(gateway, &["diff", "-f", &first, "--set", "team-a"], true)
            .await?
            .trim(),
        "No changes."
    );
    // The same value is not a conflict: ownership simply moves.
    command(gateway, &["apply", "-f", &first, "--set", "team-b"], true).await?;
    command(gateway, &["apply", "-f", &quick, "--set", "team-b"], true).await?;
    assert!(
        command(gateway, &["diff", "-f", &first, "--set", "team-a"], true)
            .await?
            .contains("spec.purpose is owned by team-b")
    );

    // A change outside apply belongs to cli until a forced apply takes it back.
    let mut operator = OperatorClient::new(protocol::dial(gateway.to_owned()).await?);
    let tag = operator
        .get_tag(authenticated_request(
            GetTagRequest {
                tag_id: "field-tag".into(),
            },
            OPERATOR,
            None,
        )?)
        .await?
        .into_inner();
    operator
        .put_tag(authenticated_request(
            PutTagRequest {
                tag_id: tag.tag_id,
                instructions: "Changed by hand.".into(),
                expected_revision: Some(tag.revision),
                ..Default::default()
            },
            OPERATOR,
            None,
        )?)
        .await?;
    let second = write("fields-c.yaml", "Ship quickly.", "Two.")?;
    let refused = command(gateway, &["apply", "-f", &second, "--set", "team-b"], false).await?;
    assert!(
        refused.contains("Tag/field-tag: spec.instructions is owned by cli"),
        "{refused}"
    );
    command(
        gateway,
        &[
            "apply",
            "-f",
            &second,
            "--set",
            "team-b",
            "--force-conflicts",
        ],
        true,
    )
    .await?;
    assert_eq!(
        command(gateway, &["diff", "-f", &second, "--set", "team-b"], true)
            .await?
            .trim(),
        "No changes."
    );
    Ok(())
}

async fn prune_apply_set(root: &Path, gateway: &str) -> Result<()> {
    let set = root.join("apply-set");
    std::fs::create_dir(&set)?;
    let volume = |name: &str, source: &str| {
        format!(
            "apiVersion: supertag/v1\nkind: Volume\nmetadata: {{name: {name}}}\nspec: {{source: \"{source}\"}}\n"
        )
    };
    std::fs::write(
        set.join("keep.yaml"),
        volume("set-keep", "file:///srv/keep"),
    )?;
    std::fs::write(set.join("a.yaml"), volume("set-a", "file:///srv/a"))?;
    std::fs::write(set.join("b.yaml"), volume("set-b", "file:///srv/b"))?;
    // `archive` already exists from an apply without a set: it is never adopted.
    std::fs::write(
        set.join("archive.yaml"),
        volume("archive", "file:///var/lib/supertag/archive"),
    )?;
    std::fs::write(
        set.join("crew.yaml"),
        r#"
apiVersion: supertag/v1
kind: Tag
metadata: {name: set-worker}
spec: {instructions: "Do the set's work."}
---
apiVersion: supertag/v1
kind: Team
metadata: {name: set-crew}
spec: {members: [set-worker]}
---
apiVersion: supertag/v1
kind: ContextSet
metadata: {name: set-context}
spec: {items: []}
"#,
    )?;
    let path = set.to_str().context("apply set path")?;
    let error = command(gateway, &["apply", "-f", path, "--prune"], false).await?;
    assert!(error.contains("--set"), "{error}");
    command(
        gateway,
        &["apply", "-f", path, "--set", "release", "--prune"],
        true,
    )
    .await?;
    assert_eq!(
        command(
            gateway,
            &["diff", "-f", path, "--set", "release", "--prune"],
            true
        )
        .await?
        .trim(),
        "No changes."
    );

    // An operator's imperative Volume and another writer's edit of a member.
    let outside = root.join("outside.yaml");
    std::fs::write(&outside, volume("set-b", "file:///srv/b-by-hand"))?;
    // The field belongs to the release set: a different value is a conflict until forced.
    let outside = outside.to_str().unwrap();
    let preview = command(gateway, &["diff", "-f", outside], true).await?;
    assert!(
        preview.contains(
            "conflict Volume/set-b: spec.source is owned by release  (use --force-conflicts)"
        ),
        "{preview}"
    );
    let refused = command(gateway, &["apply", "-f", outside], false).await?;
    assert!(
        refused.contains("Nothing was applied. Volume/set-b: spec.source is owned by release"),
        "{refused}"
    );
    command(
        gateway,
        &["apply", "-f", outside, "--force-conflicts"],
        true,
    )
    .await?;
    command(
        gateway,
        &[
            "volume",
            "put",
            "operator-volume",
            "--source",
            "file:///srv/operator",
            "--operation-id",
            "operator-volume",
        ],
        true,
    )
    .await?;

    for omitted in ["a.yaml", "b.yaml", "archive.yaml", "crew.yaml"] {
        std::fs::remove_file(set.join(omitted))?;
    }
    let preview = command(
        gateway,
        &["diff", "-f", path, "--set", "release", "--prune"],
        true,
    )
    .await?;
    assert_eq!(
        preview.trim(),
        "delete Team/set-crew\n\
         retire Tag/set-worker\n\
         delete ContextSet/set-context\n\
         delete Volume/set-a\n\
         release Volume/set-b: changed outside apply set release after it was applied",
        "{preview}"
    );
    // A diff changes nothing, and an apply without --prune removes nothing.
    command(gateway, &["get", "tag", "set-worker"], true).await?;
    assert_eq!(
        command(gateway, &["apply", "-f", path, "--set", "release"], true)
            .await?
            .trim(),
        "No changes."
    );
    assert!(volume_exists(gateway, "set-a").await?);

    let applied = command(
        gateway,
        &["apply", "-f", path, "--set", "release", "--prune"],
        true,
    )
    .await?;
    assert_eq!(
        applied.trim(),
        "deleted Team/set-crew\n\
         retired Tag/set-worker\n\
         deleted ContextSet/set-context\n\
         deleted Volume/set-a\n\
         released Volume/set-b: changed outside apply set release after it was applied",
        "{applied}"
    );
    let worker: Value =
        serde_json::from_str(&command(gateway, &["get", "tag", "set-worker"], true).await?)?;
    assert!(worker["retired_at_ms"].is_number(), "{worker}");
    assert!(!volume_exists(gateway, "set-a").await?);
    for kept in ["set-keep", "set-b", "archive", "operator-volume", "shared"] {
        assert!(volume_exists(gateway, kept).await?, "{kept}");
    }
    assert_eq!(
        command(
            gateway,
            &["diff", "-f", path, "--set", "release", "--prune"],
            true
        )
        .await?
        .trim(),
        "No changes."
    );
    Ok(())
}

database_tests! {
    #[tokio::test]
    applies_and_previews_a_multi_file_organization_through_split_services;
}

async fn applies_and_previews_a_multi_file_organization_through_split_services(
    database: String,
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    exercise(temp.path(), &database).await
}
