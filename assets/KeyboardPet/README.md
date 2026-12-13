# KeyboardPet — 键盘桌宠资产

键盘桌宠按**三层**组织：会换文件 → 文件夹；所有皮肤共用 → 程序；即时微调 → UI 卡片。

## ① 资产层：六类文件夹，根目录不放散文件

```
assets/KeyboardPet/
├── skins/<id>.png             形象：一张 PNG = 一个 DDNet 8×4 图集（可切换）
├── behaviors/<id>.json        行为方案：什么条件下执行什么动作（可切换）
├── layouts/<id>.layout.json   键盘布局（2026-12-09 起桌宠自有，与虚拟键盘解耦）
├── weapons/<id>.png           武器图集
├── emotes/<id>.png            头顶表情图集
├── particles/<id>.png         粒子图集
└── README.md                  本说明
```

★ 根目录只放说明文件：**所有可选项都是某个文件夹里的一份文件**。历史上根目录的
`game.png` / `emoticons.png` / `particles.png` 是"空 id 回退"的重复副本（与子目录
`default.png` 字节相同），工坊 HTML 是离线工具——四者已一并移除（2026-12-09）。

面板「组合方案」子卡的下拉：**形象 / 键盘布局 / 行为方案 / 武器图集 / 表情图集 / 粒子图集**。
每类下拉**直接列出对应目录里的文件名**，一个文件一个选项；只有一份文件时下拉就只有一个选项。
往目录里丢新文件（PNG / JSON）后，目录监听会在约 250ms 内重扫，面板不必重开就能选到。
随包默认资产统一叫 `default`（`skins/default.png`、`behaviors/default.json`、
`weapons/default.png`、`emotes/default.png`、`particles/default.png`），老配置里的
`tee-default` / `calm` / `ddnet` / 空串会在读配置时自动迁到 `default`。
键盘布局一项列 `layouts/` 里的文件（随包 `game`（出厂方案，游戏键位 + 左右鼠标键）/
`ansi_104` / `ansi_60` / `ansi_60_mouse`），
**与虚拟键盘各自独立**：想给桌宠换键位，改 `KeyboardPet/layouts/` 下的文件即可，不影响虚拟键盘。

- `skins/`：DDNet 0.6 标清 256×128 / 0.7 UHD 2880×1440 都是 8×4 网格；随包 6 张，
  **出厂选 `twintri`**（其余每张都是下拉里的一个可选项，丢别的 PNG 进来也会被扫到）：

  | 文件 | 形象 | 来源 / 作者 / 许可 |
  |---|---|---|
  | `twintri.png` | 绿猫耳 tee（出厂） | DDNet `kitty_twintri` 的高清图集；Ravie / CC0 |
  | `default.png` | 官方蓝 tee | DDNet 随源码 `data/skins/default.png`；Magnus Auvinen / zlib |
  | `froghat.png` | 戴帽子的青蛙 | DDNet `froghat` 原始 256×128 图集；Meyumie / CC0 |
  | `generic.png` | 灰色"通用方块" | DDNet `generic` 原始 256×128 图集；Themix / CC0 |
  | `kirby_yoshi.png` | 绿帽粉球 | DDNet `kirby_yoshi` 原始 256×128 图集；Matrose l_I / **CC BY** |
  | `P_Panda_OneTwo.png` | 熊猫（图集内含作者署名） | DDNet `P_Panda_OneTwo` 原始 256×128 图集；宝娟我嗓zi / **CC BY** |

  后四张与虚拟键盘「皮肤-ddnet」主题是**同一批皮肤的原图**（那边收的是矢量件，这边是
  DDNet 官方直接下载的 256×128 PNG；`kitty_twintri` 不另收 SD 版——`twintri.png` 就是它的
  高清版，同一张皮）。两张 CC BY 的义务是署名 + 标明许可：
  <https://creativecommons.org/licenses/by/4.0/>，全量台账见 `THIRD-PARTY-NOTICES.md`。
