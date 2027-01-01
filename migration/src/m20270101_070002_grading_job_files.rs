use loco_rs::schema::*;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        create_table(
            m,
            "grading_job_files",
            &[("id", ColType::PkAuto)],
            &[("grading_job", ""), ("uploaded_files", "file_id")],
        )
        .await?;
        m.get_connection()
            .execute_unprepared(
                "
CREATE UNIQUE INDEX uq_grading_job_files_job_file
    ON grading_job_files (grading_job_id, file_id);
CREATE INDEX idx_grading_job_files_file_id ON grading_job_files (file_id);
",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        drop_table(m, "grading_job_files").await?;
        Ok(())
    }
}
