//! A Role's standing responsibilities keep one open, ongoing Objective per Tag that holds it.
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
            purpose: "Keep the project healthy".into(),
            instructions: "Read the CI logs first.".into(),
            success: "Main stays green and issues get an answer within a day.".into(),
            responsibilities,
            status: RoleStatus::Active as i32,
            ..Default::default()
        }),
    }
}

/// The Tag's open Objectives' outcomes, sorted.
async fn open(store: &Store, tag: &str) -> Vec<String> {
    let mut outcomes: Vec<String> = all(store, tag)
        .await
        .into_iter()
        .filter(|o| o.status == ObjectiveStatus::Working as i32)
        .map(|o| o.outcome)
        .collect();
    outcomes.sort();
    outcomes
}

async fn all(store: &Store, tag: &str) -> Vec<Objective> {
    store
        .list_objectives(
            OP,
            &ListObjectivesRequest {
                limit: 100,
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .objectives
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
    let green = saved.responsibilities[1].id.clone();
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

    // Assigning the Role opens one Objective per standing responsibility, once.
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
    assert_eq!(open(&store, "lead").await, ["Keep main green"]);
    let first = all(&store, "lead").await.remove(0);
    assert!(first.ongoing);
    assert_eq!(first.created_by, OP);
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
    assert_eq!(all(&store, "lead").await.len(), 1);

    // The Tag reads the job description on every Task.
    let task = store
        .submit_task(
            OP,
            &SubmitTaskRequest {
                operation_id: "task".into(),
                tag_id: "lead".into(),
                session_id: "s".into(),
                prompt: "Hello".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(task.instructions.contains(
        "You are acting in the Maintainer Role.\nPurpose: Keep the project healthy\nResponsibilities:\n- Answer new issues\n- Keep main green (standing: an ongoing Objective you own tracks it)\nHow you work:\nRead the CI logs first.\nWhat success looks like:\nMain stays green and issues get an answer within a day."
    ));

    // Adding a standing responsibility opens its Objective for every holder; unmarking one closes
    // its Objective without deleting it. An explicit ID keeps the Objective through rewording.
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
    assert_eq!(open(&store, "peer").await, ["Triage new issues"]);
    let closed = all(&store, "lead")
        .await
        .into_iter()
        .find(|o| o.objective_id == first.objective_id)
        .unwrap();
    assert_eq!(closed.status, ObjectiveStatus::Cancelled as i32);
    assert!(closed.cancellation_reason.unwrap().contains(&format!(
        "standing responsibility {green} of Role maintainer"
    )));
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

    // Removing the Role closes the Tag's standing Objectives; assigning it again opens new ones.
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
    assert!(open(&store, "lead").await.is_empty());
    assert_eq!(open(&store, "peer").await, ["Triage new issues"]);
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
    assert_eq!(open(&store, "lead").await, ["Triage and label new issues"]);
    assert_eq!(all(&store, "lead").await.len(), 3);

    // A standing Objective does not itself keep its Tag from retiring.
    let blockers = store.retire_tag("peer", true).await.unwrap().blockers;
    assert!(
        blockers.iter().all(|b| !b.starts_with("Objective ")),
        "{blockers:?}"
    );
}

#[tokio::test]
async fn sqlite_standing_objectives() {
    let dir = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("standing.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated PostgreSQL"]
async fn postgres_standing_objectives() {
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
