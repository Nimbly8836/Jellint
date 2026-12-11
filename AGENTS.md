# Jellint UI & Engineering Conventions

## Frontend Visual System (BookOrbit-inspired OKLch Design Tokens)

- **Single-hue OKLch tokens only**: All surfaces, borders, text, statuses, and chart ramps live in `frontend/src/index.css` (`--background`, `--card`, `--sidebar`, `--primary`, `--success`, `--warning`, `--info`, `--chart-1..6`). Never hardcode hex/rgb/raw Tailwind palette classes (`bg-blue-500`, `text-emerald-400`, etc.) or manual `dark:` color overrides in components.
- **Theme persistence**: Light/dark mode (`jellint-theme`), dark surface preset (`jellint-surface`: `carbon` | `onyx` | `slate` | `midnight` | `graphite`), and accent preset (`jellint-accent`: `sky` | `indigo` | `emerald` | `amber` | `rose` | `cyan`) are applied synchronously in `frontend/index.html` and managed via `frontend/src/lib/theme.ts`.
- **Component library**: Use `@base-ui/react` shadcn primitives under `frontend/src/components/ui/`. Use `lucide-react` exclusively for icons.
- **Layout & Density**:
  - Prefer `flex` / `grid` + `gap-*` (avoid `space-y-*` / `space-x-*`).
  - Use `size-*` for square elements and `tabular-nums` for counts, storage sizes, and percentages.
  - Bento dashboard cards use `rounded-2xl border-border/80 bg-card/90` with a consistent tinted icon header badge (`size-7 rounded-lg`).
  - KPI summaries use compact horizontal pill strips instead of oversized multi-row stat cards.
  - Support both desktop (`w-60` sticky sidebar + `⌘K` command palette) and mobile (compact top bar + 5-tab bottom navigation).

## Backend Conventions

- Rust Axum + SQLite (`sqlx`) in `backend/`.
- Never block Tokio worker threads with synchronous filesystem walks or `ffmpeg` calls; wrap them in `tokio::task::spawn_blocking`.
- Keep all credentials and API keys in SQLite `settings` table only; never print secrets in logs or commit `data/`.
