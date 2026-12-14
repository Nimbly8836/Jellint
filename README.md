# Jellint

> **Don't Let Me Think** — 以极致易用与零心智负担为第一目标的自托管全栈影视与字幕管家。

使用 **Rust (`axum` + `tokio` + `sqlx` SQLite)** 与 **React 19 (`Vite` + `TypeScript` + `Tailwind CSS v4` + `shadcn/ui`)** 构建。

把 **发现求片（Jellyseerr）**、**搜种推种（Prowlarr / Torznab / RSS + Transmission）**、**硬链接整理与错片/错季自愈**、**7 源多语言字幕抓取 + FFT 离线声学验轴 + 验轴黑名单** 与 **LLM 双语 ASS 翻译** 整合进一个低内存单进程服务中。

<p align="center">
  <img src="docs/workflow.svg" alt="Jellint 全自动影视与字幕闭环" width="100%" />
</p>

---

## 它是如何运行的？

Jellint 启动后是一个**单进程 Rust HTTP 服务**，同时托管静态前端页面（`frontend/dist`）和 REST API（`/api/*`），所有配置、媒体记录、任务日志与字幕淘汰黑名单均持久化在本地 SQLite（`data/jellint.db`）中：

1. **Web 界面与实时任务流**：
   - 前端构建为纯静态资源后由 Rust 后端直接提供，无需额外 Nginx 即可局域网访问。
   - 耗时操作（字幕解压、`ffmpeg`/`ffprobe` 抽样、离线验轴、LLM 翻译、NAS 扫描）均在后台异步任务队列执行，并在「任务中心」实时展示进度与日志，支持取消、原地重试与清理。
2. **后台 Autopilot 自动巡检**（可在「设置」开启并配置巡检间隔）：
   - **① 同步 Jellyfin**：增量同步已有媒体库（可排除指定资料库），检测命名规范与中文字幕覆盖情况。
   - **② 下载完成自动入库**：轮询由 Jellint 推送至 Transmission 的种子，完成后自动解析剧集/电影信息并通过**硬链接（Hardlink）**规范入库，不破坏做种。
   - **③ 错片/错季体检与 `tvshow.nfo` 锁定**：自动识别目录内文件名与刮削片名严重不符、旧版集数溢出、根目录散落第 2+ 季剧集等问题，支持一键修正并写 `tvshow.nfo` 锁定。
   - **④ 7 源多语言字幕 + 离线验轴 + 负缓存黑名单**：
     - 检索时自动通过 TMDB 获取中文（简/繁）、英文、原名及别名；搜索英文模式优先使用官方英文片名。
     - 下载前先提取参考时间轴（优先内封文本字幕轨 → 其次音频 VAD / 内封 PGS 抽样，结果缓存于 `data/cache/timing/`），通过 FFT 互相关与分段平移校准自动对齐时间轴、拦截错版本/错集。
     - 验轴未通过或用户手动拉黑的字幕会按 `视频指纹 × 候选 ID / 内容哈希` 写入 `subtitle_rejections` 表，后续自动抓取与巡检直接跳过，顺延尝试排名靠后的候选。
   - **⑤ LLM 双语 ASS 翻译兜底**：当影片无可用中文字幕时，优先提取内封文本字幕（自动跳过 Forced/Signs 轨），若无文本轨则自动搜索并验轴在线英文字幕，分批调用 OpenAI 兼容接口生成双语 ASS，并支持 429 限流熔断与断点缓存（`data/cache/subtitles/`）。

---

## 哪些开箱即用，哪些需要自己配置？

所有密钥、API Key 与账号密码均保存在本地 SQLite `settings` 表中（**绝不写入代码库或日志**），可全部在网页 **「设置」** 中可视化配置并一键测试连通性。

### 1. 开箱即用（零配置）

| 功能模块 | 说明 |
| :--- | :--- |
| **5 个免 Key 字幕源** | `TsukiHime`（日漫原轨）、`R3Sub`（港台官中）、`迅雷字幕`、`OpenSubtitles-v3`（Stremio 公共镜像）、`AnimeTosho` |
| **离线声学验轴 & 分段校准** | 本地调用 `ffmpeg` / `ffprobe` 自动检测偏移与换段剪辑，自动落盘缓存 |
| **错轴字幕负缓存黑名单** | 验轴失败自动入黑名单、跨站同哈希去重，洗版换源后自动失效 |
| **本地缓存与硬链接整理** | 自动管理 `data/jellint.db`、`data/cache/` 与自定义命名模板 |
| **外观与主题材质** | 深/浅色模式、5 套底色材质、6 套强调色、`⌘K` 全局命令面板 |

### 2. 需要你自己配置的项目

