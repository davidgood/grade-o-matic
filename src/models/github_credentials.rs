use loco_rs::prelude::*;
use sea_orm::sea_query::OnConflict;
use zeroize::Zeroizing;

pub use super::_entities::github_credentials::{self, ActiveModel, Column, Entity, Model};
use super::{users, UserRole};
use crate::token_cipher::{SealedToken, TokenCipher};

#[async_trait::async_trait]
impl ActiveModelBehavior for ActiveModel {
    async fn before_save<C>(self, _db: &C, insert: bool) -> std::result::Result<Self, DbErr>
    where
        C: ConnectionTrait,
    {
        if !insert && self.updated_at.is_unchanged() {
            let mut this = self;
            this.updated_at = ActiveValue::Set(chrono::Utc::now().into());
            Ok(this)
        } else {
            Ok(self)
        }
    }
}

impl Model {
    /// # Errors
    /// When there is a DB query error.
    pub async fn find_for_user(db: &DatabaseConnection, user_id: i64) -> ModelResult<Option<Self>> {
        Ok(Entity::find()
            .filter(Column::UserId.eq(user_id))
            .one(db)
            .await?)
    }

    /// The token `user` saved. Only instructors have one to use: a credential
    /// left from before a role change stays unused.
    ///
    /// # Errors
    /// `BadRequest` when the stored token cannot be decrypted, or a DB error.
    pub async fn token_for(
        db: &DatabaseConnection,
        cipher: Option<&TokenCipher>,
        user: &users::Model,
    ) -> Result<Option<Zeroizing<String>>> {
        let Some(cipher) = cipher.filter(|_| user.role == UserRole::Instructor) else {
            return Ok(None);
        };
        Self::find_for_user(db, user.id)
            .await?
            .map(|credential| credential.unlock(cipher, user))
            .transpose()
    }

    /// # Errors
    /// `BadRequest` when the key, the owner or the stored bytes do not match.
    pub fn unlock(&self, cipher: &TokenCipher, user: &users::Model) -> Result<Zeroizing<String>> {
        cipher
            .open(user.pid, &self.nonce, &self.ciphertext)
            .ok_or_else(|| {
                Error::BadRequest(
                    "Cannot unlock this GitHub token. Check the server key or replace the token."
                        .into(),
                )
            })
    }

    /// Encrypts and stores a token GitHub has just accepted, replacing any
    /// earlier one.
    ///
    /// # Errors
    /// When encryption fails or there is a DB error.
    pub async fn save_verified(
        db: &DatabaseConnection,
        cipher: &TokenCipher,
        user: &users::Model,
        github_login: &str,
        token: &str,
    ) -> Result<()> {
        let SealedToken { nonce, ciphertext } = cipher.seal(user.pid, token)?;
        let now: DateTimeWithTimeZone = chrono::Utc::now().into();
        Entity::insert(ActiveModel {
            user_id: ActiveValue::Set(user.id),
            github_login: ActiveValue::Set(github_login.to_string()),
            nonce: ActiveValue::Set(nonce),
            ciphertext: ActiveValue::Set(ciphertext),
            verified_at: ActiveValue::Set(now),
            updated_at: ActiveValue::Set(now),
            ..Default::default()
        })
        .on_conflict(
            OnConflict::column(Column::UserId)
                .update_columns([
                    Column::GithubLogin,
                    Column::Nonce,
                    Column::Ciphertext,
                    Column::VerifiedAt,
                    Column::UpdatedAt,
                ])
                .to_owned(),
        )
        .exec_without_returning(db)
        .await?;
        Ok(())
    }

    /// Records that GitHub accepted this token again. Returns false, changing
    /// nothing, if the token was replaced or removed in the meantime.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn record_verified(
        &self,
        db: &DatabaseConnection,
        github_login: &str,
    ) -> ModelResult<bool> {
        let now: DateTimeWithTimeZone = chrono::Utc::now().into();
        let result = Entity::update_many()
            .set(ActiveModel {
                github_login: ActiveValue::Set(github_login.to_string()),
                verified_at: ActiveValue::Set(now),
                updated_at: ActiveValue::Set(now),
                ..Default::default()
            })
            .filter(Column::UserId.eq(self.user_id))
            // Every save draws a new nonce.
            .filter(Column::Nonce.eq(self.nonce.clone()))
            .exec(db)
            .await?;
        Ok(result.rows_affected > 0)
    }

    /// # Errors
    /// When there is a DB error.
    pub async fn remove(db: &DatabaseConnection, user_id: i64) -> ModelResult<()> {
        Entity::delete_many()
            .filter(Column::UserId.eq(user_id))
            .exec(db)
            .await?;
        Ok(())
    }
}
