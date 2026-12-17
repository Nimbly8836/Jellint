//! Additional Chinese & community subtitle providers ported from `finalpi/bazarr`:
//! - **SubHD** (multi-mirror search, temporary download protocol, domain-scoped persistent
//!   WeChat cookie session reuse, rate-limited operator notification, `wechat2tg` verify hint,
//!   direct-first + 403/429 dedicated proxy failover)
//! - **Assrt** (v1 API with process-wide 5 req/min pacing, punctuation sanitization, anime
//!   `pack_season` detection, bare-title fallback, and TTL response caches)
//! - **Zimuku** (HTML search + detail + bounded archive download with shared cooldown)
//! - **SubtitleCat** (strictly human-uploaded subtitles only; machine-translated rows skipped)
//! - **LocalSibling** (reuses verified external subtitles from same-duration ±2s local encodes)
//! - **SSRF & Bounded Download Guards** shared across all subtitle providers.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::domain::SubtitleSettings;
use crate::error::{AppError, AppResult};
use crate::providers::subtitle::{
    chinese_season_label, normalize_lang_tag, parse_episode_key_from_filename, SubtitleCandidate,
    SubtitleProvider, SubtitleSearchQuery,
};

pub const MAX_DOWNLOAD_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_ARCHIVE_MEMBER_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_ARCHIVE_TOTAL_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_ARCHIVE_FILES: usize = 512;
pub const MAX_ARCHIVE_DEPTH: usize = 3;

const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36";

// ---------------------------------------------------------------------------
// 1. SSRF URL Validation, Bounded HTTP Reads & Per-Site Proxy Failover
// ---------------------------------------------------------------------------

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64 // CGNAT 100.64/10
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00 // ULA fc00::/7
                || (v6.segments()[0] & 0xffc0) == 0xfe80 // Link-local fe80::/10
        }
    }
}