- `behaviors/`：调度参数（闲逛范围/速度、抽签概率、跳跃时长、眨眼间隔、入睡阈值）+
  ★ 闲逛范围的**上限**已改由面板「活动宽度」控制（单位 = 人物宽度，默认 3、最高 10；
  `activity_width` ≤0 时才回落本文件的 `wander.range_px`）。「走动等待」（5~30 秒）也在面板里，
  可选的 `actions` 动作表（见下节）。单位是 canonical 画布（612×410）px，与 PNG 分辨率、
  窗口缩放无关。随包 `default.json`。
- `weapons/`、`emotes/`、`particles/`：与皮肤/行为同级的三类 DDNet 图集，各按 id 独立替换
  （随包各一份 `default.png`）。「组合方案」子卡各有独立下拉；动作调度、皮肤切图都不读图集名，
  换图即换素材不改逻辑。空 id（老配置未迁移）回落到各自目录的 `default.png`。
- 调参层（2026-12-09）：**人物比例**（0.5~5.0，「形象调整」）只缩放 tee，**键盘比例**（0.5~5.0，「键盘风格」）只缩放键盘板与鼠标件；总缩放滑条已删。**Q弹速率**（「形象调整」，0~10）中 0 = 关闭形变。位置 / 偏移收在「位置」子卡。
- `layouts/`：一份 `*.layout.json` 一个布局选项；行/键几何、`at` 绝对定位、`path` 异形
  鼠标件、`backdrop`、`indicator` 的解析仍复用虚拟键盘的权威实现，桌宠只负责换坐标系与
  配色重画——**解析复用不等于文件共用**，两边下拉与磁盘目录各自独立。

### 粒子：官方图集 + 事件触发（2026-12-09）

`particles.rs` 按 DDNet `datasrc/content.py:288-322` 切 8×8 格图集，触发口径照
`effects.cpp`：榴弹炮开炮 = 1 张 `part_expl01` + 24 张 `part_smoke`（官方 341-391 行），
跳跃 = 2 张 `part_airjump`（26-46 行），奔跑 = 节流 120ms 的 `part_smoke`（147-163 行），
锤击 = `part_hit01`（394-404 行），枪口 = `part_ball`（176-191 行）。
事件在 tick 阶段只发请求，draw 阶段按 tee 几何展开；粒子池上限 256，生命周期按官方
重力 + 每 0.05s 一次摩擦推进。爆炸精灵按桌宠观感从官方 150 收到 96 单位（用户此前口径
"特效相对人物太大"），格位与触发不变。

### 行为方案：调度参数 + 数据驱动动作（2026-12-06）

`behaviors/<id>.json` 的段：`wander` / `jump` / `blink` / `sleep`（含入睡武器摆放
`weapon`）/ `weapon_switch`（切枪动画）/ `special` /
`typing_emotion` 只改"什么时候做什么"，动作库在程序里；可选的 `actions` 数组把**官方动作原语**和
**关键帧手势**都变成可调度条目。完整参数表与 AI 改法见随包文档 `assets/docs/键盘桌宠.md`：

- **`wander.sit_chance`（0..100，随包 calm=20）**：抽签进入 Idle 后**允许坐下**的概率。
  坐下原本被 `idle_chance` 间接绑死（抽到 Idle + 10 秒无输入 = 必坐），走动间隙频繁坐下；
  现在每次抽到 Idle 独立掷一次：没掷中只是站着待机，掷中且空闲超 `SIT_AFTER_MS` 才坐。
  0 = 从不坐（除非睡眠/JSON 强制），100 = 恢复旧的"每次 Idle 都坐"。打字坐姿、睡眠、
  JSON `op:"sit"` 强制坐姿都不受此开关影响。调小它即可降低坐下频率。

