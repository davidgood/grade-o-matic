//! Browser sign-in and sign-out. API clients use `/api/auth/login` instead.
use axum::http::StatusCode;
use loco_rs::prelude::*;

use crate::models::users::{self, LoginParams};

fn login_form(v: &TeraView, login: &str, error: &str) -> Result<Response> {
    format::render().view(
        v,
        "sessions/login.html",
        data!({ "title": "Login", "username": login, "error": error }),
    )
}

#[debug_handler]
async fn new(
    user: MaybeCurrentUser<users::Model>,
    State(_ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
) -> Result<Response> {
    if user.0.is_some() {
        return format::redirect("/");
    }
    login_form(&v, "", "")
}

#[debug_handler]
async fn create(
    session: Session,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Form(params): Form<LoginParams>,
) -> Result<Response> {
    let user = match users::Model::find_by_login(&ctx.db, params.email.trim()).await {
        Ok(user) => Some(user),
        Err(ModelError::EntityNotFound) => None,
        Err(err) => return Err(err.into()),
    };
    // One message for both failures, so the form does not reveal who exists.
    let Some(user) = user.filter(|user| user.verify_password(&params.password)) else {
        let page = login_form(&v, &params.email, "Wrong username or password.")?;
        return Ok((StatusCode::UNAUTHORIZED, page).into_response());
    };
    let session = session.renew().set_user_id(user.pid.to_string());
    Ok((session, format::redirect("/")?).into_response())
}

#[debug_handler]
async fn destroy(session: Session, State(_ctx): State<AppContext>) -> Result<Response> {
    Ok((session.clear(), format::redirect("/ui/login")?).into_response())
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/ui")
        .add("/login", get(new))
        .add("/login", post(create))
        .add("/logout", post(destroy))
}
