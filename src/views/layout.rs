//! What every signed-in page shares.
use axum::http::StatusCode;
use loco_rs::prelude::*;

use crate::models::users;

/// Renders `template` inside the site layout. `data` must be a JSON object.
///
/// # Errors
/// When the template cannot be rendered.
pub fn page(
    v: &TeraView,
    user: &users::Model,
    template: &str,
    title: &str,
    mut data: serde_json::Value,
) -> Result<Response> {
    data["title"] = title.into();
    data["current_user"] = data!({
        "name": user.display_name(),
        "role": user.role.as_str(),
    });
    format::render().view(v, template, data)
}

/// The same page sent as a `400`: a form shown again with its problem.
///
/// # Errors
/// When rendering the page failed.
pub fn invalid(page: Result<Response>) -> Result<Response> {
    Ok((StatusCode::BAD_REQUEST, page?).into_response())
}