```json
"actions": [
  {"id":"swing", "trigger":"idle", "weight":20, "cooldown_ms":8000,
   "op":"attack", "weapon":"hammer"},
  {"id":"love",  "trigger":"interval", "every_ms":9000, "weight":10,
   "op":"emote", "name":"hearts"},
  {"id":"glare", "trigger":"idle", "weight":8, "duration_ms":2500,
   "op":"eyes", "state":"angry"},
  {"id":"rest",  "trigger":"idle", "weight":6, "duration_ms":0,
   "op":"sit"},
  {"id":"doze",  "trigger":"idle", "weight":2, "duration_ms":0,
   "op":"sleep"},
  {"id":"nod",   "trigger":"idle", "weight":4, "duration_ms":900,
   "tracks":{"body":[{"t":0,"y":0},{"t":0.3,"y":6},{"t":1,"y":0}]}}
]
```

- **语义动作**（`op`）：`attack`（可带 `weapon`: hammer/gun/shotgun/grenade/laser/ninja）、
  `hook`、`emote`（`name`: hearts/zzz/music…）、`eyes`（`state`: normal/angry/pain/happy/
  dead/surprise）、`sit`、`sleep`。默认表现全部走官方渲染与动画时长。
- **触发**：`idle`（站着空闲够 `after_ms`）/ `interval`（每 `every_ms` 判定）/ `key`
  （每次按键）。每次判定把所有可执行条目按 `weight` 做**加权轮盘**；`weight: 0` 永不中。
  `cooldown_ms` 是两次起播的最小间隔；没抽中也会等一个 `every_ms` 再掷。
- **时长**：`eyes`/`sit`/`sleep` 的 `duration_ms` 是状态持续；`0` = 一直到有输入或下次
  决策。`attack`/`hook`/`emote` 用引擎自带时长（写了也不影响）；`tracks` 必须 > 0。
- **关键帧**：`tracks` 是部件 → 关键帧数组，部件有 `char`（整体位移，只取 x/y）、
  `body`、`eyes`、`foot_back`、`foot_front`、`hand_left`、`hand_right`。关键帧
  `{"t":0..1,"x":0,"y":0,"rot":0,"scale":1,"alpha":1}`：x/y 是 canonical 画布 px，
  rot 是度（顺时针），scale/alpha 是倍率；按 `t` 线性插值，端点之外保持端点值。
- **单一调度器**：一旦 `actions` 非空，旧 `special.attack_chance` / `hook_chance` 抽签即停用，
  攻击/钩锁只能由 `actions` 触发（避免两套调度同时生效）；`expression_mode` 的自动表情仍保留，
  它属于表情模式，不是动作调度。
- **心情符号是唯一真源，眼睛表情自动派生**：符号→表情按 DDNet 官方 `SvEmotionalTees`
  关联（`gamecontext.cpp:2955-2989`）做一张单一真源表（`Emote::eye_state()`）：
  Exclamation/Ghost/Question/Wtf→surprise，Eyes/Hearts/Music→happy，Oop/Sorry/Sushi→pain，
  Deviltee/Splattee/Zomg→angry，DotDot/Drop/Zzz→闭眼（压扁普通眼，不换图）。
  `play_emote(符号)` 自动切眼睛——调用方不再各自硬编码眼睛状态，JSON `op:"eyes"` 显式覆盖
  优先级最高。事件联动：空闲 ≥1.5s 首键→感叹号(→surprise)；2 秒连敲 ≥8 次→Deviltee(→angry，
  独立 4 秒节流)、≥4 次→Music(→happy)；悬停人物→爱心；撞墙→oop；睡眠→zzz。
- **随包 calm.json 的心情符号权重池**：`actions` 数组里一组 `trigger:"interval", every_ms:5000`
  的 emote 条目——**官方 16 种符号全覆盖**（hearts/music/eyes/exclamation/question/ghost/wtf/
  oop/sorry/sushi/deviltee/splattee/zomg/zzz/dotdot/drop，各带 weight），按加权轮盘随机抽，
  随之自动变表情——不再每次都同一张脸。正面(happy 组)权重大、惊讶/负面/愤怒/闭眼递减，
  整体观感偏可爱。**表情放慢**：every_ms=5000、cooldown=10000（原 2500/6500），符号间留
  呼吸感、不再连续刷（用户反馈"走动时表情太快"）；攻击/钩锁的 cooldown 不动、动作频率不变。
  攻击/钩锁也迁进 actions（单一调度器接管，替代旧 special 抽签）。
  睡眠是最高优先级休息态，只由真实键鼠输入唤醒，随机符号不会把睡着的宠物叫醒。
  改概率 / 增删符号只改 JSON、不用重编译。
