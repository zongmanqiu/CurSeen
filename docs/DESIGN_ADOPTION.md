# 工程总纲采纳清单

> 来源：外部参考资料 `Rust 软件工程设计总纲.md`（**不入库**，仅裁决时对照；桌面 GUI / Win10+Win11 / Rust）。
> 性质：那份文档是**通用建议集**，本文件是它对 CurSeen 的**裁决结果**——哪些采纳、哪些不采纳、
> 采纳的落到哪个文件。半年后有人问"这条规矩哪来的"，答案在这里。
>
> 裁决口径（三条）：
> 1. **只采纳能落地成门禁或代码的**。写不进 `hygiene_scan.py` / `layering_scan.py` /
>    类型 / 测试的，就只是愿望，不进本表。
> 2. **CurSeen 不是那段总纲的默认画像**：它不驻托盘、不做网络服务、不用 tokio、
>    **便携化**（运行期一个字节都不写到 exe 同级目录之外）、单 crate + 目录分层。
>    凡以"五层 workspace / `%APPDATA%` / 常驻后台服务"为前提的条目，一律按不采纳处理。
> 3. 不采纳也要写理由——**不写理由的"不做"会在半年后被当成漏项重新做一遍**。

---

## 一、已采纳并落地（本次改了源码 / 脚本）

| # | 总纲条目 | 章节 | 落地前的现状 | 落地位置 | 判据 |
|---|---|---|---|---|---|
| A1 | VERSIONINFO **七字段必填**（缺厂商信息 = 杀软重点关照对象） | §11.1 | 已有 CompanyName / FileDescription / FileVersion / InternalName / OriginalFilename / ProductName / ProductVersion，**缺 `LegalCopyright`** | `build.rs::version_rc_text()` | 属性页「版权」非空 |
| A2 | 构建后**校验版本资源非空**（防止有人改坏 `build.rs` 或机器上没有 `rc.exe`，exe 悄悄变成"三无文件"） | §16 | 无任何校验；`rc.exe` 缺失时 `build.rs` 只打一条 warning 就继续 | `tools/build/deploy.py` 报告新增 `VERINFO=ok/missing` | 有 `rc.exe` 的机器上 `VERINFO=ok`；把 `tools/build/app.rc` 挪走重编 → `missing`（失败即停） |
| A3 | 配置原子写 = **临时文件 → fsync → 原子替换 → 父目录 fsync**；目录 fsync 失败**降级告警，不得反噬整条保存路径** | §7.2 | 只有 `fs::write(tmp)` + `fs::rename(tmp, path)`，**两次 fsync 都没有** | `core/config/persist.rs::save()` 加文件 fsync；`platform/win_util.rs::sync_dir()` 做目录 fsync，经 core 的注入钩子调用（core 不得碰 Win32） | 单测：写盘后文件与父目录都 sync 过；目录 sync 失败时保存**仍成功** |
| A4 | **错误要带路径 / 操作**：`From<io::Error>` 一路自动转换会把"从哪来"抹掉 | §9.2 | `CurSeenError::Io(std::io::Error)` + `From` 自动转换，配置读写出错时日志里只有 `io error: ...` | 新增 `CurSeenError::IoAt { path, op, source }`，配置读写两条路径改用它 | 单测：`Display` 串含路径与操作名 |
| A5 | **日志头必须包含**版本 + git commit + OS + 显示器 + 完整性级别 + 启动参数 | §10 | 只有一行 `CurSeen vX 启动` | `platform/win_util.rs::log_env_banner()`（OS / 显示器 / 完整性 / DPI 都在这里取），`main.rs` 在 `init_logging()` 之后调用 | 启动日志前两行能看到版本 + git、系统版本与 build、显示器台数 / 虚拟屏 / 主屏缩放、是否提权、启动参数 |
| A6 | unsafe 块必须写 `// SAFETY:`（**义务与证据**，不是复述操作） | §15 | 408 个 `unsafe {` 只有 20 处注释 | ① 全部**指针类** unsafe（`transmute` / `from_raw_*` / `slice::from_raw_*` / `get_unchecked` / `copy_nonoverlapping`）补齐；② `tools/build/hygiene_scan.py` 新增第 6 查 | `python tools/build/hygiene_scan.py` 第 6 查「违规 0 处」；故意删掉一处 SAFETY 注释 → 变红 |

---

## 二、已采纳为纪律（写进 `AGENTS.md`，本次不改代码）

这些条目**当前已经成立或无法自动化**，只做约定，不进改动清单。

