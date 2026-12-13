# CurSeen 键盘桌宠 · DDNet 动作/表情机制改进方向规划（2026-12-08）

> 本文是 2026-12-08 对「桌宠下一步可做哪些 DDNet 动作/交互机制」的完整评审结论，基于当日对
> `ddnet-master` / `QmClient-master` / `teeview-main` 三个源码树、以及 `main/src/modules/keyboard_pet`
> 现有实现的真实阅读（逐条 file:line 出处见第一节）。
> 定位：**后续立项的依据文档**。每个方向立项时以本文为起点，独立走「备份 → 改码 → 过门禁」流程，
> 不合并大改。事实变更时只改对应章节并同步「结论速览」表。
> 本次只产出规划、不改代码。

---

## 〇、结论速览

| # | 方向 | 结论 | 一句话理由 |
|---|---|---|---|
| 1 | 补齐 Ninja 眼（官方第六眼型） | **不做** | 源码核实 DDNet 0.6/0.7 官方图集都无 ninja/sad 眼精灵（`content.py:403-408`、`seven/content.py:446-450`）；ninja/sad 只是 teeview 自有规范，硬做=自创图，偏离对齐官方 |
| 2 | 钩锁摆荡/拉扯位移（"勾住荡过去"） | **已落地（2026-12-08）** | hook op + tracks.char 摆荡关键帧，低权重(4)默认启用、可设 0 关，无物理 |
| 3 | 武器动作多样化（attack 可选 6 把武器） | **已落地（2026-12-08）** | calm.json attack 拆 6 条带 weapon，随机挥锤/开枪/激光/手里剑 |
| 4 | 表情轮盘交互（点选 16 表情） | **暂不做** | 16 表情+权重池已够用，轮盘 UI 需新增点击命中区，等用户真反馈再评 |
| 5 | 传送枪 / 地图传送（"传送到左边"） | **不做** | 纯 server 地图机制，桌宠无地图坐标语义；可用 tracks 位移替代（见方向 2 同源），不单独立项 |
| 6 | Deepfly / 高级技巧脚本动作 | **不做** | 是玩家绑键脚本检测，非人物动作，与桌宠无关 |
| 7 | Q弹形变 / 表情-符号联动 / 双手打字 | **已具备** | 本轮之前已落地，不重复 |
| 8 | 粒子 + 武器/表情/图集独立进「组合方案」 | **已落地（2026-12-09）** | `weapons/` `emotes/` `particles/` 各按 id 替换；DDNet expl/smoke/airjump/hit/ball 按官方格位与触发落到粒子池 |

落地顺序：**1（不做）→ 3 → 2 → 8**（每项独立立项、独立过门禁；3/2 已落地，8 于 2026-12-09 落地并离屏验证）。

---

## 一、现状盘点（评审依据的源码事实）

以下事实均来自 2026-12-08 当日源码阅读，立项时可按路径复核。

### 1.1 DDNet 官方人物动作与武器（datasrc/content.py）

- 官方动画共 11 种：`base / idle / inair / sit_left / sit_right / walk / run_left / run_right /
  hammer_swing / ninja_swing`（出处：`ddnet-master/datasrc/content.py:480-594`）。
- 官方武器共 6 把：hammer / gun / shotgun / grenade / laser / ninja，每把有 firedelay、
  visual_size、offset、muzzle 参数（出处：同上 `:596-659`）；muzzle 三连帧仅 gun/shotgun/ninja 有
  （同上 `:343-378`）。
- `run_left` 是 `run_right` 的"x/角度取反 + 关键帧串反放"，注释明确专为游戏里"向左走时相位递减"
  设计（出处：同上 `:531-533`）——这是桌宠不镜像步态、只乘带符号相位的官方依据。

### 1.2 DDNet 官方表情 / 眼睛（emoticon / teeview Parts.ts）

- teeview `EyeType` 共 7 种：`Normal / Angry / Pain / Happy / Ninja / Surprised / Blink`
  （出处：`teeview-main/src/lib/Parts.ts:21-40`）。
- CurSeen 眼状态只有 6 种：`normal / happy / surprise / angry / pain / dead`
  （出处：`main/src/modules/keyboard_pet/mod.rs:1457` 的 `ORDER`、`emote.rs:81` 的 `eye_state`）——
  **缺 Ninja 眼**，且 CurSeen 的 `dead` 对应 DDNet 没有独立眼型（DDNet 死亡用 blink/pain）。
- CurSeen 表情 16 种齐全（oop/exclamation/hearts/drop/dotdot/music/sorry/ghost/sushi/splattee/
  deviltee/zomg/zzz/wtf/eyes/question），按 DDNet `SvEmotionalTees` 映射到眼状态
  （出处：`main/src/modules/keyboard_pet/emote.rs:33-89`）。

### 1.3 DDNet / QmClient 交互机制

- DDNet 有 teleport gun（`/tele gun` 开火传送）、地图传送点（IsTeleport/EvilTeleport），
  均为 server 端地图/武器机制（出处：`ddnet-master/src/game/server/entities/character.cpp:1804-1841, 2037-2053`）。
