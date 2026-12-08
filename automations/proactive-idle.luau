--[[kotone
id = "proactive-idle"
name = "空闲主动陪伴（Jev 门控）"
description = "每分钟执行零开销免打扰预检后，由 Jev System-1 判断当前是否适合轻声搭话，并遵守指数退避冷却。"
schedule = "* * * * *"
default_enabled = false

[[params]]
id = "min_cooldown_sec"
type = "number"
label = "基础冷却时间（秒）"
description = "两次主动搭话之间的最短基础冷却秒数；连续未获回复时按 2 的幂指数退避（最大 16 倍）。"
default = 600
min = 60
max = 7200
tags = ["冷却", "频率"]

[[params]]
id = "threshold"
type = "number"
label = "决策概率门槛"
description = "Jev 选中某项搭话意图的校准概率必须达到该门槛才真正唤醒伙伴，调高更克制。"
default = 0.72
min = 0.5
max = 0.98
tags = ["门槛", "克制"]

[[params]]
id = "max_unanswered"
type = "number"
label = "连续未回复上限"
description = "玩家连续未回复主动搭话达到此次数后停止主动发起，直到玩家再次开口。"
default = 2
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
label = "打扰时机偏好"
description = "传给 Jev 的场景偏好备注，说明玩家什么时候欢迎搭话、什么时候需要安静。"
default = "团战和紧张操作时别打扰，回泉水、游戏刚结束或桌面空闲时可以自然聊一句"
tags = ["偏好", "人设"]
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
  local max_unanswered = math.floor(tonumber(args.max_unanswered) or 2)
  local unanswered = tonumber(companion.unansweredProactiveCount) or 0
  if unanswered >= max_unanswered then
    return
  end
  local last_proactive = tonumber(companion.lastProactiveAtMs)
  local last_user = tonumber(companion.lastUserMessageAtMs)
  local base_cd_ms = (tonumber(args.min_cooldown_sec) or 600) * 1000
  local exp = math.min(unanswered, 4)
  local backoff_ms = base_cd_ms * (2 ^ exp)
  if now_ms > 0 and last_proactive and last_proactive > 0 then
    if (now_ms - last_proactive) < backoff_ms then
      return
    end
  end
  if now_ms > 0 and last_user and last_user > 0 then
    if (now_ms - last_user) < 60000 then
      return
    end
  end
  if type(companion.personaSummary) == "string" and companion.personaSummary ~= "" then
    persona = companion.personaSummary
  end
end

local ctx = {
  trigger = "proactive_idle",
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
      { id = "stay_silent", description = "玩家正在专注、紧张操作或暂无合适话题，保持安静不打扰" },
      { id = "react_game", description = "正在游玩游戏或刚结束对局，适合自然聊一句游戏相关反应" },
      { id = "react_stream", description = "直播间处于开播活跃状态，适合顺着当前氛围聊一句" },
      { id = "casual_checkin", description = "桌面节奏轻松空闲，适合温和打个招呼或日常关心" },
      { id = "encourage", description = "玩家可能有点累或刚经历波折，适合给一句简短鼓励" },
    },
    instructions = "判断此刻是否适合桌面伙伴主动开口搭话；若存在打扰风险或不确定时机是否合适，请优先选择 stay_silent。",
    persona = persona,
    preferenceNote = args.preference_note,
    tag = "proactive_idle",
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
  ask("结合当前游戏状态，用符合你性格的一两句简短自然的话和玩家轻松聊一句，注意别打扰操作。")
elseif choice == "react_stream" then
  ask("结合当前直播间状态，用符合你性格的一两句简短自然的话和玩家顺便聊一句。")
elseif choice == "casual_checkin" then
  ask("趁现在桌面节奏比较轻松，用符合你性格的一两句温柔自然的话和玩家打个招呼。")
elseif choice == "encourage" then
  ask("用符合你性格的一两句温暖轻松的话鼓励一下玩家，简短自然即可。")
end