| # | 总纲条目 | 章节 | CurSeen 现状 / 约定 |
|---|---|---|---|
| B1 | **UI 线程只做收消息 / update / 渲染**；文件 I/O、网络、重计算全下放 | §6.1 | 已成立：HTTP 走具名 worker（`ai_chat` / `update/task`），日志走独立写线程。**新增任何阻塞调用必须先确认不在 UI 线程** |
| B2 | 长任务可取消：具名 worker + `CancellationToken` + 关停四步 | §6.9 | **部分成立**：录制等长活用 `AtomicBool` + `BusyGuard` 防重入（`CancellationToken` 未引入，无真取消）；裸 `thread::spawn` 尚有未具名反例（logger / process / input-hook）。**新增长活照此办理** |
| B3 | 进度回投**节流 50~100ms**，有界 channel，满了丢帧 | §6.4 | **部分成立**：更新下载按百分比变化才发消息（`update/task.rs`）；有界通道满丢帧在录制采样（`platform/recorder/`）而非进度回投；帧预算纪律另有落地 |
| B4 | **日志只打一次**（每层都 `error!` 是反模式） | §9.8 | 约定：错误只传递，在事件入口与后台任务完成点记一次 |
| B5 | 所有权签名：`&T` 进来就别在函数里 `.clone()` | §4.1 | 约定：要长期存储就收 `T` |
| B6 | newtype **不实现 `Deref`**（那是把约束又打开） | §3.1 | 当前 0 处，**守住** |
| B7 | 错误三分类（外部 / 用户 / 内部），响应管道不同 | §9.3 | 约定：用户错误弹提示**不重试**；外部错误有界重试 |
| B8 | 单文件行数上限：**3000 行**（2026-11-24 用户改判 2500，2026-12-09 再放宽到 3000——代码簇持续增长，2500 感觉不够用；总纲 §16 的 ~800 行**不采纳**——对桌面工具的完整功能簇过碎；"几千行肯定不行"仍成立） | §16 | 超过的存量 7 件（`clipboard_history`/`ui/model`/`core/config`/`overlay`/`vk_config`/`recorder`/`pin`）随 拆分；门禁＝`hygiene_scan.py` 第 8 查（>3000 行即红，无白名单） |
| B9 | 每次看到 `Arc<Mutex<T>>` 过五问 | §6.8 | 当前 14 处，**只准降不准升**；新增必须写明为什么不能消息传递 |
| B10 | 剪贴板 `OpenClipboard` 占用时间极短、监听用 `AddClipboardFormatListener` | §8.8 | 已成立（门禁：`hygiene_scan.py` 第 4 查 + `with_clipboard` / `lock_clip`） |
| B11 | 跨 FFI 的 unwind 是 UB，回调边界拦 `catch_unwind` | §9.7 | 已成立（脚本宿主 13 处：api_ext 10 / ext_runner 2 / overlay 1） |

---

## 三、记录但不采纳（含理由，别再捡起来）

| # | 总纲条目 | 章节 | 不采纳的理由 |
|---|---|---|---|
| C1 | 拆五层 workspace（`domain` / `application` / `platform` / `ui` / `app_main`） | §2.1 | CurSeen 是单 crate + 目录分层，**依赖方向已经物理化**：`tools/build/layering_scan.py` 扫 `use crate::` 与 `windui`/`windows` 裸调用，违规即红。拆 crate 只能再加一层物理保证，代价是构建时间与体积（本项目 `opt-level="z"`、体积优化已终局） |
| C2 | `Clock` / `UuidGen` 端口注入，领域函数不读全局时钟 | §2.2 / §0.4-D′ | 录屏、特效、防抖全靠**真实时钟**，把 `Instant::now()` 参数化要穿透几百个调用点，收益（防抖可确定性单测）远小于改造面。**不采纳** |
| C3 | 快照测试（`insta` 对 `view(state)` 做快照） | §13 | 违本项目「克制引入新库」纪律；且 UI 是即时模式自绘，没有 ViewModel 这层可快照的稳定结构 |
| C4 | 无障碍 UIA Provider / IME 候选框跟随 / 本地化字符串外置 | §12 | 面板是自绘即时模式 UI，接 UIA 要为每个控件写 Provider，成本数量级高于收益；当前无多语言需求 |
| C5 | 公共类型加 `#[non_exhaustive]` | §4.4 | **本仓是应用层不是库**，没有下游 crate 会 `match` 我们的类型；加了反而是关掉自己的穷尽性重构安全网 |
| C6 | 五层 `update(&mut state, msg) -> Vec<Effect>` 纯状态机 | §5.1 | 架构已在运行（帧驱动 + 事件队列），整体改 MVU 等于重写 `runtime`。**它的价值已由"逻辑下沉 + 分层门禁"部分兑现** |
| C7 | tokio / 异步运行时 | §6.2 | 无并发网络 I/O；`std::thread` + channel 已够 |
| C8 | 配置写 `%APPDATA%` / SQLite WAL / 托盘 / 开机自启 / 文件关联 / 自动更新签名 | §7 / §8 / §11 | **与便携化铁律冲突**：运行期一个字节都不写到 exe 同级目录之外，也不读 `%APPDATA%`。CurSeen 的"配置损坏回退默认"（§7.3）与"原子写"（§7.2）照抄，落盘位置不照抄 |
| C9 | 全局钩子 / 注入一律不用 | §11.3 | CurSeen **必须**用键鼠钩子（这是产品本体）。补偿手段已做：签名 + VERSIONINFO + 不加壳 + 不写全局注入 |
| C10 | 禁止 `once_cell` / `lazy_static` 全局单例 | §2.4 | 允许**自举类**单例（日志 `LOGGER`、本次新增的目录 fsync 钩子），除此之外新代码不得再加全局可变状态 |

