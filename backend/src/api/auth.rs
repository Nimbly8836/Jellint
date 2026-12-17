use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::api::AppState;
use crate::db::Database;
use crate::error::{AppError, AppResult};

pub const SESSION_COOKIE_NAME: &str = "jellint_session";
const SESSION_TTL_DAYS: i64 = 30;
const SESSION_TTL_SECS: i64 = SESSION_TTL_DAYS * 24 * 60 * 60;
const PBKDF2_ITERATIONS: u32 = 210_000;
const LOGIN_MAX_ATTEMPTS: usize = 8;
const LOGIN_WINDOW: Duration = Duration::from_secs(300);

static LOGIN_FAILURES: OnceLock<Mutex<HashMap<String, Vec<Instant>>>> = OnceLock::new();

#[derive(Debug, Serialize, ToSchema)]
pub struct AuthStatusResponse {
    pub setup_required: bool,
    pub authenticated: bool,
    pub username: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AuthCredentialsInput {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ChangePasswordInput {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuthActionResponse {
    pub ok: bool,
    pub username: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: i64,
    pub username: String,
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn hex_decode(input: &str) -> Option<Vec<u8>> {
    let trimmed = input.trim();
    if trimmed.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(trimmed.len() / 2);
    for chunk in trimmed.as_bytes().chunks(2) {
        let s = std::str::from_utf8(chunk).ok()?;
        let val = u8::from_str_radix(s, 16).ok()?;
        out.push(val);
    }
    Some(out)
}

fn sha256_hex(input: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input);
    hex_encode(&hasher.finalize())
}

fn random_bytes<const N: usize>() -> AppResult<[u8; N]> {
    let rng = SystemRandom::new();
    let mut buf = [0u8; N];
    rng.fill(&mut buf)
        .map_err(|_| AppError::Internal("system CSPRNG unavailable".into()))?;
    Ok(buf)
}

pub fn hash_password(password: &str) -> AppResult<String> {
    let salt: [u8; 16] = random_bytes()?;
    let mut derived = [0u8; 32];
    let iters = NonZeroU32::new(PBKDF2_ITERATIONS).expect("non-zero iterations");
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iters,
        &salt,
        password.as_bytes(),
        &mut derived,
    );
    Ok(format!(
        "pbkdf2_sha256${PBKDF2_ITERATIONS}${}${}",
        hex_encode(&salt),
        hex_encode(&derived)
    ))
}

pub fn verify_password(password: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 4 || parts[0] != "pbkdf2_sha256" {
        return false;
    }
    let Some(iters) = parts[1].parse::<u32>().ok().and_then(NonZeroU32::new) else {
        return false;
    };
    let Some(salt) = hex_decode(parts[2]) else {
        return false;
    };
    let Some(expected) = hex_decode(parts[3]) else {
        return false;
    };
    pbkdf2::verify(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iters,
        &salt,
        password.as_bytes(),
        &expected,
    )
    .is_ok()
}

fn validate_username(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.len() < 2 || trimmed.len() > 48 {
        return Err(AppError::BadRequest("用户名长度需在 2-48 个字符之间".into()));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '@'))
    {
        return Err(AppError::BadRequest(
            "用户名仅支持字母、数字以及 _ - . @".into(),
        ));
    }
    Ok(trimmed.to_string())
}

fn validate_password(raw: &str) -> AppResult<()> {
    if raw.len() < 6 {
        return Err(AppError::BadRequest("密码长度至少需要 6 位".into()));
    }
    if raw.len() > 256 {
        return Err(AppError::BadRequest("密码过长".into()));
    }
    Ok(())
}

fn check_login_rate_limit(key: &str) -> AppResult<()> {
    let map = LOGIN_FAILURES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    let entry = guard.entry(key.to_ascii_lowercase()).or_default();
    entry.retain(|ts| now.duration_since(*ts) < LOGIN_WINDOW);
    if entry.len() >= LOGIN_MAX_ATTEMPTS {
        return Err(AppError::TooManyRequests(
            "登录失败次数过多，请 5 分钟后再试".into(),
        ));
    }
    Ok(())
}

fn record_login_failure(key: &str) {
    let map = LOGIN_FAILURES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    let entry = guard.entry(key.to_ascii_lowercase()).or_default();
    entry.retain(|ts| now.duration_since(*ts) < LOGIN_WINDOW);
    entry.push(now);
}

fn clear_login_failures(key: &str) {
    let map = LOGIN_FAILURES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard.remove(&key.to_ascii_lowercase());
}

fn extract_session_token(headers: &HeaderMap) -> Option<String> {
    if let Some(auth) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(token) = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer ")) {
            let trimmed = token.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    for header in headers.get_all(COOKIE) {
        if let Ok(raw) = header.to_str() {
            for part in raw.split(';') {
                if let Some((k, v)) = part.trim().split_once('=') {
                    if k.trim() == SESSION_COOKIE_NAME {
                        let val = v.trim();
                        if !val.is_empty() {
                            return Some(val.to_string());
                        }
                    }
                }
            }
        }
    }
    None
}

fn is_https_request(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}

fn build_session_cookie(token: &str, secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={SESSION_TTL_SECS}{secure_attr}"
    )
}

