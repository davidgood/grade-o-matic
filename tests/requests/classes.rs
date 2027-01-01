use axum::http::{Method, StatusCode};
use grade_o_matic::{
    app::App,
    dtos::classes::ClassDto,
    models::{classes, users, UserRole},
};
use loco_rs::{app::AppContext, testing::prelude::*};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel};
use serde_json::json;
use serial_test::serial;

use super::prepare_data::{api_login, call};

const INTRO_TO_RUST: &str = "/api/classes/20000000-0000-0000-0000-000000000001";
const WEB_SYSTEMS: &str = "/api/classes/20000000-0000-0000-0000-000000000002";
const ADMIN: &str = "00000000-0000-0000-0000-000000000003";
const INSTRUCTOR: &str = "00000000-0000-0000-0000-000000000004";
const STUDENT: &str = "00000000-0000-0000-0000-000000000006";

#[tokio::test]
#[serial]
async fn classes_require_login() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        for (method, path) in [
            (Method::GET, "/api/classes"),
            (Method::GET, INTRO_TO_RUST),
            (Method::DELETE, INTRO_TO_RUST),
        ] {
            let response = request.method(method, path).await;
            assert_eq!(response.status_code(), StatusCode::UNAUTHORIZED);
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn instructor_can_create_update_and_delete_their_class() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let me = "instructor01";

        // The audit fields come from the login, whatever the client claims.
        let body = json!({ "title": "Compilers", "created_by": 3, "modified_by": 3 });
        let (status, created) =
            call(&request, &ctx, me, Method::POST, "/api/classes", Some(body)).await;
        assert_eq!(status, StatusCode::CREATED);
        let created: ClassDto = serde_json::from_value(created).unwrap();
        assert_eq!(created.title, "Compilers");
        assert_eq!(created.owner_id.unwrap().to_string(), INSTRUCTOR);
        let class = classes::Model::find_by_pid(&ctx.db, created.id).await;
        assert_eq!(class.unwrap().created_by, Some(4));
        let path = format!("/api/classes/{}", created.id);

        let body = json!({ "title": "Compilers II" });
        let (status, _) = call(&request, &ctx, me, Method::PUT, &path, Some(body)).await;
        assert_eq!(status, StatusCode::OK);
        let (_, fetched) = call(&request, &ctx, me, Method::GET, &path, None).await;
        assert_eq!(fetched["title"], "Compilers II");

        let (status, _) = call(
            &request,
            &ctx,
            me,
            Method::PUT,
            &path,
            Some(json!({ "title": " " })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, _) = call(&request, &ctx, me, Method::DELETE, &path, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, _) = call(&request, &ctx, me, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn members_can_read_but_not_change_a_class() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        for login in ["ta01", "student02"] {
            let (_, list) = call(&request, &ctx, login, Method::GET, "/api/classes", None).await;
            assert_eq!(list["total_items"], 1, "{login} belongs to one class");

            let (status, _) = call(&request, &ctx, login, Method::GET, INTRO_TO_RUST, None).await;
            assert_eq!(status, StatusCode::OK);

            let body = json!({ "title": "Hacked" });
            for (method, path, body) in [
                (Method::POST, "/api/classes", Some(body.clone())),
                (Method::PUT, INTRO_TO_RUST, Some(body)),
                (Method::DELETE, INTRO_TO_RUST, None),
            ] {
                let (status, _) = call(&request, &ctx, login, method, path, body).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{login} {path}");
            }
            // Not a member of this one, so it does not seem to exist.
            let (status, _) = call(&request, &ctx, login, Method::GET, WEB_SYSTEMS, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
        }
        let class = classes::Entity::find_by_id(1).one(&ctx.db).await.unwrap();
        assert_eq!(class.unwrap().title, "Intro to Rust");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn another_instructor_cannot_see_or_change_a_class() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        // student02 becomes an instructor, but still belongs to class 1 only.
        let (user, _) = api_login(&request, &ctx, "student02").await;
        set_role(&ctx, user, UserRole::Instructor).await;
        let me = "student02";

        let body = Some(json!({ "title": "Hacked" }));
        let (status, _) = call(&request, &ctx, me, Method::PUT, INTRO_TO_RUST, body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = call(&request, &ctx, me, Method::PUT, WEB_SYSTEMS, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn losing_the_instructor_role_takes_effect_immediately() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let (user, (name, value)) = api_login(&request, &ctx, "instructor01").await;
        set_role(&ctx, user, UserRole::Student).await;

        let response = request.delete(INTRO_TO_RUST).add_header(name, value).await;
        assert_eq!(response.status_code(), StatusCode::FORBIDDEN);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn only_an_admin_can_choose_the_owner() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let body = |owner: &str| Some(json!({ "title": "Intro to Rust", "owner_id": owner }));
        let put = |login, body| call(&request, &ctx, login, Method::PUT, INTRO_TO_RUST, body);

        assert_eq!(
            put("instructor01", body(ADMIN)).await.0,
            StatusCode::FORBIDDEN
        );
        // Sending back what the API returned is fine.
        assert_eq!(
            put("instructor01", body(INSTRUCTOR)).await.0,
            StatusCode::OK
        );
        assert_eq!(
            put("admin01", body(STUDENT)).await.0,
            StatusCode::BAD_REQUEST
        );
        let (status, class) = put("admin01", body(ADMIN)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(class["owner_id"], ADMIN);

        let (_, list) = call(&request, &ctx, "admin01", Method::GET, "/api/classes", None).await;
        assert_eq!(list["total_items"], 2);
    })
    .await;
}

async fn set_role(ctx: &AppContext, user: users::Model, role: UserRole) {
    let mut user = user.into_active_model();
    user.role = Set(role);
    user.update(&ctx.db).await.unwrap();
}