- **走到某处发呆几秒再继续**：抽到 Idle（站着待机）时用 `wander.idle_hold_min_ms`（默认 3000）
  + `idle_hold_span_ms`（默认 2000）作为**发呆停留时长**，覆盖普通决策间隔（1.8~3.5s）——
  于是"走到某处停下、发呆约 3~5 秒、再抽签继续走/跑/开枪"，不再一路走个不停。
  发呆是站立姿态（超时坐下由独立 `sit_chance` 管，不与发呆绑定）；wander/run/attack 概率不变。
  想更长/更短改 JSON 这两个值即可。
- **脚尖朝向随行进方向**：本作脚图有方向性（脚尖朝一侧），按 `dir` 做**纯水平镜像**
  （`feet_back` = `flip_h(feet_front)`）——走/跑/跳/坐朝左都用镜像变体，脚尖跟着朝向走，
  不再"向左走脚尖仍朝右"。这是贴图级的左右翻转，与步态相位正交：步态仍按官方带符号
  反放（`WalkTime=fmod(x,100)` 随位置递减），不镜像、不自创正速度相位。
  镜像走 pre-baked 水平变体而非 3D 旋转框架（那会把 64×32 脚拉成正方形变形）。
  打字坐姿走 `feet_rest`（轴对称 json 脚位），不受此开关影响。
- **QQ 弹（Jelly）变形（默认开启）**：移植 QmClient `jelly_tee.cpp` 的速度驱动弹簧-阻尼。
  走动/急停/换向/跳跃落地产生形变：身体/眼睛横向拉伸或纵向压扁并轻微倾斜，脚同步；静止自然回弹。
  速度口径：桌宠画布 px/s 乘 5 映射到游戏量级后走官方公式，duration=30（≈0.137）、strength=500（=5.0），
  缩放 clamp 身体 x∈[0.94,1.22]/y∈[0.74,1.22]、脚 x∈[0.95,1.15]/y∈[0.70,1.10]，倾角 ≤0.17/0.08 弧度。
  ★ 眼睛在皮肤加载时把左眼 + 镜像右眼按官方眼距（0.075×BaseSize）预烘成**一张宽图**，渲染时画一个
   quad、与身体共享同一次缩放/旋转（眼距随横向缩放同步），杜绝两眼各自变换导致的"变形裂开有间隔"；
   打字"看向按键"的整图平移保留，眼距随 dir 的 ±1% 收拢在合并图里固定舍去。合并图缺失时回退两只独立眼 quad。
   ★ 注视目标：鼠标活跃（按着鼠标键或光标 1.2s 内动过）时看**鼠标件中心**（手按鼠标处，跟手一致），
   否则看最近按下的键帽。鼠标只移动不按键时 held 无键、`pressed_key_anchor` 返回 None 会让眼睛正视
   前方（用户报的 bug）——`gaze_anchor` 在鼠标活跃时优先取鼠标件（`eyes_look_at_mouse_when_only_cursor_moves` 钉死）。
   ★ 注视目标短暂消失（慢节奏打字间隙、鼠标瞬时静默）时在 520ms 内沿用上次目标，不立刻回正——
   否则"回正又移回"看起来眼神飘忽（`gaze_holds_briefly_after_target_disappears` 钉死）。
   ★ 拼接两眼必须 **alpha 合成**（source-over），不能 `copy_from_slice` 直接覆盖：右眼图的透明边距
   会抹掉左眼珠，导致"眼睛只剩一只/一半"（踩过，像素测试 `joined_eye_pair_keeps_both_eyeballs` 钉死）。
