//! Jev 插件配置、端点解析、脱敏工具与决策历史指标模型。

use std::collections::{HashMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Map, Value};

pub const SECRET_FIELDS: &[&str] = &["api_key"];
pub const DEFAULT_BASE_URL: &str = "https://api.typesafe.ai";
pub const DEFAULT_MODEL: &str = "jev-latest";
pub const DEFAULT_TIMEOUT_MS: u64 = 8000;
pub const MIN_TIMEOUT_MS: u64 = 1000;
pub const MAX_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_PERSONA_FALLBACK: &str =
    "温和自然的桌面游戏伙伴，懂得把握打扰时机，团战专注时不打扰";
pub const MAX_DECISION_HISTORY: usize = 50;

/// 返回当前 Unix 毫秒时间戳。
pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn non_empty(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// 根据配置的 `base_url` 解析实际的 Jev System-1 / OpenRouter Decisions 请求端点。
pub fn resolve_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    let base = if trimmed.is_empty() {
        DEFAULT_BASE_URL
    } else {
        trimmed
    };

    if base.ends_with("/systemone") || base.ends_with("/decisions") {
        base.to_string()
    } else if base.ends_with("/api/v1") || base.ends_with("/v1") {
        format!("{base}/systemone")
    } else if base.ends_with("/api/alpha") {
        format!("{base}/decisions")
    } else {
        format!("{base}/v1/systemone")
    }
}

/// 对错误文本进行脱敏，确保绝不泄露口令或 Bearer 请求头。
pub fn sanitize_error(raw: &str, api_key: Option<&str>) -> String {
    let mut out = raw.to_string();
    if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
        out = out.replace(key, "***");
    }
    out = redact_token_prefix(&out, "apikey_");
    out = redact_bearer(&out);
    if out.chars().count() > 360 {
        let clipped: String = out.chars().take(357).collect();
        format!("{clipped}...")
    } else {
        out
    }
}

fn redact_token_prefix(input: &str, prefix: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find(prefix) {
        result.push_str(&rest[..idx]);
        result.push_str("***");
        let after = &rest[idx + prefix.len()..];
        let token_len = after
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
            .unwrap_or(after.len());
        rest = &after[token_len..];
    }
    result.push_str(rest);
    result
}

fn redact_bearer(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let needle = "bearer ";
    if !lower.contains(needle) {
        return input.to_string();
    }
    let mut result = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find(needle) {
        let start = pos + rel;
        result.push_str(&input[pos..start + needle.len()]);
        result.push_str("***");
        let after = &input[start + needle.len()..];
        let token_len = after
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ',')
            .unwrap_or(after.len());
        pos = start + needle.len() + token_len;
    }
    result.push_str(&input[pos..]);
    result
}

/// Jev 插件运行时配置（对应 `plugin.toml` 的 `[settings]`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JevConfig {
    pub api_key: Option<String>,
    pub base_url: String,
    pub model: String,
    pub timeout_ms: u64,
    pub persona_fallback: String,
}

impl Default for JevConfig {
    fn default() -> Self {
        Self {
            api_key: None,
            base_url: DEFAULT_BASE_URL.to_string(),
            model: DEFAULT_MODEL.to_string(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            persona_fallback: DEFAULT_PERSONA_FALLBACK.to_string(),
        }
    }
}

impl JevConfig {
    /// 从进程环境变量读取配置；仅在未配置凭据时允许读取 `JEV_TEST_API_KEY`。
    pub fn from_env() -> Self {
        let mut cfg = Self {
            api_key: non_empty(std::env::var("JEV_TEST_API_KEY").ok()),
            ..Self::default()
        };
        if let Some(base) = non_empty(std::env::var("JEV_BASE_URL").ok()) {
            cfg.base_url = base;
        }
        if let Some(model) = non_empty(std::env::var("JEV_MODEL").ok()) {
            cfg.model = model;
        }
        if let Ok(raw) = std::env::var("JEV_TIMEOUT_MS") {
            if let Ok(ms) = raw.trim().parse::<u64>() {
                cfg.timeout_ms = ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
            }
        }
        if let Some(persona) = non_empty(std::env::var("JEV_PERSONA_FALLBACK").ok()) {
            cfg.persona_fallback = persona;
        }
        cfg
    }

