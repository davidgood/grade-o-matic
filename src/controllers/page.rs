//! The dashboard each person lands on after signing in.
use loco_rs::prelude::*;

use crate::{models::users, views::layout::page};

#[debug_handler]
async fn index(
    CurrentUser(user): CurrentUser<users::Model>,
    State(_ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
) -> Result<Response> {
    page(&v, &user, "home/dashboard.html", "Dashboard", data!({}))
}

#[debug_handler]
async fn ui() -> Result<Response> {
    format::redirect("/")
}

pub fn routes() -> Routes {
    Routes::new().add("/", get(index)).add("/ui", get(ui))
}
