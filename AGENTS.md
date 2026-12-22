# CurSeen 项目规则（AGENTS.md）

本文件对 `main/`（git 仓库根）及其全部子目录生效；项目根是它的上一级。任何 AI 工具在此文件夹工作时必须遵守。

> 开发流程与提交前清单见《docs/开发指南.md》；发行步骤见 `docs/RELEASE_CHECKLIST.md`；
> **外部规范 / 通用建议的裁决清单（采纳哪些、不采纳哪些、为什么）见
> `docs/DESIGN_ADOPTION.md`**——读过通用规范先查它，已裁决的条目不重新讨论。

---

## 一、临时产物规则（硬性）

1. **所有 AI 临时产物一律只放项目根 `temp/` 目录**，包括：
   - 调试/验证脚本（`.py` / `.ps1` 等）
   - 构建日志、命令输出（**禁止重定向到 `main/` 或项目根**）
   - 计划/进度/发现类文件（`task_plan.md`、`findings.md`、`progress.md` 等）
   - 退役源码备份（`temp/retired/`）
   - ★ **`temp/` 是一次性区**：脚本随时可能被清理，**照文档引用之前先确认文件还在**；
     不在了就按该条记录的判据重写一个——「文档里写过」不等于「脚本还在」。
2. **禁止向 `main/` 内写入任何日志、临时脚本或草稿文件**。`main/` 只放：
   源码（`src/`）、测试（`tests/`）、离屏探针（`examples/`）、构建脚本与辅助
   （`build.rs` + `tools/build/`）、第三方补丁登记（`tools/patches/`）、文档（`*.md` / `docs/`）、
   资源（`assets/`）。
   ★ **`main/` 是要上传 git 仓库的目录**：凡进 `main/docs/` 的文档必须有长期价值并在
   《docs/目录结构说明.md》§九 登记（方案 / 说明 / 踩坑记录都入库，受门禁核对）；一次性草稿 / 实测转储
   放根 `temp/`，不入库。「未受控文档进仓库」是本项目明令禁止的——半年后既无人维护，
   又会被误当成现行约定。
3. 固定工具**随仓库分发**（在 `main/tools/build/` 下，随 git 走，供任何克隆者使用）：
   - `tools/build/full.bat` —— 一键流水线（体检 → 下载 → 打补丁 → 编译 → 测试 → 部署，六步）
   - `tools/build/gate.py` —— 按需跑测试组（`python tools/build/gate.py config runtime`）
   - `tools/build/layering_scan.py` —— 分层依赖体检（只读，`python tools/build/layering_scan.py`）
   - `tools/build/hygiene_scan.py` —— 静态异味体检（只读，`python tools/build/hygiene_scan.py`）
   - `tools/build/deploy.py` / `gen_licenses.py` / `sync_assets.py` / `boot_check.py` / `check_deps.ps1`
     —— 部署 / 许可随包同步 / 资源同步 / 冒烟 / 体检
   - `tools/build/deps.txt` —— 第三方源码下载登记表（`2_download.bat` 消费，**必须 ASCII-only**）
   `temp/` 只放一次性诊断脚本与运行期产物，不视为固定工具。
4. 删除临时文件时只动 `temp/` 内自己创建的文件。

---

## 二、`main/` 目录纯净性（硬性）

| 允许 | 禁止 |
|---|---|
| `src/` `tests/` `examples/` `docs/` `assets/` `tools/` `AGENTS.md` `README.md` `Cargo.toml` `Cargo.lock` `build.rs` `update.json`（2.4.0 及更早客户端读取的根清单兼容镜像，由生成器与 `docs/update.json` 同步写入；顶层共 16 项 = 下列 12 项 + `.cargo/` `.editorconfig` `.gitattributes` `.gitignore`） | 任何 `.log` / `.txt` 草稿 / `__pycache__` |
| 随包许可原文的源（`assets/licenses/`，⑥ `gen_licenses.py` 同步进 `build/licenses/`） | 驱动 / 编辑器 / 第三方工具往 `main/` 落的目录（清掉并登记 `.gitignore`） |
| 离线生产工具（`tools/` 下除 `build/` `patches/` 以外的部分，**不随包**：轮廓编辑器 / SVG 规范化与转换 / 母版 SVG） | 把 `tools/` 的离线工具写进随包文档的"用户可执行"步骤（→ 见 `docs/目录结构说明.md` §tools/） |
| `Cargo.toml` `Cargo.lock` `build.rs` | 编译中间产物（`.rs.bk`、备份等） |
| 随源码的文档（`*.md` / `docs/`） | 未在《docs/目录结构说明.md》§九 登记的文档 / 一次性草稿（→ 根 `temp/`） |
| 构建脚本（`tools/build/*.bat` + `tools/build/*.py`） | 一次性诊断脚本（→ 根 `temp/`） |

