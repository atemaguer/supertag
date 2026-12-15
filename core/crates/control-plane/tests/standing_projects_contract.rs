//! A Role duty routes events without opening or owning a Project.
use sqlx::{Connection, Executor};
use supertag_control_plane::{Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:alice";

fn item(id: &str, text: &str, standing: bool) -> RoleResponsibility {
    RoleResponsibility {
        id: id.into(),
        text: text.into(),
        standing,
        task_limit: standing.then_some(20),
        ..Default::default()
    }
}

fn role(
    operation: &str,
    revision: Option<u64>,
    responsibilities: Vec<RoleResponsibility>,
) -> PutRoleRequest {
    PutRoleRequest {
        operation_id: operation.into(),
        expected_revision: revision,
        role: Some(Role {
            role_id: "maintainer".into(),
            name: "Maintainer".into(),
            purpose: "Keep the repository healthy".into(),
            instructions: "Read the CI logs first.".into(),
            success: "Main stays green and issues get an answer within a day.".into(),
            responsibilities,
            status: RoleStatus::Active as i32,
            ..Default::default()
        }),
    }
}

/// The Tag's open Projects' outcomes, sorted.
async fn open(store: &Store, tag: &str) -> Vec<String> {
    let mut outcomes: Vec<String> = all(store, tag)
        .await
        .into_iter()
        .filter(|o| o.status == ProjectStatus::Working as i32)
        .map(|o| o.outcome)
        .collect();
    outcomes.sort();
    outcomes
}

async fn all(store: &Store, tag: &str) -> Vec<Project> {
    store
        .list_projects(
            OP,
            &ListProjectsRequest {
                limit: 100,
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .projects
        .into_iter()
        .filter(|o| o.owner_tag_id == tag)
        .collect()
}

async fn contract(url: String) {
    let store = Store::open(&url).await.unwrap();
    assert!(
        store
            .server_info()
            .await
            .unwrap()
            .capabilities
            .contains(&"role-responsibilities".to_string())
    );
    store.put_tag("lead", "Base", vec![]).await.unwrap();
    store.put_tag("peer", "Base", vec![]).await.unwrap();

    // Validation: a standing responsibility without an ID gets one from its text.
    let saved = store
        .put_role(
            OP,
            &role(
                "v1",
                None,
                vec![
                    item("", "Answer new issues", false),
                    item("", "  Keep main green  ", true),
                ],
            ),
        )
        .await
        .unwrap();
    assert_eq!(saved.responsibilities[0].id, "");
    assert_eq!(saved.responsibilities[1].text, "Keep main green");
    assert_eq!(saved.responsibilities[1].id.len(), 12);
    for (n, bad) in [
        vec![item("x", "One", false), item("x", "Two", false)],
        vec![item("", "Same", false), item("", "Same", true)],
        vec![item("Bad ID", "One", true)],
        vec![item("", "   ", false)],
    ]
    .into_iter()
    .enumerate()
    {
        assert!(matches!(
            store
                .put_role(OP, &role(&format!("bad-{n}"), Some(1), bad))
                .await,
            Err(StoreError::InvalidArgument(_))
        ));
    }

    // Assigning a Role is configuration. It starts no work.
    let assignment = store
        .assign_role(
            OP,
            &AssignRoleRequest {
                operation_id: "assign".into(),
                role: "maintainer".into(),
                tag_id: "lead".into(),
            },
        )
        .await
        .unwrap();
    assert!(all(&store, "lead").await.is_empty());
    store
        .assign_role(
            OP,
            &AssignRoleRequest {
                operation_id: "assign-again".into(),
                role: "maintainer".into(),
                tag_id: "lead".into(),
            },
        )
        .await
        .unwrap();
    store
        .put_role(
            OP,
            &role(
                "v1-again",
                Some(1),
                vec![
                    item("", "Answer new issues", false),
                    item("", "Keep main green", true),
                ],
            ),
        )
        .await
        .unwrap();
    assert!(all(&store, "lead").await.is_empty());

    // The Tag reads the job description on every Run.
    let run = store
        .submit_run(
            OP,
            &SubmitRunRequest {
                operation_id: "run".into(),
                tag_id: "lead".into(),
                session_id: "s".into(),
                prompt: "Hello".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(run.instructions.contains(
        "You are acting in the Maintainer Role.\nPurpose: Keep the repository healthy\nResponsibilities:\n- Answer new issues\n- Keep main green (standing: act when assigned an event for this duty)\nHow you work:\nRead the CI logs first.\nWhat success looks like:\nMain stays green and issues get an answer within a day."
    ));

    // An explicitly created ongoing Project remains independent, even with identical text.
    let explicit = store
        .create_project(
            OP,
            &CreateProjectRequest {
                project_id: "explicit".into(),
                operation_id: "create".into(),
                owner_tag_id: "lead".into(),
                outcome: "Triage new issues".into(),
                ongoing: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .assign_role(
            OP,
            &AssignRoleRequest {
                operation_id: "assign-peer".into(),
                role: "maintainer".into(),
                tag_id: "peer".into(),
            },
        )
        .await
        .unwrap();
    store
        .put_role(
            OP,
            &role(
                "v2",
                Some(2),
                vec![
                    item("", "Keep main green", false),
                    item("triage", "Triage new issues", true),
                ],
            ),
        )
        .await
        .unwrap();
    assert_eq!(open(&store, "lead").await, ["Triage new issues"]);
    assert!(all(&store, "peer").await.is_empty());
    store
        .put_role(
            OP,
            &role(
                "v3",
                Some(3),
                vec![item("triage", "Triage and label new issues", true)],
            ),
        )
        .await
        .unwrap();
    assert_eq!(open(&store, "lead").await, ["Triage new issues"]);

    // Removing and restoring an assignment leaves work outside the duty alone.
    store
        .deactivate_role_assignment(
            OP,
            &DeactivateRoleAssignmentRequest {
                operation_id: "remove".into(),
                assignment_id: assignment.assignment_id.clone(),
                expected_revision: assignment.revision,
            },
        )
        .await
        .unwrap();
    assert_eq!(open(&store, "lead").await, ["Triage new issues"]);
    assert!(all(&store, "peer").await.is_empty());
    store
        .assign_role(
            OP,
            &AssignRoleRequest {
                operation_id: "assign-back".into(),
                role: "maintainer".into(),
                tag_id: "lead".into(),
            },
        )
        .await
        .unwrap();
    let projects = all(&store, "lead").await;
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].project_id, explicit.project_id);
    assert!(projects[0].ongoing);
    assert_eq!(projects[0].status, ProjectStatus::Working as i32);
    assert!(
        store
            .retire_tag("peer", false)
            .await
            .unwrap()
            .blockers
            .is_empty()
    );
    assert!(all(&store, "peer").await.is_empty());
    assert!(
        store
            .retire_tag("lead", true)
            .await
            .unwrap()
            .blockers
            .iter()
            .any(|reason| reason == "Project explicit (owner)")
    );
}

#[tokio::test]
async fn sqlite_standing_projects() {
    let dir = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("standing.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated PostgreSQL"]
async fn postgres_standing_projects() {
    let file = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").expect("URL file");
    let admin_url = std::fs::read_to_string(file).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let db = format!("supertag_standing_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {db}").as_str())
        .await
        .unwrap();
    url.set_path(&db);
    let result = tokio::task::LocalSet::new()
        .run_until(async move { tokio::task::spawn_local(contract(url.to_string())).await })
        .await;
    admin
        .execute(format!("DROP DATABASE {db} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.unwrap();
}
