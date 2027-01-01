use async_trait::async_trait;
use axum::extract::DefaultBodyLimit;
use loco_rs::{
    app::{AppContext, Hooks, Initializer},
    bgworker::{BackgroundWorker, Queue},
    boot::{create_app, BootResult, StartMode},
    config::Config,
    controller::AppRoutes,
    db::{self, truncate_table},
    environment::Environment,
    task::Tasks,
    Result,
};
use migration::Migrator;
use std::{collections::HashMap, path::Path};

#[allow(unused_imports)]
use crate::{
    controllers,
    github::Github,
    initializers,
    models::_entities::{assignments, class_memberships, classes, uploaded_files, users},
    sandbox::Sandbox,
    settings::Settings,
    tasks,
    workers::grading::GradingWorker,
};

pub struct App;
#[async_trait]
impl Hooks for App {
    fn app_version() -> String {
        format!(
            "{} ({})",
            env!("CARGO_PKG_VERSION"),
            option_env!("BUILD_SHA")
                .or(option_env!("GITHUB_SHA"))
                .unwrap_or("dev")
        )
    }

    fn app_name() -> &'static str {
        env!("CARGO_CRATE_NAME")
    }

    async fn boot(
        mode: StartMode,
        environment: &Environment,
        config: Config,
    ) -> Result<BootResult> {
        Box::pin(create_app::<Self, Migrator>(mode, environment, config)).await
    }

    async fn load_config(env: &Environment) -> Result<Config> {
        let mut config = env.load()?;
        if env == &Environment::Development {
            apply_dotenv(&mut config, Path::new(".env"))?;
        }
        Ok(config)
    }

    async fn initializers(_ctx: &AppContext) -> Result<Vec<Box<dyn Initializer>>> {
        Ok(vec![Box::new(
            initializers::view_engine::ViewEngineInitializer,
        )])
    }

    fn routes(ctx: &AppContext) -> AppRoutes {
        // Everywhere else keeps the small default limit.
        let uploads = Settings::from_context(ctx).unwrap_or_default().uploads;
        let limit = DefaultBodyLimit::max(uploads.max_bytes);
        AppRoutes::with_default_routes() // controller routes below
            .add_route(controllers::assignments::routes())
            .add_route(controllers::class_memberships::routes())
            .add_route(controllers::classes::routes())
            .add_route(controllers::users::routes())
            .add_route(controllers::auth::routes())
            .add_route(controllers::page::routes())
            .add_route(controllers::sessions::routes())
            .add_route(controllers::admin_users::routes())
            .add_route(controllers::instructor_classes::routes())
            .add_route(controllers::instructor_assignments::routes().layer(limit))
            .add_route(controllers::students::routes().layer(limit))
            .add_route(controllers::files::routes())
            .add_route(controllers::github_settings::routes())
    }

    async fn after_context(ctx: AppContext) -> Result<AppContext> {
        // A mistake in `settings:` should stop the boot, not surface later.
        let settings = Settings::from_context(&ctx)?;
        if let Some(image) = &settings.grading.sandbox_image {
            Sandbox::new(image)?;
        }
        ctx.shared_store.insert(Github::new(settings.github)?);
        Ok(ctx)
    }
    async fn connect_workers(ctx: &AppContext, queue: &Queue) -> Result<()> {
        queue.register(GradingWorker::build(ctx)).await?;
        Ok(())
    }

    #[allow(unused_variables)]
    fn register_tasks(tasks: &mut Tasks) {
        // tasks-inject (do not remove)
        tasks.register(tasks::user_create::UserCreate);
        tasks.register(tasks::user_delete::UserDelete);
    }
    async fn truncate(ctx: &AppContext) -> Result<()> {
        // Users come last: classes and uploads refuse to lose their user. The
        // other tables empty through their cascades.
        truncate_table(&ctx.db, classes::Entity).await?;
        truncate_table(&ctx.db, uploaded_files::Entity).await?;
        truncate_table(&ctx.db, users::Entity).await?;
        Ok(())
    }
    async fn seed(ctx: &AppContext, base: &Path) -> Result<()> {
        let fixture = |name: &str| base.join(name).display().to_string();
        db::seed::<users::ActiveModel>(&ctx.db, &fixture("users.yaml")).await?;
        db::seed::<classes::ActiveModel>(&ctx.db, &fixture("classes.yaml")).await?;
        db::seed::<class_memberships::ActiveModel>(&ctx.db, &fixture("class_memberships.yaml"))
            .await?;
        db::seed::<assignments::ActiveModel>(&ctx.db, &fixture("assignments.yaml")).await?;
        Ok(())
    }
}

