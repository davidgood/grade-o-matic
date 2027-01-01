use loco_rs::schema::*;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        create_table(
            m,
            "assignment_repository_setups",
            &[
                ("id", ColType::PkAuto),
                ("github_repository", ColType::Text),
                ("commit_sha", ColType::Text),
                ("docker_image", ColType::TextNull),
                ("test_target", ColType::Text),
                ("file_mappings", ColType::JsonBinary),
                ("verified_at", ColType::TimestampWithTimeZone),
            ],
            &[("assignment", "")],
        )
        .await?;
        m.get_connection()
            .execute_unprepared(
                "
CREATE UNIQUE INDEX uq_repository_setups_assignment
    ON assignment_repository_setups (assignment_id);
-- A full commit id, never a branch or tag that could move later.
ALTER TABLE assignment_repository_setups
    ADD CONSTRAINT ck_repository_setups_commit_sha CHECK (commit_sha ~ '^[0-9a-f]{40}$');
",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        drop_table(m, "assignment_repository_setups").await
    }
}