---

## 四、已知缺口（本次不动，风险写明）

| # | 缺口 | 风险 | 为什么这次不做 |
|---|---|---|---|
| D1 | **未接管系统事件**：`WM_QUERYENDSESSION` / `WM_POWERBROADCAST` / `WM_DISPLAYCHANGE` / `WM_WTSSESSION_CHANGE` | 录屏中关机 → `moov` 来不及写 → 产物不可用；录屏中睡眠唤醒 → 采集设备失效 | 需要自建消息窗 + 泵 + 与 windui 主循环协作，属结构性改动，单独立项 |
| D2 | 单文件行数超标 | 原记 `core/config.rs` 5100+ 行等；2026-11-24 实测最高三件为 `clipboard_history` 7466、`ui/model` 7438、`core/config` 5638 | **已完成**（2026-11-28：七件按"纯移动、零行为改动"全部拆为子模块，最大文件 2490 行，hygiene 第 8 查 0 违规）；历史数字保留 |
| D3 | 非指针类 unsafe 缺 `// SAFETY:` | 读代码的人无从判断前提 | 存量 300+ 处，逐步清零；**新增一律要写**（A6 门禁只卡指针类，是因为那才是 UB 高发区） |
| D4 | 无"上次是否干净退出"的启动自检 | 崩在启动早期时无从分辨 | 需要落 `running.marker`，与便携化落盘规则一起评估 |

---

## 四·补、2.3.0 虚拟键盘资产裁决

外部总结建议过"布局/风格分离 + 点击注入"，也建议过 IME、字符串 DSL、选择器条件键。
本次裁决：

| 条目 | 结论 | 落地 / 理由 |
|---|---|---|
| 布局与风格分离，任意布局 × 任意风格 | 采纳 | `asset.rs` 三类资产 + `registry.rs` + `style.rs`；官方 6 布局 × 9 风格有资产门禁 |
| 作者可以把风格写死在一个文件 | 采纳 | `kind:"keyboard"` bundle；面板隐藏风格下拉，用户覆盖仍允许 |
| 重复 id 硬错误 | 采纳 | 注册表两份都不加载并写诊断；同名允许，UI 补 ` · id` |
| 点击注入继续走布局几何 | 采纳（既有能力） | `platform/input/hit.rs` / `SendInput` 不变；角色只影响外观 |
| IME 候选 / 字符串 DSL / 选择器条件键 | 不采纳 | 2.3.0 目标是把布局与风格拆清；这些会把格式变成小语言，超出当前需求 |
| 外部 NohBoard 格式直接兼容 | 不采纳 | 多边形/子目录格式与行数组不同构，没有导入器，不对外承诺兼容 |
| 可视化布局编辑器 | 后置 | 当前先把数据模型与资产生效做稳；编辑器另立一轮 |

---


## 四·补二、2.0 决议尾注索引（`§35`–`§41` / `§55`）

> 源码注释与文档里有一批 `§NN` 尾注（约 60 处），指向 2.0 那批界面与配置裁决。它们的编号册随当年
> 的计划文档一起退役了，于是这些号一度查无定义。本表把它们补回来——每条都回源核对过实现，**以代码
> 现状为准，不是照抄当年的说法**。
>
> 现行口径：**新裁决不再发号**。说明里写"为什么 + 日期"，理由进《踩坑记录》，功能变更进 `docs/HISTORY.md`。

