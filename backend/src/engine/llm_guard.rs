use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::domain::SubtitleSettings;

#[derive(Default)]
struct EndpointGuard {
    cooldown_until: Option<Instant>,
    last_reason: String,
    last_request_at: Option<Instant>,
    consecutive_errors: u32,
}

struct GuardState {
    endpoints: HashMap<String, EndpointGuard>,
}

static LLM_GUARD: OnceLock<Mutex<GuardState>> = OnceLock::new();
const DEFAULT_ENDPOINT_KEY: &str = "__default__";

fn state() -> &'static Mutex<GuardState> {
    LLM_GUARD.get_or_init(|| {
        Mutex::new(GuardState {
            endpoints: HashMap::new(),
        })
    })
}

fn format_duration_zh(secs: u64) -> String {
    if secs >= 60 {
        let mins = secs / 60;
        let rem = secs % 60;
        if rem == 0 {
            format!("{mins} 分钟")
        } else {
            format!("{mins} 分 {rem} 秒")
        }
    } else {
        format!("{secs} 秒")
    }
}

fn active_keys_for_settings(settings: &SubtitleSettings) -> Vec<String> {
    let eps = settings.resolved_llm_endpoints();
    if eps.is_empty() {
        vec![DEFAULT_ENDPOINT_KEY.to_string()]
    } else {
        eps.into_iter().map(|e| e.key).collect()
    }
}

/// Checks whether a specific LLM endpoint (`base_url::model`) is currently available.
pub fn check_endpoint_available(
    settings: &SubtitleSettings,
    endpoint_key: &str,
) -> Result<(), String> {
    if !settings.llm_circuit_breaker_enabled {
        return Ok(());
    }
    let now = Instant::now();
    let Ok(mut guard) = state().lock() else {
        return Ok(());
    };
    if let Some(ep) = guard.endpoints.get_mut(endpoint_key) {
        if let Some(until) = ep.cooldown_until {
            if until > now {
                let rem = until.saturating_duration_since(now).as_secs().max(1);
                let reason = if ep.last_reason.is_empty() {
                    "触发 HTTP 429 限流".to_string()
                } else {
                    ep.last_reason.clone()
                };
                return Err(format!(
                    "LLM 熔断冷却中（剩余 {}，原因：{}）",
                    format_duration_zh(rem),
                    reason
                ));
            }
            ep.cooldown_until = None;
            ep.last_reason.clear();
        }
    }
    Ok(())
}

/// Checks whether at least ONE configured LLM endpoint in the pool is currently available.
/// Only returns `Err` when EVERY configured model is simultaneously cooling down.
pub fn check_available(settings: &SubtitleSettings) -> Result<(), String> {
    if !settings.llm_circuit_breaker_enabled {
        return Ok(());
    }
    let keys = active_keys_for_settings(settings);
    let now = Instant::now();
    let Ok(mut guard) = state().lock() else {
        return Ok(());
    };

    let mut soonest_rem: Option<u64> = None;
    let mut sample_reason = String::new();

    for key in &keys {
        let Some(ep) = guard.endpoints.get_mut(key) else {
            return Ok(());
        };
        match ep.cooldown_until {
            Some(until) if until > now => {
                let rem = until.saturating_duration_since(now).as_secs().max(1);
                if soonest_rem.is_none_or(|cur| rem < cur) {
                    soonest_rem = Some(rem);
                    sample_reason = ep.last_reason.clone();
                }
            }
            _ => {
                ep.cooldown_until = None;
                ep.last_reason.clear();
                return Ok(());
            }
        }
    }

    let rem = soonest_rem.unwrap_or(1);
    let reason = if sample_reason.is_empty() {
        "触发 HTTP 429 限流".to_string()
    } else {
        sample_reason
    };
    if keys.len() > 1 {
        Err(format!(
            "全部 {} 个 LLM 模型均在熔断冷却中（最快 {} 后恢复，原因：{}）",
            keys.len(),
            format_duration_zh(rem),
            reason
        ))
    } else {
        Err(format!(
            "LLM 熔断冷却中（剩余 {}，原因：{}）",
            format_duration_zh(rem),
            reason
        ))
    }
}

/// Returns true only when ALL configured LLM endpoints are currently cooling down.
pub fn is_tripped(settings: &SubtitleSettings) -> bool {
    check_available(settings).is_err()
}

