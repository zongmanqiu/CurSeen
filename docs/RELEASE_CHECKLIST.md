# 版本发行流程清单（RELEASE_CHECKLIST.md）

> 发版时按顺序逐条打勾。改了流程就改本文件（见 `docs/目录结构说明.md` §九）。

## 一、版本号与文案同步

- [ ] `Cargo.toml` → `[package].version`（**唯一权威来源**，关于页 / 托盘 tooltip /
      exe 资源 / 自动更新全部编译期跟随它，无需手改别处）
- [ ] `Cargo.toml` → `description`（标语口径：与 README 主标题、托盘 tooltip、
      关于页副标题同源——2026-10-08 定稿「键鼠所至 · 屏幕所书 · 不止所见」）
- [ ] `README.md` → 下载链接文字里的版本号（"下载最新版 x.y.z"，此处是手写字面量）
- [ ] `docs/HISTORY.md` → 顶部把 `（开发中）` 小节定为正式版本号（**不压缩、不删减已写要点**；
      版本历史不限制大小，旧内容只增不改）
- [ ] 用**唯一打包器**生成上传 zip：`python tools/build/pack_release.py --version <版本>`。
      用 7-Zip 以 `-mcu=on` 写 UTF-8 文件名；同时再产出一个**包外**清单
      `temp/release/CurSeen_<版本>.manifest.txt`（逐文件字节数 / 路径，**不记哈希**，
      打包者自己核对用，**不进 zip、不上传**）。
      **包内容清单的正本见《docs/开发指南.md》§十**（必须有的四项 / 禁止的运行期文件）。
      ★ 禁止手工压缩 `build/`：会带入 `assets/cache/update.json`（运行期缓存），且文件名编码
      不受控（Windows 压缩工具可能写成 GBK）；打包器用源码树 `main/assets` 并以 UTF-8 写包名。
- [ ] 生成 `docs/update.json`：`python -B tools/build/gen_update_json.py --version <版本> --zip <刚打出的 zip>`；
      默认输出会**同时写仓库根 `update.json`**（2.4.0 及更早客户端写死读根路径的兼容镜像，
      两份字节必须相同；迁移清单目录后不可漏写，否则旧版在线升级在两个源都吃 404）。
      再用 `--out assets/cache/update.json` 生成脱机兜底清单（不进发行包）。**三次的 --zip 必须是同一个文件**
- [ ] 上传前先核对本地包：`python tools/build/check_update_asset.py --local <zip>` → `本地核对通过`
- [ ] 上传 release 资产后，运行 `python tools/build/check_update_asset.py`：Gitee / GitHub 两个镜像
      都必须 `[ok]`（地址通 + 返回 zip + 文件名与版本一致）；不通过不得宣布发布
- [ ] 下载源默认是 **Gitee**（`StoreSettings::default().source == 0`，有配置单测钉住）；
      `update.json` / `scripts.json` 两条地址都属于官方仓库，不允许第三方镜像

## 二、质量门禁（按顺序，全绿才继续）

- [ ] `main\tools\build\1_check_env.bat` —— 工具链体检（只读）
- [ ] `main\tools\build\2_download.bat` —— 按 `deps.txt` 下载第三方源码到 `.3rdParty/`
- [ ] `main\tools\build\3_patch.bat` —— 把 `tools/patches/` 单向覆盖到 `.3rdParty/`（重放补丁）
- [ ] `main\tools\build\4_build.bat` —— `cargo build --release`
- [ ] `main\tools\build\5_test.bat` —— **真门禁**：集成测试 + 单元测试；失败即停
- [ ] `main\tools\build\6_deploy.bat` —— 拷 exe + 同步 assets + 同步许可（`MD5_MATCH=True` `SIZE_MATCH=True`）

等价的一键命令：`main\tools\build\full.bat`。

★ 本版本若动过 `deps.txt` / `tools/patches/`，必须再跑一次**从零构建**：
把 `.3rdParty/` 改名腾空 → `full.bat` → 六步全过，且重建的 `.3rdParty/` 与腾空前的树
逐文件一致（否则"从零重建"只是纸面能力）。

补充检查（发版前手动过一遍，脚本在 `main/tools/build/` 下）：

- [ ] 分层体检：`python tools/build/layering_scan.py`（在 `main/` 下）→ 「违规 0 处」
- [ ] 静态异味：`python tools/build/hygiene_scan.py`（在 `main/` 下）→ 「违规 0 处」
- [ ] 启动冒烟：`python main/tools/build/boot_check.py` → 日志里无 `[FATAL]`
- [ ] 文档一致性：含于第 5 项（`tests/docs_consistency.rs`）

## 三、文档同步