- **恢复优先**：睡眠/坐姿遇到下一个动作（或被按键叫醒）不会瞬切——先醒来/起立站定
  （`WAKE_MS`/`STAND_MS`），按键还要先走回中央再进入打字坐姿。攻击/钩锁不需要位置，
  恢复后在原地执行。打字坐姿只由状态机在**到位后**设置，绘制端不按"按过键"自行推断。
- **双手打字（KuroCat 模式）**：★ 关键是**事件驱动的持久记忆**——KeyDown 时锁定哪只手接这颗键
  （鼠标活跃全给右手、左手去按鼠标件；否则按屏幕左右半区分），手记住 `keyId + 按下时刻 + down`；
  KeyUp 只清 `down`，**仍停留 520ms** 才回基准位。所以交替打字（held 里常只有一颗键）时两只手
  各自停在最近按过的键上，**不会"永远只有一只手动"**（旧版只读 held 快照、每次重算分配，是病根）。
  手在落点之间用弹簧平滑移动（不瞬移）。★ 弹簧必须用**临界阻尼解析解**，不能用显式欧拉：
  ω=40 + 真实 33ms 帧下欧拉的数值放大因子 |λ|≈2.94>1 会逐帧发散（手越抖越大、飞出去，
  用户报的 bug）；闭式解对任意 dt 稳定无过冲（`tee::crit_damped_spring_step`，
  单测 `hand_spring_is_stable_at_real_frame_intervals` 钉死）。按键手 = **同一只静止手的上下镜像**（手尖掰正朝下，
  纵向再压 ~23% 像按下去），不是 180° 旋转——手贴图阴影在右侧，旋转会把阴影翻到左边。
  有落点画按键手、无落点画竖着的静止手。
- **鼠标件**：只画**左右键**（滚轮/侧键太小、给不出反馈，桌宠里直接不画；虚拟键盘照旧全画）。
  整组（机身/左右键/方向指示器）随真实光标做 ±16 画布 px 的轻微跟随，键盘键不动，**方向与键位
  同一条 180° 规则**（物理左移 → 虚拟右移）；按下时按 `mouse.button.*` 的 `pressed` 样式高亮，
  没配样式时用内置蓝。键盘板内衬 `BEZEL_U = 0.5u` 就是它的活动空间。
- **打字 → 游戏动作有滞留**：松手后保持打字坐姿 5 秒（`TYPE_EXIT_LINGER_MS`），这段时间
  没有任何**键盘内事件**才起立、再进入游戏动作。只有当前键盘板上真实存在的键（以及鼠标件 /
  光标移动）才算键盘内事件：布局没设的键（例如键盘没有 R 却按了 R）不叫人回中、也不延长滞留。
- **没有 `actions` 时动作表为空**：不额外抽动作，人物姿态叠加全中性；但"先恢复再执行"的
  过渡（醒来/起立/回中）仍按本版生效。坏 JSON / 未知 `op` / 未知表情名都静默丢弃该条。
- **打字/点击频率 → 情绪强度 → 表情符号**（`typing_emotion` 段）：键盘按键 + 鼠标左右键
  计入 cps（窗口内次数 ÷ 窗口秒数），命中 5 档强度之一按权重抽头顶符号，眼睛按 DDNet 官方
  关联自动派生。`window_ms`(1000) / `cooldown_ms`(3000) / `neighbor_spill`(0.25，冒邻档概率) /
  `levels[]`（5 档 `min_cps`/`max_cps`/`emotes[{name,weight}]`）。随包 5 档：困倦(<2)/愉悦(2~3.5)/
  惊讶(3.5~5)/吃力(5~6)/愤怒(≥6)；强度5 的 `sushi` 素材实为**红色怒气**且权重最高。
  改阈值 / 权重即改手感，改完重启生效。
- **睡眠上限**（`sleep` 段，老顶层 `sleep_after_ms` 仍兼容）：`after_ms`(空闲多久入睡，30000) /
  `zzz_every_ms`(冒 zzz 间隔，5000) / `max_zzz`(冒几枚自动醒来，3；**0=无限睡**老行为) /
  `wake_rest_ms`(醒来后清醒期，8000，期间不回睡)。冒够 zzz 自动起来活动一阵，之后想睡再睡——
  不再一睡不起。