> 第三方依赖  `windui` 位于 `.3rdParty/wind-ui-rust-0.35.0`（本地 path 依赖）。
> `.3rdParty/` 在仓库之外，**由 `main/tools/build/deps.txt` + `2_download.bat` 取回上游源码、
> 再由 `3_patch.bat` 重放本仓库的补丁**——下载地址与补丁归档就是它存在的全部依据。
> **禁止**把 `main/` 里任何文件复制到 `.3rdParty/`；反向（`.3rdParty/` → `main/`）也不允许。

---

## 三、分层与依赖方向（强制）

```
core ← platform ← scripting ← modules ┐
   ↑                                   ├ app ← ui ← runtime
   └────────── update ─────────────────┘
```

由低到高依次为：`core → platform → scripting → modules → update → app → ui → runtime`。
**只允许低层不知道高层**，逆向依赖一律视为缺陷。由 `python tools/build/layering_scan.py`
机器校验——`use crate::` 直引与**内联全限定路径**（`crate::<高层>::…`）两种形态都查
（2026-11-28 起；后者曾让 core 引 platform、platform 读 runtime 逃过门禁），测试区豁免
（跨层对拍钉契约是测试的正当用法）。

硬规则：

1. **`core/` 必须是纯逻辑**：不得 `use crate::platform` / `crate::modules` / `crate::runtime`
   / `crate::ui` / `crate::app`，也不得使用  `windui` 与 `windows` crate。
   - 需要跨界能力时用**依赖倒置**：由调用方注入（例：[`core::backdrop::Backdrop::capture`]
     把抓屏函数当作参数收进来，而不是自己调 `platform::screenshot::grab`）。
2. **`modules/` 不得 `use crate::ui` / `crate::runtime`**。
3. **`core/` 与 `modules/` 禁用  `windui` / `windows` 裸调用**（可测试性的根基）。
4. **`ui/` 不得 `use crate::runtime`**：面板经 [`crate::ui::PanelHost`] trait 向宿主取值
   （依赖倒置，对齐 Pecia 的 `core/UiBridge.h` + `ui/UiBridge.cpp`）。
5. **消息契约放在 `core::events`**（`InputEvent` / `UiMsg` / `UpdateEvent`）——目的是让
   生产方与消费方互不依赖、分层图无环。（同样取自 Pecia 把 `PipeProtocol.h` 放进 `core` 的手法。）

改动后必须跑分层体检与静态异味体检：

```bash
python tools/build/layering_scan.py     # 期望输出：「违规 0 处」
python tools/build/hygiene_scan.py      # 期望输出：「违规 0 处」
```

---

## 四、这台机器的执行环境（踩过的坑，硬性）