/// Returns the soonest remaining cooldown seconds if ALL configured LLM endpoints are cooling down.
pub fn remaining_cooldown_secs(settings: &SubtitleSettings) -> Option<u64> {
    if !settings.llm_circuit_breaker_enabled {
        return None;
    }
    let keys = active_keys_for_settings(settings);
    let now = Instant::now();
    let guard = state().lock().ok()?;
    let mut soonest: Option<u64> = None;
    for key in &keys {
        let ep = guard.endpoints.get(key)?;
        let until = ep.cooldown_until?;
        if until <= now {
            return None;
        }
        let rem = until.saturating_duration_since(now).as_secs().max(1);
        soonest = Some(soonest.map_or(rem, |cur| cur.min(rem)));
    }
    soonest
}

/// Returns `(remaining_secs, reason)` for a specific endpoint if it is currently cooling down.
pub fn endpoint_cooldown_info(
    settings: &SubtitleSettings,
    endpoint_key: &str,
) -> Option<(u64, String)> {
    if !settings.llm_circuit_breaker_enabled {
        return None;
    }
    let now = Instant::now();
    let guard = state().lock().ok()?;
    let ep = guard.endpoints.get(endpoint_key)?;
    let until = ep.cooldown_until?;
    if until > now {
        Some((
            until.saturating_duration_since(now).as_secs().max(1),
            ep.last_reason.clone(),
        ))
    } else {
        None
    }
}

/// Gently spaces out consecutive requests for a specific LLM endpoint according to `llm_min_interval_ms`.
pub async fn pace_endpoint(settings: &SubtitleSettings, endpoint_key: &str) {
    let min_ms = settings.llm_min_interval_ms;
    if min_ms == 0 {
        return;
    }
    let min_gap = Duration::from_millis(min_ms);
    let wait_dur = {
        let Ok(mut guard) = state().lock() else {
            return;
        };
        let ep = guard
            .endpoints
            .entry(endpoint_key.to_string())
            .or_default();
        let now = Instant::now();
        let next_slot = match ep.last_request_at {
            Some(prev) if prev + min_gap > now => prev + min_gap,
            _ => now,
        };
        ep.last_request_at = Some(next_slot);
        next_slot.saturating_duration_since(now)
    };

    if !wait_dur.is_zero() {
        tokio::time::sleep(wait_dur).await;
    }
}

/// Backwards-compatible wrapper using the default endpoint key.
pub async fn pace_request(settings: &SubtitleSettings) {
    let key = active_keys_for_settings(settings)
        .into_iter()
        .next()
        .unwrap_or_else(|| DEFAULT_ENDPOINT_KEY.to_string());
    pace_endpoint(settings, &key).await;
}

/// Parses retry delay from either HTTP `Retry-After` header (seconds) or JSON `error.retryAtMs` / `retryAtMs`.
pub fn parse_retry_delay_secs(
    retry_after_header: Option<&str>,
    body_text: &str,
    default_secs: u64,
    now_unix_ms: u64,
) -> u64 {
    // 1. Check `Retry-After: <seconds>` header
    if let Some(raw) = retry_after_header {
        if let Ok(secs) = raw.trim().parse::<u64>() {
            return secs.clamp(15, 3600);
        }
    }

    // 2. Check JSON body for `error.retryAtMs` or top-level `retryAtMs`
    if let Ok(val) = serde_json::from_str::<Value>(body_text) {
        let retry_at_ms = val
            .get("error")
            .and_then(|e| e.get("retryAtMs"))
            .or_else(|| val.get("retryAtMs"))
            .and_then(Value::as_u64);
        if let Some(target_ms) = retry_at_ms {
            if target_ms > now_unix_ms {
                let delta_secs = (target_ms - now_unix_ms).div_ceil(1000);
                return delta_secs.clamp(15, 3600);
            }
        }
    }

    default_secs.clamp(15, 3600)
}

