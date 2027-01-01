use grade_o_matic::{
    app::App,
    models::{ClassMembershipRole, class_memberships},
};
use loco_rs::{model::ModelError, testing::prelude::*};
use sea_orm::IntoActiveModel;
use serial_test::serial;

const WEB_SYSTEMS: i64 = 2;
const STUDENT: i64 = 6;
const OTHER_STUDENT: i64 = 7;

#[tokio::test]
#[serial]
async fn can_enroll_once_and_change_role() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;

    let role = ClassMembershipRole::Student;
    let membership = class_memberships::Model::enroll(db, WEB_SYSTEMS, OTHER_STUDENT, role)
        .await
        .unwrap();
    let again = class_memberships::Model::enroll(db, WEB_SYSTEMS, OTHER_STUDENT, role).await;
    assert!(matches!(again, Err(ModelError::EntityAlreadyExists)));

    let pid = membership.pid;
    membership
        .into_active_model()
        .change_role(db, ClassMembershipRole::Ta)
        .await
        .unwrap();
    let found = class_memberships::Model::find_by_pid(db, pid)
        .await
        .unwrap();
    assert_eq!(found.role, ClassMembershipRole::Ta);
}

#[tokio::test]
#[serial]
async fn roster_and_lookup_cover_only_that_class() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;

    let roster = class_memberships::Model::roster(db, WEB_SYSTEMS)
        .await
        .unwrap();
    let names: Vec<_> = roster.iter().map(|(_, user)| user.name.as_str()).collect();
    assert_eq!(names, ["student01"]);

    let find = |user| class_memberships::Model::find_for(db, WEB_SYSTEMS, user);
    assert!(find(STUDENT).await.unwrap().is_some());
    assert!(find(OTHER_STUDENT).await.unwrap().is_none());
}