| 号 | 裁决日 | 裁决内容 | 落在哪里 |
|---|---|---|---|
| `§35` | 2026-09-25 | 全软件数值滑条统一为**「标签 + 滑块 + 数值输入框」三件套**：滑块自身不带值标签，数值只在输入框一处；配置现值是信号与镜像文本的**唯一初始化来源**，三方对账由它当裁判 | `ui::card::slider_row`（正本）· `ui::model::slider_pair_sync` · 门禁 `ui/model/tests_more.rs` |
| `§36` | 2026-09-25 | **输入类控件共用同一条右缘竖线**（快捷键框与下拉 / 数值输入框同宽），设置页卡结构回归「父卡正文直接挂子卡」的正本形态 | `ui::card::CONTROL_GROUP_W` · `build_title_row` · `ui/pages/screen.rs` |
| `§37` | 2026-09-25 | 下拉选项**不再预截断**：闭合框里超宽的当前项由 windui 绘制时收前置 `…`（保尾部），弹出菜单按内容自适应变宽——原先预截断会把弹出层一起截短；动态与静态选项同走一个正本 | `ui::card::choice_row` · `tools/patches/wind-ui-rust-0.35.0` 的 `Dropdown::paint` |
| `§38` | 2026-09-25 | 特效参数**只认命名空间键 `{特效id}.{参数key}`、只存当前方案**：旧的「未加前缀键兜底」与「从 legacy 共享字段播种」废除——那正是颜色影子的来源（切方案会丢参数，属已接受的代价） | `modules/trail/settings.rs` · `ui/model/apply.rs` |
| `§39` | 2026-09-25 | 波纹 / 点击特效的**脚本目录收敛为 `disc` / `multi_ring`**，出厂脚本 = `disc`；颜色出厂统一 `#FF0000`（脚本默认），不再沿用 1.0 的左黄 / 右蓝 / 中白 | `core/config/defaults.rs` · `ui/model/helpers.rs` |
| `§40` | 2026-09-25 | **「颜色选择器影子」根治裁决：迁移只重映射脚本 id，历史 `script_params` 一律一次性重置**，参数默认交给 schema——不做参数移植，因为 `§39` 已把参数键与默认值整体重写，旧键值语义无从对应。重置标记首次加载后置位，`false` 不落盘（避免默认配置产生伪差异） | `core/config/sections.rs` 的 `ripple_params_reset` · `core/config/persist.rs` · `ui/model/helpers.rs` |
| `§41` | 2026-09-25 | 点击声音音量出厂 **100**（原 50），且各按键的默认音量与旧全局音量取值一致 | `core/config/defaults.rs` · 断言在 `core/config/mod.rs` |
| `§55` | 2026-09-27 | **所有快捷键出厂留空**（含便签 / 剪贴板 / 计时器）：空框 = 停用且看得见，不再占用用户的全局键位 | `core/config/defaults.rs` · `core/config/sections.rs` |

> `§55` 之后那批决议不再发号——它们直接以功能名义登记在 `docs/HISTORY.md` 与《踩坑记录》里。
> 引用写法：在本目录下引用**本表的号**可直接写 `§40`；引用别的文档仍写全 `《文档》§节`，免得两套 `§` 编号混在一起。

## 四·补三、光标美化（官方 Lua 路线）裁决

> 外部多组开源项目深度调研与量化验收建议（报告不入库）经逐条回查源码后裁决，
> 本表只记采纳 / 不采纳结论与理由，避免半年后重新讨论。

