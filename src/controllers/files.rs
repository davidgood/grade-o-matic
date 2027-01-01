//! Uploaded files: reading them from a form, storing them, and serving them to
//! the people allowed to have them.
use std::{fmt::Write, path::Path as FilePath};

use axum::{
    body::Bytes,
    extract::multipart::MultipartError,
    http::{HeaderValue, StatusCode, header},
};
use loco_rs::prelude::*;

use crate::{
    models::{
        assignment_attachments::Model as Attachment,
        uploaded_files::{self, NewFile},
        users,
    },
    settings::{Settings, Uploads},
    workers::grading::GradingWorker,
};

const MAX_FILES: usize = 50;
const OCTET_STREAM: &str = "application/octet-stream";

pub struct UploadedFile {
    pub name: String,
    pub content_type: String,
    pub data: Bytes,
}

/// An upload form: files in `attachments`, pasted text in `code_submission`.
#[derive(Default)]
pub struct Upload {
    pub files: Vec<UploadedFile>,
    pub code: String,
    /// Why the upload cannot be accepted, in words for the person uploading.
    pub error: Option<String>,
}

/// What is wrong with a file's name, if anything.
fn check_name(name: &str, uploads: &Uploads) -> Option<String> {
    let unsafe_name =
        name.contains(['/', '\\']) || name.contains("..") || name.contains(char::is_control);
    if unsafe_name || name.chars().count() > 255 {
        return Some("One of the files has a name that cannot be used. Rename it.".to_string());
    }
    (!uploads.allows(name)).then(|| {
        let allowed = uploads.allowed_extensions.join(", ");
        format!("{name} is not an accepted file type. Accepted types: {allowed}.")
    })
}

fn describe(err: &MultipartError, uploads: &Uploads) -> String {
    if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
        let limit = uploads.max_bytes / 1024;
        format!("The upload is too large. The limit is {limit} KB for all files together.")
    } else {
        tracing::info!(error = %err, "unreadable upload");
        "The upload was interrupted. Try again.".to_string()
    }
}

/// Reads an upload form. Problems with what was sent are in [`Upload::error`].
///
/// # Errors
/// When the settings cannot be read.
pub async fn read_upload(ctx: &AppContext, mut multipart: Multipart) -> Result<Upload> {
    let uploads = Settings::from_context(ctx)?.uploads;
    let mut upload = Upload::default();
    loop {
        let field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => return Ok(upload),
            Err(err) => {
                upload.error = Some(describe(&err, &uploads));
                return Ok(upload);
            }
        };
        let field_name = field.name().unwrap_or_default().to_string();
        let result = match (field_name.as_str(), field.file_name()) {
            ("code_submission", None) => field.text().await.map(|text| upload.code = text),
            // Browsers send a nameless part when no file was chosen.
            ("attachments", Some(name)) if !name.trim().is_empty() => {
                let name = name.to_string();
                let content_type = field
                    .content_type()
                    .filter(|kind| kind.len() <= 255 && HeaderValue::from_str(kind).is_ok())
                    .unwrap_or(OCTET_STREAM)
                    .to_string();
                field.bytes().await.map(|data| {
                    let problem = check_name(&name, &uploads)
                        .or_else(|| data.is_empty().then(|| format!("{name} is empty.")))
                        .or_else(|| {
                            (upload.files.len() == MAX_FILES)
                                .then(|| format!("Upload at most {MAX_FILES} files at once."))
                        });
                    // Keep reading after a bad file: pasted code may follow.
                    if let Some(problem) = problem {
                        upload.error.get_or_insert(problem);
                    } else {
                        upload.files.push(UploadedFile {
                            name,
                            content_type,
                            data,
                        });
                    }
                })
            }
            _ => Ok(()),
        };
        if let Err(err) = result {
            upload.error = Some(describe(&err, &uploads));
            return Ok(upload);
        }
    }
}

/// Stores files and adds them to an assignment, all or none. A submission to an
/// assignment with automatic grading is sent to be graded.
///
/// # Errors
/// When storage or the database fails.
pub async fn store(
    ctx: &AppContext,
    assignment_id: i64,
    user_id: i64,
    files: Vec<UploadedFile>,
    is_submission: bool,
) -> Result<()> {
    let mut stored = Vec::with_capacity(files.len());
    let result = store_all(ctx, files, &mut stored).await;
    let result = match result {
        Ok(()) => Attachment::add_files(&ctx.db, assignment_id, &stored, user_id, is_submission)
            .await
            .map_err(Error::from),
        Err(err) => Err(err),
    };
    match result {
        Ok(Some(job)) => GradingWorker::start(ctx, &job).await,
        Ok(None) => Ok(()),
        Err(err) => {
            for file in &stored {
                discard(ctx, &file.storage_path).await;
            }
            Err(err)
        }
    }
}

