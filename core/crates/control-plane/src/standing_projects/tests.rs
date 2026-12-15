use super::*;
use crate::Store;
use sqlx::{Connection, Executor};

#[tokio::test]
async fn sqlite_standing_project_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("standing.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated PostgreSQL"]
async fn postgres_standing_project_upgrade() {
    let file = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").expect("URL file");
    let admin_url = std::fs::read_to_string(file).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let db = format!("supertag_duty_upgrade_{}", Uuid::new_v4().simple());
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

async fn contract(url: String) {
    const OP: &str = "operator:alice";
    let store = Store::open(&url).await.unwrap();
    store
        .put_role(
            OP,
            &PutRoleRequest {
                operation_id: "role".into(),
                role: Some(Role {
                    role_id: "sales".into(),
                    name: "Sales".into(),
                    purpose: "Qualify new leads".into(),
                    responsibilities: ["qualify", "ambiguous"]
                        .map(|id| RoleResponsibility {
                            id: id.into(),
                            text: id.into(),
                            standing: true,
                            task_limit: Some(12),
                            ..Default::default()
                        })
                        .to_vec(),
                    status: RoleStatus::Active as i32,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    for tag in ["west", "east"] {
        store.put_tag(tag, "Sales", vec![]).await.unwrap();
        store
            .assign_role(
                OP,
                &AssignRoleRequest {
                    operation_id: format!("assign-{tag}"),
                    tag_id: tag.into(),
                    role: "sales".into(),
                },
            )
            .await
            .unwrap();
    }
    for (project, tag, duty) in [
        ("valid", "east", "qualify"),
        ("one", "west", "ambiguous"),
        ("two", "east", "ambiguous"),
    ] {
        store
            .create_project(
                OP,
                &CreateProjectRequest {
                    project_id: project.into(),
                    operation_id: project.into(),
                    owner_tag_id: tag.into(),
                    outcome: duty.into(),
                    ongoing: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let (mut tx, _) = store.write().await.unwrap();
        sqlx::query(
            "INSERT INTO supertag_v2_standing_projects(project_id,tag_id,role_id,responsibility_id)
            VALUES($1,$2,'sales',$3)",
        )
        .bind(project)
        .bind(tag)
        .bind(duty)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let (mut tx, _) = store.write().await.unwrap();
    sqlx::query("INSERT INTO supertag_v2_triggers(trigger_id,tag_id,secret,dedupe,prompt,enabled,revision,created_at_ms,updated_at_ms,project_id)
        VALUES ('crm','east','secret','id','check',1,1,1,1,'valid'),('shared','east','secret','id','check',1,1,1,1,'two')")
        .execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO supertag_v2_trigger_deliveries(delivery_id,trigger_id,outcome,received_at_ms,dedupe_id,body_bytes)
        VALUES('receipt','crm',1,1,'lead',1)").execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO supertag_v2_schedules(schedule_id,tag_id,session_id,note,at_ms,state,next_due_at_ms,created_by,project_id,created_at_ms,updated_at_ms)
        VALUES('check','east','old','check',1000,2,1000,'operator:alice','valid',1,1)").execute(&mut *tx).await.unwrap();
    migrate_in(&mut tx).await.unwrap();
    assert_eq!(holder_in(&mut tx, "sales", "qualify").await.unwrap(), None);
    for query in [
        "SELECT COUNT(*) FROM supertag_v2_schedules WHERE project_id IS NULL AND role_id='sales' AND responsibility_id='qualify' AND session_id<>'old' AND next_due_at_ms=1000 AND state=3 AND revision=2",
        "SELECT COUNT(*) FROM supertag_v2_triggers WHERE project_id IS NULL AND role_id='sales' AND responsibility_id='qualify' AND revision=2",
        "SELECT COUNT(*) FROM supertag_v2_trigger_deliveries WHERE dedupe_id='lead' AND role_id='sales' AND responsibility_id='qualify'",
        "SELECT COUNT(*) FROM supertag_v2_triggers WHERE project_id='two' AND enabled=0",
        "SELECT COUNT(*) FROM supertag_v2_standing_projects WHERE project_id='one' AND migration_issue IS NOT NULL",
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, i64>(query)
                .fetch_one(&mut *tx)
                .await
                .unwrap(),
            1,
            "{query}"
        );
    }
    sqlx::query("UPDATE supertag_v2_runs SET state=$1 WHERE run_id IN (SELECT run_id FROM supertag_v2_project_runs WHERE project_id='valid')")
        .bind(RunState::Cancelled as i64).execute(&mut *tx).await.unwrap();
    drain_in(&mut tx, system_now_ms()).await.unwrap();
    drain_in(&mut tx, system_now_ms()).await.unwrap();
    assert_eq!(
        holder_in(&mut tx, "sales", "qualify")
            .await
            .unwrap()
            .as_deref(),
        Some("east")
    );
    assert_eq!(
        holder_in(&mut tx, "sales", "ambiguous").await.unwrap(),
        None
    );
    tx.commit().await.unwrap();
    assert_eq!(
        store.get_project(OP, "valid").await.unwrap().status,
        ProjectStatus::Cancelled as i32
    );
    store.close().await;
}