- [ ] `docs/目录结构说明.md` §九 —— 逐项核对（改了源码就有对应的文档要改）
- [ ] `docs/目录结构说明.md` —— 增删文件/目录、改职责、分层变动都要登记
- [ ] `docs/开发指南.md` —— 流程 / 清单 / 检查项变化时（修改流程唯一正本）
- [ ] `README.md` —— 顶层目录树 / 构建方式 / 技术栈
- [ ] `assets/licenses/THIRD-PARTY-NOTICES.md` —— 依赖版本变化（下载地址同步 `tools/build/deps.txt`）
- [ ] `docs/HISTORY.md` —— 顶部追加本版本小节
- [ ] Lua 文档 —— 改了脚本 API / 包格式：同步 `assets/lua/API.md`、`assets/docs/Lua开发指南.md`
      与主题文档里的挂载点 / 热重载 / v2 包规则
- [ ] 操作手册 —— 改了固定键 / 页面版图 / 产物位置：同步 `assets/docs/操作手册.html`（唯一一份人读手册）
- [ ] `tools/patches/wind-ui-rust-0.35.0/PATCHES.md` —— 本版本动过 windui 就补章节（同步归档改后完整文件）

## 四、打包

- [ ] 产物用 `python tools/build/pack_release.py --version <版本>` 生成（输出在仓库外
      `temp/release/CurSeen_<版本>.zip`）。它取 `build/curseen.exe` + `main/assets/` +
      `LICENSE` + `build/licenses/`，**排除 `assets/cache/update.json`**，
      并在**包外**写 `CurSeen_<版本>.manifest.txt`（逐文件字节数 / 路径，不记哈希）
- [ ] 清单**只管打包的人看**，不是发行内容：`zip` 里不许有 `MANIFEST.txt`
      （打包器回读时按禁名拦；上传 release 只传 zip，清单留在本地）
- [ ] **包内容清单的正本是《docs/开发指南.md》§十**：必须有的四项、禁止入包的运行期文件
      （`config.json` / `log/` / `temp/` / `data/` / `drafts/` / `*.pdb` / 任何 `update.json`
      / 任何 `MANIFEST.txt`）都在那里；打包器打完会**回读核对**（文件集合完全相等 +
      无禁用项 + 中文名 UTF-8），任一项不符即失败
- [ ] 打包器是 **7-Zip**（`-tzip -mx=9 -mcu=on`）：找不到 7z 直接失败，可用 `CURSEEN_7Z`
      指定路径；**不回退 `zipfile`**——两套打包器产出的字节不同，"官方包"就没有唯一定义
- [ ] **禁止手工压缩 `build/`**：`build/assets/` 是运行期目录（含本机已装包/旧文件），
      且 Windows 工具可能用 ANSI/GBK 写中文文件名、还会把运行期的 `update.json` 带进去。
      统一走打包器，包内文件集合才只有那一份"官方定义"。
- [ ] **许可文件随包分发已自动化**：步骤 ⑥ 先 `gen_direct_dep_licenses.py --check`（每个直接依赖
      都要有与上游逐字相同的原文），再同步 `assets/licenses/LICENSE` / `assets/licenses/THIRD-PARTY-NOTICES.md` / `assets/licenses/` 全目录
      进 `build/`，缺一即失败。**不要**从 `main/` 手工复制、也不要手工编辑 `build/` 里的副本；
      发行物只取打包器产出的 zip（`build/` 里的 `config.json` / `log/` / `temp/` 是运行期数据）。
      口径与理由见《docs/开发指南.md》§八；机制见 `tools/build/build_readme.md` §四
- [ ] `LICENSE` 为官方逐字全文、UTF-8、**一个字都不许多**（门禁
      `tests/docs_consistency.rs::test_license_is_verbatim_agpl3_and_utf8` 已校验编码 + 官方锚点
      + `build/LICENSE` 与 `main/assets/licenses/LICENSE` 逐字一致）
- [ ] 确认 `build/config.json`、`build/log/` 是**运行期数据**，不进发布包
      （便携版把它们留在程序目录，用户删目录即卸载干净）
- [ ] 体积复核（`opt-level = "z"` 是刻意的；渲染内核单独提到 3，见 `Cargo.toml` 注释。
      体积策略全貌 / 实测终点判据：`docs/DESIGN.md` §10——无新硬需求不重启体积优化）

## 五、真机验收（自动化之外，人手过一遍）

> 本节的定位：**跑一遍真实交互**。能自动化的部分已经在门禁 / 探针 / 单测里，本节只
> 补它们补不了的（真实窗口、真实输入、真实托盘）。每条末尾标了它的自动判据在哪——
> 标「仅人手」的是自动化确实兜不住的（真窗口层级 / 焦点 / 系统光标），不要为了
> 自动化而自动化（真机自动化必须独占机器，见 `PLATFORM_NOTES.md` 第四节）。

