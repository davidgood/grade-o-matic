use std::collections::HashSet;

use loco_rs::prelude::*;
use sea_orm::{sea_query::OnConflict, DatabaseTransaction, QueryOrder, QuerySelect};
use serde::{Deserialize, Serialize};

pub use super::_entities::assignment_grading_configs::{self, ActiveModel, Column, Entity, Model};
use super::{grading_jobs, GradingStatus};

pub const MAX_SOURCE_BYTES: usize = 512 * 1024;
pub const MAX_SOURCE_FILES: usize = 16;

/// The tests for an assignment: one Python program, run once per case.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PythonSuite {
    pub entrypoint: String,
    pub cases: Vec<PythonCase>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PythonCase {
    pub stdin: String,
    /// What the program must print, to the byte.
    pub stdout: String,
}

impl PythonSuite {
    #[must_use]
    pub fn is_valid(&self) -> bool {
        is_python_file_name(&self.entrypoint)
            && (1..=10).contains(&self.cases.len())
            && self
                .cases
                .iter()
                .all(|case| case.stdin.len() <= 4096 && case.stdout.len() <= 4096)
    }

    /// Whether these files, as name and content, can be graded together.
    pub fn accepts<'a>(&self, files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> bool {
        let mut names = HashSet::new();
        files.into_iter().all(|(name, data)| {
            names.insert(name)
                && is_python_file_name(name)
                && (1..=MAX_SOURCE_BYTES).contains(&data.len())
                && std::str::from_utf8(data).is_ok()
        }) && names.len() <= MAX_SOURCE_FILES
            && names.contains(self.entrypoint.as_str())
    }

    /// What to tell someone whose files were not accepted.
    #[must_use]
    pub fn requirements(&self) -> String {
        format!(
            "Submit up to {MAX_SOURCE_FILES} uniquely named UTF-8 Python files, including {}, \
             with each file no larger than {} KiB.",
            self.entrypoint,
            MAX_SOURCE_BYTES / 1024
        )
    }
}

