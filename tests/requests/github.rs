//! GitHub tokens, Docker defaults and grading setups, against a stand-in for
//! the GitHub API on this machine.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    extract::{Path, State},
    http::{header::AUTHORIZATION, HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
    routing::get,
    Json, Router,
};
use grade_o_matic::{
    app::App,
    github::Github,
    models::{
        assignment_repository_setups::Model as Setup, classes,
        github_credentials::Model as Credential, users,
    },
    settings::{GithubSettings, Settings},
};
use loco_rs::{app::AppContext, testing::prelude::*};
use sea_orm::{EntityTrait, ModelTrait};
use serde_json::json;
use serial_test::serial;

use super::prepare_data::sign_in_as;

const SETTINGS: &str = "/ui/instructors/settings/github";
const CLASS: &str = "/ui/instructors/classes/20000000-0000-0000-0000-000000000001";
const ASSIGNMENT: &str = "/ui/instructors/assignments/40000000-0000-0000-0000-000000000001";
const CLASS_PID: &str = "20000000-0000-0000-0000-000000000001";
const SHA: &str = "abababababababababababababababababababab";
const TREE: &str = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";

/// The `Authorization` header of every request, empty when there was none.
type Seen = Arc<Mutex<Vec<String>>>;

fn token(seen: &Seen, headers: &HeaderMap) -> String {
    let header = headers.get(AUTHORIZATION);
    let token = header.map_or("", |value| value.to_str().unwrap());
    seen.lock().unwrap().push(token.to_string());
    token.trim_start_matches("Bearer ").to_string()
}

async fn account(State(seen): State<Seen>, headers: HeaderMap) -> Response {
    match token(&seen, &headers).as_str() {
        "first" => Json(json!({ "login": "teacher" })).into_response(),
        "second" => Json(json!({ "login": "<b>replacement" })).into_response(),
        "limited" => StatusCode::FORBIDDEN.into_response(),
        "moved" => Redirect::temporary("/elsewhere").into_response(),
        "broken" => "not json".into_response(),
        _ => StatusCode::UNAUTHORIZED.into_response(),
    }
}

/// `cs/public` is open to all; `cs/private` needs a token that can read it.
async fn commit(
    State(seen): State<Seen>,
    Path((name, sha)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let token = token(&seen, &headers);
    if name != "public" && !matches!(token.as_str(), "first" | "server") {
        return StatusCode::NOT_FOUND.into_response();
    }
    Json(json!({ "sha": sha, "tree": { "sha": TREE } })).into_response()
}

async fn tree(State(seen): State<Seen>, headers: HeaderMap) -> Response {
    token(&seen, &headers);
    Json(json!({ "truncated": false, "tree": [
        { "path": "tests/check.csproj", "mode": "100644" },
        { "path": "src", "mode": "040000" },
        { "path": "starter/Bank.cs", "mode": "100644" },
        { "path": "link.cs", "mode": "120000" },
    ]}))
    .into_response()
}

/// Points the app at the stand-in, with the test encryption key.
async fn fake_github(ctx: &AppContext, change: impl FnOnce(&mut GithubSettings)) -> Seen {
    let seen = Seen::default();
    let app = Router::new()
        .route("/user", get(account))
        .route("/repos/cs/{name}/git/commits/{sha}", get(commit))
        .route("/repos/cs/{name}/git/trees/{sha}", get(tree))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut settings = Settings::from_context(ctx).unwrap().github;
    change(&mut settings);
    let github = Github::with_api(settings, &url).unwrap();
    ctx.shared_store.insert(github);
    seen
}

fn setup(repository: &str) -> HashMap<&'static str, String> {
    HashMap::from([
        ("github_repository", repository.to_string()),
        ("commit_sha", SHA.to_uppercase()),
        ("docker_image", String::new()),
        ("test_target", "tests/check.csproj".to_string()),
        (
            "file_mappings",
            "answers/ -> src/\nBank.cs -> starter/Bank.cs".to_string(),
        ),
    ])
}

async fn saved_setup(ctx: &AppContext) -> Option<Setup> {
    Setup::find_for_assignment(&ctx.db, 1).await.unwrap()
}

