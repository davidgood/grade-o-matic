# Two images from one build: `web` serves the site, `grader` runs submissions.

FROM rust:1-slim-trixie AS build
WORKDIR /app
# The dependencies on their own first, so that changing the app does not build
# them again.
COPY Cargo.toml Cargo.lock ./
COPY migration migration
RUN mkdir -p src/bin \
    && touch src/lib.rs \
    && echo 'fn main() {}' > src/bin/main.rs \
    && cargo build --release --locked --bin gom-cli
COPY src src
# Newer than the placeholders, or cargo would keep what it built from them.
RUN touch src/lib.rs src/bin/main.rs \
    && cargo build --release --locked --bin gom-cli

FROM debian:trixie-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 10001 --no-create-home --shell /usr/sbin/nologin gom \
    && install -d -o gom -g gom /app/storage
WORKDIR /app
COPY --from=build /app/target/release/gom-cli /usr/local/bin/gom-cli
ENV STORAGE_PATH=/app/storage
VOLUME /app/storage
ENTRYPOINT ["gom-cli"]

# Only talks to Docker through its socket, which the host has to hand over.
FROM runtime AS grader
RUN apt-get update \
    && apt-get install -y --no-install-recommends docker-cli \
    && rm -rf /var/lib/apt/lists/*
COPY assets assets
COPY config/grader.yaml config/
ENV LOCO_ENV=grader
USER gom
CMD ["start", "--worker=grading"]

# Last, so that a plain `docker build .` makes this one.
FROM runtime AS web
COPY assets assets
COPY config/production.yaml config/
ENV LOCO_ENV=production
USER gom
EXPOSE 5150
CMD ["start", "--server-and-worker"]