| 坑 | 对策 |
|---|---|
| **PowerShell 前台 stdout 取不到**（`Write-Output` 也空） | 要读输出就写进文件再 `Read`，或走 Python 脚本 `capture_output` |
| ★★ **`GetKeyState` 有进程树继承效应，测试红先查物理 Caps Lock**：`tests_bubbles.rs` 3 条气泡测试依赖物理大写锁（文件头注释已写明前提），红时先请用户按灭；工具进程树里 `keybd_event`/`SendInput` 切 toggle 键**不生效**（且新进程继承父键态，跨树读数互相矛盾），别用脚本仲裁——`GetAsyncKeyState` 低位还恒 0，不可作 toggle 真值 | 直接请用户确认指示灯，2 秒解决；2026-12-14 R3 门禁时实测烧掉十余轮探针脚本 |
| PowerShell 5.1 的 `>` 重定向写 **UTF-16**，`Read` 会报 binary | 显式 `-Encoding utf8`，或统一走 `main/tools/build/*.py`（自带输出捕获） |
| PowerShell 的 `Remove-Item` 恒失效 | 删文件用 Python（`os.remove` / `shutil`）或 Bash `rm` |
| Bash 工具是 **git bash**：不能写 PowerShell 指令（`Out-File` / `Write-Output` 会 `command not found`） | 在 Bash 里就写 shell；需要 PowerShell 时用 PowerShell 工具 |
| cargo 偶发性 `os error 5 拒绝访问`（杀软/索引持锁） | 重跑；设 `CARGO_INCREMENTAL=0` 可少一类噪声 |
| 一条几十个文件的批处理命令会静默失败 | 复杂操作落成 Python 脚本再执行 |
| target-dir 由 `main/.cargo/config.toml` 指定为 `../temp/target` | 编译产物不在 `main/` 内，别去找 `main/target` |
| ★★ **`build.rs` 的 `rerun-if-changed` 指向不存在的路径**（例如把 `main` 当成非 git 工作副本时 `.git/HEAD` 不存在）→ cargo 判"永远脏"，**每次** cargo 调用都重跑构建脚本、连带整个 crate 全量重编 | **新增 `rerun-if-changed` 前先确认目标真实存在**；2026-11-28 起不再注入 git 哈希，原 `.git/HEAD` 那行已移除——以后新增仍须先确认目标存在 |
| exe **不可复现**：PE 头 `TimeDateStamp` 写的是**构建时刻** | 别用 MD5 判"代码有没有变"——要抹掉 PE 头那 4 字节再比哈希。`deploy.py` 的 `MD5_MATCH=True` 证明的只是"部署的就是刚编出来的那个文件" |
| ★★ **沙箱 / CI 环境缺 `ProgramFiles(x86)`** → build.rs 找不到 rc.exe 会**静默**跳过图标+版本资源（设计如此：没 SDK 的机器不卡构建），exe 变"无版本信息"，`deploy.py` 以 `VERINFO=MISSING` 拦下——这是守门不是误报 | 已在 `build.rs::program_files_x86` 从 `ProgramFiles`/`ProgramW6432` 同盘推导兑底；遇到 VERINFO=MISSING 先查这个，别急着重装 SDK |
| 门禁的**成本结构**：测试本身只跑几秒，**慢的全是编译**（改任意一个 `.rs` ≈ 1m25s，过滤挡不住） | 攒一批改动再编一次，别"改一行编一次" |
| 按需检验用 `python tools/build/gate.py <组名…>`（省的是**信号**不是时间） | 内层循环 `cargo check --release --tests`（**必须带 `--tests`** 才会检查 `#[cfg(test)]` 代码） |
| 面板截图：`PrintWindow` 抓这块分层窗返回 **0**（全黑）；`SetForegroundWindow` 在非前台进程调用时**静默被拒** | 口径：`SetForegroundWindow` 前**先敲一下 ALT**解锁前台锁 → 置顶 → **截完验像素**（面板正文三点够亮）再决定是否重截。找窗口要**枚举**后挑"可见+在屏+面积最大"，`FindWindowW` 会撞上同名的 160×28 隐藏窗 |
| ★★ **面板"点不动"不是分层窗的锅**：勾选「系统 → 管理员权限启动」并重启后，CurSeen 以 High 完整性运行（出厂是普通权限），**普通权限**脚本的 `SetCursorPos + mouse_event` 被 UIPI **静默丢弃**（键鼠钩子里连日志都没有），而键盘注入能进 | 真机验收脚本必须**自己提权重跑**（本机 `ShellExecuteW(None,"runas",…)` 静默成功、无 UAC），之后点导航/箭头/按钮才生效。四条硬性：① 全部步骤必须在**同一个**提权子进程里跑完（执行环境按 Job Object 回收派生进程，父进程一 `return` 整棵树被杀；父进程要等 `=== DONE ===` 标记，不是"报告文件存在"）；② 点击/截图前 `GetForegroundWindow()==h` 校验，不成就**跳过**（实测面板被全屏视频盖住时，盲注入会把点击送进用户窗口），收尾 `HWND_NOTOPMOST` 还原；③ 报告每条带**墙钟时间戳**，否则"按钮没变"是真是假说不清；④ 折卡片**从下往上点**（上面一折、下面整块上移，旧 y 就落到别的行） |

