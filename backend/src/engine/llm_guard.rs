use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::domain::SubtitleSettings;

struct GuardState {
    cooldown_until: Option<Instant>,
    last_reason: String,
    last_request_at: Option<Instant>,
}

static LLM_GUARD: OnceLock<Mutex<GuardState>> = OnceLock::new();

fn state() -> &'static Mutex<GuardState> {
    LLM_GUARD.get_or_init(|| {
        Mutex::new(GuardState {
            cooldown_until: None,
            last_reason: String::new(),
            last_request_at: None,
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

/// Checks whether the LLM circuit breaker is currently open (cooling down after HTTP 429).
pub fn check_available(settings: &SubtitleSettings) -> Result<(), String> {
    if !settings.llm_circuit_breaker_enabled {
        return Ok(());
    }
    let now = Instant::now();
    let Ok(mut guard) = state().lock() else {
        return Ok(());
    };
    if let Some(until) = guard.cooldown_until {
        if until > now {
            let rem = until.saturating_duration_since(now).as_secs().max(1);
            let reason = if guard.last_reason.is_empty() {
                "触发 HTTP 429 限流".to_string()
            } else {
                guard.last_reason.clone()
            };
            return Err(format!(
                "LLM 熔断冷却中（剩余 {}，原因：{}）",
                format_duration_zh(rem),
                reason
            ));
        }
        guard.cooldown_until = None;
        guard.last_reason.clear();
    }
    Ok(())
}

/// Returns true if the circuit breaker is currently open (used to stop retry loops immediately on 429).
pub fn is_tripped(settings: &SubtitleSettings) -> bool {
    check_available(settings).is_err()
}

/// Returns remaining cooldown seconds if the circuit breaker is currently active.
pub fn remaining_cooldown_secs(settings: &SubtitleSettings) -> Option<u64> {
    if !settings.llm_circuit_breaker_enabled {
        return None;
    }
    let now = Instant::now();
    let guard = state().lock().ok()?;
    let until = guard.cooldown_until?;
    if until > now {
        Some(until.saturating_duration_since(now).as_secs().max(1))
    } else {
        None
    }
}

/// Gently spaces out consecutive LLM requests according to `settings.llm_min_interval_ms`.
pub async fn pace_request(settings: &SubtitleSettings) {
    let min_ms = settings.llm_min_interval_ms;
    if min_ms == 0 {
        return;
    }
    let min_gap = Duration::from_millis(min_ms);
    let wait_dur = {
        let Ok(mut guard) = state().lock() else {
            return;
        };
        let now = Instant::now();
        let next_slot = match guard.last_request_at {
            Some(prev) if prev + min_gap > now => prev + min_gap,
            _ => now,
        };
        guard.last_request_at = Some(next_slot);
        next_slot.saturating_duration_since(now)
    };

    if !wait_dur.is_zero() {
        tokio::time::sleep(wait_dur).await;
    }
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

/// Trips the global LLM circuit breaker when an upstream HTTP 429 is received.
/// Returns the formatted cooldown message.
pub fn trip_on_429(
    settings: &SubtitleSettings,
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
            guard.cooldown_until = Some(Instant::now() + Duration::from_secs(secs));
            guard.last_reason = if preview.is_empty() {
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

/// Clears any stale cooldown state after a successful LLM call.
pub fn record_success() {
    if let Ok(mut guard) = state().lock() {
        guard.cooldown_until = None;
        guard.last_reason.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_retry_after_header_and_retry_at_ms_body() {
        assert_eq!(parse_retry_delay_secs(Some("120"), "", 300, 1_000_000), 120);
        let body = r#"{"error":{"message":"exhausted","retryAtMs":1420000}}"#;
        assert_eq!(parse_retry_delay_secs(None, body, 300, 1_000_000), 420);
        // Falls back to default when body has no retry info
        assert_eq!(parse_retry_delay_secs(None, "{}", 240, 1_000_000), 240);
    }
}
