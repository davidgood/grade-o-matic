//! An instructor's own GitHub token, for checking private repositories.
use axum::http::{HeaderValue, header::CACHE_CONTROL};
use loco_rs::prelude::*;
use serde::Deserialize;
use zeroize::Zeroizing;

use super::guards::Instructor;
use crate::{
    github::Github,
    models::{github_credentials::Model as Credential, users},
    token_cipher::TokenCipher,
    views::{
        assignments::display_time,
        layout::{invalid, page},
    },
};

const SETTINGS: &str = "/ui/instructors/settings/github";

/// No `Debug`, so the token cannot be logged by accident.
#[derive(Deserialize)]
struct TokenForm {
    token: String,
}

enum Notice<'a> {
    None,
    Tested,
    Error(&'a str),
}

async fn settings_page(
    ctx: &AppContext,
    v: &TeraView,
    user: &users::Model,
    notice: Notice<'_>,
) -> Result<Response> {
    let enabled = Github::from_context(ctx)?.cipher().is_some();
    let credential = Credential::find_for_user(&ctx.db, user.id).await?;
    let data = data!({
        "enabled": enabled,
        "url": SETTINGS,
        "login": credential.as_ref().map(|credential| &credential.github_login),
        "verified_at": credential.as_ref().map(|credential| display_time(credential.verified_at)),
        "tested": matches!(notice, Notice::Tested),
        "error": if let Notice::Error(message) = notice { message } else { "" },
    });
    let template = "github/settings.html";
    let mut response = page(v, user, template, "GitHub Integration", data)?;
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// Shows a problem the instructor can act on; anything else stays an error.
async fn explain(
    ctx: &AppContext,
    v: &TeraView,
    user: &users::Model,
    err: Error,
) -> Result<Response> {
    match err {
        Error::BadRequest(message) => {
            invalid(settings_page(ctx, v, user, Notice::Error(&message)).await)
        }
        err => Err(err),
    }
}

fn cipher(github: &Github) -> Result<&TokenCipher> {
    github
        .cipher()
        .ok_or_else(|| Error::BadRequest("GitHub token storage is disabled.".into()))
}

/// Keeps the token only once GitHub accepts it, so a bad one never replaces a
/// working one.
async fn save(ctx: &AppContext, user: &users::Model, input: &str) -> Result<()> {
    let github = Github::from_context(ctx)?;
    let cipher = cipher(&github)?;
    let token = input.trim();
    if token.is_empty() || token.len() > 512 || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::BadRequest(
            "Enter a valid GitHub personal access token.".into(),
        ));
    }
    let login = github.login(token).await?;
    Credential::save_verified(&ctx.db, cipher, user, &login, token).await
}

async fn test_saved(ctx: &AppContext, user: &users::Model) -> Result<()> {
    let github = Github::from_context(ctx)?;
    let cipher = cipher(&github)?;
    let credential = Credential::find_for_user(&ctx.db, user.id)
        .await?
        .ok_or_else(|| Error::BadRequest("Save a token before testing the connection.".into()))?;
    let login = github.login(&credential.unlock(cipher, user)?).await?;
    if credential.record_verified(&ctx.db, &login).await? {
        Ok(())
    } else {
        Err(Error::BadRequest(
            "The saved token changed during verification. Check the current connection.".into(),
        ))
    }
}

#[debug_handler]
async fn show(
    Instructor(user): Instructor,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
) -> Result<Response> {
    settings_page(&ctx, &v, &user, Notice::None).await
}

#[debug_handler]
async fn create(
    Instructor(user): Instructor,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Form(form): Form<TokenForm>,
) -> Result<Response> {
    let token = Zeroizing::new(form.token);
    match save(&ctx, &user, &token).await {
        Ok(()) => format::redirect(SETTINGS),
        Err(err) => explain(&ctx, &v, &user, err).await,
    }
}

#[debug_handler]
async fn test(
    Instructor(user): Instructor,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
) -> Result<Response> {
    match test_saved(&ctx, &user).await {
        Ok(()) => settings_page(&ctx, &v, &user, Notice::Tested).await,
        Err(err) => explain(&ctx, &v, &user, err).await,
    }
}

#[debug_handler]
async fn delete(Instructor(user): Instructor, State(ctx): State<AppContext>) -> Result<Response> {
    Credential::remove(&ctx.db, user.id).await?;
    format::redirect(SETTINGS)
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix(SETTINGS)
        .add("/", get(show))
        .add("/", post(create))
        .add("/test", post(test))
        .add("/delete", post(delete))
}
