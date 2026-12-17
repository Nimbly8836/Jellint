# Jellint Product, UI & Engineering Conventions

This document defines the mandatory product principles, visual design system, component architecture, and engineering rules for all human and AI contributions to **Jellint**.

---

## 0. Product North Star — "Don't Let Me Think" (Highest Priority)

Every feature, default, API, and UI control MUST prioritize **effortless usability and zero cognitive load**:

- **Automate first, configure last**: If code can infer, verify, or self-heal it (multilingual titles, season probing, timing alignment, rejection blacklisting), do it automatically—never make the user repeat manual work.
- **Turn every one-off fix into permanent automation**: Whenever asked to diagnose or fix a concrete media/NAS/subtitle issue (mis-scraped show, duplicate rip, franchise pack, subtitle stacking, wrong season), never stop at a manual one-off cleanup—always design and ship automatic detection, prevention, or one-click self-healing (with regression tests) so the same class of problem is handled automatically next time.
- **Zero-config sensible defaults**: Work out of the box with safe defaults. Only add a setting when truly unavoidable, and clearly separate required vs optional config.
- **One obvious action, instant feedback**: Every screen/dialog has a clear primary action; every click gives immediate feedback, guards against double-clicks, and refreshes live counts.
- **Human language over jargon**: Errors and statuses must state *what happened* and *what to do next* in plain language—never surface raw internal codes without context.
- **Safe by default**: Preview batch/destructive changes, never overwrite existing media or break seeding, and only ask the user on genuinely ambiguous cases.
- **Progressive disclosure**: Keep the default view calm and uncluttered; fold verbose logs, raw paths, rejected items, and power-user switches behind collapses or toggles.

---

## 1. Visual Design System (Single-Hue OKLch Atmospheric Architecture)

### 1.1 Single-Hue OKLch Design Tokens Only
- **Single source of truth**: Every color lives in `frontend/src/index.css` as OKLch CSS variables driven by `--tint-h` and `--tint-c`:
  - Surfaces & neutrals: `--background`, `--foreground`, `--card`, `--popover`, `--secondary`, `--muted`, `--muted-foreground`, `--accent`, `--border`, `--input`, `--sidebar`, `--sidebar-accent`, `--sidebar-border`.
  - Brand & semantic statuses: `--primary`, `--primary-foreground`, `--destructive`, `--success`, `--warning`, `--info`.
  - Data visualization ramp: `--chart-1` through `--chart-6`.
- **Hard bans**:
  - **NEVER** hardcode hex (`#...`), `rgb()`, `hsl()`, or raw Tailwind palette colors (`bg-blue-500`, `text-emerald-400`, `border-zinc-800`, etc.) in TSX components.
  - **NEVER** write manual `dark:` color overrides (`dark:bg-...`, `dark:text-...`) in page/feature components. Use semantic tokens (`bg-card`, `text-muted-foreground`, `bg-success/15 text-success`, `bg-chart-1/15 text-chart-1`).

### 1.2 Theme Persistence & Presets
- Managed centrally by `frontend/src/lib/theme.ts` and applied synchronously before first paint in `frontend/index.html` (zero FOUC):
  - `jellint-theme`: `dark` (default) | `light`
  - `jellint-surface` (`data-surface` on `<html>`): `carbon` (default) | `onyx` | `slate` | `midnight` | `graphite`
  - `jellint-accent` (`data-accent` on `<html>`): `sky` (default) | `indigo` | `emerald` | `amber` | `rose` | `cyan`
- Never store duplicate theme state inside individual pages; appearance controls belong in `AppShell`.

### 1.3 Atmospheric Depth & Surface Hierarchy
- `AppShell` renders the subtle static top atmospheric glow (`.jellint-atmosphere` + `.jellint-starfield`, `contain: strict`, **never** infinite CSS animations) behind the floating sidebar and content. Do not stack extra competing hero backgrounds inside pages.
- **GPU compositor discipline (No `backdrop-blur` spam)**: Never attach `backdrop-blur-*` to `<Card>`, `<DialogOverlay>`, poster badges, or repeated grid items—combining nested `backdrop-filter` layers with fixed backgrounds causes severe Chromium compositor flickering and frame drops. Use crisp translucent OKLch surfaces (`bg-card/90`, `bg-sidebar/95`, `bg-background/88`) + hairline `ring-1 ring-border/80` + subtle shadows instead.
- **Card surface**: Use shadcn `Card` (`rounded-2xl bg-card/90 shadow-sm ring-1 ring-border/80`). Inner sub-items inside cards use `rounded-xl border border-border/70 bg-background/45`.
- **Tabs**: Use shadcn `TabsList` / `TabsTrigger` (`rounded-xl border border-border/75 bg-card/90 p-1`). When a page has 2–3 primary tabs, place `TabsList` inline inside `PageHeader`'s `inlineSlot`; when a page has 4+ tabs (e.g., Settings), place it cleanly in a scrollable row right below `PageHeader` / `KpiStrip`.

---

## 2. Page Layout & Shared Chrome Primitives