/// Validates that `raw_url` is a safe external `http(s)` URL (preventing SSRF against localhost,
/// RFC1918/ULA private ranges, metadata IPs, or `file://` schemes). When `allowed_suffixes` is
/// supplied, also enforces host suffix pinning (e.g. `.subhd.me`, `.subhd.tv`, `.subhd.com`).
pub fn validate_safe_http_url(
    raw_url: &str,
    allowed_suffixes: Option<&[&str]>,
) -> AppResult<Url> {
    let parsed = Url::parse(raw_url.trim())
        .map_err(|_| AppError::BadRequest(format!("非法下载链接：{raw_url}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AppError::BadRequest("仅允许 http/https 字幕下载链接".into()));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| AppError::BadRequest("下载链接缺少主机名".into()))?
        .to_ascii_lowercase();

    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(AppError::BadRequest(format!(
            "安全策略拒绝访问本机或内网域名：{host}"
        )));
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        if is_forbidden_ip(ip) {
            return Err(AppError::BadRequest(format!(
                "安全策略拒绝访问内网/回环地址：{ip}"
            )));
        }
    }

    if let Some(suffixes) = allowed_suffixes {
        let ok = suffixes.iter().any(|suf| {
            let clean = suf.trim_start_matches('.');
            host == clean || host.ends_with(&format!(".{clean}"))
        });
        if !ok {
            return Err(AppError::Upstream(format!(
                "下载地址域名未在站点白名单内：{host}"
            )));
        }
    }
    Ok(parsed)
}

/// Reads an HTTP response body enforcing a hard byte ceiling (`max_bytes`) to prevent OOM / Zip Bomb payloads.
pub async fn read_bounded_response(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> AppResult<Vec<u8>> {
    if let Some(len) = resp.content_length() {
        if (len as usize) > max_bytes {
            return Err(AppError::Upstream(format!(
                "远端字幕体积超限（{} bytes > 上限 {} bytes）",
                len, max_bytes
            )));
        }
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(AppError::Upstream(format!(
                "远端字幕流超出安全体积上限（{} MiB）",
                max_bytes / (1024 * 1024)
            )));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Tracks per-site direct-first proxy failover state (`site_key -> use_proxy`).
fn site_proxy_flags() -> &'static Mutex<HashMap<String, bool>> {
    static FLAGS: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    FLAGS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn build_proxy_client(proxy_url: &str, timeout_secs: u64) -> Option<Client> {
    let trimmed = proxy_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = Url::parse(trimmed).ok()?;
    if !matches!(parsed.scheme(), "http" | "https" | "socks5" | "socks5h") {
        return None;
    }
    let proxy = reqwest::Proxy::all(trimmed).ok()?;
    Client::builder()
        .proxy(proxy)
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent(BROWSER_UA)
        .build()
        .ok()
}

pub fn site_using_proxy(site: &str) -> bool {
    site_proxy_flags()
        .lock()
        .ok()
        .and_then(|m| m.get(site).copied())
        .unwrap_or(false)
}

pub fn set_site_using_proxy(site: &str, enabled: bool) {
    if let Ok(mut m) = site_proxy_flags().lock() {
        m.insert(site.to_string(), enabled);
    }
}

/// Executes a GET request with direct-first preference and automatic failover to `proxy_url`
/// ONLY when HTTP status matches `trigger_statuses` (e.g. 403/429 for SubHD, 403 for R3Sub).
/// Resets back to direct if the proxy itself encounters transport errors.
pub async fn get_with_site_proxy_failover(
    direct_http: &Client,
    site_key: &str,
    proxy_url: &str,
    url: &str,
    referer: Option<&str>,
    cookie_header: Option<&str>,
    trigger_statuses: &[u16],
    timeout_secs: u64,
    max_bytes: usize,
) -> AppResult<(u16, Vec<u8>)> {
    let send_once = |client: &Client| {
        let mut req = client
            .get(url)
            .timeout(Duration::from_secs(timeout_secs))
            .header(reqwest::header::USER_AGENT, BROWSER_UA);
        if let Some(r) = referer {
            req = req.header(reqwest::header::REFERER, r);
        }
        if let Some(c) = cookie_header {
            if !c.trim().is_empty() {
                req = req.header(reqwest::header::COOKIE, c);
            }
        }
        req.send()
    };

    if site_using_proxy(site_key) {
        if let Some(proxy_client) = build_proxy_client(proxy_url, timeout_secs) {
            match send_once(&proxy_client).await {
                Ok(resp) => {
                    let st = resp.status().as_u16();
                    let body = read_bounded_response(resp, max_bytes).await?;
                    return Ok((st, body));
                }
                Err(e) => {
                    tracing::warn!(site = site_key, error = %e, "dedicated proxy transport failed; resetting to direct");
                    set_site_using_proxy(site_key, false);
                }
            }
        }
    }

    let resp = send_once(direct_http).await?;
    let status = resp.status().as_u16();
    if trigger_statuses.contains(&status) && !proxy_url.trim().is_empty() {
        if let Some(proxy_client) = build_proxy_client(proxy_url, timeout_secs) {
            tracing::info!(
                site = site_key,
                status,
                "direct access challenged/rate-limited; switching site session to dedicated proxy"
            );
            set_site_using_proxy(site_key, true);
            match send_once(&proxy_client).await {
                Ok(p_resp) => {
                    let p_st = p_resp.status().as_u16();
                    let body = read_bounded_response(p_resp, max_bytes).await?;
                    return Ok((p_st, body));
                }
                Err(e) => {
                    set_site_using_proxy(site_key, false);
                    return Err(e.into());
                }
            }
        }
    }
    let body = read_bounded_response(resp, max_bytes).await?;
    Ok((status, body))
}

// ---------------------------------------------------------------------------
// 2. Content-Level Chinese Script Evidence (Ported from Bazarr subhd.py)
// ---------------------------------------------------------------------------

const SIMPLIFIED_FEATURES: &str = "这们说让过还听觉语汉爱给经实应无总进远边动场务员证师纸电气车马龙长万东风飞兴亲欢标转际续虽数级话备达带当读断队尔儿够广记讲紧举离连领买卖难请认声头条铁网选样业义阴阳鱼园运乐办变别宾补冲传单岛敌顶该个赶归观号获济检将节尽绝军灵刘罗满梦鸟宁齐桥轻区确热萨杀伤设术双岁孙随谈团显写谢寻严银优战张赵质众专装资组";
const TRADITIONAL_FEATURES: &str = "這們說讓過還聽覺語漢愛給經實應無總進遠邊動場務員證師紙電氣車馬龍長萬東風飛興親歡標轉際續雖數級話備達帶當讀斷隊爾兒夠廣記講緊舉離連領買賣難請認聲頭條鐵網選樣業義陰陽魚園運樂辦變別賓補沖傳單島敵頂該個趕歸觀號獲濟檢將節盡絕軍靈劉羅滿夢鳥寧齊橋輕區確熱薩殺傷設術雙歲孫隨談團顯寫謝尋嚴銀優戰張趙質眾專裝資組";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChineseScriptEvidence {
    Simplified,
    Traditional,
    Mixed,
    Unknown,
}

/// Inspects actual subtitle dialogue characters to distinguish Simplified vs Traditional Chinese.
pub fn detect_chinese_script_evidence(text: &str) -> (ChineseScriptEvidence, bool) {
    let mut han_count = 0usize;
    let mut simp_hits = 0usize;
    let mut trad_hits = 0usize;
    let mut simp_distinct = HashSet::new();
    let mut trad_distinct = HashSet::new();

    for ch in text.chars() {
        if ('\u{3400}'..='\u{9FFF}').contains(&ch) {
            han_count += 1;
            if SIMPLIFIED_FEATURES.contains(ch) {
                simp_hits += 1;
                simp_distinct.insert(ch);
            }
            if TRADITIONAL_FEATURES.contains(ch) {
                trad_hits += 1;
                trad_distinct.insert(ch);
            }
        }
    }

    let total = simp_hits + trad_hits;
    let script = if simp_hits >= 3
        && simp_distinct.len() >= 2
        && (simp_hits as f64) >= (total as f64) * 0.9
    {
        ChineseScriptEvidence::Simplified
    } else if trad_hits >= 3
        && trad_distinct.len() >= 2
        && (trad_hits as f64) >= (total as f64) * 0.9
    {
        ChineseScriptEvidence::Traditional
    } else if simp_hits >= 3
        && simp_distinct.len() >= 2
        && trad_hits >= 3
        && trad_distinct.len() >= 2
    {
        ChineseScriptEvidence::Mixed
    } else {
        ChineseScriptEvidence::Unknown
    };
    (script, han_count > 0)
}

// ---------------------------------------------------------------------------
// 3. SubHD Provider (Mirrors + Domain-Scoped Cookies + WeChat Notice Flow)
// ---------------------------------------------------------------------------

const SUBHD_BASE: &str = "https://subhd.me";
const SUBHD_MIRRORS: &[&str] = &[
    "https://subhd.me",
    "https://subhd.one",
    "https://subhd.top",
    "https://subhd.cc",
];
const SUBHD_TRUSTED_DOWNLOAD_SUFFIXES: &[&str] = &[".subhd.me", ".subhd.tv", ".subhd.com"];

fn subhd_last_notice() -> &'static Mutex<Option<Instant>> {
    static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(None))
}

fn subhd_cookie_file_path(settings: &SubtitleSettings, default_cache_dir: &Path) -> PathBuf {
    let base = if settings.subhd_cookie_dir.trim().is_empty() {
        default_cache_dir.join("subhd-session")
    } else {
        PathBuf::from(settings.subhd_cookie_dir.trim())
    };
    base.join("subhd.me.cookies.txt")
}

/// Loads persisted SubHD cookies (supports both Netscape `cookies.txt` and `k=v; k2=v2` header lines).
/// Cookies are ONLY ever attached to `subhd.me` requests and never leaked to archive CDN hosts.
pub fn load_subhd_cookie_header(settings: &SubtitleSettings, default_cache_dir: &Path) -> Option<String> {
    let path = subhd_cookie_file_path(settings, default_cache_dir);
    let raw = std::fs::read_to_string(&path).ok()?;
    let mut pairs: Vec<String> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('\t').collect();
        if cols.len() >= 7 {
            let domain = cols[0].to_ascii_lowercase();
            if domain.contains("subhd.me") {
                pairs.push(format!("{}={}", cols[5].trim(), cols[6].trim()));
            }
        } else if trimmed.contains('=') {
            pairs.push(trimmed.to_string());
        }
    }
    if pairs.is_empty() {
        None
    } else {
        Some(pairs.join("; "))
    }
}

pub fn save_subhd_cookie_header(
    settings: &SubtitleSettings,
    default_cache_dir: &Path,
    cookie_text: &str,
) -> AppResult<PathBuf> {
    let path = subhd_cookie_file_path(settings, default_cache_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, cookie_text.trim().as_bytes())?;
    Ok(path)
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SubhdSessionStatus {
    pub has_cookie_file: bool,
    pub cookie_path: String,
    pub using_proxy: bool,
    pub wechat2tg_verify_url: String,
}

pub fn get_subhd_session_status(
    settings: &SubtitleSettings,
    default_cache_dir: &Path,
) -> SubhdSessionStatus {
    let path = subhd_cookie_file_path(settings, default_cache_dir);
    SubhdSessionStatus {
        has_cookie_file: load_subhd_cookie_header(settings, default_cache_dir).is_some(),
        cookie_path: path.display().to_string(),
        using_proxy: site_using_proxy("subhd"),
        wechat2tg_verify_url: settings.subhd_wechat2tg_verify_url.clone(),
    }
}

async fn maybe_notify_subhd_wechat(
    http: &Client,
    settings: &SubtitleSettings,
    subtitle_id: &str,
    code_hint: Option<&str>,
) {
    let notice_url = settings.subhd_notice_url.trim();
    let tg_cfg = crate::engine::translation_quality::cached_notification_settings();
    let tg_enabled = tg_cfg.telegram_enabled
        && tg_cfg.notify_on_subhd_verify
        && !tg_cfg.telegram_bot_token.trim().is_empty()
        && !tg_cfg.telegram_chat_id.trim().is_empty();
    if notice_url.is_empty() && !tg_enabled {
        return;
    }
    // Rate-limit operator alerts to once per 5 minutes (matching bazarr subhd-session.py)
    if let Ok(mut guard) = subhd_last_notice().lock() {
        if let Some(prev) = *guard {
            if prev.elapsed() < Duration::from_secs(300) {
                return;
            }
        }
        *guard = Some(Instant::now());
    }
    let msg = format!(
        "SubHD 下载需要微信验证码确认（字幕 ID：{subtitle_id}{}）{}",
        code_hint.map(|c| format!("，验证码：{c}")).unwrap_or_default(),
        if settings.subhd_wechat2tg_verify_url.trim().is_empty() {
            String::new()
        } else {
            format!("\n验证入口：{}", settings.subhd_wechat2tg_verify_url.trim())
        }
    );
    if tg_enabled {
        crate::engine::translation_quality::notify_telegram_event(
            &tg_cfg,
            crate::engine::translation_quality::TelegramEventKind::SubhdVerify,
            &format!("SubHD #{subtitle_id}"),
            &msg,
        )
        .await;
    }
    if notice_url.is_empty() {
        return;
    }
    let mut req = http
        .post(notice_url)
        .timeout(Duration::from_secs(12))
        .json(&json!({
            "provider": "subhd",
            "subtitle_id": subtitle_id,
            "code": code_hint.unwrap_or(""),
            "message": msg,
        }));
    if !settings.subhd_notice_key.trim().is_empty() {
        req = req.bearer_auth(settings.subhd_notice_key.trim());
    }
    if let Err(e) = req.send().await {
        tracing::warn!(error = %e, "SubHD WeChat verification operator notification failed");
    }
}

fn re_subhd_result_link() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<a[^>]+href=["'](?:https?://[^/"']+)?/a/([A-Za-z0-9]{2,40})["'][^>]*>(.*?)</a>"#)
            .unwrap()
    })
}

