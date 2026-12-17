# Stage 1: Build Frontend
FROM node:22-alpine AS frontend-builder
WORKDIR /app/frontend
COPY frontend/package.json frontend/package-lock.json* ./
RUN npm ci
COPY frontend/ ./
RUN npm run build

# Stage 2: Build Rust Backend
FROM rust:1-slim-bookworm AS backend-builder
WORKDIR /app/backend
RUN apt-get update && apt-get install -y --no-install-recommends g++ pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
COPY backend/Cargo.toml backend/Cargo.lock* ./
COPY backend/migrations ./migrations
COPY backend/src ./src
RUN cargo build --release

# Stage 3: Minimal Runtime
FROM debian:bookworm-slim
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    ffmpeg \
    p7zip-full \
    libarchive-tools \
    xz-utils \
    opencc \
    && rm -rf /var/lib/apt/lists/*
COPY --from=backend-builder /app/backend/target/release/jellint-server /usr/local/bin/jellint-server
COPY --from=frontend-builder /app/frontend/dist /app/frontend/dist

ENV JELLINT_BIND=0.0.0.0:8080
ENV JELLINT_DB_PATH=/data/jellint.db
ENV JELLINT_FRONTEND_DIST=/app/frontend/dist

VOLUME ["/data", "/downloads", "/media"]
EXPOSE 8080
ENTRYPOINT ["jellint-server"]
