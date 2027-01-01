use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{Duration, offset::Local};
use loco_rs::{auth::jwt, hash, prelude::*};
use sea_orm::{
    QueryOrder, QuerySelect, QueryTrait, RuntimeErr, Select, SqlErr, sea_query::SelectStatement,
};
use serde::{Deserialize, Serialize};
use serde_json::Map;
use uuid::Uuid;

pub use super::_entities::users::{self, ActiveModel, Entity, Model};
use super::{_entities::class_memberships, UserRole};

/// For accounts an admin creates.
pub const MIN_PASSWORD_LENGTH: usize = 8;
pub const MAGIC_LINK_LENGTH: i8 = 32;
pub const MAGIC_LINK_EXPIRATION_MIN: i8 = 5;
pub const RESET_TOKEN_EXPIRATION_MIN: i64 = 30;

#[derive(Debug, Deserialize, Serialize)]
pub struct LoginParams {
    /// An email address or a username.
    #[serde(alias = "username")]
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct RegisterParams {
    pub email: String,
    pub password: String,
    pub name: String,
}

/// An account created by an administrator. Deliberately separate from
/// [`RegisterParams`], which comes straight from the public and so must never
/// be able to choose a role.
#[derive(Debug, Clone)]
pub struct CreateUserParams {
    pub username: Option<String>,
    pub email: String,
    pub password: String,
    pub name: String,
    pub role: UserRole,
}

/// `@` is reserved for emails, so a username can never shadow someone's email
/// address at login.
fn validate_username(username: &str) -> Result<(), validator::ValidationError> {
    if username.is_empty() || username.contains(|c: char| c == '@' || c.is_whitespace()) {
        return Err(validator::ValidationError::new("username"));
    }
    Ok(())
}

#[derive(Debug, Validate, Deserialize)]
pub struct Validator {
    #[validate(length(min = 2, message = "Name must be at least 2 characters long."))]
    pub name: String,
    #[validate(email(message = "invalid email"))]
    pub email: String,
    #[validate(
        length(max = 64, message = "Username cannot exceed 64 characters"),
        custom(
            function = "validate_username",
            message = "Username cannot be empty or contain spaces or @"
        )
    )]
    pub username: Option<String>,
}

impl Validatable for ActiveModel {
    fn validator(&self) -> Box<dyn Validate> {
        Box::new(Validator {
            name: self.name.as_ref().to_owned(),
            email: self.email.as_ref().to_owned(),
            username: self.username.try_as_ref().cloned().flatten(),
        })
    }
}

#[async_trait::async_trait]
impl ActiveModelBehavior for super::_entities::users::ActiveModel {
    async fn before_save<C>(self, _db: &C, insert: bool) -> Result<Self, DbErr>
    where
        C: ConnectionTrait,
    {
        self.validate()?;
        if insert {
            let mut this = self;
            this.pid = ActiveValue::Set(Uuid::new_v4());
            this.api_key = ActiveValue::Set(format!("lo-{}", Uuid::new_v4()));
            Ok(this)
        } else {
            Ok(self)
        }
    }
}

#[async_trait]
impl Authenticable for Model {
    async fn find_by_api_key(db: &DatabaseConnection, api_key: &str) -> ModelResult<Self> {
        Self::find_by_api_key(db, api_key).await
    }

    async fn find_by_claims_key(db: &DatabaseConnection, claims_key: &str) -> ModelResult<Self> {
        Self::find_by_pid(db, claims_key).await
    }
}

#[async_trait]
impl SessionUser for Model {
    async fn find_by_session_id(ctx: &AppContext, id: &str) -> Result<Option<Self>> {
        match Self::find_by_pid(&ctx.db, id).await {
            Ok(user) => Ok(Some(user)),
            Err(ModelError::EntityNotFound) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }
}

/// Whether a delete was refused because other records point at this one.
/// `DbErr::sql_err` does not know the code `PostgreSQL` 18 started using.
fn is_still_referenced(err: &DbErr) -> bool {
    const FOREIGN_KEY_VIOLATION: &str = "23503";
    const RESTRICT_VIOLATION: &str = "23001";
    let (DbErr::Exec(RuntimeErr::SqlxError(err)) | DbErr::Query(RuntimeErr::SqlxError(err))) = err
    else {
        return false;
    };
    err.as_database_error()
        .and_then(sea_orm::sqlx::error::DatabaseError::code)
        .is_some_and(|code| [FOREIGN_KEY_VIOLATION, RESTRICT_VIOLATION].contains(&&*code))
}

impl Entity {
    /// The accounts a teacher may look up: all of them for an admin, and the
    /// students and TAs who can join a class for an instructor.
    #[must_use]
    pub fn visible_to(user: &Model) -> Select<Self> {
        if user.is_admin() {
            return Self::find();
        }
        Self::find().filter(users::Column::Role.is_in([UserRole::Student, UserRole::Ta]))
    }
}

impl Model {
    /// The public ids of some records, by internal id.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn pids(
        db: &DatabaseConnection,
        ids: impl IntoIterator<Item = i64> + Send,
    ) -> ModelResult<HashMap<i64, Uuid>> {
        let ids: Vec<i64> = ids.into_iter().collect();
        Ok(users::Entity::find()
            .select_only()
            .columns([users::Column::Id, users::Column::Pid])
            .filter(users::Column::Id.is_in(ids))
            .into_tuple::<(i64, Uuid)>()
            .all(db)
            .await?
            .into_iter()
            .collect())
    }