fn re_html_tags_strip() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<[^>]+>").unwrap())
}

pub fn parse_subhd_search_html(html: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for caps in re_subhd_result_link().captures_iter(html) {
        let sid = caps[1].trim().to_string();
        if !seen.insert(sid.clone()) {
            continue;
        }
        let raw_label = re_html_tags_strip().replace_all(&caps[2], " ");
        let clean = raw_label
            .replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&nbsp;", " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if clean.len() >= 2 {
            out.push((sid, clean));
        }
        if out.len() >= 30 {
            break;
        }
    }
    out
}

pub struct SubhdProvider {
    http: Client,
    settings: SubtitleSettings,
    cache_dir: PathBuf,
}

impl SubhdProvider {
    pub fn new(http: Client, settings: SubtitleSettings, cache_dir: PathBuf) -> Self {
        Self {
            http,
            settings,
            cache_dir,
        }
    }

    fn build_queries(query: &SubtitleSearchQuery) -> Vec<String> {
        let mut out = Vec::new();
        for t in query.chinese_first_titles().into_iter().take(4) {
            let has_cjk = t.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
            if let (Some(s), Some(e)) = (query.season, query.episode) {
                out.push(format!("{t} S{s:02}E{e:02}"));
                if has_cjk && s >= 2 {
                    if let Some(cn_s) = chinese_season_label(s) {
                        out.push(format!("{t} {cn_s} 第{e:02}集"));
                        out.push(format!("{t} {cn_s}"));
                    }
                }
                out.push(format!("{t} S{s:02}"));
            } else if let Some(s) = query.season {
                if has_cjk && s >= 2 {
                    if let Some(cn_s) = chinese_season_label(s) {
                        out.push(format!("{t} {cn_s}"));
                    }
                }
                out.push(format!("{t} S{s:02}"));
            }
            out.push(t.to_string());
        }
        let mut dedup = Vec::new();
        for q in out {
            if !dedup.iter().any(|x: &String| x.eq_ignore_ascii_case(&q)) {
                dedup.push(q);
            }
        }
        dedup.truncate(8);
        dedup
    }

    fn active_http_client(&self) -> Client {
        if site_using_proxy("subhd") {
            if let Some(pc) = build_proxy_client(&self.settings.subhd_proxy_url, 30) {
                return pc;
            }
        }
        self.http.clone()
    }
}

#[async_trait]
impl SubtitleProvider for SubhdProvider {
    fn name(&self) -> &'static str {
        "subhd"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        if !self.settings.subhd_enabled || query.is_english_only() {
            return Ok(Vec::new());
        }
        let queries = Self::build_queries(query);
        let mut results = Vec::new();
        let mut seen = HashSet::new();

