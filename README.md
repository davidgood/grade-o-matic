# grade-o-matic

Grade-O-Matic is a classroom management and grading platform built with Rust and Axum.
It includes JWT-based auth, role-aware UI pages, and server-rendered templates with Minijinja.

Inspired by CMU's [autolab project](https://github.com/autolab/Autolab) (which seems abandoned) and GitHub classrooms.

This was born with some custom Python scripts I wrote to fetch student code from GitHub classrooms,
then compile (for compiled code) and run unit and integration tests. They've been working well for me,
but I wanted to try something new.

I wanted to evolve the "project" and improve my Rust skills while also adding features that I use in my own classroom.

I bootstrapped this project with [clean-axum-demo](https://github.com/sukjaelee/clean_axum_demo) as it seemed
to be a good starting point with an architecture very close to how I would design a layered web app, thus I can
understand it better. My background is primarily C, C++, C#, and Python.

## Project status

This project is currently a **work in progress**. Features, routes, and data models are still evolving.

## Tech stack

- Rust + Axum
- SQLx (Postgres + Migrations + offline validation)
- Minijinja (because I know Django and it works.)
- SCSS for styling
- HTMX and Alpine.js
- Docker / Docker Compose
- PostgreSQL

## How it works

- API routes are mounted in [apps/web/src/app.rs](apps/web/src/app.rs), including `/auth`, `/classes`, and `/assignments`.
- Web UI routes are defined in [apps/web/src/web/routes.rs](apps/web/src/web/routes.rs).
- Minijinja templates live in [apps/web/templates](apps/web/templates) and are registered in [apps/web/src/web/mod.rs](apps/web/src/web/mod.rs).
- Public static files live in [apps/web/assets/public](apps/web/assets/public) and are served at `/assets/public/…`.

## Run locally

1. Configure environment variables (copy `.env.example` to `.env` and adjust values).
2. Build frontend CSS:

```bash
make css
```

3. Seed database:

```bash
make seed
```

4. Start server:

```bash
cargo run
```

## Use Docker

A Dockerfile is provided that uses `cargo-chef` to build a production-ready image.

There are several docker-compose files to choose from. I already run a postgres server locally in
a separate container, so the root docker-compose file is only the grade-o-matic app.

The `docker-compose.yml` expects to find your environment variables in a `.env` file.

If you already have a postgres container running, and want to use it:

```bash
  docker compose up --build
```

If you want to run the app and postgres together:

```bash
  docker compose -f docker-compose.yml up --build
```

Add `-d` to run in detached mode as a background process.

With the example configuration, open the app on port 3030:

- App UI: `http://localhost:3030/`
- Login page: `http://localhost:3030/ui/login`
- API docs: `http://localhost:3030/docs`
- Health: `http://localhost:3030/health`

## Seeded login accounts

From [apps/web/db-seed/seed.sql](apps/web/db-seed/seed.sql):

- `admin01` / `test_password`
- `instructor01` / `test_password`
- `apitest01` / `test_password`

## UI auth and role behavior

- Browser UI uses JWT via `auth_token` cookie.
- Unauthenticated `/ui/*` requests redirect to `/ui/login`.
- Admin pages (for example `/ui/admin/users`) require admin role.
- Instructors can open **Classes** at `/ui/instructors/classes` to see the classes they own.
- **Assignments** in the main navigation opens the instructor’s assignment list at `/ui/instructors/assignments`.

## Manage assignments for a class

1. Open **Classes** and select **Assignments** beside **View** and **Edit** on the class row. This jumps directly to the **Assignments** section on the class detail page.
2. Select **Edit** next to an assignment to change its settings or manage individual student extensions.

A **Hard cutoff** blocks submissions after the applicable due time. A **Soft deadline** accepts submissions after that time and marks them late. An individual extension sets a different due time for that student.

### Instructor grading setup

1. In **Edit Class**, save a default Docker image such as `mcr.microsoft.com/dotnet/sdk:11.0`.
2. In **Edit Assignment → Grading setup**, enter the GitHub repository containing the starter project and tests, the full commit SHA, and the repository-relative test target. An assignment Docker override takes precedence over the class default.
3. Add one mapping per line. For example, `BankAccount.cs -> src/Banking/BankAccount.cs` replaces one file. `solution/ -> src/Banking/` maps a directory and preserves paths relative to that directory.
4. Select **Verify and save setup**. The app checks the commit, test target, and mapping destinations against GitHub before saving, then shows the effective image and mapping table.

Public repositories can be verified anonymously. For private repositories, configure the web server with `GRADER_GITHUB_TOKEN` (a fine-grained GitHub token with read-only **Contents** access to the selected repositories) and `GRADER_GITHUB_CLASS_REPOSITORIES`. The latter is a JSON object mapping class UUIDs to arrays of authorized `owner/repository` names. The web app sends the token only for those class and repository pairs. Keep it out of source control and the grading worker environment.

GitHub verification reads commit and tree metadata. A setup saved before this check was introduced remains pending until it is verified and saved again. Verification needs a complete GitHub tree and does not check Docker image availability or queue grading jobs.

## Frontend styles (SCSS)

SCSS sources live in `apps/web/scss/` and compile to `apps/web/assets/public/grade-o-matic.min.css`, served at:

- `/assets/public/grade-o-matic.min.css`

Build styles:

```bash
make css
```

## Database seeding

Seed using `DATABASE_URL`:

```bash
make seed
```

Seed test DB using `DATABASE_URL_TEST`:

```bash
make seed-test
```

## CI environment contract

CI is configured to run without relying on a local `.env` file. The workflow sets:

- `SQLX_OFFLINE=true`
- `JWT_SECRET_KEY=ci-test-jwt-secret`
- `OIDC_ENABLED=false`

Notes:

- `SQLX_OFFLINE=true` prevents SQLx compile-time DB lookups during CI builds.
- `JWT_SECRET_KEY` ensures JWT-dependent tests and middleware initialize.
- `OIDC_ENABLED=false` avoids OIDC config failures when vars are not provided.
