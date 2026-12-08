---
name: jev-decision
description: 需要由 Jev System-1 超快智能决策模型进行多选项门控、布尔阈值判断、连续打分评估或排查 Jev 引擎运行状态时先读这个技能。
---

# Jev 决策引擎

通过 `jev.*` 系列工具接入 TypeSafe AI Jev System-1（或 OpenRouter / 兼容网关），以极低延迟获取带校准概率与置信度的结构化决策，用于主动陪伴门控、意图路由与实时局面打分。

## 工具清单

- `jev.choose`（对外）：多选项校准概率决策。参数：
  - `context`（必填）：当前上下文状态（字符串或结构化对象）；
  - `options`（必填）：2 到 20 个候选项（字符串数组，或 `{ id, description }` 对象数组）；
  - `descriptions`（可选）：各选项 `id` 的补充说明映射；
  - `instructions`（可选）：补充决策准则；
  - `persona`（可选）：角色性格简述（缺省时自动使用插件设置里的 `persona_fallback`）；
  - `preferenceNote`（可选）：玩家偏好备注（例如团战专注时不打扰）；
  - `tag`（可选）：场景标签，会记录到 `jev.decided` 事件与面板历史。
- `jev.yes_no`（对外）：布尔概率判断（`noul`）。参数：`context`（必填）、`question`（必填）、`threshold`（0..1，默认 `0.5`）、`trueLabel`、`falseLabel`、`tag`。
- `jev.score`（对外）：连续打分（`score`）。参数：`context`（必填）、`question`（必填）、`levels`（可选 2..10 个从低到高描述字符串）、`tag`。
- `jev.status`（只读）：查看是否已配置 Jev 接口口令、目标请求地址、当前模型、累计调用与成功率、平均耗时、`nowUnixMs` 与最近 50 条决策记录。

## 共享状态字段（`state("jev.*")`）

- `jev.configured`：是否已配置有效的 Jev 接口口令（布尔值）
- `jev.model`：当前模型名称
- `jev.totalCalls` / `jev.successCalls` / `jev.failedCalls` / `jev.hitRate`
- `jev.avgLatencyMs` / `jev.lastLatencyMs` / `jev.lastError`
- `jev.nowUnixMs`：每 15 秒及每次调用刷新的当前 Unix 毫秒时间戳（供自带自动化计算冷却退避）

## 使用建议

1. 引导或调用前先检查 `state("jev.configured")` 或 `jev.status`；未配置时请提示玩家打开「Jev 决策引擎 → 插件设置」填入 Jev 接口口令（由系统密码库保管）。
2. 在自动化门控场景中优先使用 `jev.choose`，将 `"stay_silent"` 作为保底静音选项，并结合校准概率门槛（如 `>= 0.72`）与 `kotone.companion` 忙闲状态控制打扰频率。
3. 内置的 `proactive-idle` 与 `proactive-event` 自动化默认关闭，玩家可在 Kotone「自动化」页按需开启并调整冷却时间与偏好提示。
