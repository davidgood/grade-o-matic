use loco_rs::schema::*;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "CREATE TYPE grading_status AS ENUM ('queued', 'running', 'completed', 'failed');",
            )
            .await?;
        create_table(
            m,
            "grading_jobs",
            &[
                ("id", ColType::PkAuto),
                (
                    "pid",
                    ColType::UuidUniqWithDefault("gen_random_uuid()".to_string()),
                ),
                // What to run is copied here, so later edits to the assignment
                // do not change a submission already made.
                ("suite", ColType::JsonBinary),
                ("runtime_image", ColType::TextNull),
                ("reference_run", ColType::BooleanWithDefault(false)),
                ("attempt_count", ColType::IntegerWithDefault(0)),
                ("started_at", ColType::TimestampWithTimeZoneNull),
                ("completed_at", ColType::TimestampWithTimeZoneNull),
                ("result_summary", ColType::TextNull),
                ("all_tests_passed", ColType::BooleanNull),
            ],
            &[("assignment", ""), ("users?", "submitted_by")],
        )
        .await?;
        m.get_connection()
            .execute_unprepared(
                "
ALTER TABLE grading_jobs ADD COLUMN status grading_status NOT NULL DEFAULT 'queued';
CREATE INDEX idx_grading_jobs_assignment_submitted_by
    ON grading_jobs (assignment_id, submitted_by);
",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        drop_table(m, "grading_jobs").await?;
        m.get_connection()
            .execute_unprepared("DROP TYPE grading_status;")
            .await?;
        Ok(())
    }
}
