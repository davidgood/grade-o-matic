# grade-o-matic

Classroom management and automatic grading: instructors run classes and hand out
assignments, students hand in work, and a separate worker grades it in Docker.

Inspired by CMU's [autolab project](https://github.com/autolab/Autolab) and
GitHub classrooms. This is a **work in progress**.

Built with [Loco](https://loco.rs) (Axum, SeaORM and Tera), PostgreSQL, HTMX,
Alpine.js and SCSS. Working on the code? Start with [AGENTS.md](AGENTS.md).

## Run it locally

You need Rust and PostgreSQL. Set `DATABASE_URL`, or change the default in
[config/development.yaml](config/development.yaml).

```sh
cargo run -- db migrate
cargo run -- db seed      # optional: example classes and accounts
cargo run -- start
```

Then open <http://localhost:5150/ui/login>. The seed command loads the YAML
fixtures in [src/fixtures](src/fixtures). The accounts `admin01`, `instructor01`,
`ta01`, `student01`, `student02` and `apitest01` all use the password
`test_password`. Never seed a server other people can reach.

## Who can do what

| Role | Can |
|---|---|
| Admin | manage accounts and every class |
| Instructor | create classes, and manage the assignments, extensions, roster and results of their own |
| TA | see the classes they assist in |
| Student | see their classes, hand in work, and see their own results |

There is no public registration: an admin creates the accounts.

An assignment with a **hard cutoff** refuses work after it is due. One with a
**soft deadline** accepts it and marks it late. An extension gives one student a
later due time.

## Grading

There are two kinds of setup, and they are separate.

**Python submissions** are graded automatically. Each runs in a container of its
own with no network, a read-only disk, and limits on time, memory and processes.
There is no page for writing these test suites yet: a setup is a row in
`assignment_grading_configs`.

**A GitHub repository** with starter code and tests can be linked under
**Edit Assignment → Grading setup**: the repository, a full commit SHA, the test
target, and one file mapping per line, such as
`BankAccount.cs -> src/Banking/BankAccount.cs` or `solution/ -> src/Banking/`.
Saving checks all of that against GitHub. Nothing runs from these setups yet.

### The grading worker

In development, grading happens inside the web server once
`GRADER_SANDBOX_IMAGE` is set. In production it is a separate process, which
should get none of the web server's secrets:

```sh
docker pull python:3.13-slim
docker inspect --format '{{index .RepoDigests 0}}' python:3.13-slim

LOCO_ENV=grader DATABASE_URL=… STORAGE_PATH=… GRADER_SANDBOX_IMAGE=python@sha256:… \
  gom-cli start --worker=grading
```

It must see the same `STORAGE_PATH` as the web server; reading is enough. Work
whose worker died is graded again after 15 minutes.

### Private GitHub repositories

Instructors save their own token under **GitHub** in the menu: a
[fine-grained token](https://github.com/settings/personal-access-tokens/new)
with read-only **Contents** access to the repositories they use. Removing it here
does not revoke it on GitHub.

Saving tokens needs `GRADER_GITHUB_ENCRYPTION_KEY`, created once with
`openssl rand -base64 32` and shared by every web server. Keep the key out of
source control, database backups, shared dotenv files and grading workers. If it
is lost, instructors have to enter their tokens again.

Without a saved token, `GRADER_GITHUB_TOKEN` is used, but only for the
repositories listed for the class in `GRADER_GITHUB_CLASS_REPOSITORIES`:
`{"<class id>": ["owner/repository"]}`. All others are checked anonymously.

## Production

Set `LOCO_ENV=production` and run `gom-cli start --server-and-worker`; without
the worker, no mail is sent. Put a reverse proxy with HTTPS in front of it.

| Variable | |
|---|---|
| `DATABASE_URL` | PostgreSQL. Migrations run at startup unless `DB_AUTO_MIGRATE=false` |
| `HOST` | the public address, used in mail |
| `JWT_SECRET`, `SESSION_SECRET` | a different random value each: `openssl rand -base64 48` |
| `STORAGE_PATH` | where uploads are kept; back it up with the database |
| `MAILER_HOST`, `MAILER_USER`, `MAILER_PASSWORD` | SMTP with TLS; `MAILER_PORT` defaults to 587 |
| `GRADER_GITHUB_*` | optional, see above |
| `PORT`, `BINDING`, `LOG_LEVEL`, `UPLOAD_MAX_BYTES`, `DB_*` | optional, see [config/production.yaml](config/production.yaml) |

Create the first admin once the server has started:

```sh
gom-cli task user:create username:boss name:"The Boss" email:boss@example.com \
  password:"…" role:admin
```

### Docker

```sh
cp .env.example .env    # and fill it in
docker compose up --build
```

This runs the web server on <http://localhost:5150> against a PostgreSQL that is
already running. Add `--profile db` before `up` for one in a container, and
`--profile grader` for the grading worker. The first admin is
`docker compose run --rm web task user:create …`, as above.

The grading worker uses the host's Docker socket, and whoever controls that
socket controls the host. Submissions never see it, but give the worker a machine
of its own if you can.

## JSON API

Log in with `POST /api/auth/login` and send the token as
`Authorization: Bearer …`. A token lasts 7 days, even if the password changes.

| Path | |
|---|---|
| `/api/classes` | list, create, read, change, delete |
| `/api/assignments` | the same; filter with `class_id` |
| `/api/class-memberships` | the same; filter with `class_id` or `user_id` |
| `/api/users` | the same for admins; instructors can look up students and TAs; filter with `username` or `email` |
| `/api/files/{id}` | download |

Every `id` is a UUID. Lists take `page` and `page_size`. The request and response
types are in [src/dtos](src/dtos); `cargo run -- routes` lists every route.

## Development

```sh
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
```

Tests erase their database, which is the one in
[config/test.yaml](config/test.yaml) unless `DATABASE_URL` is set. One more test
runs real submissions in Docker:

```sh
GRADER_SANDBOX_IMAGE=python@sha256:… cargo test -- --ignored
```

After changing `assets/scss`, rebuild the stylesheet:

```sh
sass assets/scss/app.scss assets/static/grade-o-matic.min.css --style=compressed
```