fn build_clear_cookie(secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!("{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{secure_attr}")
}

async fn count_users(db: &Database) -> AppResult<i64> {
    let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM auth_users")
        .fetch_one(db.pool())
        .await?;
    Ok(count)
}

async fn create_session(db: &Database, user_id: i64) -> AppResult<String> {
    let raw: [u8; 32] = random_bytes()?;
    let token = hex_encode(&raw);
    let token_hash = sha256_hex(token.as_bytes());

    let _ = sqlx::query("DELETE FROM auth_sessions WHERE expires_at <= datetime('now')")
        .execute(db.pool())
        .await;

    sqlx::query(
        "INSERT INTO auth_sessions (token_hash, user_id, expires_at)
         VALUES (?, ?, datetime('now', ?))",
    )
    .bind(&token_hash)
    .bind(user_id)
    .bind(format!("+{SESSION_TTL_DAYS} days"))
    .execute(db.pool())
    .await?;

    Ok(token)
}

pub async fn resolve_session_user(db: &Database, headers: &HeaderMap) -> AppResult<Option<AuthUser>> {
    let Some(token) = extract_session_token(headers) else {
        return Ok(None);
    };
    let token_hash = sha256_hex(token.as_bytes());
    let row: Option<(i64, String)> = sqlx::query_as(
        "SELECT u.id, u.username
         FROM auth_sessions s
         INNER JOIN auth_users u ON u.id = s.user_id
         WHERE s.token_hash = ? AND s.expires_at > datetime('now')
         LIMIT 1",
    )
    .bind(&token_hash)
    .fetch_optional(db.pool())
    .await?;

    Ok(row.map(|(id, username)| AuthUser { id, username }))
}

/// Optional startup seed: if `JELLINT_AUTH_USERNAME` and `JELLINT_AUTH_PASSWORD` are set
/// and no users exist yet, automatically creates the initial admin account.
pub async fn ensure_env_bootstrap_user(db: &Database) {
    let Ok(raw_user) = std::env::var("JELLINT_AUTH_USERNAME") else {
        return;
    };
    let Ok(raw_pass) = std::env::var("JELLINT_AUTH_PASSWORD") else {
        return;
    };
    if raw_user.trim().is_empty() || raw_pass.is_empty() {
        return;
    }
    if count_users(db).await.unwrap_or(1) > 0 {
        return;
    }
    let Ok(username) = validate_username(&raw_user) else {
        tracing::warn!("JELLINT_AUTH_USERNAME invalid; skipping env auth bootstrap");
        return;
    };
    if validate_password(&raw_pass).is_err() {
        tracing::warn!("JELLINT_AUTH_PASSWORD too short (<6); skipping env auth bootstrap");
        return;
    }
    if let Ok(pw_hash) = hash_password(&raw_pass) {
        if sqlx::query("INSERT OR IGNORE INTO auth_users (username, password_hash) VALUES (?, ?)")
            .bind(&username)
            .bind(&pw_hash)
            .execute(db.pool())
            .await
            .is_ok()
        {
            tracing::info!(username = %username, "Bootstrapped initial admin user from env");
        }
    }
}

