//! The review shown for one Project's exact Workspace delivery.
use crate::store::Result;
use sqlx::{Any, Row, Transaction};

pub(crate) async fn latest_in(
    tx: &mut Transaction<'_, Any>,
    project_id: &str,
    source_run_id: &str,
    workspace_id: &str,
    commit_sha: &str,
) -> Result<Option<(String, Option<i64>)>> {
    // A reviewer can retry a failed request. Only their newest request counts; among those,
    // show an unresolved review before a terminal verdict from another reviewer.
    let row = sqlx::query(
        "SELECT r.reviewer_tag_id,r.decision FROM supertag_v2_commit_reviews r
         WHERE r.project_id=$1 AND r.source_run_id=$2 AND r.workspace_id=$3 AND r.commit_sha=$4
           AND NOT EXISTS (
             SELECT 1 FROM supertag_v2_commit_reviews newer
             WHERE newer.project_id=r.project_id AND newer.source_run_id=r.source_run_id
               AND newer.workspace_id=r.workspace_id AND newer.commit_sha=r.commit_sha
               AND newer.reviewer_tag_id=r.reviewer_tag_id AND newer.created_order>r.created_order
           )
         ORDER BY CASE WHEN r.decision IS NULL THEN 0 ELSE 1 END, r.created_order DESC LIMIT 1",
    )
    .bind(project_id)
    .bind(source_run_id)
    .bind(workspace_id)
    .bind(commit_sha)
    .fetch_optional(&mut **tx)
    .await?;
    row.map(|row| Ok((row.try_get("reviewer_tag_id")?, row.try_get("decision")?)))
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::AnyPool;

    #[tokio::test]
    async fn same_sha_keeps_each_projects_delivery_review() {
        sqlx::any::install_default_drivers();
        let pool = AnyPool::connect("sqlite::memory:").await.unwrap();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("CREATE TABLE supertag_v2_commit_reviews (project_id TEXT, source_run_id TEXT, workspace_id TEXT, commit_sha TEXT, reviewer_tag_id TEXT, decision BIGINT, created_order BIGINT)")
            .execute(&mut *tx).await.unwrap();
        for (project, run, workspace, reviewer, decision, order) in [
            ("pending", "run-a", "repo", "first", None, 1),
            ("approved", "run-b", "repo", "second", Some(1), 2),
            ("pending", "run-c", "other-repo", "third", Some(2), 3),
            ("pending", "run-old", "repo", "fourth", Some(1), 4),
            ("pending", "run-a", "repo", "fifth", Some(1), 5),
            ("resolved", "run-d", "repo", "first", None, 6),
            ("resolved", "run-d", "repo", "first", Some(1), 7),
        ] {
            sqlx::query("INSERT INTO supertag_v2_commit_reviews VALUES ($1,$2,$3,$4,$5,$6,$7)")
                .bind(project)
                .bind(run)
                .bind(workspace)
                .bind("same-sha")
                .bind(reviewer)
                .bind(decision)
                .bind(order)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        assert_eq!(
            latest_in(&mut tx, "pending", "run-a", "repo", "same-sha")
                .await
                .unwrap(),
            Some(("first".into(), None))
        );
        assert_eq!(
            latest_in(&mut tx, "approved", "run-b", "repo", "same-sha")
                .await
                .unwrap(),
            Some(("second".into(), Some(1)))
        );
        assert_eq!(
            latest_in(&mut tx, "pending", "run-c", "other-repo", "same-sha")
                .await
                .unwrap(),
            Some(("third".into(), Some(2)))
        );
        assert_eq!(
            latest_in(&mut tx, "resolved", "run-d", "repo", "same-sha")
                .await
                .unwrap(),
            Some(("first".into(), Some(1)))
        );
        assert_eq!(
            latest_in(&mut tx, "unrelated", "run-a", "repo", "same-sha")
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            latest_in(&mut tx, "pending", "run-a", "repo", "unrelated-sha")
                .await
                .unwrap(),
            None
        );
    }
}