- [ ] 托盘图标 → 开面板（`Ctrl+Shift+D` 是**开关**）—— 仅人手
- [ ] 拖尾 / 点击效果 / 击键回显 / 击键音效 —— 自动：`probe.py run soak_link`（真机联动）
- [ ] 截图（普通 / 选区编辑 / 贴图）、GIF 录制与裁剪、MP4 录屏 —— 自动：
      `tests/record_smoke.rs`（门禁）、`capture_smoke`（真机）、`shot_edit.rs` 与
      `core/gif_trim.rs` 单测；**选区编辑的存盘 / 取消路径仅人手**
- [ ] 屏幕书写（保存 = 另存为；退出 = 默认位置留档）—— 仅人手
      （渲染有 `render_probe` / `shape_probe`，存盘与留档落点没有自动判据）
- [ ] 画中画 / 全屏放大（「快捷键」出厂留空，配置后一键切换；Esc 退全屏；倍率 = Ctrl+Win+滚轮）
      —— 自动：`pip_probe` / `pip_zoom_probe` / `fullscreen_zoom_probe` / `rec_pip_share`
- [ ] 截图与贴图（三把快捷键出厂**全留空**；贴图右键菜单不**被贴图窗盖住**、子菜单不盖父菜单
      ——靠屏幕右缘再验一遍）—— 仅人手（窗口层级与遮挡自动化兜不住）
- [ ] 「脚本」：贴图右键**总有**「脚本」子菜单（这一级**恒挂载**，撤掉 = 用户以为功能坏了）。
      里面有条目 ⟺ 该脚本被 `assets/lua/scripts/` 磁盘扫到、在脚本页勾开了，
      **并且**它声明的 `requires` 外置文件都在（缺文件就不出现，见）。
      两道判据都只在 `runtime::Runtime::lua_ext_menu_items` 这一处过。
      出厂全关 → 子菜单是空壳 + 一条置灰的「（暂无脚本）」；把目录里的脚本文件再挪走 → 子菜单
      仍是空壳，**不能整个消失**
      —— 自动：`pin.rs::lua_submenu_rows_keep_the_entry_even_when_empty`（空表恒留一行
      置灰占位 + 命令号 0；有脚本时命令号与下标严格对齐）
- [ ] MP4 录屏默认带声音：出厂「系统声音 / 麦克风」都是**跟随系统默认**；「麦克风降噪」出厂值是**中**。
      「录屏」「录制」「裁剪」三把快捷键出厂留空，验收前在面板里各配一把
      —— 声音自动：`audio_probe` / `audio_e2e` / `monitor_probe` / `denoise_probe`；
      出厂键位留空有 config 单测钉住，验收本身仅人手
- [ ] 剪贴板历史（热键**出厂留空**，「工具」页自配后再验）：文本 / 图片 / 文件条目齐备；点行粘贴进记事本与 QQ/TIM
      **到货**（QQ/TIM 是焦点恢复特异环境，必测）；面板可见时悬停**不出现启动转圈**
      （2026-10-07 修的「应用启动中」锁存，回归点）；关闭 CurSeen 后系统剪贴板
      恢复正常（屏蔽格式不残留）—— 自动：`clip_focus_restore` / `qq_paste`（真机）
      + `clipboard_history.rs` 单测；**悬停转圈与退出后格式不残留仅人手**
- [ ] 设置页三张**合并 / 多段卡**：「功能开关」= 模块开关 + 脚本开关两段、「快捷键」= 模块快捷键 +
      脚本快捷键两段、「高级」= 下载源 + 图层 + 工作文件夹 + 系统四段；段名是**暗红加粗**、与数据行
      **同高**（行距在段名处不能塌），段间有横线；脚本段为空时给的是提示文字而非空框
      —— 仅人手（排版判据要真机截图；卡 id 与行序有 ui 单测钉住）
- [ ] 脚本页第一张卡是「官方资源下载」：显示「N 个可下载」+ 灰字当前来源 + 刷新；下载源在
      「高级」卡切换后，商店行尾动作与计数当帧重算
      —— 自动：`ui::pages::lua::store_card_is_the_first_card_on_the_script_page`
- [ ] 设置页「高级 > 管理员权限」行名随状态四态显示：`(未启用)` / `(重启后有效)` /
      `(重启后取消)` / `(已启用)`；勾选后**重启**才生效，勾上那一次启动会弹 UAC 确认；
      不勾则普通权限启动（出厂值）
      —— 自动：`global.rs::advanced_card_holds_all_four_merged_groups`（四态文案齐备）
      ；UAC 弹窗与重启生效仅人手