---

## 五、源码内的已知陷阱（改代码前必读）

### ★ 长度单位：物理像素 vs 逻辑像素

- `Window::position(x, y)` 是**物理像素**；`Window::new(title, w, h)` 是**逻辑 dp**。两者单位不同。
- Canvas 坐标是逻辑；GDI 冻结帧 / `ScreenRect` 是物理。
- 世界 → 窗口唯一换算 = `/dpi`（`src/runtime/overlay/` 的 `scale = 1/dpi` 就是这个约定）。
  **禁止在 consumer 里手写 `as i32` 直传**。
- `core::geometry::Rect`（`f32`，窗口内逻辑）/ `core::geometry::ScreenRect`（`i32`，虚拟桌面
  物理）**不可互相强转**。

### ★ `Sender` 是 windui 的，不是 std 的

`windui::prelude::Sender` 是 `std::sync::mpsc::Sender` 的**包装**，额外携带"唤醒 UI 线程一帧"
的 waker。写成 `use std::sync::mpsc::Sender` 会编译失败或静默丢失唤醒语义——表现为
"后台线程消息发出去了，但 UI 不重绘（更新进度条不动）"。详见 `src/ui/host.rs` 的注释。

### ★ 无边框窗的最外 8px 是缩放热区

`.frameless(true)` 在 `WM_NCHITTEST` 里把外圈 `RESIZE_BORDER_LOGICAL = 8` 判为缩放热区，
且**不看 `resizable`** → 全屏区域窗最外 8px 点不出选区（补丁 022-a 已修）。

### ★ 别用 `Element::window_drag()`

它返回 `HTCAPTION` 后鼠标消息进不了客户区，`PointerEvent::click_count`（双击）拿不到。

### ★ 单实例必须早仲裁

`curseen_ui::run()` 第一行就要 `windui::claim_instance(APP_ID)`，且**必须与**
`App::single_instance` 用的是同一个 `APP_ID`（不一致会导致本进程把自己判成二次实例、
窗口永不出现）。理由见 `src/lib.rs` 常量注释。

### ★ 浏览器源：帧倍率必须由帧尺寸反解

`runtime/layer/web_out.rs` 的帧尺寸跟着页面上报的视口走，绘制倍率**必须**由实际帧尺寸
反解（`frame_scale` = min(帧宽/包围盒宽, 帧高/包围盒高)），并同时喂给画布
（`make_canvas`）与文字引擎（`set_scale`）。写成常数（旧 `OUT_SCALE = 2.0`）会得到
「帧大只填一角、帧小裁边」；只给画布不给文字则是「键帽放大了、字没放大」。
`OUT_SCALE` 只保留首帧兜底与面板初值，不许进渲染路径。判据见
`viewport_frame_is_filled_and_not_clipped`。

### ★ `assets/` 资产热更新：监听只有一条，分发必须手动接

**监听是通用的，分发不是。** 整个 `assets/` 只有一条递归监听
（`dir_watch::watch_dir(asset_dir(""), "assets")`，见 `runtime/overlay/eventloop.rs`）：
任何增删改只置一个全局脏标记，250ms 对账里由
`Runtime::refresh_assets_if_changed()` 统一重扫。**不要**给某个子目录另起一条
`watch_dir`——标记本来就是全局的，多一条监听只是多一个争用点。

**新增一类"从磁盘扫出来"的资产（新目录、新脚本类型、新音效/图片），必须在
`refresh_assets_if_changed` 里加对应的重载或清缓存调用。** 只加扫描、不加这一步，
表现就是"文件改了、运行中的程序没反应，重启才生效"。

现行覆盖（2026-12-09 核对）：