Every top-level route MUST use the shared chrome primitives from `frontend/src/components/page-chrome.tsx`:

1. **`PageHeader`** (mandatory at top of every page):
   - Tinted rounded-2xl icon badge (`size-10 rounded-2xl ring-1`), concise uppercase eyebrow, `text-xl sm:text-2xl font-semibold tracking-tight` title, optional muted subtitle, optional `inlineSlot` (inline `TabsList` or active search badge), and right-aligned `rounded-xl` action buttons.
2. **`KpiStrip`** (use instead of bulky 4-card KPI grids — ONLY where metrics add non-redundant value):
   - Single-row rounded-2xl pill strip (`border-border/80 bg-card/85 backdrop-blur-sm`) with circular tinted icon badges (`size-8 rounded-full`), crisp `tabular-nums` figures, and micro labels.
   - **Anti-duplication & uniform interactivity**: Never place a `KpiStrip` that duplicates the top `TabsList` or in-tab filter pills (e.g. Requests/Downloads/Tasks/Library/Settings), and never mix clickable and non-clickable items inside the same `KpiStrip`. Keep `KpiStrip` for pure overview metrics (like Dashboard).
   - **Auto-save on Settings (Zero Save buttons)**: Settings auto-save on change (debounced) and flush immediately on tab/route switch or page unload, showing a calm live status indicator in `PageHeader`—never ask the user to click a manual Save button.
3. **`BentoCardHeader`**:
   - Consistent card header with a tinted `size-7 rounded-lg` icon badge, `text-sm font-semibold` title, optional `text-xs` description, and right-aligned action/meta controls.

---

## 3. Component & Tailwind v4 Rules

- **Primitive library**: Use `@base-ui/react` shadcn primitives under `frontend/src/components/ui/`. Use `render={<Link ... />}` (Base UI API), never Radix `asChild`.
- **Icons**: Use `lucide-react` exclusively. Inside `Button`, always set `data-icon="inline-start"` or `data-icon="inline-end"` on the icon and never add manual `size-*` classes on button icons.
- **Layout & spacing**:
  - Use `flex` / `grid` + `gap-*` everywhere. **Never** use `space-y-*` or `space-x-*`.
  - Use `size-*` for square elements (`size-4`, `size-8`, `size-10`) instead of `w-* h-*`.
  - Use `tabular-nums` on all numeric metrics, counts, percentages, file sizes, years, and timestamps.
  - Use `truncate` shorthand instead of manual `overflow-hidden text-ellipsis whitespace-nowrap`.
  - Always use `cn()` from `@/lib/utils` for conditional class merging.
- **Overlays & accessibility**:
  - Every `Dialog` MUST include `DialogTitle` (use `className="sr-only"` if visually hidden).
  - Never add manual `z-index` on `Dialog` / `Select` / `Popover` overlays.
  - Inside `ScrollArea`, keep flex height constraints (`min-h-0 flex-1`) intact so content never overflows dialog footers.
- **Navigation & Responsiveness**:
  - Desktop: `w-60` sticky viewport-height sidebar (`sticky top-0 h-dvh`) with `⌘K` Command Palette (`CommandPalette`), collapsible live-counted library links, and bottom utility dock.
  - Mobile: compact sticky top bar (brand + Search / Palette / Theme / Settings icons) + 5-tab fixed bottom nav with safe-area padding (`pb-[max(0.5rem,env(safe-area-inset-bottom))]`), and card layouts below `md` for wide tables.
- **Data Visualizations**:
  - Prefer lightweight, crisp, interactive SVG charts driven by `var(--chart-1..6)` and semantic tokens (radial gauges, donuts, histograms, horizontal bars, treemaps) over heavy third-party chart bundles.
  - Clicking visual segments/bars/tiles should deep-link to filtered views (e.g. `/library?filter=missing_sub`, `/library?q=...`).

---

## 4. Backend & Full-Stack Conventions

- **Stack**: Rust (`axum` + `tokio` + `sqlx` SQLite) in `backend/`, React 19 + TypeScript + Vite 8 + TanStack Query in `frontend/`.
- **Async discipline**: Never block Tokio worker threads with synchronous filesystem walks, archive extraction, or `ffmpeg`/`ffprobe` subprocesses; wrap blocking work in `tokio::task::spawn_blocking`.
- **Caching & performance**: Heavy NAS/NFS directory scans (like `/api/dashboard/stats`) must use an in-memory TTL cache with an explicit `?refresh=true` bypass so navigation and scope switching remain sub-20ms.
- **Query invalidation**: Any mutation that alters media items, requests, downloads, or jobs must invalidate `["dashboard-stats"]` alongside its domain query key so sidebar live counts and Bento charts stay in sync.
- **Secrets & data safety**: Keep all API keys, passwords, and tokens strictly inside SQLite `settings`. Never print credentials in logs or commit `data/`.
- **Verification before finishing**:
  - Frontend: `cd frontend && npm run build` (must pass `tsc -b` + `vite build` cleanly).
  - Backend: `cd backend && cargo test` (all tests green, zero compiler warnings).
