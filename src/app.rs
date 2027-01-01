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
use std::path::Path;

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
    fn app_name() -> &'static str {
        env!("CARGO_CRATE_NAME")
    }

    fn app_version() -> String {
        format!(
            "{} ({})",
            env!("CARGO_PKG_VERSION"),
            option_env!("BUILD_SHA")
                .or(option_env!("GITHUB_SHA"))
                .unwrap_or("dev")
        )
    }

    async fn boot(
        mode: StartMode,
        environment: &Environment,
        config: Config,
    ) -> Result<BootResult> {
        Box::pin(create_app::<Self, Migrator>(mode, environment, config)).await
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