    /// 合并 Kotone `kotone/settings.get` 与 `kotone/secret.get` 的值。
    pub fn apply_kotone_settings(
        &mut self,
        values: Option<&Map<String, Value>>,
        secrets: &HashMap<String, Option<String>>,
    ) {
        if let Some(vals) = values {
            if let Some(base) = vals.get("base_url").and_then(Value::as_str) {
                self.base_url = non_empty(Some(base.to_string()))
                    .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
            }
            if let Some(model) = vals.get("model").and_then(Value::as_str) {
                self.model =
                    non_empty(Some(model.to_string())).unwrap_or_else(|| DEFAULT_MODEL.to_string());
            }
            if let Some(ms) = vals.get("timeout_ms").and_then(Value::as_u64) {
                self.timeout_ms = ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
            } else if let Some(ms_f) = vals.get("timeout_ms").and_then(Value::as_f64) {
                if ms_f.is_finite() && ms_f >= 0.0 {
                    self.timeout_ms = (ms_f.round() as u64).clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
                }
            }
            if let Some(persona) = vals.get("persona_fallback").and_then(Value::as_str) {
                self.persona_fallback = non_empty(Some(persona.to_string()))
                    .unwrap_or_else(|| DEFAULT_PERSONA_FALLBACK.to_string());
            }
        }

        let secret_val = secrets
            .get("api_key")
            .and_then(|opt| non_empty(opt.clone()));
        self.api_key = secret_val.or_else(|| non_empty(std::env::var("JEV_TEST_API_KEY").ok()));
    }

    pub fn is_configured(&self) -> bool {
        self.api_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty())
    }

    pub fn endpoint(&self) -> String {
        resolve_endpoint(&self.base_url)
    }
}

/// 单条决策历史记录（最多保留最近 50 条）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionRecord {
    pub id: u64,
    pub kind: String,
    pub tag: Option<String>,
    pub summary: String,
    pub choice: Option<String>,
    pub probability: Option<f64>,
    pub score: Option<f64>,
    pub latency_ms: u64,
    pub success: bool,
    pub error: Option<String>,
    pub timestamp_ms: u64,
}

/// 运行期调用统计与环形历史缓冲。
#[derive(Debug, Default)]
pub struct JevMetrics {
    pub total_calls: u64,
    pub success_calls: u64,
    pub failed_calls: u64,
    pub total_latency_ms: u64,
    pub last_latency_ms: Option<u64>,
    pub last_error: Option<String>,
    pub history: VecDeque<DecisionRecord>,
    pub next_id: u64,
}

impl JevMetrics {
    #[allow(clippy::too_many_arguments)]
    pub fn record_success(
        &mut self,
        kind: &str,
        tag: Option<String>,
        summary: String,
        choice: Option<String>,
        probability: Option<f64>,
        score: Option<f64>,
        latency_ms: u64,
    ) {
        self.total_calls += 1;
        self.success_calls += 1;
        self.total_latency_ms += latency_ms;
        self.last_latency_ms = Some(latency_ms);
        self.last_error = None;
        self.next_id += 1;

        self.push_history(DecisionRecord {
            id: self.next_id,
            kind: kind.to_string(),
            tag,
            summary,
            choice,
            probability,
            score,
            latency_ms,
            success: true,
            error: None,
            timestamp_ms: now_unix_ms(),
        });
    }

    pub fn record_failure(
        &mut self,
        kind: &str,
        tag: Option<String>,
        error: String,
        latency_ms: u64,
    ) {
        self.total_calls += 1;
        self.failed_calls += 1;
        self.total_latency_ms += latency_ms;
        self.last_latency_ms = Some(latency_ms);
        self.last_error = Some(error.clone());
        self.next_id += 1;

        self.push_history(DecisionRecord {
            id: self.next_id,
            kind: kind.to_string(),
            tag,
            summary: error.clone(),
            choice: None,
            probability: None,
            score: None,
            latency_ms,
            success: false,
            error: Some(error),
            timestamp_ms: now_unix_ms(),
        });
    }

    fn push_history(&mut self, rec: DecisionRecord) {
        self.history.push_front(rec);
        while self.history.len() > MAX_DECISION_HISTORY {
            self.history.pop_back();
        }
    }