    /// A subquery for the internal id behind a public one.
    #[must_use]
    pub fn ids_of(pid: Uuid) -> SelectStatement {
        users::Entity::find()
            .select_only()
            .column(users::Column::Id)
            .filter(users::Column::Pid.eq(pid))
            .into_query()
    }

    /// Deletes the account with its memberships and saved GitHub token.
    ///
    /// # Errors
    /// `EntityAlreadyExists` while it owns classes or uploaded files, or a DB
    /// error.
    pub async fn remove(self, db: &DatabaseConnection) -> ModelResult<()> {
        match self.delete(db).await {
            Ok(_) => Ok(()),
            Err(err) if is_still_referenced(&err) => Err(ModelError::EntityAlreadyExists {}),
            Err(err) => Err(err.into()),
        }
    }

    #[must_use]
    pub fn is_admin(&self) -> bool {
        self.role == UserRole::Admin
    }

    /// Whether this user may own classes and run them.
    #[must_use]
    pub const fn can_teach(&self) -> bool {
        matches!(self.role, UserRole::Admin | UserRole::Instructor)
    }

    /// What to call this user on screen: accounts made through the API may
    /// have no username.
    #[must_use]
    pub fn display_name(&self) -> &str {
        self.username.as_deref().unwrap_or(&self.name)
    }

