use std::sync::Arc;

use aes_gcm::aead::Generate;
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use axum::{
    Extension, Form,
    http::{StatusCode, header::CACHE_CONTROL},
    response::{Html, IntoResponse, Redirect, Response},
};
use axum_csrf::CsrfToken;
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use minijinja::{context, value::Serde};
use serde::Deserialize;
use sqlx::PgPool;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{github_verification::authenticated_login, render_template};
use crate::{
    common::{error::AppError, jwt::Claims},
    domains::user::UserRole,
};

const SETTINGS: &str = "/ui/instructors/settings/github";

#[derive(Clone, Default)]
pub struct GithubCredentials(Option<Arc<Store>>);

struct Store {
    pool: PgPool,
    cipher: Aes256Gcm,
}

impl GithubCredentials {
    pub fn from_env(pool: PgPool) -> anyhow::Result<Self> {
        let encoded = match std::env::var("GRADER_GITHUB_ENCRYPTION_KEY") {
            Err(std::env::VarError::NotPresent) => return Ok(Self::default()),
            Ok(value) if value.is_empty() => return Ok(Self::default()),
            Ok(value) => Zeroizing::new(value),
            Err(_) => anyhow::bail!("Invalid GRADER_GITHUB_ENCRYPTION_KEY"),
        };
        let cipher = cipher_from_key(&encoded)?;
        Ok(Self(Some(Arc::new(Store { pool, cipher }))))
    }

    pub(super) async fn token_for(
        &self,
        claims: &Claims,
    ) -> Result<Option<Zeroizing<String>>, AppError> {
        match &self.0 {
            Some(store) if matches!(claims.user_role, UserRole::Instructor) => {
                Ok(store.load(claims.sub).await?.map(|(_, token)| token))
            }
            _ => Ok(None),
        }
    }
}

fn cipher_from_key(encoded: &str) -> anyhow::Result<Aes256Gcm> {
    let invalid =
        || anyhow::anyhow!("GRADER_GITHUB_ENCRYPTION_KEY must be 32 bytes encoded as base64");
    let key = Zeroizing::new(STANDARD.decode(encoded).map_err(|_| invalid())?);
    Aes256Gcm::new_from_slice(&key).map_err(|_| invalid())
}

fn encrypt(cipher: &Aes256Gcm, user: Uuid, token: &str) -> Result<(Vec<u8>, Vec<u8>), AppError> {
    let nonce = Nonce::generate();
    let ciphertext = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: token.as_bytes(),
                aad: user.as_bytes(),
            },
        )
        .map_err(|_| AppError::InternalError)?;
    Ok((nonce.to_vec(), ciphertext))
}

fn decrypt(
    cipher: &Aes256Gcm,
    user: Uuid,
    nonce: &[u8],
    ciphertext: &[u8],
) -> Result<Zeroizing<String>, AppError> {
    let nonce: [u8; 12] = nonce.try_into().map_err(|_| AppError::InternalError)?;
    let bytes = cipher
        .decrypt(
            &Nonce::from(nonce),
            Payload {
                msg: ciphertext,
                aad: user.as_bytes(),
            },
        )
        .map_err(|_| {
            AppError::ValidationError(
                "Cannot unlock this GitHub token. Check the server key or replace the token."
                    .into(),
            )
        })?;
    String::from_utf8(bytes)
        .map(Zeroizing::new)
        .map_err(|_| AppError::InternalError)
}

impl Store {
    async fn metadata(&self, user: Uuid) -> Result<Option<(String, DateTime<Utc>)>, AppError> {
        Ok(sqlx::query_as(
            "SELECT github_login, verified_at FROM instructor_github_credentials WHERE user_id = $1",
        )
        .bind(user)
        .fetch_optional(&self.pool)
        .await?)
    }

