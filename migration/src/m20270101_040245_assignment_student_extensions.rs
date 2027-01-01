use loco_rs::schema::*;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        create_table(
            m,
            "assignment_student_extensions",
            &[
                ("id", ColType::PkAuto),
                (
                    "pid",
                    ColType::UuidUniqWithDefault("gen_random_uuid()".to_string()),
                ),
                ("due_at", ColType::TimestampWithTimeZone),
            ],
            &[
                ("assignment", ""),
                ("users", "student_id"),
                ("users?", "created_by"),
                ("users?", "modified_by"),
            ],
        )
        .await?;
        m.get_connection()
            .execute_unprepared(
                "
CREATE UNIQUE INDEX uq_extensions_assignment_student
    ON assignment_student_extensions (assignment_id, student_id);
CREATE INDEX idx_extensions_student_id ON assignment_student_extensions (student_id);
",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        drop_table(m, "assignment_student_extensions").await?;
        Ok(())
    }
}
