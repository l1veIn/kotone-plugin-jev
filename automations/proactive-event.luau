--[[kotone
id = "proactive-event"
name = "游戏启停智能搭话（Jev 门控）"
description = "检测到游戏启动或关闭事件时，经过免打扰与冷却预检后由 Jev 判断是否适合自然搭话。"
on = { event = ["game-library.started", "game-library.stopped"], cooldown_seconds = 90, mode = "single" }
default_enabled = false

[[params]]
id = "threshold"
type = "number"
label = "决策概率门槛"
description = "Jev 选中某项搭话意图的校准概率达到该门槛才真正唤醒伙伴。"
default = 0.72
min = 0.5
max = 0.98
tags = ["门槛", "克制"]

[[params]]
id = "min_cooldown_sec"
type = "number"
label = "最短冷却时间（秒）"
description = "两次主动搭话之间的基础冷却秒数，连续未回复时按指数退避。"
default = 180
min = 30
max = 3600
tags = ["冷却", "频率"]

[[params]]
id = "max_unanswered"
type = "number"
label = "连续未回复上限"
description = "玩家连续未回复主动搭话达到此次数后保持安静，直到玩家再次发言。"
default = 3
min = 1
max = 10
tags = ["免打扰", "上限"]

[[params]]
id = "allowed_intents"
type = "string"
label = "允许的主动意图"
description = "逗号分隔的允许意图白名单（react_game, react_stream, casual_checkin, encourage）。"
default = "react_game,react_stream,casual_checkin,encourage"
tags = ["意图", "过滤"]

[[params]]
id = "preference_note"
type = "string"
label = "启停时机偏好"
description = "传给 Jev 的场景偏好提示，指导游戏开局或退出时如何判断是否开口。"
default = "游戏刚启动或刚结束结算时可以轻声关心或接梗一句，若玩家正忙于其他对话或刚切回工作则保持安静"
tags = ["偏好", "游戏"]
]]

if state("jev.configured") ~= true then
  return
end

local now_ms = tonumber(state("jev.nowUnixMs")) or 0

local hearing = state("kotone.hearing")
if type(hearing) == "table" and type(hearing.listening) == "table" then
  for _, item in ipairs(hearing.listening) do
    if type(item) == "table" then
      if item.by == "companion" or item.by == "automation" then
        return
      end
      if item.by == "plugin" and item.source == "mic" then
        return
      end
    end
  end
end

local companion = state("kotone.companion")
local persona = nil
if type(companion) == "table" then
  if companion.busy == true then
    return
  end
  local max_unanswered = math.floor(tonumber(args.max_unanswered) or 3)
  local unanswered = tonumber(companion.unansweredProactiveCount) or 0
  if unanswered >= max_unanswered then
    return
  end
  local last_proactive = tonumber(companion.lastProactiveAtMs)
  local base_cd_ms = (tonumber(args.min_cooldown_sec) or 180) * 1000
  local exp = math.min(unanswered, 4)
  local backoff_ms = base_cd_ms * (2 ^ exp)
  if now_ms > 0 and last_proactive and last_proactive > 0 then
    if (now_ms - last_proactive) < backoff_ms then
      return
    end
  end
  if type(companion.personaSummary) == "string" and companion.personaSummary ~= "" then
    persona = companion.personaSummary
  end
end

local ctx = {
  trigger = "game_lifecycle_event",
  nowUnixMs = now_ms,
  playing = state("kotone.playing"),
  gameLibrary = state("game-library"),
  music = state("music"),
  lol = state("lol"),
  cs2 = state("cs2"),
  bilibiliLive = state("bilibili-live"),
}

local ok, res = pcall(function()
  return tool("jev.choose", {
    context = ctx,
    options = {
      { id = "stay_silent", description = "此时不适合打扰（例如刚误开、正在忙或状态不明），保持安静" },
      { id = "react_game", description = "游戏状态刚发生明显变化（开局或结束），适合轻声聊一句游戏话题" },
      { id = "react_stream", description = "当前直播间氛围活跃，适合顺带聊一句直播动态" },
      { id = "casual_checkin", description = "游戏结束后适合轻松寒暄一句或提醒休息" },
      { id = "encourage", description = "适合用一句简短鼓励陪伴玩家" },
    },
    instructions = "结合刚刚发生的游戏启停状态，判断此刻是否适合桌面伙伴轻声开口；拿不准或有打扰风险时选 stay_silent。",
    persona = persona,
    preferenceNote = args.preference_note,
    tag = "proactive_event",
  })
end)

if not ok or type(res) ~= "table" then
  return
end

local choice = res.choice
local prob = tonumber(res.probability) or 0
local threshold = tonumber(args.threshold) or 0.72
if type(choice) ~= "string" or choice == "stay_silent" or prob < threshold then
  return
end

local function intent_allowed(allowed_csv, target)
  if type(allowed_csv) ~= "string" then
    return false
  end
  for part in string.gmatch(allowed_csv, "([^,]+)") do
    local trimmed = (part:gsub("^%s+", ""):gsub("%s+$", ""))
    if trimmed == target then
      return true
    end
  end
  return false
end

if not intent_allowed(args.allowed_intents or "", choice) then
  return
end

if choice == "react_game" then
  ask("游戏状态刚刚发生变化，用符合你性格的一两句简短自然的话回应一下玩家。")
elseif choice == "react_stream" then
  ask("结合当前直播间状态，用符合你性格的一两句简短自然的话和玩家聊一句。")
elseif choice == "casual_checkin" then
  ask("趁着游戏刚切出或结束，用符合你性格的一两句轻松关心的话和玩家聊一句。")
elseif choice == "encourage" then
  ask("用符合你性格的一两句温暖鼓励的话陪伴玩家。")
end
