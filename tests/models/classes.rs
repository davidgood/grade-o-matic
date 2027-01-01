use grade_o_matic::{
    app::App,
    models::{
        classes::{self, ClassParams},
        users,
    },
};
use loco_rs::testing::prelude::*;
use sea_orm::{DatabaseConnection, EntityTrait, IntoActiveModel, ModelTrait};
use serial_test::serial;

const INSTRUCTOR: i64 = 4;
const TA: i64 = 5;
const STUDENT: i64 = 6;

async fn find_user(db: &DatabaseConnection, id: i64) -> users::Model {
    users::Entity::find_by_id(id)
        .one(db)
        .await
        .unwrap()
        .unwrap()
}

fn params(title: &str) -> ClassParams {
    ClassParams {
        title: title.to_string(),
        description: None,
        term: Some("Fall 2027".to_string()),
    }
}

#[tokio::test]
#[serial]
async fn can_create_and_update_class() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;

    let class = classes::Model::create(db, &params("Compilers"), INSTRUCTOR, 3)
        .await
        .unwrap();
    assert_eq!(class.owner_id, INSTRUCTOR);
    assert_eq!(class.created_by, Some(3));
    let found = classes::Model::find_by_pid(db, class.pid).await.unwrap();
    assert_eq!(found, class);

    let updated = class
        .clone()
        .into_active_model()
        .update_details(db, &params("Compilers II"), INSTRUCTOR)
        .await
        .unwrap();
    assert_eq!(updated.title, "Compilers II");
    assert_eq!(updated.modified_by, Some(INSTRUCTOR));
    assert_eq!(updated.created_by, Some(3));
    assert!(updated.updated_at > class.updated_at);
}

#[tokio::test]
#[serial]
async fn rejects_blank_or_overlong_title() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;

    for title in ["", "   ", "x".repeat(256).as_str()] {
        assert!(
            classes::Model::create(db, &params(title), INSTRUCTOR, INSTRUCTOR)
                .await
                .is_err()
        );
    }
}

#[tokio::test]
#[serial]
async fn lists_the_classes_each_person_may_see_with_assignments() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;
    classes::Model::create(db, &params("Someone else's"), 3, 3)
        .await
        .unwrap();
    classes::Model::create(db, &params("Empty"), INSTRUCTOR, INSTRUCTOR)
        .await
        .unwrap();

    let instructor = find_user(db, INSTRUCTOR).await;
    let rows = classes::Model::list_visible_with_assignments(db, &instructor)
        .await
        .unwrap();
    let rows: Vec<(&str, Vec<&str>)> = rows
        .iter()
        .map(|(class, assignments)| {
            let titles = assignments.iter().map(|a| a.title.as_str()).collect();
            (class.title.as_str(), titles)
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Empty", vec![]),
            (
                "Intro to Rust",
                vec!["Error Handling", "Ownership and Borrowing"]
            ),
            ("Web Systems", vec!["HTTP Middleware"]),
        ]
    );

    let ta = find_user(db, TA).await;
    let ta = classes::Model::list_visible(db, &ta).await.unwrap();
    assert_eq!(ta.len(), 1);
    assert!(!ta[0].is_managed_by(&find_user(db, TA).await));
    let admin = find_user(db, 3).await;
    let all = classes::Model::list_visible(db, &admin).await.unwrap();
    assert_eq!(all.len(), 4);
}

#[tokio::test]
#[serial]
async fn lists_classes_a_member_belongs_to() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;

    let titles = |classes: Vec<classes::Model>| -> Vec<String> {
        classes.into_iter().map(|class| class.title).collect()
    };
    let student = classes::Model::list_for_member(db, STUDENT).await.unwrap();
    assert_eq!(titles(student), ["Intro to Rust", "Web Systems"]);
    let ta = classes::Model::list_for_member(db, TA).await.unwrap();
    assert_eq!(titles(ta), ["Intro to Rust"]);
}

#[tokio::test]
#[serial]
async fn an_owner_cannot_be_deleted_while_they_have_classes() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;

    let owner = find_user(db, INSTRUCTOR).await;
    assert!(owner.delete(db).await.is_err());
}