        for q in queries {
            let encoded = urlencoding_encode(&q);
            for host in SUBHD_MIRRORS {
                let search_url = format!("{host}/search/{encoded}");
                match get_with_site_proxy_failover(
                    &self.http,
                    "subhd",
                    &self.settings.subhd_proxy_url,
                    &search_url,
                    Some(host),
                    None,
                    &[403, 429],
                    15,
                    2 * 1024 * 1024,
                )
                .await
                {
                    Ok((200, body)) => {
                        let html = String::from_utf8_lossy(&body);
                        let parsed = parse_subhd_search_html(&html);
                        for (sid, label) in parsed {
                            if !seen.insert(sid.clone()) {
                                continue;
                            }
                            let rel = query.best_title_relevance(&label);
                            if rel <= 0 && query.season.is_none() {
                                continue;
                            }
                            let lower = label.to_ascii_lowercase();
                            let lang = if lower.contains("繁") || lower.contains("cht") || lower.contains("tc") {
                                "zh-Hant"
                            } else {
                                "zh-Hans"
                            };
                            let bilingual_bonus = if lower.contains("双语")
                                || lower.contains("雙語")
                                || lower.contains("中英")
                                || lower.contains("简英")
                                || lower.contains("bilingual")
                            {
                                12
                            } else {
                                0
                            };
                            let score = (62 + rel / 4 + bilingual_bonus).clamp(20, 98);
                            results.push(SubtitleCandidate {
                                id: sid.clone(),
                                provider: "subhd".to_string(),
                                language: lang.to_string(),
                                filename: label,
                                download_url: format!("{host}/a/{sid}"),
                                score,
                                rejected: false,
                                rejection_reason: None,
                                rejection_source: None,
                            });
                        }
                        if !results.is_empty() {
                            results.sort_by(|a, b| b.score.cmp(&a.score));
                            return Ok(results);
                        }
                        // Valid empty search page on one mirror -> move to next query rather than hitting every mirror
                        break;
                    }
                    Ok(_) | Err(_) => continue,
                }
            }
        }

        results.sort_by(|a, b| b.score.cmp(&a.score));
        Ok(results)
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        let sid = candidate.id.trim();
        if sid.is_empty() || !sid.chars().all(|c| c.is_ascii_alphanumeric()) || sid.len() > 40 {
            return Err(AppError::BadRequest(format!("非法 SubHD 字幕 ID：{sid}")));
        }

        let cookie_opt = load_subhd_cookie_header(&self.settings, &self.cache_dir);
        let host = if cookie_opt.is_some() {
            SUBHD_BASE.to_string()
        } else {
            Url::parse(&candidate.download_url)
                .ok()
                .and_then(|u| Some(format!("{}://{}", u.scheme(), u.host_str()?)))
                .filter(|h| SUBHD_MIRRORS.contains(&h.as_str()))
                .unwrap_or_else(|| SUBHD_BASE.to_string())
        };

        let detail_url = format!("{host}/a/{sid}");
        let down_page_url = format!("{host}/down/{sid}");
        let mut session_cookies = cookie_opt.unwrap_or_default();
        let client = self.active_http_client();

        // Step 1: POST /api/sub/prepare-download
        let mut prep_req = client
            .post(format!("{host}/api/sub/prepare-download"))
            .timeout(Duration::from_secs(20))
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .header(reqwest::header::REFERER, &detail_url)
            .header("X-Requested-With", "XMLHttpRequest")
            .header(reqwest::header::ORIGIN, &host)
            .json(&json!({ "sid": sid }));
        if !session_cookies.is_empty() {
            prep_req = prep_req.header(reqwest::header::COOKIE, &session_cookies);
        }
        let prep_resp = prep_req.send().await?;
        let prep_status = prep_resp.status().as_u16();
        if matches!(prep_status, 403 | 429) && !self.settings.subhd_proxy_url.trim().is_empty() {
            set_site_using_proxy("subhd", true);
        }
        for val in prep_resp.headers().get_all(reqwest::header::SET_COOKIE) {
            if let Ok(s) = val.to_str() {
                if let Some(pair) = s.split(';').next() {
                    if !session_cookies.is_empty() {
                        session_cookies.push_str("; ");
                    }
                    session_cookies.push_str(pair.trim());
                }
            }
        }
        let prep_body = read_bounded_response(prep_resp, 1024 * 1024).await?;
        let prep_json: Value = serde_json::from_slice(&prep_body).unwrap_or(Value::Null);
        if !prep_json.get("success").and_then(Value::as_bool).unwrap_or(false) {
            return Err(AppError::Upstream(format!(
                "SubHD prepare-download 失败（HTTP {prep_status}）"
            )));
        }

        // Step 2: GET /down/{sid}
        let mut page_req = client
            .get(&down_page_url)
            .timeout(Duration::from_secs(20))
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .header(reqwest::header::REFERER, &detail_url);
        if !session_cookies.is_empty() {
            page_req = page_req.header(reqwest::header::COOKIE, &session_cookies);
        }
        let page_resp = page_req.send().await?;
        for val in page_resp.headers().get_all(reqwest::header::SET_COOKIE) {
            if let Ok(s) = val.to_str() {
                if let Some(pair) = s.split(';').next() {
                    if !session_cookies.is_empty() {
                        session_cookies.push_str("; ");
                    }
                    session_cookies.push_str(pair.trim());
                }
            }
        }
        let _ = read_bounded_response(page_resp, 2 * 1024 * 1024).await;

        // Step 3: POST /api/sub/down
        let mut down_req = client
            .post(format!("{host}/api/sub/down"))
            .timeout(Duration::from_secs(20))
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .header(reqwest::header::REFERER, &down_page_url)
            .header("X-Requested-With", "XMLHttpRequest")
            .header(reqwest::header::ORIGIN, &host)
            .json(&json!({ "sid": sid }));
        if !session_cookies.is_empty() {
            down_req = down_req.header(reqwest::header::COOKIE, &session_cookies);
        }
        let down_resp = down_req.send().await?;
        let down_status = down_resp.status().as_u16();
        let down_body = read_bounded_response(down_resp, 1024 * 1024).await?;
        let down_json: Value = serde_json::from_slice(&down_body).unwrap_or(Value::Null);

        if down_json
            .get("wechatRequired")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || String::from_utf8_lossy(&down_body).contains("微信")
        {
            let code_hint = down_json.get("code").and_then(Value::as_str);
            maybe_notify_subhd_wechat(&self.http, &self.settings, sid, code_hint).await;
            let verify_hint = if !self.settings.subhd_wechat2tg_verify_url.trim().is_empty() {
                format!(
                    "；可前往 {} 完成验证后重试",
                    self.settings.subhd_wechat2tg_verify_url.trim()
                )
            } else {
                "；请在设置中导入已验证的 SubHD Cookie 会话后重试".to_string()
            };
            return Err(AppError::Upstream(format!(
                "SubHD 需要微信验证码验证（字幕 ID：{sid}）{verify_hint}"
            )));
        }

        if matches!(down_status, 403 | 429) {
            return Err(AppError::Upstream(format!(
                "SubHD 下载接口触发访问校验（HTTP {down_status}），请在设置导入已通过验证的 SubHD Cookie 或改用其他字幕源"
            )));
        }

