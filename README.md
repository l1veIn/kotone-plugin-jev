# kotone-plugin-jev

[Kotone](https://github.com/l1veIn/kotone) 的 **Jev 决策引擎** 插件，遵循 **Kotone 插件标准 0.2**。接入 **TypeSafe AI Jev System-1**（并兼容 OpenRouter Decisions API 与自定义网关），为伙伴和自动化提供低延迟、校准概率化的决策门控能力。

- 单个独立可执行文件（Rust + `reqwest` rustls-tls），无需安装 Node.js 或 Python；
- 兼容 TypeSafe AI 官方接口（`/v1/systemone`）、OpenRouter（`/api/alpha/decisions`）与自定义网关自动地址解析；
- 提供 `jev.choose`（选项决策）、`jev.yes_no`（布尔判断）、`jev.score`（连续打分）与 `jev.status`（引擎状态与最近 50 条决策记录）四个 MCP 工具；
- 内置 15 秒级时间戳刷新 ticker（`state("jev.nowUnixMs")`），配合双层自适应 Luau 自动化（`proactive-idle.luau` 与 `proactive-event.luau`，默认关闭）实现零浪费前置门控、指数退避冷却与严格免打扰控制；
- 内置无闪烁 MCP App 控制台（`ui://jev/home`），支持中英双语切换、实时指标遥测、交互式决策测试与最近决策历史追踪；
- MIT 许可证。

## 功能概览

### 工具（`[[tools]]`）

| 工具 | 影响分级 | 说明 | 参数 |
| --- | --- | --- | --- |
| `jev.choose` | `external` | 多选项校准概率决策 | `context`（必填）、`options`（必填）、`descriptions`、`instructions`、`persona`、`preferenceNote`、`tag` |
| `jev.yes_no` | `external` | 布尔概率判断与阈值判定 | `context`（必填）、`question`（必填）、`threshold`、`trueLabel`、`falseLabel`、`tag` |
| `jev.score` | `external` | 有序等级与连续分值评估 | `context`（必填）、`question`（必填）、`levels`、`tag` |
| `jev.status` | `read` | 查看配置状态、统计指标与最近 50 条记录 | 无 |

### 事件（`[[events]]`）与共享状态（`[state]`）

- `jev.decided`：决策完成时触发（`kind`、`tag`、`choice`、`probability`、`latencyMs`）
- `jev.failed`：决策请求失败时触发（`kind`、`tag`、`error`）
- 状态表 `[state]`：`configured`、`model`、`totalCalls`、`successCalls`、`failedCalls`、`hitRate`、`avgLatencyMs`、`lastLatencyMs`、`nowUnixMs`、`lastError`

### 自带的自动化（`automations/`）

- `proactive-idle.luau`（默认关闭）：每分钟执行零开销前置门控（检查配置、收听状态、忙闲状态、连续未回复上限与指数退避冷却），通过后再调用 `jev.choose` 决定是否唤醒伙伴，并映射到固定静态中文提示词。
- `proactive-event.luau`（默认关闭）：监听 `game-library.started` 与 `game-library.stopped`，经过免打扰与冷却校验后由 `jev.choose` 判定开局/关局时是否适合轻声反应。

### MCP App 页面（`ui://jev/home`）

- 实时遥测看板（累计调用、成功率、平均耗时、最近耗时、模型与目标端点）
- 交互式 `jev.choose` 决策试验台（直接输入上下文、候选项、准则与偏好备注查看各选项校准概率条）
- 最近 50 条决策历史追踪与状态筛选（全部 / 成功 / 失败）
- 可折叠使用引导与直达插件设置入口

## 安装到 Kotone

```sh
kotone-cli plugin install market:jev
# 或从 GitHub Releases / npm 安装：
kotone-cli plugin install https://github.com/l1veIn/kotone-plugin-jev
```

## 编译与测试

```sh
cargo test
cargo build --release
```

---

## English

**Jev Decision Engine** plugin for [Kotone](https://github.com/l1veIn/kotone), built on **MCP 2025-11-25** and **Kotone Plugin Standard 0.2**. Powered by **TypeSafe AI Jev System-1** (with OpenRouter Decisions API & custom gateway support) for ultra-fast, calibrated-probability gating and decision making.

- Single standalone Rust binary (`rustls-tls`, zero Node.js/Python runtime required);
- Automatic endpoint resolution for TypeSafe AI (`/v1/systemone`), OpenRouter (`/api/alpha/decisions`), and custom gateways;
- Exposes 4 MCP tools (`jev.choose`, `jev.yes_no`, `jev.score`, `jev.status`), live telemetry state (`jev.nowUnixMs`), anti-flicker MCP App dashboard (`ui://jev/home`), skill guide (`skills/jev-decision/SKILL.md`), and two adaptive Luau automations (`proactive-idle`, `proactive-event`, disabled by default).

MIT licensed.