async fn saved_token(ctx: &AppContext, user: &users::Model) -> Option<String> {
    let github = Github::from_context(ctx).unwrap();
    let token = Credential::token_for(&ctx.db, github.cipher(), user).await;
    token.unwrap().map(|token| token.to_string())
}

#[tokio::test]
#[serial]
async fn only_instructors_have_a_github_token() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let seen = fake_github(&ctx, |_| ()).await;
        let actions = [
            SETTINGS.to_string(),
            format!("{SETTINGS}/test"),
            format!("{SETTINGS}/delete"),
        ];
        for login in ["admin01", "ta01", "student01"] {
            sign_in_as(&mut request, &ctx, login).await;
            let status = request.get(SETTINGS).await.status_code();
            assert_eq!(status, StatusCode::FORBIDDEN, "{login}");
            for url in &actions {
                let form = [("token", "first")];
                let status = request.post(url).form(&form).await.status_code();
                assert_eq!(status, StatusCode::FORBIDDEN, "{login} {url}");
            }
            assert!(!request.get("/").await.text().contains(SETTINGS));
        }
        assert!(seen.lock().unwrap().is_empty());

        sign_in_as(&mut request, &ctx, "instructor01").await;
        let response = request.get(SETTINGS).await;
        response.assert_status_ok();
        assert_eq!(response.header("cache-control"), "no-store");
        assert!(response.text().contains("Connect your GitHub account"));
        assert!(request.get("/").await.text().contains(SETTINGS));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_token_is_verified_encrypted_replaced_and_removed() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        fake_github(&ctx, |_| ()).await;
        let user = sign_in_as(&mut request, &ctx, "instructor01").await;
        let test = format!("{SETTINGS}/test");

        let response = request.post(&test).await;
        assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
        assert!(response.text().contains("Save a token before testing"));

        let response = request.post(SETTINGS).form(&[("token", " first ")]).await;
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        let html = request.get(SETTINGS).await.text();
        assert!(html.contains("Connected as @teacher") && html.contains("Replace Token"));
        let saved = Credential::find_for_user(&ctx.db, user.id).await.unwrap();
        let saved = saved.unwrap();
        assert!(!saved.ciphertext.windows(5).any(|bytes| bytes == b"first"));
        assert_eq!(saved_token(&ctx, &user).await.unwrap(), "first");

        // A bad token never replaces a working one, nor is it shown back.
        for (bad, message) in [
            ("", "Enter a valid GitHub personal access token."),
            ("two words", "Enter a valid GitHub personal access token."),
            ("revoked-token", "GitHub rejected the token."),
            ("limited", "GitHub denied or rate-limited"),
            ("moved", "GitHub redirected this request."),
            ("broken", "GitHub verification is unavailable."),
        ] {
            let response = request.post(SETTINGS).form(&[("token", bad)]).await;
            assert_eq!(response.status_code(), StatusCode::BAD_REQUEST, "{bad}");
            assert_eq!(response.header("cache-control"), "no-store");
            let html = response.text();
            assert!(html.contains(message), "{bad}: {html}");
            assert!(html.contains("Saved account @teacher"));
            assert!(bad.len() < 9 || !html.contains(bad));
        }
        assert_eq!(saved_token(&ctx, &user).await.unwrap(), "first");

        let response = request.post(&test).await;
        response.assert_status_ok();
        assert!(response.text().contains("GitHub connection verified."));

        request.post(SETTINGS).form(&[("token", "second")]).await;
        let html = request.get(SETTINGS).await.text();
        assert!(html.contains("@&lt;b&gt;replacement"), "{html}");
        // The row read before the replacement may no longer be marked verified.
        assert!(!saved.record_verified(&ctx.db, "stale").await.unwrap());
        assert_eq!(saved_token(&ctx, &user).await.unwrap(), "second");

        let response = request.post(&format!("{SETTINGS}/delete")).await;
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        assert!(saved_token(&ctx, &user).await.is_none());
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_token_serves_only_the_instructor_who_saved_it() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        fake_github(&ctx, |_| ()).await;
        let user = sign_in_as(&mut request, &ctx, "instructor01").await;
        request.post(SETTINGS).form(&[("token", "first")]).await;

        // After a role change the token is out of reach.
        let demoted = users::Model {
            role: grade_o_matic::models::UserRole::Admin,
            ..user.clone()
        };
        assert!(saved_token(&ctx, &demoted).await.is_none());
        // The same row under another identity does not open.
        let other = users::Model {
            pid: uuid::Uuid::new_v4(),
            ..user.clone()
        };
        let saved = Credential::find_for_user(&ctx.db, user.id).await.unwrap();
        let github = Github::from_context(&ctx).unwrap();
        let cipher = github.cipher().unwrap();
        assert!(saved.as_ref().unwrap().unlock(cipher, &other).is_err());

        // A replaced server key is explained, not a crash, and never sends the
        // request anonymously instead.
        let seen = fake_github(&ctx, |settings| {
            settings.encryption_key = "ICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICA=".into();
        })
        .await;
        let response = request
            .post(&format!("{ASSIGNMENT}/grading"))
            .form(&setup("cs/public"))
            .await;
        assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
        assert!(response.text().contains("Cannot unlock this GitHub token."));
        assert!(seen.lock().unwrap().is_empty());

        // Without a key nothing can be saved, and the page says so.
        fake_github(&ctx, |settings| settings.encryption_key = "".into()).await;
        let html = request.get(SETTINGS).await.text();
        assert!(html.contains("Personal token storage is disabled.") && !html.contains("<input"));
        let response = request.post(SETTINGS).form(&[("token", "first")]).await;
        assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);

        let other = users::Entity::find_by_id(4).one(&ctx.db).await.unwrap();
        classes::Entity::delete_many().exec(&ctx.db).await.unwrap();
        other.unwrap().delete(&ctx.db).await.unwrap();
        let left = Credential::find_for_user(&ctx.db, user.id).await.unwrap();
        assert!(left.is_none(), "a deleted user leaves no token behind");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn grading_setup_is_saved_only_after_github_confirms_it() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let seen = fake_github(&ctx, |_| ()).await;
        let url = format!("{ASSIGNMENT}/grading");
        for login in ["ta01", "student01"] {
            sign_in_as(&mut request, &ctx, login).await;
            let response = request.post(&url).form(&setup("cs/public")).await;
            assert_eq!(response.status_code(), StatusCode::FORBIDDEN, "{login}");
        }
        sign_in_as(&mut request, &ctx, "instructor01").await;
        let html = request.get(&format!("{ASSIGNMENT}/edit")).await.text();
        assert!(html.contains("Grading setup") && !html.contains("Saved setup preview"));

        let with = |field, value: &str| {
            let mut form = setup("cs/public");
            form.insert(field, value.to_string());
            form
        };
        for (form, message) in [
            (with("commit_sha", "main"), "full 40-character"),
            (
                with("docker_image", "--privileged"),
                "Docker image reference",
            ),
            (with("file_mappings", "a -> ../b"), "Mapping line 1."),
        ] {
            let response = request.post(&url).form(&form).await;
            assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
            assert!(response.text().contains(message), "{message}");
        }
        assert!(
            seen.lock().unwrap().is_empty(),
            "GitHub was asked too early"
        );
        for (form, message) in [
            (setup("cs/private"), "could not find this repository"),
            (with("test_target", "tests/none"), "is not a regular file"),
            (
                with("file_mappings", "a.cs -> link.cs"),
                "must be a regular file",
            ),
            (
                with("file_mappings", "a.cs -> src"),
                "must be a regular file",
            ),
        ] {
            let response = request.post(&url).form(&form).await;
            assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
            let html = response.text();
            assert!(html.contains(message), "{message}");
            // What was typed is still there, beside the saved assignment.
            let typed = format!("value=\"{}\"", form["github_repository"]);
            assert!(html.contains(&typed), "{typed}");
            assert!(html.contains("Ownership"));
        }
        assert!(saved_setup(&ctx).await.is_none());

        let response = request.post(&url).form(&setup("cs/public")).await;
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        let saved = saved_setup(&ctx).await.unwrap();
        assert_eq!((saved.commit_sha.as_str(), saved.docker_image), (SHA, None));
        let html = request.get(&format!("{ASSIGNMENT}/edit")).await.text();
        assert!(html.contains("Saved setup preview") && html.contains("answers/…"));
        assert!(html.contains("pending a class default"));

        let form = with("docker_image", "python:3.13");
        request.post(&url).form(&form).await;
        let image = saved_setup(&ctx).await.unwrap().docker_image;
        assert_eq!(image.as_deref(), Some("python:3.13"));
        let html = request.get(&format!("{ASSIGNMENT}/edit")).await.text();
        assert!(html.contains("(assignment override)"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn each_check_uses_the_right_token() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let url = format!("{ASSIGNMENT}/grading");
        let allow = |settings: &mut GithubSettings| {
            let class = CLASS_PID.parse().unwrap();
            settings.token = "server".into();
            settings.class_repositories =
                Some(HashMap::from([(class, vec!["CS/Private".to_string()])]));
        };
        sign_in_as(&mut request, &ctx, "instructor01").await;

        // Listed for the class: the server's token. Not listed: none at all.
        let seen = fake_github(&ctx, allow).await;
        let response = request.post(&url).form(&setup("cs/private")).await;
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        request.post(&url).form(&setup("cs/public")).await;
        let expected = ["Bearer server", "Bearer server", "", ""];
        assert_eq!(*seen.lock().unwrap(), expected);

        // A personal token goes first, and its failure is final.
        request.post(SETTINGS).form(&[("token", "second")]).await;
        seen.lock().unwrap().clear();
        let response = request.post(&url).form(&setup("cs/private")).await;
        assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
        assert_eq!(*seen.lock().unwrap(), ["Bearer second"]);

        // An admin never borrows the instructor's token.
        sign_in_as(&mut request, &ctx, "admin01").await;
        seen.lock().unwrap().clear();
        request.post(&url).form(&setup("cs/private")).await;
        assert_eq!(*seen.lock().unwrap(), ["Bearer server", "Bearer server"]);

        // Listed, but the server has no token.
        let seen = fake_github(&ctx, |settings| {
            allow(settings);
            settings.token = "".into();
        })
        .await;
        let response = request.post(&url).form(&setup("cs/private")).await;
        assert!(response.text().contains("GitHub authentication is missing"));
        assert!(seen.lock().unwrap().is_empty());
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_class_has_a_default_docker_image() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let url = format!("{CLASS}/docker-default");
        let image = || async {
            let class = classes::Entity::find_by_id(1).one(&ctx.db).await.unwrap();
            class.unwrap().docker_image
        };
        for login in ["ta01", "student01"] {
            sign_in_as(&mut request, &ctx, login).await;
            let response = request.post(&url).form(&[("image", "python:3")]).await;
            assert_eq!(response.status_code(), StatusCode::FORBIDDEN, "{login}");
        }
        sign_in_as(&mut request, &ctx, "instructor01").await;
        let response = request.post(&url).form(&[("image", " python:3.13 ")]).await;
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        assert_eq!(image().await.as_deref(), Some("python:3.13"));
        let html = request.get(&format!("{ASSIGNMENT}/edit")).await.text();
        assert!(html.contains("inherit <code>python:3.13</code>"));

        let response = request.post(&url).form(&[("image", "-v /:/host")]).await;
        assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
        let html = response.text();
        assert!(
            html.contains("Enter a Docker image reference")
                && html.contains("value=\"-v /:/host\"")
        );
        assert_eq!(image().await.as_deref(), Some("python:3.13"));

        // Editing the class details leaves the image alone.
        let form = [("title", "Renamed")];
        request.post(&format!("{CLASS}/edit")).form(&form).await;
        assert_eq!(image().await.as_deref(), Some("python:3.13"));
        request.post(&url).form(&[("image", " ")]).await;
        assert_eq!(image().await, None);
    })
    .await;
}

#[test]
fn secrets_are_checked_early_and_never_printed() {
    let settings = GithubSettings {
        token: "server-token".into(),
        ..Default::default()
    };
    assert!(!format!("{settings:?}").contains("server-token"));
    let settings = GithubSettings {
        encryption_key: "too-short".into(),
        ..Default::default()
    };
    let Err(err) = Github::new(settings) else {
        panic!("a malformed key was accepted");
    };
    assert!(!err.to_string().contains("too-short"));
}
