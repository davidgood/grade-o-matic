use loco_rs::schema::*;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        create_table(
            m,
            "assignments",
            &[
                ("id", ColType::PkAuto),
                (
                    "pid",
                    ColType::UuidUniqWithDefault("gen_random_uuid()".to_string()),
                ),
                ("title", ColType::StringLen(255)),
                ("description", ColType::TextNull),
                ("due_at", ColType::TimestampWithTimeZoneNull),
                (
                    "deadline_type",
                    ColType::EnumWithDefault(
                        "assignment_deadline_type".to_string(),
                        vec!["hard_cutoff".to_string(), "soft_deadline".to_string()],
                        "soft_deadline".to_string(),
                    ),
                ),
                ("points", ColType::SmallIntegerNull),
            ],
            &[
                ("class", ""),
                ("users?", "created_by"),
                ("users?", "modified_by"),
            ],
        )
        .await?;
        m.get_connection()
            .execute_unprepared("CREATE INDEX idx_assignments_class_id ON assignments (class_id);")
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        drop_table(m, "assignments").await?;
        m.get_connection()
            .execute_unprepared("DROP TYPE IF EXISTS assignment_deadline_type")
            .await?;
        Ok(())
    }
}
