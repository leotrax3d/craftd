# syntax=docker/dockerfile:1

# --- Stage 1: frontend build (runs on the build host's native arch) ---
FROM --platform=$BUILDPLATFORM node:22-alpine AS frontend
WORKDIR /frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend/ ./
ARG VITE_CRAFTD_VERSION=dev
ARG VITE_SOURCE_URL
ARG VITE_LEGAL_URL
RUN npm run build

# --- Stage 2: Rust build (musl, static; native per target platform) ---
FROM rust:alpine AS backend
RUN apk add --no-cache musl-dev gcc openssl-dev openssl-libs-static pkgconf
# sqlx checks queries against the committed .sqlx metadata.
ENV SQLX_OFFLINE=true
WORKDIR /src/backend
COPY backend/Cargo.toml backend/Cargo.lock ./
# Pre-build dependencies for better layer caching.
RUN mkdir src && echo 'fn main() {}' > src/main.rs && mkdir -p ../frontend/dist \
    && cargo build --release; rm -rf src
COPY backend/ ./
COPY --from=frontend /frontend/dist /src/frontend/dist
ARG VITE_CRAFTD_VERSION=dev
RUN touch src/main.rs build.rs && CRAFTD_BUILD_VERSION="$VITE_CRAFTD_VERSION" cargo build --release

# Compose update worker, built separately from the panel.
FROM ghcr.io/sigstore/cosign/cosign:v2.6.1 AS cosign
FROM docker:28-cli AS docker-cli
FROM python:3.13-slim AS updater
COPY --from=docker-cli /usr/local/bin/docker /usr/local/bin/docker
COPY --from=docker-cli /usr/local/libexec/docker/cli-plugins/docker-compose /usr/local/libexec/docker/cli-plugins/docker-compose
COPY --from=cosign /ko-app/cosign /usr/local/bin/cosign
WORKDIR /app
COPY install.py docker_updater.py ./
ENTRYPOINT ["python3", "/app/docker_updater.py"]

# --- Stage 3: minimal runtime ---
FROM scratch
COPY --from=backend /src/backend/target/release/craftd /craftd
# Empty /data directory to be used as a volume mount point.
COPY --from=backend /tmp /data
ENV CRAFTD_DATA_DIR=/data
VOLUME /data
EXPOSE 8080
ENTRYPOINT ["/craftd"]
