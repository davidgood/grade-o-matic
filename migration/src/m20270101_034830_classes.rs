use loco_rs::schema::*;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        create_table(
            m,
            "classes",
            &[
                ("id", ColType::PkAuto),
                ("title", ColType::StringNull),
                ("description", ColType::TextNull),
                ("term", ColType::StringNull),
                ("owner_id", ColType::BigInteger),
                ("created_by", ColType::BigInteger),
                ("modified_by", ColType::BigIntegerNull),
                ("modified_at", ColType::DateTimeNull),
            ],
            &[],
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        drop_table(m, "classes").await
    }
}