| 优先级 | 配置项 | 设置页面位置 | 用途 |
| :---: | :--- | :--- | :--- |
| **必填** | **TMDB API Key** | 设置 → TMDB & Jellyfin | 发现墙、海报/演职员信息、多语言片名解析、错片/错季体检 |
| **必填** | **Jellyfin 地址 & API Key** | 设置 → TMDB & Jellyfin | 同步现有媒体库、识别已入库状态、整理/补字幕后自动刷新 |
| **必填** | **路径前缀映射** | 设置 → TMDB & Jellyfin | 将 Jellyfin 容器内路径（如 `/media`）映射为运行 Jellint 的宿主机路径（如 `/mnt/NAS/media`） |
| **必填** | **媒体库根目录** | 设置 → 媒体目录 & 命名 | 指定电影 / 剧集 / 日漫的目标整理目录与自定义命名模板 |
| **按需** | **Prowlarr / Jackett / 番剧 RSS** | 设置 → 索引器 & RSS | 仅使用「求片自动搜种」时需要配置（支持 Torznab 与 RSS） |
| **按需** | **Transmission RPC** | 设置 → 下载器 | 仅使用「自动推种下载 + 完成后硬链入库」时需要配置 |
| **按需** | **OpenSubtitles / SubDL API Key** | 设置 → 字幕抓取 | 补充更多欧美剧/冷门电影中英字幕源（不填也可使用 5 个内置免 Key 源） |
| **按需** | **OpenAI 兼容 LLM 接口** | 设置 → 内置字幕 & LLM | 仅启用「LLM 双语 ASS 翻译」或「灰区种子/字幕智能审核」时需要配置 |

> **硬链接提示**：为了让下载完成的文件能零空间占用硬链接入库，Transmission 的下载目录与 Jellyfin 的媒体目录需位于**同一文件系统/挂载点**下。

---

## 快速开始

### 前置依赖

- **Rust**（1.80+）与 **Node.js**（20+）
- 系统命令行工具（用于字幕验轴、内封提取与压缩包解包）：
  - `ffmpeg` & `ffprobe`（必装）
  - `7z` 或 `unrar`（可选，用于解压 `.7z` / `.rar` 格式的字幕包；`.zip` 由 Rust 原生解压）

### 方式一：单进程生产运行（推荐）

```bash
# 1. 克隆并准备环境变量
git clone https://github.com/Nimbly8836/Jellint.git
cd Jellint
cp .env.example .env
# 编辑 .env，设置监听端口（例如 JELLINT_BIND=0.0.0.0:8787）和 JELLINT_FRONTEND_DIST=./frontend/dist

# 2. 构建前端静态产物
cd frontend
npm install
npm run build
cd ..

# 3. 构建并启动 Rust 后端（自动托管 frontend/dist 并执行 SQLite 迁移）
cd backend
cargo build --release
cd ..
./backend/target/release/jellint-server
```

启动后打开浏览器访问 `http://<你的机器IP>:8080`（或你在 `.env` 中自定义的端口），进入 **「设置」** 填入 TMDB、Jellyfin 与路径映射即可开始使用。

### 方式二：开发模式（前后端热重载）

```bash
# 终端 1：启动 Rust 后端（默认监听 0.0.0.0:8080，OpenAPI 文档位于 /api/openapi.json）
cd backend && cargo run

# 终端 2：启动 Vite 前端（默认 5173，自动代理 /api 到后端）
cd frontend && npm install && npm run dev
```

### `.env` 环境变量参考

| 变量名 | 默认值 | 说明 |
| :--- | :--- | :--- |
| `JELLINT_BIND` | `0.0.0.0:8080` | 服务监听地址与端口 |
| `JELLINT_DB_PATH` | `./data/jellint.db` | SQLite 数据库路径（缓存目录自动建在其同级 `cache/` 下） |
| `JELLINT_FRONTEND_DIST` | *(未设置)* | 生产模式下静态前端目录，设为 `./frontend/dist` 即可单端口托管 |
| `JELLINT_DOWNLOAD_DIR` | `/downloads` | 默认下载目录（可在设置页覆盖） |
| `JELLINT_MOVIES_DIR` | `/media/Movies` | 默认电影库目录（可在设置页覆盖） |
| `JELLINT_SERIES_DIR` | `/media/TV` | 默认剧集库目录（可在设置页覆盖） |
| `JELLINT_ANIME_DIR` | `/media/Anime` | 默认日漫库目录（可在设置页覆盖） |
| `RUST_LOG` | `jellint_server=debug,tower_http=info` | 日志输出级别 |

---

## 本地目录结构

```text
Jellint/
├── backend/                # Rust (Axum + Tokio + SQLx) 后端与字幕/验轴/整理引擎
│   ├── migrations/         # SQLite 自动迁移脚本
│   └── src/
│       ├── api/            # REST API、任务调度与 Autopilot 巡检
│       ├── engine/         # 解析/打分/硬链整理/身份体检/FFT 验轴/ASS 清洗/LLM 审核
│       └── providers/      # TMDB、Jellyfin、Torznab、Transmission、7 大字幕源
├── frontend/               # React 19 + Vite + Tailwind v4 + shadcn/ui 前端
├── docs/                   # 架构图与设计说明
└── data/                   # 运行时本地数据（已 gitignore，含 jellint.db 与缓存）
```

详细工程与 UI 规范见 [AGENTS.md](AGENTS.md)。