    /// Students who are not in a class yet, ordered by name.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn list_students_outside(
        db: &DatabaseConnection,
        class_id: i64,
    ) -> ModelResult<Vec<Self>> {
        let enrolled = class_memberships::Entity::find()
            .select_only()
            .column(class_memberships::Column::UserId)
            .filter(class_memberships::Column::ClassId.eq(class_id))
            .into_query();
        Ok(users::Entity::find()
            .filter(users::Column::Role.eq(UserRole::Student))
            .filter(users::Column::Id.not_in_subquery(enrolled))
            .order_by_asc(users::Column::Username)
            .order_by_asc(users::Column::Name)
            .all(db)
            .await?)
    }

    /// finds a user by the provided email
    ///
    /// # Errors
    ///
    /// When could not find user by the given token or DB query error
    pub async fn find_by_email(db: &DatabaseConnection, email: &str) -> ModelResult<Self> {
        let user = users::Entity::find()
            .filter(
                model::query::condition()
                    .eq(users::Column::Email, email)
                    .build(),
            )
            .one(db)
            .await?;
        user.ok_or_else(|| ModelError::EntityNotFound)
    }

    /// finds a user by what they typed at login: their email or username
    ///
    /// # Errors
    ///
    /// When could not find user or DB query error
    pub async fn find_by_login(db: &DatabaseConnection, login: &str) -> ModelResult<Self> {
        if login.contains('@') {
            return Self::find_by_email(db, login).await;
        }
        users::Entity::find()
            .filter(users::Column::Username.eq(login))
            .one(db)
            .await?
            .ok_or_else(|| ModelError::EntityNotFound)
    }

    /// finds a user by the provided verification token
    ///
    /// # Errors
    ///
    /// When could not find user by the given token or DB query error
    pub async fn find_by_verification_token(
        db: &DatabaseConnection,
        token: &str,
    ) -> ModelResult<Self> {
        let user = users::Entity::find()
            .filter(
                model::query::condition()
                    .eq(users::Column::EmailVerificationToken, token)
                    .build(),
            )
            .one(db)
            .await?;
        user.ok_or_else(|| ModelError::EntityNotFound)
    }

    /// finds a user by the magic token and verify and token expiration
    ///
    /// # Errors
    ///
    /// When could not find user by the given token or DB query error ot token expired
    pub async fn find_by_magic_token(db: &DatabaseConnection, token: &str) -> ModelResult<Self> {
        let user = users::Entity::find()
            .filter(
                query::condition()
                    .eq(users::Column::MagicLinkToken, token)
                    .build(),
            )
            .one(db)
            .await?;

        let user = user.ok_or_else(|| ModelError::EntityNotFound)?;
        if let Some(expired_at) = user.magic_link_expiration {
            if expired_at >= Local::now() {
                Ok(user)
            } else {
                tracing::debug!(
                    user_pid = user.pid.to_string(),
                    token_expiration = expired_at.to_string(),
                    "magic token expired for the user."
                );
                Err(ModelError::msg("magic token expired"))
            }
        } else {
            tracing::error!(
                user_pid = user.pid.to_string(),
                "magic link expiration time not exists"
            );
            Err(ModelError::msg("expiration token not exists"))
        }
    }

    /// finds a user by the provided reset token
    ///
    /// # Errors
    ///
    /// When could not find user by the given token or DB query error
    pub async fn find_by_reset_token(db: &DatabaseConnection, token: &str) -> ModelResult<Self> {
        let user = users::Entity::find()
            .filter(
                model::query::condition()
                    .eq(users::Column::ResetToken, token)
                    .build(),
            )
            .one(db)
            .await?;

        let user = user.ok_or_else(|| ModelError::EntityNotFound)?;
        if let Some(sent_at) = user.reset_sent_at {
            if sent_at + Duration::minutes(RESET_TOKEN_EXPIRATION_MIN) >= Local::now() {
                Ok(user)
            } else {
                tracing::debug!(
                    user_pid = user.pid.to_string(),
                    "reset token expired for the user."
                );
                Err(ModelError::msg("reset token expired"))
            }
        } else {
            tracing::error!(
                user_pid = user.pid.to_string(),
                "reset token sent time does not exist"
            );
            Err(ModelError::msg("reset token sent time not exists"))
        }
    }

    /// finds a user by the provided pid
    ///
    /// # Errors
    ///
    /// When could not find user  or DB query error
    pub async fn find_by_pid(db: &DatabaseConnection, pid: &str) -> ModelResult<Self> {
        let parse_uuid = Uuid::parse_str(pid).map_err(|e| ModelError::Any(e.into()))?;
        let user = users::Entity::find()
            .filter(
                model::query::condition()
                    .eq(users::Column::Pid, parse_uuid)
                    .build(),
            )
            .one(db)
            .await?;
        user.ok_or_else(|| ModelError::EntityNotFound)
    }

    /// finds a user by the provided api key
    ///
    /// # Errors
    ///
    /// When could not find user by the given token or DB query error
    pub async fn find_by_api_key(db: &DatabaseConnection, api_key: &str) -> ModelResult<Self> {
        let user = users::Entity::find()
            .filter(
                model::query::condition()
                    .eq(users::Column::ApiKey, api_key)
                    .build(),
            )
            .one(db)
            .await?;
        user.ok_or_else(|| ModelError::EntityNotFound)
    }

    /// Verifies whether the provided plain password matches the hashed password
    ///
    /// # Errors
    ///
    /// when could not verify password
    #[must_use]
    pub fn verify_password(&self, password: &str) -> bool {
        hash::verify_password(password, &self.password)
    }

    /// Asynchronously creates a user with a password and saves it to the
    /// database.
    ///
    /// # Errors
    ///
    /// When could not save the user into the DB
    pub async fn create_with_password(
        db: &DatabaseConnection,
        params: &RegisterParams,
    ) -> ModelResult<Self> {
        Self::create_account(
            db,
            &CreateUserParams {
                username: None,
                email: params.email.clone(),
                password: params.password.clone(),
                name: params.name.clone(),
                role: UserRole::Student,
            },
        )
        .await
    }

    /// Creates an account with a chosen role. Callers must have checked that
    /// whoever is asking may hand out that role.
    ///
    /// # Errors
    ///
    /// `EntityAlreadyExists` when the email or username is taken, or when could
    /// not save the user into the DB
    pub async fn create_account(
        db: &DatabaseConnection,
        params: &CreateUserParams,
    ) -> ModelResult<Self> {
        let txn = db.begin().await?;

        let mut taken = Condition::any().add(users::Column::Email.eq(&params.email));
        if let Some(username) = &params.username {
            taken = taken.add(users::Column::Username.eq(username));
        }
        if users::Entity::find()
            .filter(taken)
            .one(&txn)
            .await?
            .is_some()
        {
            return Err(ModelError::EntityAlreadyExists {});
        }

        let password_hash =
            hash::hash_password(&params.password).map_err(|e| ModelError::Any(e.into()))?;
        let user = users::ActiveModel {
            email: ActiveValue::set(params.email.clone()),
            password: ActiveValue::set(password_hash),
            name: ActiveValue::set(params.name.clone()),
            username: ActiveValue::set(params.username.clone()),
            role: ActiveValue::set(params.role),
            ..Default::default()
        };
        // See `classes::Model::create`: keeps this a validation error.
        user.validate()?;
        let user = user.insert(&txn).await?;

        txn.commit().await?;

        Ok(user)
    }

    /// Creates a JWT
    ///
    /// # Errors
    ///
    /// when could not convert user claims to jwt token
    pub fn generate_jwt(&self, secret: &str, expiration: u64) -> ModelResult<String> {
        jwt::JWT::new(secret)
            .generate_token(expiration, self.pid.to_string(), Map::new())
            .map_err(ModelError::from)
    }
}

