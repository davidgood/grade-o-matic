use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                r#"
ALTER TABLE classes ADD COLUMN pid uuid NOT NULL UNIQUE DEFAULT gen_random_uuid();

UPDATE classes SET title = 'Untitled class' WHERE title IS NULL;
ALTER TABLE classes ALTER COLUMN title SET NOT NULL;

-- A class always has an owner, so its owner cannot be deleted before the class
-- is handed over. The audit columns simply forget a deleted user.
ALTER TABLE classes ALTER COLUMN created_by DROP NOT NULL;
ALTER TABLE classes
    ADD CONSTRAINT "fk-classes-owner_id-to-users"
        FOREIGN KEY (owner_id) REFERENCES users (id) ON DELETE RESTRICT,
    ADD CONSTRAINT "fk-classes-created_by-to-users"
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL,
    ADD CONSTRAINT "fk-classes-modified_by-to-users"
        FOREIGN KEY (modified_by) REFERENCES users (id) ON DELETE SET NULL;

CREATE INDEX idx_classes_owner_id ON classes (owner_id);
"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                r#"
DROP INDEX idx_classes_owner_id;
ALTER TABLE classes
    DROP CONSTRAINT "fk-classes-owner_id-to-users",
    DROP CONSTRAINT "fk-classes-created_by-to-users",
    DROP CONSTRAINT "fk-classes-modified_by-to-users";
UPDATE classes SET created_by = owner_id WHERE created_by IS NULL;
ALTER TABLE classes
    ALTER COLUMN created_by SET NOT NULL,
    ALTER COLUMN title DROP NOT NULL,
    DROP COLUMN pid;
"#,
            )
            .await?;
        Ok(())
    }
}