## ② 程序层：动作与"怎么画"全固化

切图格位、静止零件布局、按键零件布局、基础动作集（坐/走/跑/跳/睡眠）、180° 倒置、
三维投影与透视全部写死在 `modular.rs` / `mod.rs` / `scene3d.rs`：**没有配置项、没有下拉**。
这正是 DDNet 的做法——`CAnimState` 的关键帧是引擎，皮肤只是贴图。
换皮肤不会改动作，换行为方案只改调度条件，换布局只改键位。

固定切图格位（DDNet 0.6 `default.png`）：

| 部件 | fill | outline | 合成 |
|---|---|---|---|
| body | (0,0,3,3) | (3,0,3,3) | 描边在下、填充在上 alpha 合成 → 96×96 |
| hand | (6,0,1,1) | (7,0,1,1) | → 32×32，右手水平镜像 |
| feet | (6,1,2,1) | (6,2,2,1) | → 64×32，back 水平镜像 |
| eyes | 第 3 行第 2..7 列，顺序 normal/angry/pain/happy/dead/surprise | → 各 32×32 |

格位是"第几列/行 + 占几格"，运行时按实际 PNG 宽/8、高/4 折算像素——百分比口径的离散写法，
标清与 UHD 都归一到 32px/格 canonical 尺寸。

★ **半透明边去白边**：按 DDNet `SetColor × 纹理` 语义，描边色来自纹理自身，不硬编码黑色。
`defringe` 对描边/填充切图的半透明像素取其邻域不透明像素 RGB（alpha 原样保留），
body/hand/feet/eyes 全部走这条；早期"outline_as_color 染黑"方案已删除
（用户口径：不要硬编码颜色，学官方）。测试 `fringe_color_comes_from_texture_not_hardcoded_black`
钉死黑描边得黑边、品红描边得品红边。

场景高度随布局长高：宽恒 612（人物坐标与手位基准），高 = 人物区 295.2 + 键盘板高 + 6。

## ③ 调参层：三张 UI 卡片，不落文件

- **形象调整**：整体色相旋转（-180~180°），对切出的部件位图逐像素生效，任意皮肤可用。
  新增 **常驻表情** 下拉：普通 / 开心 / 惊讶 / 愤怒 / 痛苦 / 闭眼，只改常态眼睛
  （config `keyboard_pet.expression`，事件联动的临时表情仍会压过它、到点回落）。
  **头顶表情符号** 勾选项控制的是头顶 emoticons 16 符号（原含糊标签「游戏表情」已改名），
  与眼睛表情下拉不是一回事；关掉只隐藏头顶符号，事件联动的眼睛表情/眨眼仍生效。
- **3D旋转**（原「键盘视角」，★ 名字改掉：这套 XYZ 旋转同时作用于人物与键盘，
  不只是键盘视角）：X 俯仰 / Y 偏航 / Z 平面旋转（-180~180°），**人物与键盘一起转**；
  透视固定（相机距离 = 场景长边 2.2 倍）。键帽文字预烘成位图，随键帽四边形透视采样。
- **键盘风格**（6 项，写 `config.json`，空色/0 = 内建默认）：**按键颜色 / 按下颜色 /
  键帽描边 / 气泡颜色 / 气泡字大小 / 气泡字色**。按键色/按下色/描边键鼠统一
  （鼠标件也读 key role，不再有单独鼠标色），描边色由 `key_border` 读 style 的
  `"key"/state/"border"` 路径，空值回落 `UNIFIED_BORDER=0xFF697383`（★ 用户要求加颜色项，
  不再写死常量）。默认：idle `0xFF3A424E`、pressed `0xFF4A86E8`、
  气泡白底 / 20px / 黑字。此前一轮曾删成"统一常量无选项"，用户改为要这 6 项可调。
  ★ 键盘板大背景已去掉：不画外框填充/描边，只剩键帽与鼠标件浮在透明背景上。
