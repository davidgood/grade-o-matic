//! Grades submissions. Runs as its own process, apart from the web server:
//! `LOCO_ENV=grader grade_o_matic-cli start --worker=grading`.
use std::{collections::BTreeMap, path::Path};

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    models::{
        assignment_grading_configs::{MAX_SOURCE_BYTES, MAX_SOURCE_FILES},
        grading_jobs::Model as Job,
    },
    sandbox::{Run, Sandbox},
    settings::Settings,
};

pub struct GradingWorker {
    pub ctx: AppContext,
}

#[derive(Deserialize, Debug, Serialize)]
pub struct GradingWorkerArgs {
    pub job_id: i64,
}

#[async_trait]
impl BackgroundWorker<GradingWorkerArgs> for GradingWorker {
    /// Only a worker started for this tag takes these jobs, never the one that
    /// sends mail beside the web server.
    fn tags() -> Vec<String> {
        vec!["grading".to_string()]
    }

    fn build(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    async fn perform(&self, args: GradingWorkerArgs) -> Result<()> {
        let db = &self.ctx.db;
        let image = Settings::from_context(&self.ctx)?.grading.sandbox_image;
        let Some(job) = Job::claim(db, args.job_id, image.as_deref()).await? else {
            return Ok(());
        };
        let passed = match self.grade(&job).await {
            Ok(passed) => Some(passed),
            Err(err) => {
                tracing::error!(job = %job.pid, error = %err, "grading failed");
                None
            }
        };
        if job.finish(db, passed).await? {
            tracing::info!(job = %job.pid, ?passed, "published grading result");
        }
        Ok(())
    }
}

fn refuse<T>(message: &str) -> Result<T> {
    Err(Error::Message(message.to_string()))
}

impl GradingWorker {
    /// Sends a job to the worker. If that fails the submission is still safe,
    /// so the job is marked as failed rather than left waiting for ever.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn start(ctx: &AppContext, job: &Job) -> Result<()> {
        let args = GradingWorkerArgs { job_id: job.id };
        if let Err(err) = Self::perform_later(ctx, args).await {
            tracing::error!(job = %job.pid, error = %err, "could not queue grading");
            job.finish(&ctx.db, None).await?;
        }
        Ok(())
    }

    /// How many cases pass.
    async fn grade(&self, job: &Job) -> Result<usize> {
        let Some(image) = &job.runtime_image else {
            return refuse("no grading image: set GRADER_SANDBOX_IMAGE for the worker");
        };
        let sandbox = Sandbox::new(image)?;
        let suite = job.python_suite()?;
        if !suite.is_valid() {
            return refuse("invalid suite");
        }
        let files = self.sources(job).await?;
        let sources = files
            .iter()
            .map(|(name, source)| (name.as_str(), source.as_bytes()));
        if !suite.accepts(sources) {
            return refuse("these files cannot be graded");
        }

        let mut passed = 0;
        for (index, case) in suite.cases.iter().enumerate() {
            if job.attempt_count > 1 {
                Sandbox::remove(job.pid, index).await?;
            }
            let run = Run {
                job: job.pid,
                case: index,
                files: &files,
                entrypoint: &suite.entrypoint,
                stdin: &case.stdin,
            };
            passed += usize::from(sandbox.passes(&run, &case.stdout).await?);
        }
        Ok(passed)
    }

    async fn sources(&self, job: &Job) -> Result<BTreeMap<String, String>> {
        let files = job.files(&self.ctx.db).await?;
        // Checked from the records first, so nothing large is read.
        let limit = i64::try_from(MAX_SOURCE_BYTES).unwrap_or(i64::MAX);
        if files.len() > MAX_SOURCE_FILES || files.iter().any(|file| file.file_size > limit) {
            return refuse("the submission exceeds the grading limits");
        }
        let mut sources = BTreeMap::new();
        for file in files {
            let path = Path::new(&file.storage_path);
            let source: String = self.ctx.storage.download(path).await?;
            if sources.insert(file.original_name, source).is_some() {
                return refuse("duplicate source file name");
            }
        }
        Ok(sources)
    }
}
