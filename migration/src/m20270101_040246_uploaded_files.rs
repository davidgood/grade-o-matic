use loco_rs::schema::*;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        create_table(
            m,
            "uploaded_files",
            &[
                ("id", ColType::PkAuto),
                (
                    "pid",
                    ColType::UuidUniqWithDefault("gen_random_uuid()".to_string()),
                ),
                ("user_id", ColType::BigInteger),
                ("original_name", ColType::StringLen(255)),
                ("storage_path", ColType::StringLenUniq(512)),
                ("content_type", ColType::StringLen(255)),
                ("file_size", ColType::BigInteger),
            ],
            &[],
        )
        .await?;
        m.get_connection()
            .execute_unprepared(
                r#"
-- Uploads are academic records: a user who has any cannot be deleted.
ALTER TABLE uploaded_files
    ADD CONSTRAINT "fk-uploaded_files-user_id-to-users"
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE RESTRICT,
    ADD CONSTRAINT chk_uploaded_files_file_size CHECK (file_size >= 0);
CREATE INDEX idx_uploaded_files_user_id ON uploaded_files (user_id);
"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        drop_table(m, "uploaded_files").await?;
        Ok(())
    }
}