- **气泡**：纯色 + 边框 + 文字**三层**，★ 去掉了底部 3D 阴影层（用户口径"只需要边框+纯色+文字"）。
  字号按**屏幕像素**（配置 `bubble_font`，默认 20px，绘制乘 scale）——场景坐标下限会被 scale 缩小到
  十几 px 发锯齿（用户报的 bug）。颜色/字色走 `bubble_fill`/`bubble_text`。
- **Q 弹速率**：面板「Q弹速率」滑条 / config `jelly_speed`（0.5~10，**默认 5.0**）。值越大回弹越快：
  弹簧 `duration_cfg = 30 / jelly_speed`，duration 越小刚度越大（`jelly.rs::duration_scale`）。
  因速率可到 10，`duration_scale` 下限从 QmClient 的 0.2 放宽到 0.02；同时 deform/compression
  两组弹簧从显式欧拉改为**临界阻尼解析解**（对齐手部弹簧同款），否则 speed=10 时
  `spring*dt≈32` 会振荡发散。测试 `duration_cfg_controls_spring_speed` 和
  `fastest_speed_stays_stable` 钉死速率真的影响积分且最快档稳定收敛。
- **手脚清晰度**：★ 手/静止脚切图**保留高分辨率**（手 HAND_BAKE=160、脚沿用 feet_hr 192×96），
  不再降到 32px/格 canonical——twintri 360px/格的高清源被压成 32px 再双线性旋转必然糊（用户报的
  bug，高清 PNG 也救不了）。绘制端用 canonical 基准保持显示尺寸不变（`HAND_CANONICAL`），
  `tee_rect` 底边计算同步补 `64/bmp.w` 归一（否则人物整体上浮 23px）。
- **面板子卡缩进**：★ 正解是子卡**挂进父卡 body**（`pet_body`），继承父卡 body_indent=INDENT_CARD
  的 24px 缩进——和虚拟键盘"直播捕获"同款。标题行自己不缩进（card.rs 定案），所以改子卡自己的
  body_indent 无效（用户报"依然没缩进"两轮的根因）。此前 4 张子卡挂在 content 上与父卡标题平级，
  已重排进父卡 body（`keyboard_pet_subcards_are_mounted_inside_parent_body` 钉死）。

三张卡片都直接改 `config.json`，不产生新文件。

## 兼容

老安装里的 `assets/DeskPet/` 仍会被 `paths::keyboard_pet_dir()` 只读回退扫到；
旧的 `layouts/`（桌宠私有布局）、`slices/`（切割）、`paw/`（爪图）、`_shared/`（共享场景）、
`actions/`（动作）、`styles/`（配色）、`*.zzz.png`（睡眠 Z）均已删除。老配置里的对应字段
由 serde 静默忽略。随包 default 源图来自 DDNet `data/skins/default.png`（zlib, Magnus Auvinen）。

## 游戏表情与武器素材（2026-12-03）

`emoticons.png`（16 枚官方表情）与 `game.png`（武器/钩锁精灵，P2/P3 用）取自
DDNet 客户端数据（本地镜像 `.ex/ddnet/QmClient-master/data/`），格位定义见
`ddnet-master/datasrc/content.py:410-425`（emoticons 4×4）与 `:355-385`（game 25×16）。
DDNet 数据文件许可为 CC-BY-SA 4.0（见 DDNet 仓库 LICENSE）——随包分发需保留本署名。

★ **武器/动作与皮肤无关**：`game.png` 是共享图集，不按皮肤分份；`default.json` 的 6 把武器 attack
（含 ninja 手里剑）对所有皮肤同权重。常驻武器按 `auto_weapon` 每 15 秒轮换一次，整轮 90 秒——
手里剑是第 6 槽（第 75~90 秒），刚换皮肤或只看十几秒时看不到属正常；打字坐姿期间武器不显示。
离屏探针已实拍 default / twintri 两张图都画出同一把手里剑（动作调度不读 skin）。
