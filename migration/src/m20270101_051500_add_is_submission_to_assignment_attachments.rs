use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "
-- A student's work, as opposed to a file the instructor hands out. The whole
-- class can read the latter, so this must not be guessed from the uploader's
-- role, which can change. Existing rows count as private.
ALTER TABLE assignment_attachments ADD COLUMN is_submission BOOLEAN;
UPDATE assignment_attachments SET is_submission = TRUE;
ALTER TABLE assignment_attachments ALTER COLUMN is_submission SET NOT NULL;
CREATE INDEX idx_attachments_assignment_created_by
    ON assignment_attachments (assignment_id, created_by);
",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "
DROP INDEX idx_attachments_assignment_created_by;
ALTER TABLE assignment_attachments DROP COLUMN is_submission;
",
            )
            .await?;
        Ok(())
    }
}