- 钩锁渲染含"钩线碰撞线预测"（最长 5 秒模拟），是显示功能不是人物动作
  （出处：`ddnet-master/src/game/client/components/players.cpp:162-300`）。
- QmClient 相对 DDNet 的扩展集中在 UI（pie_menu / 资源注册表 / deepfly 绑键检测 / jelly tee），
  **没有额外的人物桌宠动作**（出处：`QmClient-master/src/game/client/components/` 目录枚举 +
  `binds_deepfly_mode.cpp:55-84` 的 Deepfly 模式识别）。

### 1.4 CurSeen 桌宠已具备的动作基础设施

- 行为状态机：`Idle / Wander / Run / Type / Sit(睡)`（出处：`main/src/modules/keyboard_pet/mod.rs:144`）。
- 动作原语（Op）：`attack{weapon} / hook / emote / eyes{state} / sit / sleep`
  （出处：`main/src/modules/keyboard_pet/actions.rs:71-83`）。
- 6 把武器渲染全落地（hammer/gun/shotgun/grenade/laser/ninja）+ muzzle 三连帧 + hammer/ninja
  挥击轨道（出处：`main/src/modules/keyboard_pet/props.rs:28-68`、`tee.rs` 的 draw_weapon）。
- 关键帧轨道 `tracks`：`char / body / eyes / hand_left / hand_right`，可对任意部件做自定义手势
  （出处：`main/src/modules/keyboard_pet/actions.rs:107-125, 475-477`）。
- 钩锁状态 `HookState` + 时长 `HOOK_TOTAL_MS`、攻击 `ATTACK_MS`（出处：`mod.rs:1323-1336`）。
- 已落地（本轮之前）：Q 弹形变（jelly）、表情-符号联动、双手打字、眼睛看鼠标、发呆停留——
  不重复列入方向。

### 1.5 工程门禁与红线事实

- `main/` 根文档白名单、`docs/` 文档需在《目录结构说明》§九 登记；`test_repo_holds_no_process_documents`
  扫 `docs/` 全量 `.md`（出处：`tests/docs_consistency.rs:1317-1356`、目录结构说明 §九）。
- 改动后必须跑 `layering_scan.py` / `hygiene_scan.py` / `gate.py`（出处：`main/AGENTS.md`）。

---

## 二、方向 1：补齐 Ninja 眼

### 1.1 目标

补上 DDNet/teeview 官方有、CurSeen 缺的第六/第七眼型 `Ninja`，让忍者状态/表情有对应眼睛。

### 1.2 认可的做法

- **无——核实后判定不做**。立项初判"加一张图+状态名"过于乐观：深读发现图集根本没有 ninja/sad
  眼精灵，见 1.3。重启条件见下。

### 1.3 明确不做 / 暂不做

- **Ninja/Sad 眼**：DDNet 0.6 官方图集眼睛只有 6 格 `normal/angry/pain/happy/dead/surprise`
  （出处：`ddnet-master/datasrc/content.py:403-408`），0.7 也是这几种（出处：
  `datasrc/seven/content.py:446-450`）；`Ninja/Sad` 仅是 teeview 自有 `EyeType` 规范
  （出处：`teeview-main/src/lib/Parts.ts:21-40`），DDNet 客户端图集里没有对应精灵。
  CurSeen 当前 6 眼状态已与 DDNet 0.6 图集一一对应（`mod.rs:1457` ORDER 含 dead 对应官方 `tee_eye_dead`）。
  硬加 ninja 眼=自创图、偏离"对齐官方"红线。重启条件 = 用户提供 ninja 眼的官方/自制皮肤格位并明确
  要脱离 DDNet 官方口径。

### 1.4 涉及改动面

- `mod.rs`（ORDER）、皮肤切图（`modular.rs` 眼格位）、README；需皮肤资产有 ninja 眼图。

---

## 三、方向 3：武器动作多样化（✅ 2026-12-08 已落地）

落地形态：`calm.json` 的 attack 拆成 6 条带 `weapon` 的条目（hammer6/gun4/shotgun3/grenade2/
laser2/ninja2，权重递减）、各自 cooldown；无需改渲染（6 把武器渲染本就齐全）。验证
`shipped_attack_covers_all_six_weapons`。

### 3.1 目标

让桌宠的 `attack` 动作真正用上已落地的 6 把武器（当前 attack 默认偏 hammer），使按键/随机事件能
抽出"开一枪 / 挥锤 / 激光 / 手里剑"等不同表现。

### 3.2 认可的做法

- **attack op 的 weapon 字段暴露给 JSON / 情绪事件**：`Op::Attack{weapon}` 已支持
  （`actions.rs:73`），在 calm.json 的 actions 里配多条不同 weapon 的 attack、按 weight 抽，
  即可"有时挥锤、有时开枪"。零渲染改动。
- **武器态与眼睛/姿态联动**：持 gun/shotgun 时眼微眯、持 hammer 时 inert——与方向 1 共用眼状态入口。

