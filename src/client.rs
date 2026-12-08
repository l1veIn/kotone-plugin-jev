//! TypeSafe AI Jev System-1 HTTP 客户端与决策引擎。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::state::{now_unix_ms, sanitize_error, DecisionRecord, JevConfig, JevMetrics};

/// 将插件事件与共享状态补丁转发给 MCP 桥的回调接口。
pub trait BridgeSink: Send + Sync {
    fn patch_state(&self, patch: Value);
    fn emit_event(&self, event: &str, data: Value);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceOption {
    pub id: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ChooseRequest {
    pub context: Value,
    pub options: Vec<ChoiceOption>,
    pub instructions: Option<String>,
    pub persona: Option<String>,
    pub preference_note: Option<String>,
    pub tag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChooseResult {
    pub choice: String,
    pub probability: f64,
    pub confidence: f64,
    pub scores: BTreeMap<String, f64>,
    pub model: String,
    pub latency_ms: u64,
}

#[derive(Debug, Clone)]
pub struct YesNoRequest {
    pub context: Value,
    pub question: String,
    pub threshold: f64,
    pub true_label: Option<String>,
    pub false_label: Option<String>,
    pub tag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct YesNoResult {
    pub yes: bool,
    pub probability: f64,
    pub threshold: f64,
    pub model: String,
    pub latency_ms: u64,
}

#[derive(Debug, Clone)]
pub struct ScoreRequest {
    pub context: Value,
    pub question: String,
    pub levels: Vec<String>,
    pub tag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoreResult {
    pub score: f64,
    pub probability: f64,
    pub confidence: f64,
    pub probabilities: BTreeMap<String, f64>,
    pub legend: BTreeMap<String, String>,
    pub model: String,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusSnapshot {
    pub configured: bool,
    pub base_url: String,
    pub endpoint: String,
    pub model: String,
    pub timeout_ms: u64,
    pub persona_fallback: String,
    pub total_calls: u64,
    pub success_calls: u64,
    pub failed_calls: u64,
    pub hit_rate: f64,
    pub avg_latency_ms: u64,
    pub last_latency_ms: Option<u64>,
    pub last_error: Option<String>,
    pub now_unix_ms: u64,
    pub recent_decisions: Vec<DecisionRecord>,
}

/// 构造 `choice` 请求体。
pub fn build_choice_payload(cfg: &JevConfig, req: &ChooseRequest) -> Value {
    let persona = req
        .persona
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&cfg.persona_fallback);
    let pref = req
        .preference_note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let state = enrich_context(&req.context, Some(persona), pref);
    let mut criteria = Map::new();
    for opt in &req.options {
        let desc = opt
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        criteria.insert(
            opt.id.clone(),
            desc.map_or(Value::Null, |d| Value::String(d.to_string())),
        );
    }

    let instructions = req
        .instructions
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("根据当前上下文状态、角色性格与玩家偏好，在候选项中选出最合适的一项。");

    json!({
        "model": cfg.model,
        "state": state,
        "questions": {
            "decision": {
                "type": "choice",
                "instructions": instructions,
                "criteria": Value::Object(criteria),
            }
        }
    })
}

/// 构造 `noul`（yes/no）请求体。
pub fn build_noul_payload(cfg: &JevConfig, req: &YesNoRequest) -> Value {
    let mut question = Map::new();
    question.insert("type".into(), json!("noul"));
    question.insert("instructions".into(), json!(req.question.trim()));

    let true_lbl = req
        .true_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let false_lbl = req
        .false_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if true_lbl.is_some() || false_lbl.is_some() {
        let mut criteria = Map::new();
        criteria.insert("true".into(), json!(true_lbl.unwrap_or("True")));
        criteria.insert("false".into(), json!(false_lbl.unwrap_or("False")));
        question.insert("criteria".into(), Value::Object(criteria));
    }

    json!({
        "model": cfg.model,
        "state": req.context,
        "questions": {
            "decision": Value::Object(question),
        }
    })
}

/// 构造 `score` 请求体。
pub fn build_score_payload(cfg: &JevConfig, req: &ScoreRequest) -> Value {
    json!({
        "model": cfg.model,
        "state": req.context,
        "questions": {
            "decision": {
                "type": "score",
                "instructions": req.question.trim(),
                "criteria": req.levels,
            }
        }
    })
}

fn enrich_context(context: &Value, persona: Option<&str>, preference_note: Option<&str>) -> Value {
    let mut obj = match context {
        Value::Object(map) => map.clone(),
        other => {
            let mut map = Map::new();
            map.insert("context".into(), other.clone());
            map
        }
    };
    if let Some(p) = persona {
        obj.entry("persona".to_string())
            .or_insert_with(|| Value::String(p.to_string()));
    }
    if let Some(note) = preference_note {
        obj.entry("preferenceNote".to_string())
            .or_insert_with(|| Value::String(note.to_string()));
    }
    Value::Object(obj)
}

#[derive(Debug, Deserialize)]
struct ApiResponseEnvelope {
    answers: Option<Map<String, Value>>,
    error: Option<Value>,
}

/// 解析 `choice` 响应体。
pub fn parse_choice_response(
    raw: &Value,
    model: &str,
    latency_ms: u64,
) -> Result<ChooseResult, String> {
    let dec = extract_decision(raw)?;
    let choice = dec
        .get("choice")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Jev 响应缺少有效的 answers.decision.choice".to_string())?
        .to_string();

    let confidence = dec
        .get("confidence")
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);

    let mut scores = BTreeMap::new();
    if let Some(probs) = dec.get("probabilities").and_then(Value::as_object) {
        for (k, v) in probs {
            if let Some(val) = v.as_f64() {
                scores.insert(k.clone(), val);
            }
        }
    }

    let probability = scores.get(&choice).copied().unwrap_or(confidence);
    Ok(ChooseResult {
        choice,
        probability,
        confidence,
        scores,
        model: model.to_string(),
        latency_ms,
    })
}

/// 解析 `noul` 响应体。
pub fn parse_noul_response(
    raw: &Value,
    threshold: f64,
    model: &str,
    latency_ms: u64,
) -> Result<YesNoResult, String> {
    let dec = extract_decision(raw)?;
    let prob = dec
        .get("noul")
        .and_then(Value::as_f64)
        .ok_or_else(|| "Jev 响应缺少有效的 answers.decision.noul".to_string())?
        .clamp(0.0, 1.0);

    let clamped_threshold = threshold.clamp(0.0, 1.0);
    Ok(YesNoResult {
        yes: prob >= clamped_threshold,
        probability: prob,
        threshold: clamped_threshold,
        model: model.to_string(),
        latency_ms,
    })
}

/// 解析 `score` 响应体。
pub fn parse_score_response(
    raw: &Value,
    model: &str,
    latency_ms: u64,
) -> Result<ScoreResult, String> {
    let dec = extract_decision(raw)?;
    let score = dec
        .get("score")
        .and_then(Value::as_f64)
        .ok_or_else(|| "Jev 响应缺少有效的 answers.decision.score".to_string())?;
    let confidence = dec
        .get("confidence")
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);

    let mut probabilities = BTreeMap::new();
    if let Some(probs) = dec.get("probabilities").and_then(Value::as_object) {
        for (k, v) in probs {
            if let Some(val) = v.as_f64() {
                probabilities.insert(k.clone(), val);
            }
        }
    }

    let mut legend = BTreeMap::new();
    if let Some(leg) = dec.get("legend").and_then(Value::as_object) {
        for (k, v) in leg {
            if let Some(val) = v.as_str() {
                legend.insert(k.clone(), val.to_string());
            }
        }
    }

    let probability = probabilities
        .values()
        .copied()
        .fold(None::<f64>, |acc, v| Some(acc.map_or(v, |a| a.max(v))))
        .unwrap_or(confidence);

    Ok(ScoreResult {
        score,
        probability,
        confidence,
        probabilities,
        legend,
        model: model.to_string(),
        latency_ms,
    })
}

fn extract_decision(raw: &Value) -> Result<&Map<String, Value>, String> {
    let env: ApiResponseEnvelope =
        serde_json::from_value(raw.clone()).map_err(|e| format!("无法解析 Jev 响应 JSON：{e}"))?;
    if let Some(err) = env.error {
        return Err(format!("Jev 接口返回错误：{}", format_api_error(&err)));
    }
    env.answers
        .as_ref()
        .and_then(|a| a.get("decision"))
        .and_then(Value::as_object)
        .ok_or_else(|| "Jev 响应缺少 answers.decision 字段".to_string())
        .cloned()
        .map(|_| {
            raw.get("answers")
                .and_then(|a| a.get("decision"))
                .and_then(Value::as_object)
                .expect("decision object verified")
        })
}

fn format_api_error(err: &Value) -> String {
    if let Some(s) = err.as_str() {
        return s.to_string();
    }
    if let Some(msg) = err.get("message").and_then(Value::as_str) {
        return msg.to_string();
    }
    err.to_string()
}

/// Jev 决策核心引擎。
#[derive(Clone)]
pub struct JevEngine {
    config: Arc<RwLock<JevConfig>>,
    metrics: Arc<Mutex<JevMetrics>>,
    http: reqwest::Client,
    sink: Arc<Mutex<Option<Arc<dyn BridgeSink>>>>,
}

impl JevEngine {
    pub fn new(config: JevConfig) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            config: Arc::new(RwLock::new(config)),
            metrics: Arc::new(Mutex::new(JevMetrics::default())),
            http,
            sink: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_sink(&self, sink: Arc<dyn BridgeSink>) {
        *self.sink.lock().unwrap_or_else(|p| p.into_inner()) = Some(sink);
    }

    pub fn config(&self) -> JevConfig {
        self.config
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn update_config(&self, cfg: JevConfig) {
        *self.config.write().unwrap_or_else(|p| p.into_inner()) = cfg;
        self.sync_bridge_state();
    }

    pub fn sync_bridge_state(&self) {
        let sink = self.sink.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(sink) = sink else {
            return;
        };
        let cfg = self.config();
        let patch = self
            .metrics
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .state_json(&cfg);
        sink.patch_state(patch);
    }

    pub fn tick_now_unix_ms(&self) {
        let sink = self.sink.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(sink) = sink {
            sink.patch_state(json!({ "nowUnixMs": now_unix_ms() }));
        }
    }

    fn emit_event(&self, event: &str, data: Value) {
        let sink = self.sink.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(sink) = sink {
            sink.emit_event(event, data);
        }
    }

    pub fn status_snapshot(&self) -> StatusSnapshot {
        let cfg = self.config();
        let metrics = self.metrics.lock().unwrap_or_else(|p| p.into_inner());
        StatusSnapshot {
            configured: cfg.is_configured(),
            base_url: cfg.base_url.clone(),
            endpoint: cfg.endpoint(),
            model: cfg.model.clone(),
            timeout_ms: cfg.timeout_ms,
            persona_fallback: cfg.persona_fallback.clone(),
            total_calls: metrics.total_calls,
            success_calls: metrics.success_calls,
            failed_calls: metrics.failed_calls,
            hit_rate: metrics.hit_rate(),
            avg_latency_ms: metrics.avg_latency_ms(),
            last_latency_ms: metrics.last_latency_ms,
            last_error: metrics.last_error.clone(),
            now_unix_ms: now_unix_ms(),
            recent_decisions: metrics.recent_decisions(),
        }
    }

    pub async fn choose(&self, req: ChooseRequest) -> Result<ChooseResult, String> {
        let cfg = self.config();
        let payload = build_choice_payload(&cfg, &req);
        let started = Instant::now();
        match self.execute_api(&cfg, &payload).await {
            Ok((raw, latency_ms)) => match parse_choice_response(&raw, &cfg.model, latency_ms) {
                Ok(res) => {
                    let summary = format!("{} ({:.0}%)", res.choice, res.probability * 100.0);
                    {
                        let mut m = self.metrics.lock().unwrap_or_else(|p| p.into_inner());
                        m.record_success(
                            "choice",
                            req.tag.clone(),
                            summary,
                            Some(res.choice.clone()),
                            Some(res.probability),
                            None,
                            latency_ms,
                        );
                    }
                    self.emit_event(
                        "jev.decided",
                        json!({
                            "kind": "choice",
                            "tag": req.tag,
                            "choice": res.choice,
                            "probability": res.probability,
                            "latencyMs": res.latency_ms,
                        }),
                    );
                    self.sync_bridge_state();
                    Ok(res)
                }
                Err(err) => {
                    let clean = sanitize_error(&err, cfg.api_key.as_deref());
                    self.record_failure("choice", req.tag, &clean, latency_ms);
                    Err(clean)
                }
            },
            Err((err, should_record)) => {
                let latency_ms = started.elapsed().as_millis() as u64;
                if should_record {
                    self.record_failure("choice", req.tag, &err, latency_ms);
                }
                Err(err)
            }
        }
    }

    pub async fn yes_no(&self, req: YesNoRequest) -> Result<YesNoResult, String> {
        let cfg = self.config();
        let payload = build_noul_payload(&cfg, &req);
        let started = Instant::now();
        match self.execute_api(&cfg, &payload).await {
            Ok((raw, latency_ms)) => {
                match parse_noul_response(&raw, req.threshold, &cfg.model, latency_ms) {
                    Ok(res) => {
                        let choice_str = if res.yes { "true" } else { "false" }.to_string();
                        let summary = format!("{choice_str} ({:.0}%)", res.probability * 100.0);
                        {
                            let mut m = self.metrics.lock().unwrap_or_else(|p| p.into_inner());
                            m.record_success(
                                "noul",
                                req.tag.clone(),
                                summary,
                                Some(choice_str.clone()),
                                Some(res.probability),
                                None,
                                latency_ms,
                            );
                        }
                        self.emit_event(
                            "jev.decided",
                            json!({
                                "kind": "noul",
                                "tag": req.tag,
                                "choice": choice_str,
                                "probability": res.probability,
                                "latencyMs": res.latency_ms,
                            }),
                        );
                        self.sync_bridge_state();
                        Ok(res)
                    }
                    Err(err) => {
                        let clean = sanitize_error(&err, cfg.api_key.as_deref());
                        self.record_failure("noul", req.tag, &clean, latency_ms);
                        Err(clean)
                    }
                }
            }
            Err((err, should_record)) => {
                let latency_ms = started.elapsed().as_millis() as u64;
                if should_record {
                    self.record_failure("noul", req.tag, &err, latency_ms);
                }
                Err(err)
            }
        }
    }

    pub async fn score(&self, req: ScoreRequest) -> Result<ScoreResult, String> {
        let cfg = self.config();
        let payload = build_score_payload(&cfg, &req);
        let started = Instant::now();
        match self.execute_api(&cfg, &payload).await {
            Ok((raw, latency_ms)) => match parse_score_response(&raw, &cfg.model, latency_ms) {
                Ok(res) => {
                    let score_str = format!("{:.2}", res.score);
                    let summary = format!("score {score_str} ({:.0}%)", res.probability * 100.0);
                    {
                        let mut m = self.metrics.lock().unwrap_or_else(|p| p.into_inner());
                        m.record_success(
                            "score",
                            req.tag.clone(),
                            summary,
                            Some(score_str.clone()),
                            Some(res.probability),
                            Some(res.score),
                            latency_ms,
                        );
                    }
                    self.emit_event(
                        "jev.decided",
                        json!({
                            "kind": "score",
                            "tag": req.tag,
                            "choice": score_str,
                            "probability": res.probability,
                            "latencyMs": res.latency_ms,
                        }),
                    );
                    self.sync_bridge_state();
                    Ok(res)
                }
                Err(err) => {
                    let clean = sanitize_error(&err, cfg.api_key.as_deref());
                    self.record_failure("score", req.tag, &clean, latency_ms);
                    Err(clean)
                }
            },
            Err((err, should_record)) => {
                let latency_ms = started.elapsed().as_millis() as u64;
                if should_record {
                    self.record_failure("score", req.tag, &err, latency_ms);
                }
                Err(err)
            }
        }
    }

    fn record_failure(&self, kind: &str, tag: Option<String>, error: &str, latency_ms: u64) {
        {
            let mut m = self.metrics.lock().unwrap_or_else(|p| p.into_inner());
            m.record_failure(kind, tag.clone(), error.to_string(), latency_ms);
        }
        self.emit_event(
            "jev.failed",
            json!({
                "kind": kind,
                "tag": tag,
                "error": error,
            }),
        );
        self.sync_bridge_state();
    }

    async fn execute_api(
        &self,
        cfg: &JevConfig,
        payload: &Value,
    ) -> Result<(Value, u64), (String, bool)> {
        let Some(api_key) = cfg
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        else {
            return Err((
                "尚未配置 Jev 接口口令，请前往「插件设置」填入 Jev 接口口令。".to_string(),
                false,
            ));
        };

        let endpoint = cfg.endpoint();
        let timeout = Duration::from_millis(cfg.timeout_ms);
        let started = Instant::now();

        let resp = self
            .http
            .post(&endpoint)
            .timeout(timeout)
            .bearer_auth(api_key)
            .header("Content-Type", "application/json")
            .json(payload)
            .send()
            .await
            .map_err(|e| {
                let clean = sanitize_error(&format!("请求 Jev 接口失败：{e}"), Some(api_key));
                (clean, true)
            })?;

        let status = resp.status();
        let body_text = resp.text().await.map_err(|e| {
            let clean = sanitize_error(&format!("读取 Jev 响应失败：{e}"), Some(api_key));
            (clean, true)
        })?;

        let latency_ms = started.elapsed().as_millis() as u64;

        if !status.is_success() {
            let detail = serde_json::from_str::<Value>(&body_text)
                .ok()
                .and_then(|v| v.get("error").cloned())
                .map(|e| format_api_error(&e))
                .unwrap_or_else(|| body_text.clone());
            let clean = sanitize_error(
                &format!("Jev 接口返回 HTTP {}：{}", status.as_u16(), detail),
                Some(api_key),
            );
            return Err((clean, true));
        }

        let parsed: Value = serde_json::from_str(&body_text).map_err(|e| {
            let clean = sanitize_error(&format!("Jev 响应不是有效 JSON：{e}"), Some(api_key));
            (clean, true)
        })?;

        Ok((parsed, latency_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_builders_produce_expected_systemone_shapes() {
        let cfg = JevConfig::default();

        let choice_req = ChooseRequest {
            context: json!({ "inTeamfight": true }),
            options: vec![
                ChoiceOption {
                    id: "stay_silent".into(),
                    description: Some("保持安静".into()),
                },
                ChoiceOption {
                    id: "react_game".into(),
                    description: None,
                },
            ],
            instructions: Some("选最合适的策略".into()),
            persona: None,
            preference_note: Some("团战不打扰".into()),
            tag: Some("test".into()),
        };
        let choice_payload = build_choice_payload(&cfg, &choice_req);
        assert_eq!(choice_payload["model"], "jev-latest");
        assert_eq!(
            choice_payload["state"]["persona"],
            cfg.persona_fallback.as_str()
        );
        assert_eq!(choice_payload["state"]["preferenceNote"], "团战不打扰");
        assert_eq!(choice_payload["questions"]["decision"]["type"], "choice");
        assert_eq!(
            choice_payload["questions"]["decision"]["criteria"]["stay_silent"],
            "保持安静"
        );
        assert_eq!(
            choice_payload["questions"]["decision"]["criteria"]["react_game"],
            Value::Null
        );

        let noul_req = YesNoRequest {
            context: json!("玩家刚刚赢下一局排位"),
            question: "现在是否适合夸奖一句？".into(),
            threshold: 0.7,
            true_label: Some("适合夸奖".into()),
            false_label: Some("暂不打扰".into()),
            tag: None,
        };
        let noul_payload = build_noul_payload(&cfg, &noul_req);
        assert_eq!(noul_payload["questions"]["decision"]["type"], "noul");
        assert_eq!(
            noul_payload["questions"]["decision"]["criteria"]["true"],
            "适合夸奖"
        );

        let score_req = ScoreRequest {
            context: json!({ "hpPercent": 15 }),
            question: "当前局势紧张程度".into(),
            levels: vec!["轻松".into(), "紧张".into(), "极危急".into()],
            tag: None,
        };
        let score_payload = build_score_payload(&cfg, &score_req);
        assert_eq!(score_payload["questions"]["decision"]["type"], "score");
        assert_eq!(
            score_payload["questions"]["decision"]["criteria"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn response_parsers_handle_choice_noul_and_score() {
        let choice_raw = json!({
            "answers": {
                "decision": {
                    "type": "choice",
                    "choice": "stay_silent",
                    "confidence": 0.91,
                    "probabilities": {
                        "stay_silent": 0.93,
                        "react_game": 0.07
                    }
                }
            }
        });
        let c = parse_choice_response(&choice_raw, "jev-latest", 120).unwrap();
        assert_eq!(c.choice, "stay_silent");
        assert_eq!(c.probability, 0.93);
        assert_eq!(c.confidence, 0.91);
        assert_eq!(c.latency_ms, 120);

        let noul_raw = json!({
            "answers": {
                "decision": {
                    "type": "noul",
                    "noul": 0.78
                }
            }
        });
        let y = parse_noul_response(&noul_raw, 0.72, "jev-latest", 95).unwrap();
        assert!(y.yes);
        assert_eq!(y.probability, 0.78);
        assert_eq!(y.threshold, 0.72);

        let n_low = parse_noul_response(&noul_raw, 0.85, "jev-latest", 95).unwrap();
        assert!(!n_low.yes);

        let score_raw = json!({
            "answers": {
                "decision": {
                    "type": "score",
                    "score": 2.15,
                    "confidence": 0.88,
                    "probabilities": { "0": 0.05, "1": 0.15, "2": 0.80 },
                    "legend": { "0": "低", "1": "中", "2": "高" }
                }
            }
        });
        let s = parse_score_response(&score_raw, "jev-latest", 110).unwrap();
        assert_eq!(s.score, 2.15);
        assert_eq!(s.probability, 0.80);
        assert_eq!(s.confidence, 0.88);
        assert_eq!(s.legend.get("2").map(String::as_str), Some("高"));
    }
}