| 资产 | 重载入口 |
|---|---|
| 虚拟键盘 布局 / 风格 / 皮肤图 / 地图图 | `vk.invalidate_asset_cache()`（catalog + 皮肤位图缓存）。★ 2026-12-14 起键盘桌宠的**布局与键帽配色共用这套资产**（布局池合一 + 风格同链解析，见 `keyboard_pet::style::resolve`）——同一次对账里的 `keyboard_pet.reload_assets()` 会顺势让桌宠重建皮肤，改 vk 风格文件两个键盘一起生效 |
| 键盘桌宠 形象 / 行为 / 武器 / 表情 / 粒子图集 | `keyboard_pet.reload_assets()`（磁盘位图缓存）+ `PanelModel::reload_asset_lists()`（五类下拉选项，按 id 保选中项） |
| `lua/MouseTrail` | `trail.reload_assets()` → `effect.reload_script()` |
| `lua/HoverDot`（`.lua` / `.png` / `.gif`） | 同上 → `hover.reload_scripts()` |
| `lua/ClickFx`（含常驻实例） | 同上 → `click_fx` / `persistent_fx` |
| `lua/scripts`（复合脚本包） | 同上 → `companions.ensure_fresh()` |
| `lua/KeySound`、`Sounds/*.wav` | `PanelModel::reload_asset_lists()`（面板开着时） |
| `KeyDisplay/keynames.ini` | 自身 mtime 检测（按键时重读），不走这条 |

不参与的：`cache/`（运行时数据）、`docs/`（打开时读）、`icons/` 与 `images/`
（`include_bytes!` 编译期嵌入，改文件必须重编译）。

**自检**：改完一类资产，不重启程序，改磁盘上的文件，应当在一个对账周期
（≈250ms）后看到效果；看不到，就是漏了上面那一步。

---

## 六、编码纪律

1. **禁止 `unwrap` / `expect` / `panic!`**（`test` 与 `main` 启动极早期豁免）；**禁止 `todo!`**。
   暴露给 Lua 的 API 尤其不得 panic（`rng` 空区间要兜底）。
2. 改 [`DrawCmd`](src/core/draw.rs) 必须同步改 `src/runtime/render.rs`——两边的命令集是一份契约。
3. 新增多于 60 行的逻辑必须带对应单测；纯逻辑优先（UI 相关的用离屏渲染探针）。
4. 注释写**为什么**而不是**做了什么**；每条非常规取舍都要留"踩过才知道"的理由。
5. **★ unsafe 必须写 `// SAFETY:`**（义务与证据，不是复述操作）。**指针类** unsafe
   （`transmute` / `from_raw_*` / `slice::from_raw_*` / `get_unchecked` / `copy_nonoverlapping`）
   一律要写，漏写 `python tools/build/hygiene_scan.py` 第 6 查会红（硬门禁，阈值 0）。
   非指针类存量见 `docs/DESIGN_ADOPTION.md` D3，**新增的一律要写**。
6. **错误要带路径 / 操作**：配置读写这类"用户数据"路径禁止无上下文的自动转换，
   用 `CurSeenError::IoAt { path, op, source }`；只有上下文无关处才能 `From` 自动转。
   （同一底层错误出现在 ≥2 条语义不同的路径时，自动转换会让日志只剩 `io error: …`。）
7. **日志只打一次**：错误只传递，在事件入口和后台任务完成点统一记录——每一层都
   `log::error!` 会让同一次失败产生五条日志，读的人无从判断影响面。
8. **所有权签名**：要长期存储就收 `T`，只读就收 `&T`——**绝不让 `&T` 进函数再 `.clone()`**
   （隐藏成本，还剥夺调用方"这份数据你拿走"的选择权）。newtype 不实现 `Deref`。
9. 对第三方  `windui` 的任何修改都必须登记进
   **`main/tools/patches/wind-ui-rust-0.35.0/PATCHES.md`**（编号递增，含背景 / 改法 /
   可复实验收表），并在被改文件里用 `★ CurSeen 补丁 0NN` 标注。
   `tests/docs_consistency.rs` 会扫源码里的标记、回查登记表有没有对应章节——
   漏登记直接红。升级依赖时按该目录从头重放。
   ★ 两条硬约束（同 `tools/patches/README.md`）：**只增不减**（补丁章节永不删节）、
   **禁止反向覆盖**（不得把 `.3rdParty/` 的文件复制回 `tools/patches/` 当归档——那可能是
   未打补丁的副本，会让归档残缺）。