/// A plain module name, so it cannot point outside the sandbox's work folder.
fn is_python_file_name(name: &str) -> bool {
    name.strip_suffix(".py").is_some_and(|stem| {
        (1..=100).contains(&stem.len())
            && stem
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}

#[async_trait::async_trait]
impl ActiveModelBehavior for ActiveModel {
    async fn before_save<C>(self, _db: &C, insert: bool) -> std::result::Result<Self, DbErr>
    where
        C: ConnectionTrait,
    {
        if !insert && self.updated_at.is_unchanged() {
            let mut this = self;
            this.updated_at = ActiveValue::Set(chrono::Utc::now().into());
            Ok(this)
        } else {
            Ok(self)
        }
    }
}

impl Model {
    /// # Errors
    /// When there is a DB query error.
    pub async fn find_for_assignment(
        db: &impl ConnectionTrait,
        assignment_id: i64,
    ) -> ModelResult<Option<Self>> {
        Ok(Entity::find()
            .filter(Column::AssignmentId.eq(assignment_id))
            .one(db)
            .await?)
    }

    /// # Errors
    /// When the stored suite is not in the format this app writes.
    pub fn python_suite(&self) -> ModelResult<PythonSuite> {
        serde_json::from_value(self.suite.clone()).map_err(ModelError::wrap)
    }

    /// Sets the tests. A changed suite is switched off until a reference run
    /// passes it again.
    ///
    /// # Errors
    /// `BadRequest` when the suite is invalid, or a DB error.
    pub async fn save_suite(
        db: &DatabaseConnection,
        assignment_id: i64,
        suite: &PythonSuite,
    ) -> Result<()> {
        if !suite.is_valid() {
            return Err(Error::BadRequest(
                "A suite needs a Python entrypoint and 1 to 10 cases of at most 4096 bytes.".into(),
            ));
        }
        let suite = serde_json::to_value(suite)?;
        let txn = db.begin().await?;
        Entity::insert(ActiveModel {
            assignment_id: ActiveValue::Set(assignment_id),
            suite: ActiveValue::Set(suite.clone()),
            ..Default::default()
        })
        .on_conflict(
            OnConflict::column(Column::AssignmentId)
                .do_nothing()
                .to_owned(),
        )
        .exec_without_returning(&txn)
        .await?;
        if let Some(config) = Self::lock(&txn, assignment_id).await? {
            if config.suite != suite {
                let mut config = config.into_active_model();
                config.suite = ActiveValue::Set(suite);
                config.enabled = ActiveValue::Set(false);
                config.runtime_image = ActiveValue::Set(None);
                config.update(&txn).await?;
            }
        }
        txn.commit().await?;
        Ok(())
    }

    /// Starts grading submissions, with the image of the latest reference run
    /// that passed this very suite. Returns false, changing nothing, if there
    /// is none.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn enable(db: &DatabaseConnection, assignment_id: i64) -> ModelResult<bool> {
        let txn = db.begin().await?;
        let Some(config) = Self::lock(&txn, assignment_id).await? else {
            return Ok(false);
        };
        let reference = grading_jobs::Entity::find()
            .filter(grading_jobs::Column::AssignmentId.eq(assignment_id))
            .filter(grading_jobs::Column::ReferenceRun.eq(true))
            .filter(grading_jobs::Column::Status.eq(GradingStatus::Completed))
            .filter(grading_jobs::Column::AllTestsPassed.eq(true))
            .filter(grading_jobs::Column::RuntimeImage.is_not_null())
            .filter(grading_jobs::Column::Suite.eq(config.suite.clone()))
            .order_by_desc(grading_jobs::Column::CompletedAt)
            .order_by_desc(grading_jobs::Column::Id)
            .one(&txn)
            .await?;
        let Some(reference) = reference else {
            return Ok(false);
        };
        let mut config = config.into_active_model();
        config.enabled = ActiveValue::Set(true);
        config.runtime_image = ActiveValue::Set(reference.runtime_image);
        config.update(&txn).await?;
        txn.commit().await?;
        Ok(true)
    }

    /// Stops grading new submissions. Returns whether there was a suite.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn disable(db: &DatabaseConnection, assignment_id: i64) -> ModelResult<bool> {
        let result = Entity::update_many()
            .set(ActiveModel {
                enabled: ActiveValue::Set(false),
                runtime_image: ActiveValue::Set(None),
                updated_at: ActiveValue::Set(chrono::Utc::now().into()),
                ..Default::default()
            })
            .filter(Column::AssignmentId.eq(assignment_id))
            .exec(db)
            .await?;
        Ok(result.rows_affected > 0)
    }

    async fn lock(txn: &DatabaseTransaction, assignment_id: i64) -> ModelResult<Option<Self>> {
        Ok(Entity::find()
            .filter(Column::AssignmentId.eq(assignment_id))
            .lock_exclusive()
            .one(txn)
            .await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suite(entrypoint: &str, cases: usize, size: usize) -> PythonSuite {
        PythonSuite {
            entrypoint: entrypoint.to_string(),
            cases: vec![
                PythonCase {
                    stdin: String::new(),
                    stdout: "x".repeat(size),
                };
                cases
            ],
        }
    }

    #[test]
    fn suites_have_limits() {
        assert!(suite("main.py", 1, 4096).is_valid());
        assert!(suite("main.py", 10, 0).is_valid());
        for bad in [
            suite("main.py", 0, 0),
            suite("main.py", 11, 0),
            suite("main.py", 1, 4097),
            suite("../main.py", 1, 0),
            suite(".py", 1, 0),
            suite("main.txt", 1, 0),
        ] {
            assert!(!bad.is_valid(), "{bad:?}");
        }
    }

    #[test]
    fn accepts_only_complete_sets_of_python_files() {
        let suite = suite("main.py", 1, 0);
        let main = ("main.py", b"pass".as_slice());
        assert!(suite.accepts([main, ("helper.py", b"x = 1")]));
        let large = vec![b'#'; MAX_SOURCE_BYTES + 1];
        assert!(suite.accepts([main, ("big.py", &large[1..])]));
        for extra in [
            main,
            ("notes.txt", b"hi".as_slice()),
            ("a b.py", b"pass"),
            ("empty.py", b""),
            ("latin.py", b"\xe9"),
            ("big.py", &large),
        ] {
            assert!(!suite.accepts([main, extra]), "{}", extra.0);
        }
        assert!(!suite.accepts([("helper.py", b"pass".as_slice())]));
        let names: Vec<_> = (0..16).map(|n| format!("m{n}.py")).collect();
        let many = names.iter().map(|name| (name.as_str(), b"pass".as_slice()));
        assert!(suite.accepts(many.clone().take(15).chain([main])));
        assert!(!suite.accepts(many.chain([main])));
    }
}