/// Trips the circuit breaker for a SPECIFIC LLM endpoint when HTTP 429 is received,
/// leaving other models in the pool immediately available for failover.
pub fn trip_endpoint_on_429(
    settings: &SubtitleSettings,
    endpoint_key: &str,
    retry_after_header: Option<&str>,
    body_text: &str,
) -> String {
    let now_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let secs = parse_retry_delay_secs(
        retry_after_header,
        body_text,
        settings.llm_cooldown_seconds,
        now_unix_ms,
    );

    let detail = serde_json::from_str::<Value>(body_text)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.get("message").or(Some(e)))
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .unwrap_or_else(|| body_text.trim().to_string());
    let preview: String = detail.chars().take(160).collect();

    if settings.llm_circuit_breaker_enabled {
        if let Ok(mut guard) = state().lock() {
            let ep = guard
                .endpoints
                .entry(endpoint_key.to_string())
                .or_default();
            ep.cooldown_until = Some(Instant::now() + Duration::from_secs(secs));
            ep.last_reason = if preview.is_empty() {
                "HTTP 429 限流".to_string()
            } else {
                preview.clone()
            };
        }
        if preview.is_empty() {
            format!(
                "触发 LLM 限流 (HTTP 429)，已熔断冷却 {}",
                format_duration_zh(secs)
            )
        } else {
            format!(
                "触发 LLM 限流 (HTTP 429)，已熔断冷却 {}（{}）",
                format_duration_zh(secs),
                preview
            )
        }
    } else if preview.is_empty() {
        "触发 LLM 限流 (HTTP 429)".to_string()
    } else {
        format!("触发 LLM 限流 (HTTP 429)（{preview}）")
    }
}

/// Backwards-compatible wrapper tripping the primary endpoint.
pub fn trip_on_429(
    settings: &SubtitleSettings,
    retry_after_header: Option<&str>,
    body_text: &str,
) -> String {
    let key = active_keys_for_settings(settings)
        .into_iter()
        .next()
        .unwrap_or_else(|| DEFAULT_ENDPOINT_KEY.to_string());
    trip_endpoint_on_429(settings, &key, retry_after_header, body_text)
}

/// Clears any stale cooldown state for a specific endpoint after a successful call.
pub fn record_endpoint_success(endpoint_key: &str) {
    if let Ok(mut guard) = state().lock() {
        if let Some(ep) = guard.endpoints.get_mut(endpoint_key) {
            ep.cooldown_until = None;
            ep.last_reason.clear();
            ep.consecutive_errors = 0;
        }
    }
}

/// Records a non-429 failure for a specific endpoint. Automatically quarantines models that
/// repeatedly fail (e.g. misconfigured model name, `503 auth_unavailable`, `401/403/404`,
/// or 3+ consecutive 5xx/timeout errors) so healthy models in the pool run at full speed.
/// Returns `Some(cooldown_secs)` if the endpoint was quarantined.
pub fn record_endpoint_error(
    settings: &SubtitleSettings,
    endpoint_key: &str,
    http_status: Option<u16>,
    reason: &str,
) -> Option<u64> {
    let lower = reason.to_lowercase();
    let is_hard_config_err = matches!(http_status, Some(401 | 403 | 404))
        || lower.contains("auth_unavailable")
        || lower.contains("no auth available")
        || lower.contains("invalid_api_key")
        || lower.contains("model_not_found")
        || lower.contains("model not found")
        || lower.contains("does not exist");

    let Ok(mut guard) = state().lock() else {
        return None;
    };
    let ep = guard
        .endpoints
        .entry(endpoint_key.to_string())
        .or_default();
    ep.consecutive_errors = ep.consecutive_errors.saturating_add(1);
    let count = ep.consecutive_errors;

    let quarantine_secs = if matches!(http_status, Some(401 | 403 | 404)) {
        Some(900) // Immediate 15m quarantine for clear auth/model-not-found errors
    } else if is_hard_config_err && count >= 2 {
        Some(900) // 15m quarantine after 2 consecutive `auth_unavailable` / config errors
    } else if count >= 3 {
        // Exponential backoff for repeated transient errors: 3m -> 10m -> 30m
        let step = (count - 3).min(2);
        Some(match step {
            0 => 180,
            1 => 600,
            _ => 1800,
        })
    } else {
        None
    };

    if let Some(secs) = quarantine_secs {
        // Note: quarantine broken models even if user disabled 429 breaker? Respect `llm_circuit_breaker_enabled`
        // when there is only 1 model, but ALWAYS isolate broken models when >1 models exist in the pool!
        let multi_model = settings.resolved_llm_endpoints().len() > 1;
        if settings.llm_circuit_breaker_enabled || multi_model {
            let preview: String = reason.trim().chars().take(140).collect();
            ep.cooldown_until = Some(Instant::now() + Duration::from_secs(secs));
            ep.last_reason = if preview.is_empty() {
                format!("连续失败 {count} 次，已自动暂停调用")
            } else {
                format!("连续失败 {count} 次（{preview}）")
            };
            return Some(secs);
        }
    }
    None
}

