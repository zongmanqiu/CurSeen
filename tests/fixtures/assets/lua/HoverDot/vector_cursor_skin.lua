-- 官方参考皮肤模板：VectorSkin（纯矢量箭头 + 五键色标 + 速度拉伸 + 可选尾迹 + 摇一摇定位）
-- 目标宿主通道：HoverDot 非 png（stem ~= "png"）。
-- 契约要点（全部对齐 CurSeen 宿主源码）：
--  1) init() 收 0 个参数；参数从回调第 4 参 params 读取，兜底 `params.x or default`。
--  2) on_mouse_down(button, x, y, params) / on_mouse_up(button, x, y, params) 都是 4 参（无 t）。
--  3) step(dt, t, params) 的 dt 固定 1/120s；draw(ctx, params) 返回正数毫秒=请求续帧，返回 nil=不请求。
--     要在「0fps 休眠」时皮肤仍留在屏上，最后一拍必须照常画出干净皮肤后再返回 nil（Idle 不清屏、不 park）。
--  4) 主体填充用 ctx:polygon（SourceOver），不用 fill_polygon / plus_circle / diamond_rot（Blend::Plus 白底发白）。
--  5) hex_to_rgb 返回 (r,g,b,a) 四值（#RRGGBBAA 顺序是 R,G,B,A）；宿主 lerp 会把 t 夹在 [0,1]，外插必须手写 a+(b-a)*k。
--  6) 重要：真实 HoverDot 只在指针移动时调 move_to 刷新 cursor_vx/vy，静止时全局 cursor_vx 会残留旧值！
--     所以速度拉伸必须在脚本内用 cursor_x/y 位移与 wall_ms 自算平滑速度并让它收敛回 0；测静止用 wall_ms。
--  7) 默认 hide_cursor = false：覆盖层在菜单让位/全屏让位/非 OCR_NORMAL 角色下若隐藏系统箭头会丢指针或双光标。

effect_name = "矢量光标皮肤"
name = "矢量光标皮肤"
role = "effect"
hide_cursor = false

function schema()
  return {
    { key = "mode", label = "工作模式（companion=保留原生箭头的外环增强 / replace=自绘箭头主体）", type = "choice", choices = {"companion", "replace"}, default = "companion" },
    { key = "size", label = "尺寸基准（像素）", type = "float", min = 12, max = 48, step = 1, default = 22 },
    { key = "fill_color", label = "常态填充", type = "color", alpha = true, default = "#FFFFFFFF" },
    { key = "hover_color", label = "悬停填充", type = "color", alpha = true, default = "#5AC8FAFF" },
    { key = "outline_color", label = "描边颜色", type = "color", alpha = true, default = "#202024FF" },
    { key = "press_scale", label = "按下收缩幅度", type = "float", min = 0, max = 0.5, step = 0.05, default = 0.20 },
    { key = "speed_stretch", label = "速度拉伸强度", type = "float", min = 0, max = 1.0, step = 0.05, default = 0.35 },
    { key = "trail_dots", label = "运动尾迹点数（0=关闭最省）", type = "int", min = 0, max = 16, step = 1, default = 0 },
    { key = "shake_locate", label = "摇一摇找指针", type = "bool", default = true },
  }
end

-- 基础箭头轮廓（单位坐标，热点 (0,0) 位于尖端）：7 点简单实心多边形
local BASE_ARROW = {
  {0.0, 0.0}, {0.0, 1.00}, {0.25, 0.76}, {0.42, 1.18},
  {0.58, 1.11}, {0.42, 0.70}, {0.72, 0.70},
}

-- 五键配色（R,G,B）：左蓝、右绿、中橙、X1 紫、X2 品红
local BTN_COLOR = {
  left = {40, 150, 255}, right = {60, 205, 115}, middle = {255, 170, 40},
  x1 = {170, 110, 255}, x2 = {235, 95, 175},
}

local pressed = {}
local last_press_wall = 0
local pulse = 0.0            -- 按下脉冲 1→0
local stretch_x, stretch_y = 1.0, 1.0 -- 平滑后的按下收缩缩放
local cur_stretch = 0.0      -- 当前平滑后的速度拉伸量（收敛到 0 才允许 Idle）
local last_draw_wall = nil
local last_draw_x, last_draw_y = nil, nil
local last_ux, last_uy = 1.0, 0.0
local trail = {}             -- 尾迹点 {x,y,life}
local trail_active = false

