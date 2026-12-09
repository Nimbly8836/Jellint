# Jellint

All-in-one self-hosted media manager built with **Rust** (`axum` + `SQLite`) and **React** (`Vite` + `TypeScript` + `Tailwind CSS` + `shadcn/ui`).

Combines media discovery & requests (Jellyseerr), Torznab/RSS search (via Prowlarr/Jackett & anime RSS feeds), download tracking (Transmission first, extensible to qBittorrent/Aria2), hardlink organization for Jellyfin, and subtitle fetching into a single lightweight app.

See [docs/architecture.md](docs/architecture.md) for full design details.

## Quick Start (Development)

### 1. Backend (Rust)

```bash
cp .env.example .env
cd backend
cargo run
```

API listens on `http://localhost:8080` by default (OpenAPI spec at `/api/openapi.json`).

### 2. Frontend (React + Vite)

```bash
cd frontend
npm install
npm run dev
```

Frontend dev server runs on `http://localhost:5173` and proxies `/api` to `http://localhost:8080`.

## Docker Deployment

```bash
docker compose up -d --build
```
