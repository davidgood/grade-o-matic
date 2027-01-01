use loco_rs::schema::*;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        create_table(
            m,
            "class_memberships",
            &[
                ("id", ColType::PkAuto),
                (
                    "pid",
                    ColType::UuidUniqWithDefault("gen_random_uuid()".to_string()),
                ),
                (
                    "role",
                    ColType::Enum(
                        "class_membership_role".to_string(),
                        vec!["ta".to_string(), "student".to_string()],
                    ),
                ),
            ],
            &[("class", ""), ("user", "")],
        )
        .await?;
        m.get_connection()
            .execute_unprepared(
                "
CREATE UNIQUE INDEX uq_class_memberships_class_user ON class_memberships (class_id, user_id);
CREATE INDEX idx_class_memberships_user_id ON class_memberships (user_id);
",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        drop_table(m, "class_memberships").await?;
        m.get_connection()
            .execute_unprepared("DROP TYPE IF EXISTS class_membership_role")
            .await?;
        Ok(())
    }
}