/// Clears all endpoint cooldowns & error counters (called when the user saves updated LLM settings).
pub fn reset_all_cooldowns() {
    if let Ok(mut guard) = state().lock() {
        for ep in guard.endpoints.values_mut() {
            ep.cooldown_until = None;
            ep.last_reason.clear();
            ep.consecutive_errors = 0;
        }
    }
}

/// Clears stale cooldown state for the primary/default endpoint.
pub fn record_success() {
    record_endpoint_success(DEFAULT_ENDPOINT_KEY);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::LlmModelProfile;

    #[test]
    fn parses_retry_after_header_and_retry_at_ms_body() {
        assert_eq!(parse_retry_delay_secs(Some("120"), "", 300, 1_000_000), 120);
        let body = r#"{"error":{"message":"exhausted","retryAtMs":1420000}}"#;
        assert_eq!(parse_retry_delay_secs(None, body, 300, 1_000_000), 420);
        // Falls back to default when body has no retry info
        assert_eq!(parse_retry_delay_secs(None, "{}", 240, 1_000_000), 240);
    }

    #[test]
    fn isolates_429_cooldown_per_model_endpoint() {
        let mut settings = SubtitleSettings::default();
        settings.llm_base_url = "https://pool-test.local/v1".to_string();
        settings.llm_model = "model-a".to_string();
        settings.llm_fallback_models = vec![LlmModelProfile {
            name: "Backup".to_string(),
            base_url: String::new(), // inherits primary base_url
            api_key: String::new(),
            model: "model-b".to_string(),
            enabled: true,
        }];
        let eps = settings.resolved_llm_endpoints();
        assert_eq!(eps.len(), 2);
        assert_eq!(eps[0].base_url, "https://pool-test.local/v1");
        assert_eq!(eps[1].base_url, "https://pool-test.local/v1");

        // Trip only model-a -> model-b and overall pool remain available!
        let _ = trip_endpoint_on_429(&settings, &eps[0].key, Some("60"), "");
        assert!(check_endpoint_available(&settings, &eps[0].key).is_err());
        assert!(check_endpoint_available(&settings, &eps[1].key).is_ok());
        assert!(check_available(&settings).is_ok());
        assert!(!is_tripped(&settings));

        // Trip model-b too -> now entire pool is tripped with soonest cooldown (30s)
        let _ = trip_endpoint_on_429(&settings, &eps[1].key, Some("30"), "");
        assert!(is_tripped(&settings));
        let rem = remaining_cooldown_secs(&settings).unwrap();
        assert!(rem <= 30 && rem >= 25, "got rem={rem}");

        // Clean up global guard state for test hygiene
        record_endpoint_success(&eps[0].key);
        record_endpoint_success(&eps[1].key);
    }

    #[test]
    fn quarantines_consistently_failing_model_without_blocking_healthy_peer() {
        let mut settings = SubtitleSettings::default();
        settings.llm_base_url = "https://quarantine-test.local/v1".to_string();
        settings.llm_model = "healthy-model".to_string();
        settings.llm_fallback_models = vec![LlmModelProfile {
            name: "Broken".to_string(),
            base_url: String::new(),
            api_key: String::new(),
            model: "broken-gemini".to_string(),
            enabled: true,
        }];
        let eps = settings.resolved_llm_endpoints();

        // 1st `503 auth_unavailable` doesn't quarantine yet; 2nd immediately quarantines for 15m
        assert_eq!(
            record_endpoint_error(&settings, &eps[1].key, Some(503), "auth_unavailable: no auth"),
            None
        );
        assert_eq!(
            record_endpoint_error(&settings, &eps[1].key, Some(503), "auth_unavailable: no auth"),
            Some(900)
        );
        assert!(check_endpoint_available(&settings, &eps[1].key).is_err());
        assert!(check_endpoint_available(&settings, &eps[0].key).is_ok());
        assert!(check_available(&settings).is_ok());

        // Saving settings resets all quarantines immediately
        reset_all_cooldowns();
        assert!(check_endpoint_available(&settings, &eps[1].key).is_ok());
    }
}