/// Axum middleware protecting all non-public `/api/*` endpoints.
pub async fn require_auth(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    match resolve_session_user(&state.db, req.headers()).await {
        Ok(Some(_user)) => next.run(req).await,
        Ok(None) => AppError::Unauthorized("请先登录管理员账号".into()).into_response(),
        Err(err) => err.into_response(),
    }
}

pub async fn auth_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<AuthStatusResponse>> {
    let total = count_users(&state.db).await?;
    if total == 0 {
        return Ok(Json(AuthStatusResponse {
            setup_required: true,
            authenticated: false,
            username: None,
        }));
    }
    let user = resolve_session_user(&state.db, &headers).await?;
    Ok(Json(AuthStatusResponse {
        setup_required: false,
        authenticated: user.is_some(),
        username: user.map(|u| u.username),
    }))
}

pub async fn auth_setup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<AuthCredentialsInput>,
) -> AppResult<Response> {
    let username = validate_username(&input.username)?;
    validate_password(&input.password)?;

    let pw_hash = tokio::task::spawn_blocking(move || hash_password(&input.password))
        .await
        .map_err(|e| AppError::Internal(format!("password hash task failed: {e}")))??;

    let mut tx = state.db.pool().begin().await?;
    let (existing,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM auth_users")
        .fetch_one(&mut *tx)
        .await?;
    if existing > 0 {
        return Err(AppError::BadRequest("管理员账号已初始化，请直接登录".into()));
    }

    let inserted = sqlx::query("INSERT INTO auth_users (username, password_hash) VALUES (?, ?)")
        .bind(&username)
        .bind(&pw_hash)
        .execute(&mut *tx)
        .await?;
    let user_id = inserted.last_insert_rowid();
    tx.commit().await?;

    let token = create_session(&state.db, user_id).await?;
    let cookie = build_session_cookie(&token, is_https_request(&headers));

    let mut resp = Json(AuthActionResponse {
        ok: true,
        username: Some(username),
        message: "管理员账号已创建并自动登录".into(),
    })
    .into_response();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().append(SET_COOKIE, val);
    }
    Ok(resp)
}

pub async fn auth_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<AuthCredentialsInput>,
) -> AppResult<Response> {
    let username = input.username.trim().to_string();
    if username.is_empty() || input.password.is_empty() {
        return Err(AppError::BadRequest("请输入用户名和密码".into()));
    }

    check_login_rate_limit(&username)?;

    let total = count_users(&state.db).await?;
    if total == 0 {
        return Err(AppError::BadRequest("尚未创建管理员账号，请先完成初始化".into()));
    }

    let row: Option<(i64, String, String)> =
        sqlx::query_as("SELECT id, username, password_hash FROM auth_users WHERE username = ? LIMIT 1")
            .bind(&username)
            .fetch_optional(state.db.pool())
            .await?;

    let Some((user_id, canonical_username, stored_hash)) = row else {
        record_login_failure(&username);
        return Err(AppError::Unauthorized("用户名或密码错误".into()));
    };

    let pw = input.password;
    let valid = tokio::task::spawn_blocking(move || verify_password(&pw, &stored_hash))
        .await
        .map_err(|e| AppError::Internal(format!("password verify task failed: {e}")))?;

    if !valid {
        record_login_failure(&username);
        return Err(AppError::Unauthorized("用户名或密码错误".into()));
    }

    clear_login_failures(&username);
    let token = create_session(&state.db, user_id).await?;
    let cookie = build_session_cookie(&token, is_https_request(&headers));

    let mut resp = Json(AuthActionResponse {
        ok: true,
        username: Some(canonical_username),
        message: "登录成功".into(),
    })
    .into_response();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().append(SET_COOKIE, val);
    }
    Ok(resp)
}