    async fn load(&self, user: Uuid) -> Result<Option<(Vec<u8>, Zeroizing<String>)>, AppError> {
        let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT nonce, ciphertext FROM instructor_github_credentials WHERE user_id = $1",
        )
        .bind(user)
        .fetch_optional(&self.pool)
        .await?;
        let Some((nonce, ciphertext)) = row else {
            return Ok(None);
        };
        let token = decrypt(&self.cipher, user, &nonce, &ciphertext)?;
        Ok(Some((nonce, token)))
    }

    async fn save(&self, user: Uuid, login: &str, token: &str) -> Result<(), AppError> {
        let (nonce, ciphertext) = encrypt(&self.cipher, user, token)?;
        sqlx::query(
            "INSERT INTO instructor_github_credentials (user_id, github_login, nonce, ciphertext)
            VALUES ($1, $2, $3, $4)
            ON CONFLICT (user_id) DO UPDATE SET github_login = EXCLUDED.github_login,
            nonce = EXCLUDED.nonce, ciphertext = EXCLUDED.ciphertext, verified_at = now()",
        )
        .bind(user)
        .bind(login)
        .bind(nonce)
        .bind(ciphertext)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn remove(&self, user: Uuid) -> Result<(), AppError> {
        sqlx::query("DELETE FROM instructor_github_credentials WHERE user_id = $1")
            .bind(user)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn apply(
        &self,
        user: Uuid,
        form: SettingsForm,
        verify: impl AsyncFn(&str) -> Result<String, AppError>,
    ) -> Result<(), AppError> {
        match form.action.as_str() {
            "remove" => self.remove(user).await,
            "save" => {
                let input = Zeroizing::new(form.pat.unwrap_or_default());
                let token = input.trim();
                if token.is_empty()
                    || token.len() > 512
                    || !token.bytes().all(|b| b.is_ascii_graphic())
                {
                    return Err(AppError::ValidationError(
                        "Enter a valid GitHub personal access token.".into(),
                    ));
                }
                let login = verify(token).await?;
                self.save(user, &login, token).await
            }
            "test" => {
                let (nonce, token) = self.load(user).await?.ok_or_else(|| {
                    AppError::ValidationError("Save a token before testing the connection.".into())
                })?;
                let login = verify(&token).await?;
                // A concurrent replacement or removal must win over this test.
                let result = sqlx::query(
                    "UPDATE instructor_github_credentials SET github_login = $1, verified_at = now()
                     WHERE user_id = $2 AND nonce = $3",
                )
                .bind(login)
                .bind(user)
                .bind(nonce)
                .execute(&self.pool)
                .await?;
                if result.rows_affected() == 0 {
                    return Err(AppError::ValidationError(
                        "The saved token changed during verification. Check the current connection.".into(),
                    ));
                }
                Ok(())
            }
            _ => Err(AppError::ValidationError(
                "Unknown GitHub settings action.".into(),
            )),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct SettingsForm {
    authenticity_token: String,
    action: String,
    pat: Option<String>,
}

async fn render(
    credentials: &GithubCredentials,
    user: Uuid,
    csrf: CsrfToken,
    error: Option<&str>,
    tested: bool,
) -> Result<Response, AppError> {
    let metadata = match &credentials.0 {
        Some(store) => store.metadata(user).await?,
        None => None,
    };
    let html = render_template(
        "github_settings.html",
        context! {
            title => "GitHub Integration",
            current_user => context! { role => "instructor" },
            enabled => credentials.0.is_some(),
            login => metadata.as_ref().map(|(login, _)| login),
            verified_at => metadata.as_ref().map(|(_, at)| Serde(at)),
            error => error,
            tested => tested,
            authenticity_token => csrf.authenticity_token().map_err(|_| AppError::InternalError)?,
        },
    )?;
    let status = if error.is_some() {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::OK
    };
    Ok((status, csrf, [(CACHE_CONTROL, "no-store")], Html(html)).into_response())
}

pub(super) async fn page(
    Extension(claims): Extension<Claims>,
    Extension(credentials): Extension<GithubCredentials>,
    csrf: CsrfToken,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor) {
        return Err(AppError::Forbidden);
    }
    render(&credentials, claims.sub, csrf, None, false).await
}

pub(super) async fn submit(
    Extension(claims): Extension<Claims>,
    Extension(credentials): Extension<GithubCredentials>,
    csrf: CsrfToken,
    Form(form): Form<SettingsForm>,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor)
        || csrf.verify(&form.authenticity_token).is_err()
    {
        return Err(AppError::Forbidden);
    }
    let store = credentials
        .0
        .as_ref()
        .ok_or_else(|| AppError::ValidationError("GitHub token storage is disabled.".into()))?;
    let testing = form.action == "test";
    match store.apply(claims.sub, form, authenticated_login).await {
        Ok(()) if testing => render(&credentials, claims.sub, csrf, None, true).await,
        Ok(()) => Ok(Redirect::to(SETTINGS).into_response()),
        Err(AppError::ValidationError(message)) => {
            render(&credentials, claims.sub, csrf, Some(&message), false).await
        }
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encryption_binds_the_user_and_rejects_corruption() {
        assert!(cipher_from_key("bad key").is_err());
        assert!(cipher_from_key(&STANDARD.encode([1; 31])).is_err());
        let cipher = cipher_from_key(&STANDARD.encode([1; 32])).unwrap();
        let user = Uuid::new_v4();
        let (nonce, mut bytes) = encrypt(&cipher, user, "fixture").unwrap();
        assert_ne!(nonce, encrypt(&cipher, user, "fixture").unwrap().0);
        assert_eq!(
            decrypt(&cipher, user, &nonce, &bytes).unwrap().as_str(),
            "fixture"
        );
        assert!(decrypt(&cipher, Uuid::new_v4(), &nonce, &bytes).is_err());
        let other = cipher_from_key(&STANDARD.encode([2; 32])).unwrap();
        assert!(decrypt(&other, user, &nonce, &bytes).is_err());
        assert!(decrypt(&cipher, user, &nonce[..4], &bytes).is_err());
        bytes[0] ^= 1;
        assert!(decrypt(&cipher, user, &nonce, &bytes).is_err());
    }

    #[test]
    fn embedded_settings_never_refill_the_password() {
        let env = crate::web::build_embedded_environment();
        let html = env
            .get_template("github_settings.html")
            .unwrap()
            .render(context! {
                enabled => true, login => "teacher", verified_at => Serde(Utc::now()),
                pat => "never-render-this", authenticity_token => "csrf",
            })
            .unwrap();
        assert!(html.contains("Connected as @teacher"));
        assert!(html.contains("Replace Token"));
        assert!(html.contains("Test Connection"));
        assert!(html.contains("Remove Token"));
        assert!(!html.contains("never-render-this"));
    }

    #[tokio::test]
    #[ignore = "requires PostgreSQL with temporary table privileges"]
    async fn github_credential_lifecycle() {
        dotenvy::dotenv().ok();
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .after_connect(|conn, _| {
                Box::pin(async move {
                    sqlx::query("SET search_path = pg_temp")
                        .execute(&mut *conn)
                        .await?;
                    sqlx::query("CREATE TEMP TABLE users (id uuid PRIMARY KEY)")
                        .execute(&mut *conn)
                        .await?;
                    sqlx::query(include_str!(
                        "../../migrations/20261223000000_instructor_github_credentials.sql"
                    ))
                    .execute(&mut *conn)
                    .await?;
                    Ok(())
                })
            })
            .connect(&std::env::var("DATABASE_URL").unwrap())
            .await
            .unwrap();
        let instructor = Claims {
            sub: Uuid::new_v4(),
            user_role: UserRole::Instructor,
            ..Default::default()
        };
        let user = instructor.sub;
        let other = Uuid::new_v4();
        sqlx::query("INSERT INTO users VALUES ($1), ($2)")
            .bind(user)
            .bind(other)
            .execute(&pool)
            .await
            .unwrap();
        let store = Arc::new(Store {
            pool,
            cipher: cipher_from_key(&STANDARD.encode([1; 32])).unwrap(),
        });
        let credentials = GithubCredentials(Some(store.clone()));
        let form = |action: &str, token: &str| SettingsForm {
            action: action.into(),
            pat: Some(token.into()),
            authenticity_token: String::new(),
        };
        async fn identity(token: &str) -> Result<String, AppError> {
            match token {
                "first" => Ok("teacher".into()),
                "second" => Ok("replacement".into()),
                _ => Err(AppError::Unauthorized),
            }
        }
        assert!(credentials.token_for(&instructor).await.unwrap().is_none());
        store
            .apply(user, form("save", "first"), identity)
            .await
            .unwrap();
        assert_eq!(store.metadata(user).await.unwrap().unwrap().0, "teacher");
        assert!(store.load(other).await.unwrap().is_none());
        let admin = Claims {
            sub: user,
            user_role: UserRole::Admin,
            ..Default::default()
        };
        assert!(credentials.token_for(&admin).await.unwrap().is_none());
        assert!(
            store
                .apply(user, form("save", "invalid"), identity)
                .await
                .is_err()
        );
        assert_eq!(
            credentials
                .token_for(&instructor)
                .await
                .unwrap()
                .unwrap()
                .as_str(),
            "first"
        );
        store.apply(user, form("test", ""), identity).await.unwrap();
        store
            .apply(user, form("save", "second"), identity)
            .await
            .unwrap();
        assert_eq!(
            store.metadata(user).await.unwrap().unwrap().0,
            "replacement"
        );
        assert_eq!(
            credentials
                .token_for(&instructor)
                .await
                .unwrap()
                .unwrap()
                .as_str(),
            "second"
        );
        store
            .apply(other, form("save", "first"), identity)
            .await
            .unwrap();
        store
            .apply(user, form("remove", ""), identity)
            .await
            .unwrap();
        assert!(store.load(user).await.unwrap().is_none());
        assert!(store.load(other).await.unwrap().is_some());
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(other)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store.load(other).await.unwrap().is_none());
    }
}