-- 摇一摇状态（纯 Lua 实现，无需宿主 shake 信号；用 wall_ms 计时）
local shake_armed = false
local shake_last_move_wall = 0
local shake_last_dir = 0
local shake_travel = 0.0
local shake_last_x = nil
local shake_cooldown_until = 0
local ring_t = nil           -- 非 nil 表示定位环正在播放（0→1）

local function finite(v, fallback)
  if type(v) ~= "number" or v ~= v or v == math.huge or v == -math.huge then
    return fallback
  end
  return v
end

local function any_pressed()
  for _, v in pairs(pressed) do
    if v then return true end
  end
  return false
end

local function clear_press()
  for k in pairs(pressed) do pressed[k] = false end
end

function init()
  -- 宿主 init() 调用时不传参数（engine.rs f.call(())），此处只重置状态
  clear_press()
  last_press_wall = 0
  pulse = 0.0
  stretch_x, stretch_y = 1.0, 1.0
  cur_stretch = 0.0
  last_draw_wall = nil
  last_draw_x, last_draw_y = nil, nil
  last_ux, last_uy = 1.0, 0.0
  trail = {}
  trail_active = false
  shake_armed = false
  shake_last_move_wall = 0
  shake_last_dir = 0
  shake_travel = 0.0
  shake_last_x = nil
  shake_cooldown_until = 0
  ring_t = nil
end

function on_mouse_down(button, x, y, params)
  if BTN_COLOR[button] == nil then
    button = "left"
  end
  pressed[button] = true
  pulse = 1.0
  last_press_wall = wall_ms
end

function on_mouse_up(button, x, y, params)
  pressed[button] = false
  if not any_pressed() then
    last_press_wall = 0
  end
end

local function update_shake(x, params)
  params = params or {}
  local shake_on = params.shake_locate
  if shake_on == nil then shake_on = true end
  if not shake_on then
    ring_t = nil
    return false
  end
  local now = wall_ms
  if shake_last_x == nil then
    shake_last_x = x
    shake_last_move_wall = now
    return false
  end
  local dx = x - shake_last_x
  shake_last_x = x
  if math.abs(dx) > 0.5 then
    local dir = dx > 0 and 1 or -1
    if shake_last_dir ~= 0 and dir ~= shake_last_dir then
      -- 方向反转：只有当反转前同向累计幅度足够大才计一次有效摆，防止手抖误触
      if math.abs(shake_travel) >= 45.0 and now >= shake_cooldown_until and shake_armed then
        ring_t = 0.0
        shake_cooldown_until = now + 1500
        shake_armed = false
        shake_travel = 0.0
      else
        shake_travel = dx
      end
    else
      -- 同向累计（带 400ms 窗口衰减，避免很久前的小幅移动累积进来）
      if now - shake_last_move_wall < 350 then
        shake_travel = shake_travel + dx
      else
        shake_travel = dx
      end
    end
    shake_last_dir = dir
    shake_last_move_wall = now
  elseif now - shake_last_move_wall > 700 then
    -- 静止超过 0.7s 后重新武装（参考官方 locate.lua 的「先静止再武装」防误触思路）
    shake_armed = true
    shake_travel = 0.0
    shake_last_dir = 0
  end

  if ring_t ~= nil then
    ring_t = ring_t + (1.0 / 60.0) * 1.1
    if ring_t >= 1.0 then
      ring_t = nil
      return false
    end
    return true
  end
  return false
end