        let dl_url = down_json
            .get("url")
            .and_then(Value::as_str)
            .filter(|_| down_json.get("success").and_then(Value::as_bool).unwrap_or(false))
            .ok_or_else(|| AppError::Upstream("SubHD 未返回有效下载地址".into()))?;

        // Strict host allowlist check & NEVER send subhd.me cookies to the archive download host
        let validated = validate_safe_http_url(dl_url, Some(SUBHD_TRUSTED_DOWNLOAD_SUFFIXES))?;
        let (st, payload) = get_with_site_proxy_failover(
            &self.http,
            "subhd",
            &self.settings.subhd_proxy_url,
            validated.as_str(),
            None,
            None,
            &[403, 429],
            60,
            MAX_DOWNLOAD_BYTES,
        )
        .await?;
        if !(200..300).contains(&st) {
            return Err(AppError::Upstream(format!(
                "SubHD 压缩包下载失败（HTTP {st}）"
            )));
        }
        Ok(payload)
    }
}

// ---------------------------------------------------------------------------
// 4. Assrt Provider (Pacing + Punctuation Sanitization + Anime pack_season + Cache)
// ---------------------------------------------------------------------------

fn assrt_last_req() -> &'static tokio::sync::Mutex<Option<Instant>> {
    static LOCK: OnceLock<tokio::sync::Mutex<Option<Instant>>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(None))
}

fn assrt_search_cache() -> &'static Mutex<HashMap<String, (Instant, Value)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, Value)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Sanitizes punctuation that triggers Assrt's `30002 search engine is unavailable` error.
pub fn assrt_sanitize_query(raw: &str) -> String {
    raw.chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Detects whole-season pack season number (e.g. `Foo! 2 [Ma10p]` -> 2, `第三季` -> 3, `1+2` -> None).
pub fn assrt_pack_season(name: &str) -> Option<i32> {
    static RE_BRACKETS: OnceLock<Regex> = OnceLock::new();
    static RE_MULTI: OnceLock<Regex> = OnceLock::new();
    static RE_S: OnceLock<Regex> = OnceLock::new();
    static RE_CN: OnceLock<Regex> = OnceLock::new();
    static RE_TAIL: OnceLock<Regex> = OnceLock::new();

    let stripped = RE_BRACKETS
        .get_or_init(|| Regex::new(r"\[[^\]]*\]|\([^)]*\)|【[^】]*】").unwrap())
        .replace_all(name, " ");
    let clean = stripped.trim();
    if RE_MULTI
        .get_or_init(|| Regex::new(r"\d\s*\+\s*\d").unwrap())
        .is_match(clean)
    {
        return None;
    }
    if let Some(c) = RE_S
        .get_or_init(|| Regex::new(r"(?i)(?:^|[^a-z])(?:S|Season\s*)0*(\d{1,2})(?:$|[^\da-z])").unwrap())
        .captures(clean)
    {
        return c[1].parse().ok();
    }
    if let Some(c) = RE_CN
        .get_or_init(|| Regex::new(r"第\s*([\d〇一二三四五六七八九]{1,2})\s*季").unwrap())
        .captures(clean)
    {
        let digits: String = c[1]
            .chars()
            .map(|ch| match ch {
                '〇' => '0',
                '一' => '1',
                '二' => '2',
                '三' => '3',
                '四' => '4',
                '五' => '5',
                '六' => '6',
                '七' => '7',
                '八' => '8',
                '九' => '9',
                other => other,
            })
            .collect();
        return digits.parse().ok();
    }
    if let Some(c) = RE_TAIL
        .get_or_init(|| Regex::new(r"[\s!?]0*(\d)$").unwrap())
        .captures(clean)
    {
        return c[1].parse().ok();
    }
    Some(1)
}

pub struct AssrtProvider {
    http: Client,
    token: String,
}

impl AssrtProvider {
    pub fn new(http: Client, token: String) -> Self {
        Self { http, token }
    }

    async fn pace_request() {
        // Assrt allows ~5 requests/min per account; pace globally across concurrent tasks
        let mut guard = assrt_last_req().lock().await;
        if let Some(prev) = *guard {
            let min_gap = Duration::from_secs(12);
            if prev.elapsed() < min_gap {
                tokio::time::sleep(min_gap - prev.elapsed()).await;
            }
        }
        *guard = Some(Instant::now());
    }

    async fn fetch_search_json(&self, q: &str) -> AppResult<Value> {
        let key = q.to_ascii_lowercase();
        if let Ok(guard) = assrt_search_cache().lock() {
            if let Some((ts, val)) = guard.get(&key) {
                if ts.elapsed() < Duration::from_secs(3600) {
                    return Ok(val.clone());
                }
            }
        }

        Self::pace_request().await;
        let resp = self
            .http
            .get("https://api.assrt.net/v1/sub/search")
            .timeout(Duration::from_secs(15))
            .query(&[("token", self.token.as_str()), ("q", q), ("cnt", "15")])
            .send()
            .await?;
        let bytes = read_bounded_response(resp, 4 * 1024 * 1024).await?;
        let val: Value = serde_json::from_slice(&bytes)?;
        if val.get("status").and_then(Value::as_i64).unwrap_or(-1) != 0 {
            let msg = val
                .get("errmsg")
                .and_then(Value::as_str)
                .unwrap_or("unknown assrt error");
            return Err(AppError::Upstream(format!("Assrt 搜索错误：{msg}")));
        }
        if let Ok(mut guard) = assrt_search_cache().lock() {
            guard.insert(key, (Instant::now(), val.clone()));
        }
        Ok(val)
    }
}

#[async_trait]
impl SubtitleProvider for AssrtProvider {
    fn name(&self) -> &'static str {
        "assrt"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        if self.token.trim().is_empty() || query.is_english_only() {
            return Ok(Vec::new());
        }

        let mut queries = Vec::new();
        for t in query.chinese_first_titles().into_iter().take(2) {
            let clean = assrt_sanitize_query(t);
            if clean.is_empty() {
                continue;
            }
            let has_cjk = clean.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
            if let (Some(s), Some(e)) = (query.season, query.episode) {
                queries.push(format!("{clean} S{s:02}E{e:02}"));
                if has_cjk && s >= 2 {
                    if let Some(cn_s) = chinese_season_label(s) {
                        queries.push(format!("{clean} {cn_s}"));
                    }
                }
            } else if let Some(s) = query.season {
                if has_cjk && s >= 2 {
                    if let Some(cn_s) = chinese_season_label(s) {
                        queries.push(format!("{clean} {cn_s}"));
                    }
                }
            }
            // Bare-title fallback captures anime season packs cleanly
            if !queries.iter().any(|x| x.eq_ignore_ascii_case(&clean)) {
                queries.push(clean);
            }
        }
        queries.truncate(5);

        let mut results = Vec::new();
        let mut seen = HashSet::new();

        for q in queries {
            let Ok(val) = self.fetch_search_json(&q).await else {
                continue;
            };
            let Some(subs) = val
                .get("sub")
                .and_then(|s| s.get("subs"))
                .and_then(Value::as_array)
            else {
                continue;
            };

            for item in subs {
                let Some(id) = item.get("id").and_then(Value::as_i64) else {
                    continue;
                };
                if !seen.insert(id) {
                    continue;
                }
                let raw_name = item
                    .get("videoname")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty() && *s != "不知道")
                    .or_else(|| item.get("native_name").and_then(Value::as_str))
                    .unwrap_or("subtitle");

                // Season pack filter when searching a specific season
                if let Some(target_s) = query.season {
                    if let Some(ps) = assrt_pack_season(raw_name) {
                        if ps != target_s && parse_episode_key_from_filename(raw_name).0 != Some(target_s) {
                            continue;
                        }
                    }
                }

                let rel = query.best_title_relevance(raw_name);
                let lang_desc = item
                    .get("lang")
                    .and_then(|l| l.get("desc"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let lang = if lang_desc.contains("繁") && !lang_desc.contains("简") {
                    "zh-Hant"
                } else {
                    "zh-Hans"
                };
                let bilingual = lang_desc.contains("双语") || lang_desc.contains("英");
                let score = (68 + rel / 4 + if bilingual { 12 } else { 0 }).clamp(25, 97);

                results.push(SubtitleCandidate {
                    id: id.to_string(),
                    provider: "assrt".to_string(),
                    language: lang.to_string(),
                    filename: raw_name.to_string(),
                    download_url: format!("https://api.assrt.net/v1/sub/detail?id={id}"),
                    score,
                    rejected: false,
                    rejection_reason: None,
                    rejection_source: None,
                });
            }
            if results.iter().filter(|c| c.score >= 82).count() >= 3 {
                break;
            }
        }

        results.sort_by(|a, b| b.score.cmp(&a.score));
        Ok(results)
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        if self.token.trim().is_empty() {
            return Err(AppError::BadRequest("未配置 Assrt Token".into()));
        }
        Self::pace_request().await;
        let resp = self
            .http
            .get("https://api.assrt.net/v1/sub/detail")
            .timeout(Duration::from_secs(15))
            .query(&[("token", self.token.as_str()), ("id", candidate.id.as_str())])
            .send()
            .await?;
        let bytes = read_bounded_response(resp, 4 * 1024 * 1024).await?;
        let val: Value = serde_json::from_slice(&bytes)?;
        let dl_url = val
            .get("sub")
            .and_then(|s| s.get("subs"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|s| s.get("url"))
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Upstream("Assrt 详情页未返回下载链接".into()))?;

        let safe = validate_safe_http_url(dl_url, None)?;
        let file_resp = self
            .http
            .get(safe)
            .timeout(Duration::from_secs(45))
            .send()
            .await?;
        if !file_resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "Assrt 下载字幕失败（HTTP {}）",
                file_resp.status()
            )));
        }
        read_bounded_response(file_resp, MAX_DOWNLOAD_BYTES).await
    }
}

