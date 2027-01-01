use loco_rs::schema::*;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        // Nothing ever wrote it: `updated_at` holds the time of the last change.
        remove_column(m, "classes", "modified_at").await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        add_column(m, "classes", "modified_at", ColType::DateTimeNull).await
    }
}