function step(dt, t, params)
  params = params or {}
  -- 抬起同步与未修宿主防卡死双层保护：
  -- 1) 只要全局 mouse_down 为 false（正常宿主或 Companion 通道），立即清所有按压色标（比回调还可靠）；
  -- 2) 在漏 release 的 HoverDot 宿主上 mouse_down 会卡 true，此时仅靠第 1 条清不掉——加 20s 极限兜底：
  --    按住超 20s 强制释放色标（正常点击与数秒拖拽完全无感；若用户做超 20s 按住不动操作，仅色标提前熄灭，
  --    指针与点击本身不受任何影响）。宿主修好 on_mouse_up 转发后第 1 条 + 回调双保险，兜底几乎不会触发。
  if any_pressed() then
    if mouse_down == false or (wall_ms - last_press_wall) > 20000 then
      clear_press()
    end
  end

  -- 平滑收缩与按压脉冲（固定 dt 积分，不依赖帧率）
  local target_s = 1.0 - (any_pressed() and (params.press_scale or 0.20) or 0.0)
  local k = math.min(1.0, dt * 22.0)
  stretch_x = stretch_x + (target_s - stretch_x) * k
  stretch_y = stretch_y + (target_s - stretch_y) * k
  if pulse > 0.0 then
    pulse = math.max(0.0, pulse - dt * 5.0)
  end

  -- 运动尾迹寿命推进（与皮肤同通道自管，消散干净后才允许 Idle）
  local nmax = math.floor((params.trail_dots or 0) + 0.5)
  local any_alive = false
  if nmax > 0 then
    local px = finite(cursor_x, 0.0)
    local py = finite(cursor_y, 0.0)
    trail[#trail + 1] = {x = px, y = py, life = 1.0}
    while #trail > nmax do
      table.remove(trail, 1)
    end
  end
  local keep = {}
  for i = 1, #trail do
    local p = trail[i]
    p.life = p.life - dt * 4.5
    if p.life > 0.02 then
      keep[#keep + 1] = p
      any_alive = true
    end
  end
  trail = keep
  trail_active = any_alive

  local ring_busy = update_shake(finite(cursor_x, 0.0), params)
  -- 只要有尾迹消散或定位环播放，或者刚按下的脉冲未回零，就还需要续帧
  local need_anim = trail_active or ring_busy or pulse > 0.005
  _need_anim = need_anim
end

function draw(ctx, params)
  params = params or {}
  local mx = finite(cursor_x, 0.0)
  local my = finite(cursor_y, 0.0)
  local size = math.max(4.0, params.size or 22)
  local hover = cursor_hover == true
  -- cursor_role 精确分流：I 形 / 手形 / 缩放 / 忙碌等系统角色下系统原生提示必须可见，
  -- replace 分支不得再画完整箭头叠影，只留轻点缀（A15）。
  local role = cursor_role
  if type(role) ~= "string" then role = "arrow" end
  local interactive_role = role ~= "arrow" and role ~= "custom" and role ~= "hidden"
  local fr, fg, fb, fa = hex_to_rgb(params.fill_color or "#FFFFFFFF")
  if hover then
    fr, fg, fb, fa = hex_to_rgb(params.hover_color or "#5AC8FAFF")
  end
  -- 五键差异：宿主位掩码 mouse_buttons（左 1 / 右 2 / 中 4 / X1 8 / X2 16）是权威真源，
  -- 多键同按不串状态；缺全局时退回脚本内 pressed 表（兼容旧宿主与沙箱）。
  local mb = 0
  if type(mouse_buttons) == "number" then mb = mouse_buttons end
  local badge = nil
  if (mb & 16) ~= 0 then badge = BTN_COLOR.x2
  elseif (mb & 8) ~= 0 then badge = BTN_COLOR.x1
  elseif (mb & 4) ~= 0 then badge = BTN_COLOR.middle
  elseif (mb & 2) ~= 0 then badge = BTN_COLOR.right
  elseif (mb & 1) ~= 0 then badge = BTN_COLOR.left
  else
    for k in pairs(BTN_COLOR) do
      if pressed[k] then badge = BTN_COLOR[k] end
    end
  end
  local left_held = ((mb & 1) ~= 0) or (mb == 0 and pressed.left == true)
  if badge then
    fr, fg, fb = badge[1], badge[2], badge[3]
  end
  local or_, og, ob, oa = hex_to_rgb(params.outline_color or "#202024FF")

  -- 速度拉伸：不读全局 cursor_vx（静止时宿主保留旧值），用位移/wall_ms 自算并平滑收敛到 0
  local sx = stretch_x
  local sy = stretch_y
  local ss = math.max(0.0, math.min(1.0, params.speed_stretch or 0.35))
  local dtw = 0.016
  local dx_step, dy_step = 0.0, 0.0
  if last_draw_wall ~= nil then
    dtw = math.max(0.001, math.min(0.25, (wall_ms - last_draw_wall) / 1000.0))
    dx_step = mx - (last_draw_x or mx)
    dy_step = my - (last_draw_y or my)
  end
  last_draw_wall = wall_ms
  last_draw_x, last_draw_y = mx, my
  local step_px = math.sqrt(dx_step * dx_step + dy_step * dy_step)
  if step_px > 0.05 then
    last_ux, last_uy = dx_step / step_px, dy_step / step_px
  end
  local ux, uy = last_ux or 1.0, last_uy or 0.0
  local speed_pxs = step_px / dtw
  local target_amt = math.min(0.65, (speed_pxs / 900.0) * ss)
  local vk = math.min(1.0, dtw * 18.0)
  cur_stretch = cur_stretch + (target_amt - cur_stretch) * vk
  if step_px < 0.05 and cur_stretch < 0.004 then
    cur_stretch = 0.0
  end
  local stretch_amt = cur_stretch

  -- 1) 可选尾迹（先画底层尾迹，再画主体箭头保证主体清晰）
  if trail_active then
    for i = 1, #trail do
      local p = trail[i]
      local a = math.floor(110 * p.life)
      if a > 0 then
        ctx:circle(p.x, p.y, size * 0.16 * p.life + 1.0, fr, fg, fb, a)
      end
    end
  end

  -- 2) 定位扩散环（非主体，定位时才画）
  if ring_t ~= nil then
    local rr = size * (1.0 + ring_t * 3.2)
    local ra = math.floor(210 * (1.0 - ring_t))
    if ra > 0 then
      ctx:ring(mx, my, rr, 2.5, fr, fg, fb, ra)
      ctx:ring(mx, my, rr * 0.7, 1.5, or_, og, ob, math.floor(ra * 0.6))
    end
  end

  -- 3) 主体绘制：companion 模式画围绕系统箭头的跟随外环（不挡系统指针，菜单/全屏让位时原生箭头始终在）；
  --    replace 模式画矢量替代箭头（供宿主完成 P0 门控后开启 hide_cursor 使用）。
  local mode = params.mode or "companion"
  if mode == "companion" then
    -- 系统箭头指向左上，尖端在 (mx,my)、箭身向右下延伸；外环中心略向右下偏移套住箭身且不盖热点
    local rcx = mx + size * 0.40
    local rcy = my + size * 0.44
    local rr = size * (1.05 + (1.0 - stretch_x) * 1.4)
      * (interactive_role and 0.72 or 1.0) * (1.0 + stretch_amt * 0.35)
    local ring_a = interactive_role and math.floor(fa * 0.45) or fa
    ctx:ring(rcx, rcy, rr + 1.6, 3.6, or_, og, ob, math.min(255, math.floor(oa * 0.85)))
    ctx:ring(rcx, rcy, rr, 2.2, fr, fg, fb, ring_a)
    -- 中心小点仅作轻微指示（alpha 适中不遮系统箭头）
    if badge and not left_held then
      ctx:circle(mx + size * 1.25, my + size * 1.35, 4.0, or_, og, ob, 220)
      ctx:circle(mx + size * 1.25, my + size * 1.35, 2.6, badge[1], badge[2], badge[3], 255)
    end
  elseif interactive_role then
    -- 系统正在给出 I 形 / 手形 / 缩放 / 忙碌提示：只画轻点缀，避免双光标叠影
    ctx:circle(mx + size * 0.25, my + size * 0.25, 3.0, fr, fg, fb, math.min(140, fa))
  else
  -- replace 分支：外扩描边两层 SourceOver 叠加 + 主体填充
  local function build_pts(scale_add)
    local pts = {}
    for i = 1, #BASE_ARROW do
      local bx = BASE_ARROW[i][1] * (size + scale_add) * sx
      local by = BASE_ARROW[i][2] * (size + scale_add) * sy
      local dot = bx * ux + by * uy
      local perp_x = bx - dot * ux
      local perp_y = by - dot * uy
      local px = perp_x + ux * dot * (1.0 + stretch_amt)
      local py = perp_y + uy * dot * (1.0 + stretch_amt)
      pts[#pts + 1] = {mx + px, my + py}
    end
    return pts
  end

  ctx:polygon(build_pts(3.2), or_, og, ob, oa)
  ctx:polygon(build_pts(1.4), or_, og, ob, oa)
  ctx:polygon(build_pts(0.0), fr, fg, fb, fa)

  -- 按压脉冲外环（仅在 pulse>0 的几帧内出现，结束后最后一拍干净）
  if pulse > 0.02 then
    ctx:ring(mx, my, size * (0.9 + (1.0 - pulse) * 1.4), 2.0, fr, fg, fb, math.floor(160 * pulse))
  end

  -- 五键差异角标：右下角小色点标明当前按住的是哪个非左键
  if badge and not left_held then
    ctx:circle(mx + size * 0.95, my + size * 1.15, 4.2, 30, 30, 30, 220)
    ctx:circle(mx + size * 0.95, my + size * 1.15, 3.0, badge[1], badge[2], badge[3], 255)
  end
  end -- end of replace branch

  -- 关键：每帧都画出皮肤，但只有还有未完成的物理/尾迹/环动画时才请求下一帧。
  -- 手停且无动画时返回 nil → 宿主画完这一拍进入 Idle（0fps）并保留本帧像素。
  if _need_anim or pulse > 0.005 or cur_stretch > 0 then
    return 16
  end
  return nil
end