// ---------------------------------------------------------------------------
// 5. Zimuku Provider (Search + Detail + Bounded Download)
// ---------------------------------------------------------------------------

const ZIMUKU_BASE: &str = "https://zimuku.org";

fn re_zimuku_detail() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<a[^>]+href=["'](/detail/\d+\.html)["'][^>]*title=["']([^"']+)["']"#)
            .unwrap()
    })
}

fn re_zimuku_dld() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?i)href=["']((?:https?://[^"']+)?/dld/[^"']+)["']"#).unwrap())
}

pub struct ZimukuProvider {
    http: Client,
    enabled: bool,
}

impl ZimukuProvider {
    pub fn new(http: Client, enabled: bool) -> Self {
        Self { http, enabled }
    }
}

#[async_trait]
impl SubtitleProvider for ZimukuProvider {
    fn name(&self) -> &'static str {
        "zimuku"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        if !self.enabled || query.is_english_only() {
            return Ok(Vec::new());
        }
        let mut results = Vec::new();
        let mut seen = HashSet::new();

        let mut search_terms: Vec<String> = Vec::new();
        for title in query.chinese_first_titles().into_iter().take(2) {
            let has_cjk = title.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
            if let (Some(s), Some(e)) = (query.season, query.episode) {
                search_terms.push(format!("{title} S{s:02}E{e:02}"));
                if has_cjk && s >= 2 {
                    if let Some(cn_s) = chinese_season_label(s) {
                        search_terms.push(format!("{title} {cn_s}"));
                    }
                }
            } else if let Some(s) = query.season {
                if has_cjk && s >= 2 {
                    if let Some(cn_s) = chinese_season_label(s) {
                        search_terms.push(format!("{title} {cn_s}"));
                    }
                }
            }
            if !search_terms.iter().any(|x| x.eq_ignore_ascii_case(title)) {
                search_terms.push(title.to_string());
            }
        }
        search_terms.truncate(4);

