//! Jev 决策引擎 MCP 工具实现。

use std::collections::HashSet;

use serde_json::{json, Map, Value};

use crate::client::{ChoiceOption, ChooseRequest, JevEngine, ScoreRequest, YesNoRequest};

const DEFAULT_SCORE_LEVELS: &[&str] = &[
    "1 - 极低 / 不推荐",
    "2 - 较低",
    "3 - 一般 / 中立",
    "4 - 较高",
    "5 - 极高 / 非常合适",
];

#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutput {
    pub text: String,
    pub structured: Value,
}

pub type ToolOutcome = Result<ToolOutput, String>;

pub fn result_to_mcp_json(outcome: ToolOutcome) -> Value {
    match outcome {
        Ok(out) => json!({
            "content": [{"type": "text", "text": out.text}],
            "structuredContent": out.structured,
            "isError": false,
        }),
        Err(msg) => json!({
            "content": [{"type": "text", "text": msg}],
            "isError": true,
        }),
    }
}

pub async fn call(
    engine: &JevEngine,
    name: &str,
    args: &Map<String, Value>,
) -> Option<ToolOutcome> {
    Some(match name {
        "jev.choose" => choose(engine, args).await,
        "jev.yes_no" => yes_no(engine, args).await,
        "jev.score" => score(engine, args).await,
        "jev.status" => status(engine).await,
        _ => return None,
    })
}

fn parse_context(args: &Map<String, Value>) -> Result<Value, String> {
    let Some(ctx) = args.get("context") else {
        return Err("缺少必填参数 context（当前上下文状态）".to_string());
    };
    match ctx {
        Value::String(s) if s.trim().is_empty() => Err("参数 context 不能为空字符串".to_string()),
        Value::String(_) | Value::Object(_) => Ok(ctx.clone()),
        _ => Err("参数 context 必须是字符串或 JSON 对象".to_string()),
    }
}

fn opt_non_empty_str(args: &Map<String, Value>, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

async fn choose(engine: &JevEngine, args: &Map<String, Value>) -> ToolOutcome {
    let context = parse_context(args)?;
    let Some(raw_options) = args.get("options").and_then(Value::as_array) else {
        return Err("缺少必填参数 options（候选项数组）".to_string());
    };
    if raw_options.len() < 2 || raw_options.len() > 20 {
        return Err("参数 options 需要包含 2 到 20 个候选项".to_string());
    }

    let descriptions_map = args.get("descriptions").and_then(Value::as_object);
    let mut seen_ids = HashSet::new();
    let mut options = Vec::with_capacity(raw_options.len());

    for item in raw_options {
        let (id, inline_desc) = match item {
            Value::String(s) => (s.trim().to_string(), None),
            Value::Object(obj) => {
                let id = obj
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default()
                    .to_string();
                let desc = obj
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                (id, desc)
            }
            _ => return Err("options 数组元素必须是字符串或包含 id 的对象".to_string()),
        };

        if id.is_empty() {
            return Err("options 中存在空的选项 id".to_string());
        }
        if !seen_ids.insert(id.clone()) {
            return Err(format!("options 中存在重复的选项 id：{id}"));
        }

        let fallback_desc = descriptions_map
            .and_then(|m| m.get(&id))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        options.push(ChoiceOption {
            id,
            description: inline_desc.or(fallback_desc),
        });
    }

    let req = ChooseRequest {
        context,
        options,
        instructions: opt_non_empty_str(args, "instructions"),
        persona: opt_non_empty_str(args, "persona"),
        preference_note: opt_non_empty_str(args, "preferenceNote"),
        tag: opt_non_empty_str(args, "tag"),
    };

    let res = engine.choose(req).await?;
    let text = format!(
        "Jev 决策选中：{}（校准概率 {:.1}%，置信度 {:.1}%，耗时 {}ms）",
        res.choice,
        res.probability * 100.0,
        res.confidence * 100.0,
        res.latency_ms
    );
    Ok(ToolOutput {
        text,
        structured: serde_json::to_value(res).unwrap_or_else(|_| json!({})),
    })
}

async fn yes_no(engine: &JevEngine, args: &Map<String, Value>) -> ToolOutcome {
    let context = parse_context(args)?;
    let Some(question) = opt_non_empty_str(args, "question") else {
        return Err("缺少必填参数 question（布尔判断问题）".to_string());
    };
    let threshold = match args.get("threshold") {
        None => 0.5,
        Some(v) => {
            let Some(t) = v.as_f64() else {
                return Err("参数 threshold 必须是 0 到 1 之间的数字".to_string());
            };
            if !t.is_finite() || !(0.0..=1.0).contains(&t) {
                return Err("参数 threshold 必须在 0 到 1 之间".to_string());
            }
            t
        }
    };

    let req = YesNoRequest {
        context,
        question,
        threshold,
        true_label: opt_non_empty_str(args, "trueLabel"),
        false_label: opt_non_empty_str(args, "falseLabel"),
        tag: opt_non_empty_str(args, "tag"),
    };

    let res = engine.yes_no(req).await?;
    let text = format!(
        "Jev 判断结论：{}（校准概率 {:.1}%，阈值 {:.1}%，耗时 {}ms）",
        if res.yes { "是 (true)" } else { "否 (false)" },
        res.probability * 100.0,
        res.threshold * 100.0,
        res.latency_ms
    );
    Ok(ToolOutput {
        text,
        structured: serde_json::to_value(res).unwrap_or_else(|_| json!({})),
    })
}

async fn score(engine: &JevEngine, args: &Map<String, Value>) -> ToolOutcome {
    let context = parse_context(args)?;
    let Some(question) = opt_non_empty_str(args, "question") else {
        return Err("缺少必填参数 question（连续打分维度）".to_string());
    };

    let levels = match args.get("levels") {
        None => DEFAULT_SCORE_LEVELS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        Some(v) => {
            let Some(arr) = v.as_array() else {
                return Err("参数 levels 必须是字符串数组".to_string());
            };
            if arr.len() < 2 || arr.len() > 10 {
                return Err("参数 levels 需要包含 2 到 10 个等级描述".to_string());
            }
            let mut parsed = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                    return Err("参数 levels 的每一项都必须是非空字符串".to_string());
                };
                parsed.push(s.to_string());
            }
            parsed
        }
    };

    let req = ScoreRequest {
        context,
        question,
        levels,
        tag: opt_non_empty_str(args, "tag"),
    };

    let res = engine.score(req).await?;
    let text = format!(
        "Jev 连续打分：{:.2}（峰值概率 {:.1}%，置信度 {:.1}%，耗时 {}ms）",
        res.score,
        res.probability * 100.0,
        res.confidence * 100.0,
        res.latency_ms
    );
    Ok(ToolOutput {
        text,
        structured: serde_json::to_value(res).unwrap_or_else(|_| json!({})),
    })
}

async fn status(engine: &JevEngine) -> ToolOutcome {
    let snap = engine.status_snapshot();
    let hit_pct = snap.hit_rate * 100.0;
    let text = if snap.configured {
        format!(
            "Jev 引擎已配置（模型 {}），累计调用 {} 次，成功率 {:.1}%，平均耗时 {}ms，最近记录 {} 条。",
            snap.model,
            snap.total_calls,
            hit_pct,
            snap.avg_latency_ms,
            snap.recent_decisions.len()
        )
    } else {
        "Jev 引擎尚未配置接口口令，请前往「插件设置」填入 Jev 接口口令。".to_string()
    };
    Ok(ToolOutput {
        text,
        structured: serde_json::to_value(snap).unwrap_or_else(|_| json!({})),
    })
}