| 条目 | 结论 | 落地 / 理由 |
|---|---|---|
| 光标美化以 HoverDot 官方 Lua 脚本承载，不往本体堆功能与体积 | 采纳 | 随包新增 `assets/lua/HoverDot/vector_cursor_skin.lua`（`companion` / `replace` 双模式）与 `assets/docs/光标皮肤资产规范.md`；覆盖层自绘与既有 Lua 绘图指令已足够，无需新运行时 |
| 悬浮标转发五键抬起、按住状态改为多键位掩码 | 采纳 | `src/modules/trail/fx_core.rs` 的 `held_mask` 与 `hover_dot.rs` / `controller.rs` 转发；修掉悬浮标脚本 `mouse_down` 按下后不复位的问题 |
| 菜单 / 全屏让位与面板打开时恢复系统光标，运行期门控隐藏 | 采纳 | `topmost.rs` 让位前 `ensure_shown()`、`hide_cursor::is_active()`、`runtime/mod.rs::cursor_hide_wanted()`；`replace` 模式不会在菜单里盲操作 |
| 官方资源包 `kind="cursor"` 皮肤归入悬浮标目录并与普通脚本卡去重 | 采纳 | `EffectCatalog::hoverdot()` 多源扫描、带 `scripts/` 完整路径 id 作参数键；`is_script_card` 排除 `cursor`，防跨包同名参数串台 |
| 向 Lua 注入 `cursor_role` 与 `mouse_buttons` | 采纳 | `cursor_hint.rs::cursor_role()` + 宿主注入，皮肤按 I 梁 / 手型 / 缩放等角色分流；位掩码由宿主统一给出权威五键状态 |
| 全量 `OCR_*` 系统光标替换与跨进程 `SetCursor` hook | 不采纳 | 依赖系统句柄替换，兼容性脆弱、维护与体积成本高；与「本体轻量、脚本扩展」定位冲突，且保留交互光标是用户实测裁决 |
| UIAccess 自签证书 | 不采纳 | 需签名与系统级提权配置，违背便携化与轻量定位 |
| 独立主题宿主与位图图集 API | 不采纳 | 膨胀本体；第一版纯矢量单文件皮肤 + 参数预设即可覆盖需求 |
| 光标皮肤脚本内 `play_sound` | 不采纳 | 本体点击声音卡已有按键发声，Lua 再播会双音；五键音效由「点击声音」卡各自配置 |

## 四·补四、剪贴板可靠性（借鉴 ClipboardX）裁决

> 外部开源项目 ClipboardX（MIT，25 crate + GPUI）的源码经逐条回查后裁决，
> 只采纳零新依赖的纯 Win32 / 纯函数机制，不搬重架构。

| 条目 | 结论 | 落地 / 理由 |
|---|---|---|
| 序列号看门狗 + 有界重试状态机 | 采纳 | `clipboard_history/api.rs::SequenceTracker` + 1s `WM_TIMER`；补回丢失的 `WM_CLIPBOARDUPDATE` 与瞬时读失败，预算耗尽即结算不空转 |
| 非空 `HWND_MESSAGE` 拥有者窗 + 6×12ms 开板重试 | 采纳 | `platform/clipboard.rs::with_clipboard`；与既有进程级 `clip_lock` 互补，减少与别的监听工具竞争导致丢条目 |
| 隐私标记补 `CanIncludeInClipboardHistory = 0` | 采纳 | 密码管理器常用；`CanUploadToCloudClipboard = 0` 刻意不认（只禁云同步，不该阻断本地离线历史） |
| 读前读后序列号复验 + `CF_LOCALE` / `CF_HTML` 错位乱码检测 | 采纳 | 纯函数检测，命中即放弃本次并触发重试，避免把错位字节当正文入库 |
| 突发更新 40ms 合并与消息排空 | 采纳 | 一次性 `WM_TIMER` + `PeekMessageW`，消息泵线程不 sleep；解决 Excel / WPS 多步写 |
| 25 crate 分层 / GPUI / SQLite + FTS5 / 加密保险箱 / E2EE 同步 / OCR 插件池 / 桌面贴纸 | 不采纳 | 与「极致轻量、单 crate + 目录分层、便携化、不驻托盘、克制引依赖」冲突 |
| 内存只驻 5,000 条 / 8 MiB 热索引 + 冷库回退 | 不采纳（现状已够） | 5 万条合成历史实测：JSONL 15.9 MB、载入并排序 69ms、关键词搜索 30ms、全表流式重写 45ms、堆估算约 23.5 MB；再以含 6,500 条真实 PNG（缩略图 + 24px 图标 + 原件 + CF_HTML）的混合历史复测：JSONL 14.87 MB、载入 61ms、图片页签 <1ms、关键词搜索 22ms、全表重写 49ms、堆估算约 22.5 MB，可见 10 行首次缩略图解码约 16ms。对方 5 万条基准本身也不含图片条目、图片内存靠双上限 LRU 约束；现有「缩略图懒解 + 大文本落盘 + 流式写 + O(1) 追加 + 防抖合流」已满足秒开与轻量，无需拆分冷热存储 |

## 五、维护

- 再读那份总纲（或任何通用规范）时，先搜本文件：已裁决的条目**直接照本文件执行**，不重新讨论。
- 采纳 / 不采纳的结论变了，必须**同时**改本文件的理由栏和对应落地处，不能只改一边。
