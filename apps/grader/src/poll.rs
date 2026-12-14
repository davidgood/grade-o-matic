use anyhow::{Context, Result, ensure};
use libgrader::common::config::Config;
use libgrader::grading::{
    MAX_SOURCE_BYTES, PythonSuite, sandbox::DockerSandboxRunner, valid_python_filename,
};
use sqlx::{FromRow, PgPool, types::Json};
use std::{collections::BTreeMap, path::Path};
use tokio::{
    io::AsyncReadExt,
    time::{Duration, MissedTickBehavior},
};
use tracing::{error, info};
use uuid::Uuid;

#[derive(FromRow)]
struct GradingJob {
    id: Uuid,
    attempt_count: i32,
    suite: Json<PythonSuite>,
    submission_file_ids: Vec<Uuid>,
    runtime_image: Option<String>,
}

#[derive(FromRow)]
struct SubmissionFile {
    origin_file_name: String,
    file_relative_path: String,
}

async fn claim_next_job(
    pool: &PgPool,
    default_image: Option<&str>,
) -> Result<Option<GradingJob>, sqlx::Error> {
    sqlx::query_as(
        "WITH candidate AS (
            SELECT id FROM grading_jobs
            WHERE suite IS NOT NULL AND (
                status = 'queued' OR (status = 'running' AND locked_at < NOW() - INTERVAL '15 minutes')
            )
            ORDER BY created_at, id FOR UPDATE SKIP LOCKED LIMIT 1
        )
        UPDATE grading_jobs AS job
        SET status = 'running', locked_at = NOW(), updated_at = NOW(),
            runtime_image = COALESCE(runtime_image, $1),
            started_at = COALESCE(started_at, NOW()), attempt_count = attempt_count + 1
        FROM candidate WHERE job.id = candidate.id
        RETURNING job.id, job.attempt_count, job.suite, job.submission_file_ids, job.runtime_image",
    )
    .bind(default_image)
    .fetch_optional(pool)
    .await
}

async fn grade(pool: &PgPool, config: &Config, job: &GradingJob) -> Result<usize> {
    let image = job
        .runtime_image
        .clone()
        .context("GRADER_SANDBOX_IMAGE must name an approved Python image pinned by digest")?;
    let runner = DockerSandboxRunner::new(image)?;
    ensure!(job.suite.validate(), "invalid suite");
    ensure!(
        (1..=16).contains(&job.submission_file_ids.len()),
        "invalid input count"
    );
    let files: Vec<SubmissionFile> = sqlx::query_as(
        "SELECT origin_file_name, file_relative_path FROM uploaded_files WHERE id = ANY($1)",
    )
    .bind(&job.submission_file_ids)
    .fetch_all(pool)
    .await?;
    ensure!(
        files.len() == job.submission_file_ids.len(),
        "missing submitted file"
    );

    let root = tokio::fs::canonicalize(&config.assets_private_path).await?;
    let mut sources = BTreeMap::new();
    for file in files {
        ensure!(
            valid_python_filename(&file.origin_file_name),
            "invalid Python source filename"
        );
        let path = tokio::fs::canonicalize(root.join(Path::new(&file.file_relative_path))).await?;
        ensure!(
            path.starts_with(&root) && tokio::fs::metadata(&path).await?.is_file(),
            "invalid source path"
        );
        let mut bytes = Vec::new();
        tokio::fs::File::open(path)
            .await?
            .take(MAX_SOURCE_BYTES + 1)
            .read_to_end(&mut bytes)
            .await?;
        ensure!(
            bytes.len() as u64 <= MAX_SOURCE_BYTES,
            "source file exceeds grading size limit"
        );
        ensure!(
            sources
                .insert(file.origin_file_name, String::from_utf8(bytes)?)
                .is_none(),
            "duplicate source filename"
        );
    }
    ensure!(
        sources.contains_key(&job.suite.entrypoint),
        "missing Python entrypoint"
    );

    let mut passed = 0;
    for (case_index, case) in job.suite.cases.iter().enumerate() {
        if job.attempt_count > 1 {
            DockerSandboxRunner::remove_case(job.id, case_index).await?;
        }
        if runner
            .run_case(
                job.id,
                case_index,
                &sources,
                &job.suite.entrypoint,
                &case.stdin,
                &case.stdout,
            )
            .await?
        {
            passed += 1;
        }
    }
    Ok(passed)
}

async fn poll_once(pool: &PgPool, config: &Config) -> Result<()> {
    let default_image = std::env::var("GRADER_SANDBOX_IMAGE").ok();
    let Some(job) = claim_next_job(pool, default_image.as_deref()).await? else {
        return Ok(());
    };
    let total = job.suite.cases.len();
    let (status, summary, all_tests_passed) = match grade(pool, config, &job).await {
        Ok(passed) => (
            "completed",
            format!("{passed} of {total} tests passed."),
            Some(passed == total),
        ),
        Err(error) => {
            error!(job_id = %job.id, error = %error, "grading failed");
            (
                "failed",
                "The grader could not complete this attempt.".to_string(),
                None,
            )
        }
    };
    let update = sqlx::query(
        "UPDATE grading_jobs SET status = $2, result_summary = $3,
             completed_at = NOW(), updated_at = NOW(), all_tests_passed = $5
         WHERE id = $1 AND status = 'running' AND attempt_count = $4",
    )
    .bind(job.id)
    .bind(status)
    .bind(summary)
    .bind(job.attempt_count)
    .bind(all_tests_passed)
    .execute(pool)
    .await
    .context("publishing grading result")?;
    if update.rows_affected() == 1 {
        info!(job_id = %job.id, status, "published grading result");
    }
    Ok(())
}

pub async fn run(pool: PgPool, config: Config) -> Result<()> {
    let interval_ms = std::env::var("GRADER_POLL_INTERVAL_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(2_000);
    let mut ticker = tokio::time::interval(Duration::from_millis(interval_ms));
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            result = &mut shutdown => {
                result?;
                break;
            }
            _ = ticker.tick() => {
                if let Err(error) = poll_once(&pool, &config).await {
                    error!(%error, "grading poll failed");
                }
            }
        }
    }
    Ok(())
}
