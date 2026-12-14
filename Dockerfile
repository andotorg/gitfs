# syntax=docker/dockerfile:1

FROM rust:1.82-bookworm AS builder
WORKDIR /build
RUN apt-get update && apt-get install -y --no-install-recommends \
        cmake perl pkg-config \
    && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml ./
COPY src ./src
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd -m -u 1000 gitfs
COPY --from=builder /build/target/release/gitfs /usr/local/bin/gitfs
RUN mkdir -p /data && chown -R gitfs:gitfs /data

USER gitfs
ENV GITFS_LOCAL_PATH=/data \
    GITFS_GIT_BRANCH=main \
    GITFS_SYNC_MODE=one-way \
    GITFS_SYNC_INTERVAL=60 \
    RUST_LOG=info

VOLUME ["/data"]
ENTRYPOINT ["gitfs"]
CMD ["run"]
