use loco_rs::schema::*;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        create_table(
            m,
            "github_credentials",
            &[
                ("id", ColType::PkAuto),
                ("github_login", ColType::Text),
                ("nonce", ColType::Blob),
                ("ciphertext", ColType::Blob),
                ("verified_at", ColType::TimestampWithTimeZone),
            ],
            &[("user", "")],
        )
        .await?;
        // AES-GCM: a 12-byte nonce, and a 16-byte tag after the encrypted token.
        m.get_connection()
            .execute_unprepared(
                "
CREATE UNIQUE INDEX uq_github_credentials_user ON github_credentials (user_id);
ALTER TABLE github_credentials
    ADD CONSTRAINT ck_github_credentials_nonce CHECK (octet_length(nonce) = 12),
    ADD CONSTRAINT ck_github_credentials_ciphertext CHECK (octet_length(ciphertext) > 16);
",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        drop_table(m, "github_credentials").await
    }
}
