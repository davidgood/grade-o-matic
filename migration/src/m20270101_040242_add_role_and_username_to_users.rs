use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "
CREATE TYPE user_role AS ENUM ('admin', 'instructor', 'ta', 'student');
ALTER TABLE users
    ADD COLUMN role user_role NOT NULL DEFAULT 'student',
    ADD COLUMN username VARCHAR(64) UNIQUE;
",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "
ALTER TABLE users DROP COLUMN username, DROP COLUMN role;
DROP TYPE user_role;
",
            )
            .await?;
        Ok(())
    }
}