pub async fn auth_logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Response> {
    if let Some(token) = extract_session_token(&headers) {
        let token_hash = sha256_hex(token.as_bytes());
        let _ = sqlx::query("DELETE FROM auth_sessions WHERE token_hash = ?")
            .bind(&token_hash)
            .execute(state.db.pool())
            .await;
    }

    let cookie = build_clear_cookie(is_https_request(&headers));
    let mut resp = (
        StatusCode::OK,
        Json(AuthActionResponse {
            ok: true,
            username: None,
            message: "已退出登录".into(),
        }),
    )
        .into_response();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().append(SET_COOKIE, val);
    }
    Ok(resp)
}

pub async fn auth_change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<ChangePasswordInput>,
) -> AppResult<Response> {
    let Some(user) = resolve_session_user(&state.db, &headers).await? else {
        return Err(AppError::Unauthorized("请先登录".into()));
    };
    validate_password(&input.new_password)?;

    let (stored_hash,): (String,) =
        sqlx::query_as("SELECT password_hash FROM auth_users WHERE id = ?")
            .bind(user.id)
            .fetch_one(state.db.pool())
            .await?;

    let curr_pw = input.current_password;
    let ok = tokio::task::spawn_blocking(move || verify_password(&curr_pw, &stored_hash))
        .await
        .map_err(|e| AppError::Internal(format!("password verify failed: {e}")))?;
    if !ok {
        return Err(AppError::BadRequest("当前密码不正确".into()));
    }

    let new_pw = input.new_password;
    let new_hash = tokio::task::spawn_blocking(move || hash_password(&new_pw))
        .await
        .map_err(|e| AppError::Internal(format!("password hash failed: {e}")))??;

    sqlx::query("UPDATE auth_users SET password_hash = ?, updated_at = datetime('now') WHERE id = ?")
        .bind(&new_hash)
        .bind(user.id)
        .execute(state.db.pool())
        .await?;

    // Revoke all old sessions and issue a fresh cookie for this client
    sqlx::query("DELETE FROM auth_sessions WHERE user_id = ?")
        .bind(user.id)
        .execute(state.db.pool())
        .await?;

    let new_token = create_session(&state.db, user.id).await?;
    let cookie = build_session_cookie(&new_token, is_https_request(&headers));

    let mut resp = Json(AuthActionResponse {
        ok: true,
        username: Some(user.username),
        message: "密码已更新，其他设备会话已自动失效".into(),
    })
    .into_response();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().append(SET_COOKIE, val);
    }
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_and_verifies_passwords_with_unique_salts() {
        let h1 = hash_password("Secret123!").expect("hash 1");
        let h2 = hash_password("Secret123!").expect("hash 2");
        assert_ne!(h1, h2, "each hash must use a random salt");
        assert!(verify_password("Secret123!", &h1));
        assert!(verify_password("Secret123!", &h2));
        assert!(!verify_password("WrongPass!", &h1));
    }

    #[tokio::test]
    async fn setup_login_session_and_logout_flow_works() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::connect(&dir.path().join("auth-test.db"))
            .await
            .expect("connect db");

        assert_eq!(count_users(&db).await.unwrap(), 0);
        let pw_hash = hash_password("my-strong-pass").unwrap();
        let res = sqlx::query("INSERT INTO auth_users (username, password_hash) VALUES (?, ?)")
            .bind("admin")
            .bind(&pw_hash)
            .execute(db.pool())
            .await
            .unwrap();
        let uid = res.last_insert_rowid();

        let token = create_session(&db, uid).await.unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            COOKIE,
            HeaderValue::from_str(&format!("{SESSION_COOKIE_NAME}={token}")).unwrap(),
        );
        let resolved = resolve_session_user(&db, &headers).await.unwrap();
        assert_eq!(resolved.as_ref().map(|u| u.username.as_str()), Some("admin"));

        // Logout invalidates the session
        let token_hash = sha256_hex(token.as_bytes());
        sqlx::query("DELETE FROM auth_sessions WHERE token_hash = ?")
            .bind(&token_hash)
            .execute(db.pool())
            .await
            .unwrap();
        let after = resolve_session_user(&db, &headers).await.unwrap();
        assert!(after.is_none());
    }
}