        for q_term in search_terms {
            let encoded = urlencoding_encode(&q_term);
            let url = format!("{ZIMUKU_BASE}/search?q={encoded}");
            let Ok(resp) = self
                .http
                .get(&url)
                .timeout(Duration::from_secs(15))
                .header(reqwest::header::USER_AGENT, BROWSER_UA)
                .send()
                .await
            else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(body) = read_bounded_response(resp, 4 * 1024 * 1024).await else {
                continue;
            };
            let html = String::from_utf8_lossy(&body);

            for caps in re_zimuku_detail().captures_iter(&html) {
                let path = caps[1].to_string();
                let name = caps[2].trim().to_string();
                if !seen.insert(path.clone()) || name.is_empty() {
                    continue;
                }
                let rel = query.best_title_relevance(&name);
                let lower = name.to_ascii_lowercase();
                let lang = if lower.contains("繁") || lower.contains("cht") {
                    "zh-Hant"
                } else {
                    "zh-Hans"
                };
                let (cand_s, cand_e) = parse_episode_key_from_filename(&name);
                let ep_bonus = match (query.episode, cand_e) {
                    (Some(want_e), Some(got_e)) if want_e == got_e => 18,
                    (Some(_), Some(_)) => -24,
                    _ => 0,
                };
                let season_bonus = match (query.season, cand_s) {
                    (Some(want_s), Some(got_s)) if want_s == got_s => 6,
                    (Some(_), Some(_)) => -18,
                    _ => 0,
                };
                let score = (60 + rel / 4
                    + ep_bonus
                    + season_bonus
                    + if lower.contains("双语") || lower.contains("中英") { 12 } else { 0 })
                .clamp(15, 98);
                results.push(SubtitleCandidate {
                    id: path.clone(),
                    provider: "zimuku".to_string(),
                    language: lang.to_string(),
                    filename: name,
                    download_url: format!("{ZIMUKU_BASE}{path}"),
                    score,
                    rejected: false,
                    rejection_reason: None,
                    rejection_source: None,
                });
                if results.len() >= 20 {
                    break;
                }
            }
            if results.iter().filter(|c| c.score >= 82).count() >= 3 {
                break;
            }
        }
        results.sort_by(|a, b| b.score.cmp(&a.score));
        Ok(results)
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        let safe_detail = validate_safe_http_url(&candidate.download_url, None)?;
        let resp = self
            .http
            .get(safe_detail.clone())
            .timeout(Duration::from_secs(15))
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .send()
            .await?;
        let detail_bytes = read_bounded_response(resp, 2 * 1024 * 1024).await?;
        let detail_html = String::from_utf8_lossy(&detail_bytes);
        let dld_href = re_zimuku_dld()
            .captures(&detail_html)
            .map(|c| c[1].to_string())
            .ok_or_else(|| AppError::Upstream("Zimuku 详情页未找到下载链接（可能触发站点验证）".into()))?;
        let dld_url = if dld_href.starts_with("http") {
            dld_href
        } else {
            format!("{ZIMUKU_BASE}{dld_href}")
        };
        let safe_dld = validate_safe_http_url(&dld_url, None)?;
        let dl_resp = self
            .http
            .get(safe_dld)
            .timeout(Duration::from_secs(40))
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .header(reqwest::header::REFERER, safe_detail.as_str())
            .send()
            .await?;
        if !dl_resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "Zimuku 字幕下载失败（HTTP {}）",
                dl_resp.status()
            )));
        }
        read_bounded_response(dl_resp, MAX_DOWNLOAD_BYTES).await
    }
}

// ---------------------------------------------------------------------------
// 6. SubtitleCat Provider (Human Uploads Only — Never Machine-Translated)
// ---------------------------------------------------------------------------

const SUBTITLECAT_BASE: &str = "https://www.subtitlecat.com";

fn re_subcat_row() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<a[^>]+href=["'](/?subs/[^"']+\.html)["'][^>]*>([^<]+)</a>\s*(?:\(translated from ([^)]+)\))?"#)
            .unwrap()
    })
}

fn re_subcat_dl() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)href=["'](/?subs/[^"']+\.srt)["']"#).unwrap()
    })
}

pub struct SubtitleCatProvider {
    http: Client,
    enabled: bool,
}

impl SubtitleCatProvider {
    pub fn new(http: Client, enabled: bool) -> Self {
        Self { http, enabled }
    }
}

#[async_trait]
impl SubtitleProvider for SubtitleCatProvider {
    fn name(&self) -> &'static str {
        "subtitlecat"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        if !self.enabled {
            return Ok(Vec::new());
        }
        let want_en = query.is_english_only();
        let mut results = Vec::new();
        let mut seen = HashSet::new();

        let mut queries: Vec<String> = Vec::new();
        for title in query.english_titles().into_iter().take(2) {
            if let (Some(s), Some(e)) = (query.season, query.episode) {
                queries.push(format!("{title} S{s:02}E{e:02}"));
                queries.push(format!("{title} {e:02}"));
            } else if let Some(e) = query.episode {
                queries.push(format!("{title} {e:02}"));
            }
            queries.push(title.to_string());
        }
        let mut dedup_queries = Vec::new();
        for q in queries {
            if !dedup_queries.iter().any(|x: &String| x.eq_ignore_ascii_case(&q)) {
                dedup_queries.push(q);
            }
        }
        dedup_queries.truncate(4);

        for q_str in dedup_queries {
            let url = format!("{SUBTITLECAT_BASE}/index.php?search={}", urlencoding_encode(&q_str));
            let Ok(resp) = self
                .http
                .get(&url)
                .timeout(Duration::from_secs(12))
                .header(reqwest::header::USER_AGENT, BROWSER_UA)
                .send()
                .await
            else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(body) = read_bounded_response(resp, 2 * 1024 * 1024).await else {
                continue;
            };
            let html = String::from_utf8_lossy(&body);

            // Inspect up to 5 detail pages where the original uploaded language matches our target
            let mut detail_checked = 0usize;
            for caps in re_subcat_row().captures_iter(&html) {
                let raw_path = caps[1].trim();
                let page_path = if raw_path.starts_with('/') {
                    raw_path.to_string()
                } else {
                    format!("/{raw_path}")
                };
                let rel_name = caps[2].trim().to_string();
                let src_lang = caps.get(3).map(|m| m.as_str().trim().to_ascii_lowercase());
                if !seen.insert(page_path.clone()) {
                    continue;
                }
                // Strictly human-uploaded only: source language MUST match desired language (skip machine translation!)
                let src_matches = match src_lang.as_deref() {
                    Some(l) if want_en => l.contains("english"),
                    Some(l) => l.contains("chinese"),
                    None => false,
                };
                if !src_matches {
                    continue;
                }
                let rel_score = query.best_title_relevance(&rel_name);
                if rel_score < 45 {
                    continue;
                }
                let mut ep_bonus = 0i32;
                if let Some(target_e) = query.episode {
                    let (parsed_s, parsed_e) = parse_episode_key_from_filename(&rel_name);
                    if let Some(pe) = parsed_e {
                        if pe != target_e {
                            continue;
                        }
                        ep_bonus += 12;
                    }
                    if let (Some(ts), Some(ps)) = (query.season, parsed_s) {
                        if ps == ts {
                            ep_bonus += 4;
                        }
                    }
                }
                detail_checked += 1;
                if detail_checked > 5 {
                    break;
                }

                let detail_url = format!("{SUBTITLECAT_BASE}{}", page_path.replace(' ', "%20"));
                let Ok(d_resp) = self
                    .http
                    .get(&detail_url)
                    .timeout(Duration::from_secs(10))
                    .header(reqwest::header::USER_AGENT, BROWSER_UA)
                    .send()
                    .await
                else {
                    continue;
                };
                let Ok(d_bytes) = read_bounded_response(d_resp, 1024 * 1024).await else {
                    continue;
                };
                let d_html = String::from_utf8_lossy(&d_bytes);
                let target_suffix = if want_en { "-en.srt" } else { "-zh" };
                for dl_cap in re_subcat_dl().captures_iter(&d_html) {
                    let raw_href = dl_cap[1].trim();
                    let norm_href = if raw_href.starts_with('/') {
                        raw_href.to_string()
                    } else {
                        format!("/{raw_href}")
                    };
                    let lower_href = norm_href.to_ascii_lowercase();
                    if lower_href.contains(target_suffix) || (!want_en && lower_href.ends_with("-orig.srt")) {
                        let lang = if want_en {
                            "en".to_string()
                        } else if lower_href.contains("tw") || lower_href.contains("hant") {
                            "zh-Hant".to_string()
                        } else {
                            "zh-Hans".to_string()
                        };
                        let encoded_href = norm_href.replace(' ', "%20");
                        results.push(SubtitleCandidate {
                            id: norm_href.clone(),
                            provider: "subtitlecat".to_string(),
                            language: lang,
                            filename: format!("{rel_name}.srt"),
                            download_url: format!("{SUBTITLECAT_BASE}{encoded_href}"),
                            score: (66 + rel_score / 4 + ep_bonus).clamp(30, 95),
                            rejected: false,
                            rejection_reason: None,
                            rejection_source: None,
                        });
                        break;
                    }
                }
            }
            if results.iter().filter(|c| c.score >= 82).count() >= 3 {
                break;
            }
        }
        results.sort_by(|a, b| b.score.cmp(&a.score));
        Ok(results)
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        let safe = validate_safe_http_url(&candidate.download_url, Some(&[".subtitlecat.com"]))?;
        let resp = self
            .http
            .get(safe)
            .timeout(Duration::from_secs(20))
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "SubtitleCat 下载失败（HTTP {}）",
                resp.status()
            )));
        }
        read_bounded_response(resp, MAX_ARCHIVE_MEMBER_BYTES).await
    }
}