async fn store_all(
    ctx: &AppContext,
    files: Vec<UploadedFile>,
    stored: &mut Vec<NewFile>,
) -> Result<()> {
    for file in files {
        // Never built from the file's own name, which the uploader controls.
        let storage_path = format!("uploads/{}", Uuid::new_v4());
        ctx.storage
            .upload(FilePath::new(&storage_path), &file.data)
            .await?;
        stored.push(NewFile {
            original_name: file.name,
            storage_path,
            content_type: file.content_type,
            file_size: i64::try_from(file.data.len()).unwrap_or(i64::MAX),
        });
    }
    Ok(())
}

/// Deletes stored content nothing refers to any more. A failure only wastes
/// space, so it is logged rather than returned.
pub async fn discard(ctx: &AppContext, storage_path: &str) {
    if let Err(err) = ctx.storage.delete(FilePath::new(storage_path)).await {
        tracing::warn!(error = %err, storage_path, "could not delete a stored file");
    }
}

/// [`discard`] for everything a deleted class or assignment held.
pub async fn discard_all(ctx: &AppContext, storage_paths: Vec<String>) {
    for path in storage_paths {
        discard(ctx, &path).await;
    }
}

/// A `Content-Disposition` that downloads the file under its own name, whatever
/// characters that name has (RFC 6266).
fn disposition(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|c| match c {
            ' '..='~' if c != '"' && c != '\\' => c,
            _ => '_',
        })
        .collect();
    let mut encoded = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            // Writing to a `String` cannot fail.
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    format!("attachment; filename=\"{plain}\"; filename*=UTF-8''{encoded}")
}

#[debug_handler]
async fn download(
    CurrentUser(user): CurrentUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    serve(&ctx, &user, pid).await
}

#[debug_handler]
async fn api_download(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    serve(&ctx, &auth.user, pid).await
}

async fn serve(ctx: &AppContext, user: &users::Model, pid: Uuid) -> Result<Response> {
    let file = uploaded_files::Model::find_by_pid(&ctx.db, pid).await?;
    if !file.is_readable_by(&ctx.db, user).await? {
        // The same answer as for a file that does not exist.
        return not_found();
    }
    let path = FilePath::new(&file.storage_path);
    if !ctx.storage.exists(path).await? {
        tracing::error!(file = %file.pid, "a recorded file is missing from storage");
        return not_found();
    }
    let body = ctx.storage.download_stream(path).await?.into_body();
    let headers = [
        (header::CONTENT_TYPE, file.content_type),
        (header::CONTENT_LENGTH, file.file_size.to_string()),
        (
            header::CONTENT_DISPOSITION,
            disposition(&file.original_name),
        ),
        // Uploads are untrusted: never let a browser run one as a page.
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        (header::CACHE_CONTROL, "private, no-store".to_string()),
    ];
    Ok((headers, body).into_response())
}

pub fn routes() -> Routes {
    Routes::new()
        .add("/ui/files/{pid}", get(download))
        .add("/api/files/{pid}", get(api_download))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposition_survives_hostile_and_foreign_names() {
        assert_eq!(
            disposition("a\"; x=\".py"),
            "attachment; filename=\"a_; x=_.py\"; filename*=UTF-8''a%22%3B%20x%3D%22.py"
        );
        let header = disposition("résumé 1.pdf");
        assert!(header.ends_with("filename*=UTF-8''r%C3%A9sum%C3%A9%201.pdf"));
        assert!(HeaderValue::from_str(&header).is_ok());
    }

    #[test]
    fn checks_names() {
        let uploads = Uploads::default();
        for name in ["main.py", "Notes.PDF", "archive.tar.zip", "Main.cs"] {
            assert_eq!(check_name(name, &uploads), None, "{name}");
        }
        let long = format!("{}.py", "x".repeat(255));
        for name in [
            "a/b.py", "..\\b.py", "a..py", "a\n.py", "run.exe", "py", &long,
        ] {
            assert!(check_name(name, &uploads).is_some(), "{name}");
        }
    }
}