// Keep development credentials local to this config. Exporting DATABASE_URL
// process-wide could point Loco's destructive test setup at the development DB.
fn apply_dotenv(config: &mut Config, path: &Path) -> Result<()> {
    let entries = match dotenvy::from_path_iter(path) {
        Ok(entries) => entries,
        Err(err) if err.not_found() => return Ok(()),
        Err(_) => return Err(loco_rs::Error::Message("Cannot open .env".into())),
    };
    let mut values = HashMap::new();
    for entry in entries {
        // dotenvy's parse errors can contain the full line, including secrets.
        let (key, value) =
            entry.map_err(|_| loco_rs::Error::Message("Cannot parse .env".into()))?;
        if !value.trim().is_empty() && std::env::var_os(&key).is_none() {
            values.insert(key, value);
        }
    }
    if std::env::var_os("PORT").is_some() || std::env::var_os("WEB_PORT").is_some() {
        values.remove("PORT");
        values.remove("WEB_PORT");
    }
    apply_development_values(config, values)
}

fn apply_development_values(
    config: &mut Config,
    mut values: HashMap<String, String>,
) -> Result<()> {
    fn set<T: std::str::FromStr>(
        target: &mut T,
        key: &str,
        values: &mut HashMap<String, String>,
    ) -> Result<()> {
        if let Some(value) = values.remove(key) {
            *target = value
                .parse()
                .map_err(|_| loco_rs::Error::Message(format!("Invalid {key} in .env")))?;
        }
        Ok(())
    }

    let db = &mut config.database;
    set(&mut db.uri, "DATABASE_URL", &mut values)?;
    set(&mut db.enable_logging, "DB_LOGGING", &mut values)?;
    set(&mut db.connect_timeout, "DB_CONNECT_TIMEOUT", &mut values)?;
    set(&mut db.idle_timeout, "DB_IDLE_TIMEOUT", &mut values)?;
    set(&mut db.min_connections, "DB_MIN_CONNECTIONS", &mut values)?;
    set(&mut db.max_connections, "DB_MAX_CONNECTIONS", &mut values)?;
    set(&mut config.server.host, "HOST", &mut values)?;
    set(&mut config.server.binding, "BINDING", &mut values)?;
    if let Some(port) = values.remove("PORT").or_else(|| values.remove("WEB_PORT")) {
        config.server.port = port
            .parse::<u16>()
            .map(i32::from)
            .map_err(|_| loco_rs::Error::Message("Invalid PORT or WEB_PORT in .env".into()))?;
    }
    if let Some(level) = values.remove("LOG_LEVEL") {
        config.logger.level = serde_json::from_value(level.into())
            .map_err(|_| loco_rs::Error::Message("Invalid LOG_LEVEL in .env".into()))?;
    }
    if let Some(auth) = &mut config.auth {
        if let Some(jwt) = &mut auth.jwt {
            set(&mut jwt.secret, "JWT_SECRET", &mut values)?;
        }
        if let (Some(session), Some(secret)) = (&mut auth.session, values.remove("SESSION_SECRET"))
        {
            session.secret = Some(secret);
        }
    }
    if let Some(smtp) = config.mailer.as_mut().and_then(|m| m.smtp.as_mut()) {
        set(&mut smtp.host, "MAILER_HOST", &mut values)?;
        set(&mut smtp.port, "MAILER_PORT", &mut values)?;
    }
    if let Some(settings) = &mut config.settings {
        for (key, section, field) in [
            ("GRADER_GITHUB_ENCRYPTION_KEY", "github", "encryption_key"),
            ("GRADER_GITHUB_TOKEN", "github", "token"),
            ("GRADER_SANDBOX_IMAGE", "grading", "sandbox_image"),
        ] {
            if let Some(value) = values.remove(key) {
                settings[section][field] = value.into();
            }
        }
        if let Some(json) = values.remove("GRADER_GITHUB_CLASS_REPOSITORIES") {
            settings["github"]["class_repositories"] =
                serde_json::from_str(&json).map_err(|_| {
                    loco_rs::Error::Message(
                        "Invalid GRADER_GITHUB_CLASS_REPOSITORIES in .env".into(),
                    )
                })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn development_overrides() -> Result<()> {
        let mut config = Environment::Development.load()?;
        let values = [
            ("DATABASE_URL", "postgres://localhost/example"),
            ("HOST", "http://localhost:6100"),
            ("WEB_PORT", "6100"),
            ("JWT_SECRET", "test # jwt"),
            ("SESSION_SECRET", "test session"),
            ("MAILER_PORT", "2525"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .into();
        apply_development_values(&mut config, values)?;
        assert_eq!(config.database.uri, "postgres://localhost/example");
        assert_eq!(config.server.port, 6100);
        assert_eq!(config.server.host, "http://localhost:6100");
        let auth = config.auth.expect("auth");
        assert_eq!(auth.jwt.expect("jwt").secret, "test # jwt");
        assert_eq!(
            auth.session.expect("session").secret.as_deref(),
            Some("test session")
        );
        assert_eq!(
            config.mailer.expect("mailer").smtp.expect("smtp").port,
            2525
        );
        Ok(())
    }
}