// ---------------------------------------------------------------------------
// 7. LocalSibling Helper (Reuse External Subtitles from Same-Duration Encodes)
// ---------------------------------------------------------------------------

fn ffprobe_duration_secs(path: &Path) -> Option<f64> {
    let out = Command::new(crate::config::ffprobe_bin())
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|d| d.is_finite() && *d > 0.0)
}

/// Searches the parent directory of `target_video` for another local encode of the same episode/movie
/// whose duration matches within `±2.0s` and already has a non-LLM Chinese external subtitle.
pub fn find_local_sibling_chinese_subtitle(
    target_video: &Path,
    expected_ep: Option<(i32, i32)>,
) -> Option<PathBuf> {
    let dir = target_video.parent()?;
    let target_dur = ffprobe_duration_secs(target_video)?;
    let entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();

    for cand_vid in &entries {
        if cand_vid == target_video {
            continue;
        }
        let ext = cand_vid
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "mkv" | "mp4" | "avi" | "mov" | "m4v" | "ts" | "webm") {
            continue;
        }
        if let Some((want_s, want_e)) = expected_ep {
            let fname = cand_vid.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let (s, e) = parse_episode_key_from_filename(fname);
            if e != Some(want_e) || (s.is_some() && s != Some(want_s)) {
                continue;
            }
        }
        let Some(sib_dur) = ffprobe_duration_secs(cand_vid) else {
            continue;
        };
        if (sib_dur - target_dur).abs() > 2.0 {
            continue;
        }
        let Some(stem) = cand_vid.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let prefix = format!("{stem}.");
        for sub in &entries {
            let sname = sub.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !sname.starts_with(&prefix) {
                continue;
            }
            let lower = sname.to_ascii_lowercase();
            if lower.contains(".llm.") {
                continue;
            }
            let sext = sub
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(sext.as_str(), "ass" | "ssa" | "srt" | "vtt") {
                continue;
            }
            let lang = normalize_lang_tag(&lower);
            if lang.starts_with("zh") {
                return Some(sub.clone());
            }
        }
    }
    None
}

fn urlencoding_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push_str("%20"),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_ssrf_private_loopback_and_untrusted_hosts() {
        assert!(validate_safe_http_url("http://127.0.0.1:8080/secret", None).is_err());
        assert!(validate_safe_http_url("http://192.168.1.10/admin", None).is_err());
        assert!(validate_safe_http_url("http://169.254.169.254/latest/meta-data", None).is_err());
        assert!(validate_safe_http_url("http://localhost:6767/api", None).is_err());
        assert!(validate_safe_http_url("file:///etc/passwd", None).is_err());
        assert!(validate_safe_http_url(
            "https://evil.example.com/file.zip",
            Some(SUBHD_TRUSTED_DOWNLOAD_SUFFIXES)
        )
        .is_err());
        assert!(validate_safe_http_url(
            "https://dl.subhd.me/file.zip",
            Some(SUBHD_TRUSTED_DOWNLOAD_SUFFIXES)
        )
        .is_ok());
    }

    #[test]
    fn detects_simplified_vs_traditional_chinese_scripts() {
        let (s1, has1) = detect_chinese_script_evidence("我们应该给他们说说这个计划，别让队伍走远");
        assert!(has1);
        assert_eq!(s1, ChineseScriptEvidence::Simplified);

        let (s2, has2) = detect_chinese_script_evidence("我們應該給他們說說這個計劃，別讓隊伍走遠");
        assert!(has2);
        assert_eq!(s2, ChineseScriptEvidence::Traditional);
    }

    #[test]
    fn parses_assrt_pack_season_and_sanitizes_query() {
        assert_eq!(assrt_pack_season("KonoSuba! 2 [Ma10p_1080p]"), Some(2));
        assert_eq!(assrt_pack_season("[Group] 鬼灭之刃 第三季 [1080p]"), Some(3));
        assert_eq!(assrt_pack_season("Show 1+2+Movie"), None);
        assert_eq!(
            assrt_sanitize_query("KonoSuba – God’s blessing!! S02E03"),
            "KonoSuba God s blessing S02E03"
        );
    }

    #[test]
    fn parses_subhd_search_cards() {
        let html = r#"<div class="row"><a href="/a/AbC123">Frieren S01E01 简英双语 1080p</a></div>"#;
        let parsed = parse_subhd_search_html(html);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0, "AbC123");
        assert!(parsed[0].1.contains("简英双语"));
    }
}
