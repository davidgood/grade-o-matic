use loco_rs::schema::*;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        create_table(
            m,
            "assignment_grading_configs",
            &[
                ("id", ColType::PkAuto),
                ("suite", ColType::JsonBinary),
                ("enabled", ColType::BooleanWithDefault(false)),
                ("runtime_image", ColType::TextNull),
            ],
            &[("assignment", "")],
        )
        .await?;
        m.get_connection()
            .execute_unprepared(
                "
CREATE UNIQUE INDEX uq_grading_configs_assignment
    ON assignment_grading_configs (assignment_id);
",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        drop_table(m, "assignment_grading_configs").await?;
        Ok(())
    }
}