- [ ] 自动更新：检查 → 说明窗 → 更新（按钮原地变进度条）→ 下载 → 校验 → 重启 —— 仅人手
- [ ] 托盘「退出」后系统光标恢复正常；用任务管理器强杀后再启动，启动时应自动恢复
      （显式恢复在 `run_overlay` 的 `app.run()` 之后；首实例启动还会无条件重载一次系统光标）

> 真机自动化必须**独占机器**（见 `PLATFORM_NOTES.md` 第四节）。

## 六、上传与发行

- [ ] 仓库只提交 `main/`（`.3rdParty/` `temp/` `build/` 都在仓库外）
- [ ] **源码只推 Gitee**（`origin`）；GitHub 不作为源码提交目标
- [ ] 在 `docs/HISTORY.md` 当版本小节已定稿的前提下，直接用它作 Release 正文：
      标题 = 版本号，正文 = `## <版本>（日期）` 到下一节之前的原文（不另写摘要）
- [ ] 发行附件 `CurSeen_<版本>.zip` 同时上传 **Gitee 与 GitHub** 的 Release
      （只传 zip；包外清单与源码压缩包不上传）
- [ ] tag 用裸版本号（与附件文件名一致）
- [ ] **`docs/update.json`、仓库根兼容镜像 `update.json`、`assets/cache/update.json` 随源码一起进 commit**
      （2026-11-28 用户拍板：下载地址按 tag 推理预写），**不单独作为 release 资产上传**；包外清单只留在仓库里给客户端拉取
- [ ] **上传后必须跑 `python -B tools/build/check_update_asset.py`**：两个镜像都 `[ok]`；
      手工包 / 传错文件 / 镜像未同步都会被它当场拦下。**这只证明附件地址可达，不等于软件内更新可用，不能替代下一项。**
- [ ] 自动更新地址与实际下载地址一致
- [ ] **★★★ 发版硬门禁：从 `0.0.1` 经「关于」页实际升级到本版，Gitee 与 GitHub 两个源各跑一遍。**
      必须在附件已上传、准备宣布发布之前完成；任一路失败都不得宣布发布，应修复后重新上传并两路重测。
      现有 `check_update_asset.py`、单测、检查更新文字/清单可达都不能替代实际软件内下载、解包、替换、重启。

      **为什么必须实测整条 UI 链路**：2.4.0 为了防 SSRF 给更新下载加了“禁止自动重定向”，
      但没实现安全的手工跟随；两个平台现在都 302 到各自 CDN。2.3.4 的默认 Agent 会跟随，
      所以升到 2.4.0 正常；2.4.0 自己却会把 302 页面/空体当 zip，之后再也无法在线升级。
      该回归在构建、单测、附件 HTTP 200 里都看不出来，只有旧版真点「关于 → 检查更新 → 更新」才暴露。

      1. [ ] 准备两个隔离目录，例如 `temp/update-smoke/gitee/` 与 `temp/update-smoke/github/`，
         分别复制当前 `build/` 的运行文件；不要拿真实使用中的安装目录做试验。
      2. [ ] 临时把 `Cargo.toml` 的 `[package].version` 改为 `0.0.1`（同时同步 `Cargo.lock` 根包版本或让 cargo 更新），
         `cargo build --release`，把产出的旧版测试 exe 复制到上述两个目录。
         **这个 0.0.1 临时改动绝不提交**；构建完立即把版本号还原为本版并再次 `cargo build --release`，
         用 `git diff -- Cargo.toml Cargo.lock` 确认没有残留。
      3. [ ] 运行 Gitee 测试副本：在「设置 → 高级」把下载源选为 Gitee；
         打开「关于」，确认当前版本显示 `0.0.1` → 点「检查更新」→ 应出现本版更新说明 →
         点「更新」→ 进度到 100% → 程序退出并由安装脚本替换、自动重启 →
         新进程「关于」与 exe 文件版本都等于本版。日志须能看出下载来自 Gitee 的附件/官方 CDN，
         不能只凭“最后升级成功了”掩盖实际走了 GitHub 备用源。
      4. [ ] 运行 GitHub 测试副本：同样把下载源选为 GitHub，重复 3 的完整步骤；
         日志须能看出走的是 GitHub Release 资产及其官方 CDN。
      5. [ ] 两路都确认 `update/curseen_update.zip` 已被正常安装流程处理、新 exe 的版本资源等于本版；
         清理 `temp/update-smoke/`，确认工作树没有 `0.0.1` 或临时产物。
      6. [ ] 若只有一路可用：判定为**未达标**。先修复/重发并重新两路测试；不能把另一源的兜底成功当作两源都通过。

> 红线：本清单只负责检查。本仓已接入 git（主仓 Gitee）；`commit` / `push` 必须先取得用户明确许可。