impl ActiveModel {
    /// Changes what the account signs in with.
    ///
    /// # Errors
    /// `EntityAlreadyExists` when the username or email is taken, a validation
    /// error, or a DB error.
    pub async fn rename(
        mut self,
        db: &DatabaseConnection,
        username: &str,
        email: &str,
    ) -> ModelResult<Model> {
        self.username = ActiveValue::Set(Some(username.to_string()));
        self.email = ActiveValue::Set(email.to_string());
        self.validate()?;
        self.update(db).await.map_err(|err| match err.sql_err() {
            Some(SqlErr::UniqueConstraintViolation(_)) => ModelError::EntityAlreadyExists {},
            _ => err.into(),
        })
    }

    /// Sets the email verification information for the user and
    /// updates it in the database.
    ///
    /// This method is used to record the timestamp when the email verification
    /// was sent and generate a unique verification token for the user.
    ///
    /// # Errors
    ///
    /// when has DB query error
    pub async fn set_email_verification_sent(
        mut self,
        db: &DatabaseConnection,
    ) -> ModelResult<Model> {
        self.email_verification_sent_at = ActiveValue::set(Some(Local::now().into()));
        self.email_verification_token = ActiveValue::Set(Some(Uuid::new_v4().to_string()));
        self.update(db).await.map_err(ModelError::from)
    }

    /// Sets the information for a reset password request,
    /// generates a unique reset password token, and updates it in the
    /// database.
    ///
    /// This method records the timestamp when the reset password token is sent
    /// and generates a unique token for the user.
    ///
    /// # Arguments
    ///
    /// # Errors
    ///
    /// when has DB query error
    pub async fn set_forgot_password_sent(mut self, db: &DatabaseConnection) -> ModelResult<Model> {
        self.reset_sent_at = ActiveValue::set(Some(Local::now().into()));
        self.reset_token = ActiveValue::Set(Some(Uuid::new_v4().to_string()));
        self.update(db).await.map_err(ModelError::from)
    }

    /// Records the verification time when a user verifies their
    /// email and updates it in the database.
    ///
    /// This method sets the timestamp when the user successfully verifies their
    /// email.
    ///
    /// # Errors
    ///
    /// when has DB query error
    pub async fn verified(mut self, db: &DatabaseConnection) -> ModelResult<Model> {
        self.email_verified_at = ActiveValue::set(Some(Local::now().into()));
        // Invalidate the verification token so it cannot be replayed after use.
        self.email_verification_token = ActiveValue::Set(None);
        self.update(db).await.map_err(ModelError::from)
    }

    /// Resets the current user password with a new password and
    /// updates it in the database.
    ///
    /// This method hashes the provided password and sets it as the new password
    /// for the user.
    ///
    /// # Errors
    ///
    /// when has DB query error or could not hashed the given password
    pub async fn reset_password(
        mut self,
        db: &DatabaseConnection,
        password: &str,
    ) -> ModelResult<Model> {
        self.password =
            ActiveValue::set(hash::hash_password(password).map_err(|e| ModelError::Any(e.into()))?);
        self.reset_token = ActiveValue::Set(None);
        self.reset_sent_at = ActiveValue::Set(None);
        self.update(db).await.map_err(ModelError::from)
    }

    /// Creates a magic link token for passwordless authentication.
    ///
    /// Generates a random token with a specified length and sets an expiration time
    /// for the magic link. This method is used to initiate the magic link authentication flow.
    ///
    /// # Errors
    /// - Returns an error if database update fails
    pub async fn create_magic_link(mut self, db: &DatabaseConnection) -> ModelResult<Model> {
        let random_str = hash::random_string(MAGIC_LINK_LENGTH as usize);
        let expired = Local::now() + Duration::minutes(MAGIC_LINK_EXPIRATION_MIN.into());

        self.magic_link_token = ActiveValue::set(Some(random_str));
        self.magic_link_expiration = ActiveValue::set(Some(expired.into()));
        self.update(db).await.map_err(ModelError::from)
    }

    /// Verifies and invalidates the magic link after successful authentication.
    ///
    /// Clears the magic link token and expiration time after the user has
    /// successfully authenticated using the magic link.
    ///
    /// # Errors
    /// - Returns an error if database update fails
    pub async fn clear_magic_link(mut self, db: &DatabaseConnection) -> ModelResult<Model> {
        self.magic_link_token = ActiveValue::set(None);
        self.magic_link_expiration = ActiveValue::set(None);
        self.update(db).await.map_err(ModelError::from)
    }
}
