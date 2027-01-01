use loco_rs::schema::*;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        create_table(
            m,
            "assignment_attachments",
            &[
                ("id", ColType::PkAuto),
                (
                    "pid",
                    ColType::UuidUniqWithDefault("gen_random_uuid()".to_string()),
                ),
            ],
            &[
                ("assignment", ""),
                ("uploaded_files", "file_id"),
                ("users?", "created_by"),
            ],
        )
        .await?;
        m.get_connection()
            .execute_unprepared(
                "
CREATE UNIQUE INDEX uq_attachments_assignment_file
    ON assignment_attachments (assignment_id, file_id);
CREATE INDEX idx_attachments_file_id ON assignment_attachments (file_id);
",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        drop_table(m, "assignment_attachments").await?;
        Ok(())
    }
}