10. **文档维护**：改了源码 / API / 目录结构，按《docs/开发指南.md》第三节的对照表同步文档，
   并逐项核对《docs/目录结构说明.md》§九（文档登记表）；新增文档必须同时登记（`main/` 根 `.md` 有白名单门禁）。
   写"新测出来的结论"进现行文档，别只留在 `temp/`。
   ★ **文档不限制大小，只记要点，旧内容永不删**（2026-11-24 用户拍板）：不得为省篇幅
   压缩 / 删除已写的条目——尤其 `docs/HISTORY.md`，写过的就是必要内容，只会追加、发版定稿时
   也不压缩。旧的篇幅门禁已废止（`test_docs_are_point_notes_without_size_cap` 只守踩坑记录
   分册结构）。若担心内容放错位置，按《docs/开发指南.md》§五的分工搬运，但**不许删事实**。
   ★ **版本历史只记「与上一发版比较的功能变化」**（2026-12-13 用户拍板）：写 `docs/HISTORY.md` 时，每一版只记相对上一发版源码比较得出的、面向用户的功能变化（新增 / 变更 / 修复）；审计、注释整理、代码拆分、复核、归因、构建产物、门禁结果属于「我们的行为」，不进版本历史；新增功能整体记一条，不展开其内部迭代，也不把新功能的内部调整写成「修复」。★ 与上面「旧内容永不删」不冲突：那条约束**已发布**的历史，本条约束**怎么写当前版**；当前未发版的小节可在定稿前按本条口径整理。

11. **字节级纪律：行尾 / 编码 / 引号**（改源码只动该动的行，不做顺手重排）：
    - **写文件按字节写**（`write_bytes` / 直接写 `&[u8]`），不要用会把 `\n` 转成 `\r\n`
      的文本模式（Windows 上 Python `open(..,"w")` 与 shell 重定向都会转）。
    - 全仓文本文件统一为 **UTF-8 无 BOM + LF + 末尾恰好一个换行**。三条例外，各有硬理由：

      | 例外 | 规则 | 理由 |
      |---|---|---|
      | `*.bat` / `*.cmd` | **CRLF** | cmd.exe 按字节解析块语句与续行，LF 报错还指不到真问题 |
      | `*.ps1` 含非 ASCII | **必须带 BOM** | Windows PowerShell 5.1 读无 BOM 的 UTF-8 会按 ANSI 解码，中文变乱码 |
      | `assets/licenses/`、`build/licenses/`、`tests/fixtures/` | 豁免末尾换行 | 逐字保留的第三方原文，多补一个换行就不是原文 |
      | `assets/` | 豁免末尾换行 | 形状由**导出工具**决定：虚拟键盘有「原样再导出一遍 = 官方文件逐字节相等」的判据 |

    - **行尾的唯一正本是 `.gitattributes`**：git 读它，门禁也解析它，不存在第二份扩展名表。
      新增文件类型时在那里加一行（`*.xxx text eol=lf` 或 `binary`）；**忘了加会被
      "文本文件未登记"判据挡住**——没登记就没人知道它该是什么行尾。
    - **`.editorconfig` 是编辑器侧的镜像**，与 `.gitattributes` 的同名条目必须一致
      （两者管的时机不同：一个管落盘那一刻，一个管 git 进出，都不能删）。
    - ⚠️ **git 会把工作区的 CRLF 静默归一化**：`git status` / `git diff` 看不出异常
      （只有 `git ls-files --eol` 显示 `w/crlf`），而 `include_str!` 读的是真实字节。
      判据因此在 `tests/file_policy.rs`——**直接查字节**，不看 git 的脸色。
    - **代码里只用 ASCII 直引号** `"` `'`；弯引号 / 全角引号（`“”‘’`）只允许出现在
      中文注释与中文字符串**内容**里，且**不得为了统一风格去改既有注释**——那只会
      制造无意义 diff，掩盖真实改动。

---

## 七、交付前核查清单（硬性）

**清单唯一正本 =《docs/开发指南.md》§四「提交前检查清单」**——按顺序完成，全部通过方可
答复"完成了"。本节不再复制条目，防止两处漂移（2026-11-28 收敛；原表的判据细节——
测试数量不少于上一版、`nnnoiseless` 的 clippy 既有告警别去修、`build/licenses/` 非空——
已并入《docs/开发指南.md》§四 对应条目）。

> 红线：本清单只检查、不提交。★ 本仓已接入 git（2026-10-31，主仓 Gitee）；`git status` /
> `git diff` 是回退基线，`.bf/` 快照仍可用于大幅改动前的额外留档。`commit` / `push` 必须先取得用户明确许可。