    pub fn hit_rate(&self) -> f64 {
        if self.total_calls == 0 {
            0.0
        } else {
            let ratio = self.success_calls as f64 / self.total_calls as f64;
            (ratio * 10_000.0).round() / 10_000.0
        }
    }

    pub fn avg_latency_ms(&self) -> u64 {
        self.total_latency_ms
            .checked_div(self.total_calls)
            .unwrap_or(0)
    }

    pub fn state_json(&self, cfg: &JevConfig) -> Value {
        json!({
            "configured": cfg.is_configured(),
            "model": cfg.model,
            "totalCalls": self.total_calls,
            "successCalls": self.success_calls,
            "failedCalls": self.failed_calls,
            "hitRate": self.hit_rate(),
            "avgLatencyMs": self.avg_latency_ms(),
            "lastLatencyMs": self.last_latency_ms,
            "nowUnixMs": now_unix_ms(),
            "lastError": self.last_error,
        })
    }

    pub fn recent_decisions(&self) -> Vec<DecisionRecord> {
        self.history.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_endpoint_handles_typesafe_openrouter_and_custom_urls() {
        assert_eq!(
            resolve_endpoint("https://api.typesafe.ai"),
            "https://api.typesafe.ai/v1/systemone"
        );
        assert_eq!(
            resolve_endpoint("https://api.typesafe.ai/"),
            "https://api.typesafe.ai/v1/systemone"
        );
        assert_eq!(
            resolve_endpoint("https://api.typesafe.ai/v1"),
            "https://api.typesafe.ai/v1/systemone"
        );
        assert_eq!(
            resolve_endpoint("https://api.typesafe.ai/v1/systemone"),
            "https://api.typesafe.ai/v1/systemone"
        );
        assert_eq!(
            resolve_endpoint("https://openrouter.ai/api/alpha"),
            "https://openrouter.ai/api/alpha/decisions"
        );
        assert_eq!(
            resolve_endpoint("https://openrouter.ai/api/alpha/decisions"),
            "https://openrouter.ai/api/alpha/decisions"
        );
        assert_eq!(
            resolve_endpoint("https://openrouter.ai/api/v1"),
            "https://openrouter.ai/api/v1/systemone"
        );
        assert_eq!(
            resolve_endpoint("https://openrouter.ai/api/v1/systemone"),
            "https://openrouter.ai/api/v1/systemone"
        );
        assert_eq!(
            resolve_endpoint("https://gateway.example.com/jev"),
            "https://gateway.example.com/jev/v1/systemone"
        );
        assert_eq!(resolve_endpoint(""), "https://api.typesafe.ai/v1/systemone");
    }

    #[test]
    fn sanitize_error_redacts_secrets_and_bearer_headers() {
        let secret = "test_secret_token_999";
        let raw = "HTTP 401 Authorization: Bearer my_secret_bearer_abc apikey_dummy12345 test_secret_token_999";
        let clean = sanitize_error(raw, Some(secret));
        assert!(!clean.contains(secret));
        assert!(!clean.contains("my_secret_bearer_abc"));
        assert!(!clean.contains("apikey_dummy12345"));
        assert!(clean.contains("***"));
    }

    #[test]
    fn metrics_ring_buffer_caps_at_50_and_computes_hit_rate_and_avg_latency() {
        let mut m = JevMetrics::default();
        for i in 0..55 {
            if i % 5 == 0 {
                m.record_failure("choice", Some("idle".into()), format!("err-{i}"), 100);
            } else {
                m.record_success(
                    "choice",
                    Some("idle".into()),
                    format!("ok-{i}"),
                    Some("stay_silent".into()),
                    Some(0.8),
                    None,
                    200,
                );
            }
        }
        assert_eq!(m.total_calls, 55);
        assert_eq!(m.failed_calls, 11);
        assert_eq!(m.success_calls, 44);
        assert_eq!(m.hit_rate(), 0.8);
        assert_eq!(m.avg_latency_ms(), (11 * 100 + 44 * 200) / 55);
        assert_eq!(m.history.len(), MAX_DECISION_HISTORY);
        assert_eq!(m.history.front().unwrap().id, 55);
        assert_eq!(m.history.back().unwrap().id, 6);
    }
}