### 3.3 明确不做 / 暂不做

- 真实弹道 / 命中判定：桌宠无世界坐标，重启条件 = 桌宠引入可交互的虚拟世界。

### 3.4 涉及改动面

- `behaviors/calm.json`（attack 条目加 weapon）、README；验证各武器渲染分支正常。

---

## 四、方向 2：钩锁摆荡 / 拉扯位移（✅ 2026-12-08 已落地）

落地形态：`calm.json` 的 `hk` 条目 = 普通 idle 动作、权重 4（低、默认启用、用户可设 0 关），
带 `duration_ms:1600` + `tracks.char` 摆荡关键帧（甩出→拉向右 28px/上移 10px→回弹到 0）。
验证 `shipped_hook_has_swing_tracks_and_low_weight` + `hook_swing_tracks_produce_real_displacement`。
限制：摆荡方向固定朝右（tracks.char 是固定值），不跟随 dir；若之后要双向摆荡需改渲染层按 dir 取符号。

### 4.1 目标

实现用户点名的"勾住荡过去一下"——钩锁命中后人物有一段被拉/摆荡的位移，而非现在静态握钩。

### 4.2 认可的做法

- **tracks 关键帧模拟摆荡（无物理）**：用现有 `tracks.char` 给钩锁动作加一段
  `x/y` 关键帧（甩出 → 拉近 → 回弹），配合 `hook` 语义动作，纯动画、不引入物理引擎。
  复用 `HookState` / `HOOK_TOTAL_MS` 与关键帧采样（`actions.rs:475`），无新基础设施。
- **默认关 + 事件触发**：做成 JSON 动作条目（默认不启用），由按键/间隔事件触发，避免桌宠
  频繁乱飞。复用了"动作可 default-off"的既有模式（与 cycle 表情同源）。

### 4.3 明确不做 / 暂不做

- 真实钩锁物理 / 碰撞摆荡：重启条件 = 桌宠有地图碰撞语义且用户明确要物理级拟真。
- 钩线碰撞线预测（`players.cpp:162-300`）：是调试显示功能，桌宠无意义，不做。

### 4.4 涉及改动面

- `behaviors/calm.json`（加一个 hook+tracks 动作）、`actions.rs`（确认 tracks 与 hook 能同帧叠加）、
  tee.rs（摆荡期人物锚点）、README；验收用离屏探针连帧看位移。

---

## 五、其他改进方向（按优先级）

1. **表情轮盘交互（暂不做）**：DDNet 的 16 表情轮盘（`emoticon.cpp:142-159`）可点选；桌宠当前用
  权重池随机已够可爱，轮盘要新增点击命中区+UI，等用户明确"想手动选表情"再评。
2. **传送枪（不做，并入方向 2 同源）**：DDNet teleport gun 是 server 武器机制，桌宠无地图坐标；
   想要"瞬移到左边"的效果用 tracks.char 关键帧即可，不单独立项。
3. **Deepfly 等脚本动作（不做）**：绑键脚本检测，非人物动作。

---

## 六、落地顺序与依赖

```
前置  方向1 的 ninja 眼图（皮肤资产）——若皮肤没有 ninja 格位则方向1 阻塞
  ① 方向1  Ninja 眼（依赖：ninja 眼图；最简、独立）
  ② 方向3  武器动作多样化（依赖：无，复用现有 attack+weapon）
  ③ 方向2  钩锁摆荡位移（依赖：tracks.char 采样已验证；可复用②的事件触发模式）
```

每项独立立项：改前备份 → 改码 → 门禁全绿 → 文档连锁核对 → 经用户明确许可才提交。

---

## 七、立项时的文档连锁速查

| 改动 | 必须同步 |
|---|---|
| 眼状态增减 / 表情映射 | `README.md`、`mod.rs::ORDER`、`emote.rs::eye_state`、`tests.rs` 眼状态断言 |
| 新增/改动作原语或 tracks 用法 | `actions.rs`、`README.md`、`tests.rs`/`tests_tee.rs` 动作断言 |
| 改 `behaviors/calm.json` | 行为方案测试、`README.md` 行为方案段 |
| 新增皮肤格位（ninja 眼） | 皮肤资产、切图常量 `modular.rs`、离屏探针 |

---

## 八、红线与实施环境提醒

- 红线：**不镜像步态相位**（`content.py:531-533`、`记忆定论`）——向左走的相位靠带符号递减，
  任何"按 dir 镜像关键帧串"的做法都会让腿循环方向与游戏相反。
- 红线：**脚/手翻转是贴图级 flip_h、不走 3D 旋转框架**——否则 64×32 脚被拉成正方形。
- 红线：不改官方 6 武器几何与 muzzle 口径（props.rs 的 CELLS），那是逐帧对照 DDNet 的。
- 环境：本机 PowerShell 5.1 stdout 取不到，验证输出写 `temp/` 文件再读；改 `.rs` ≈ 1m25s，
  攒一批再编；部署会 taskkill 在跑的桌宠，部署后需用户手动启动 `build/curseen.exe`。
