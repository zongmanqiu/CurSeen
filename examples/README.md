# 离屏验收探针（`examples/`）

本目录存放 **Rust 编写的离屏渲染验收探针**：绕开窗口 / 输入链路（UIPI 会静默吞掉跨完整性
级别的合成输入），直接驱动真实控制器产出 `DrawList`，在进程内做**像素级判据**。
只在开发期使用，**不进发布产物**。（同类真机脚本用 Python 写，一律放根 `temp/`。）

## 为什么放在 `examples/`

这是 Cargo 的惯例目录：`Cargo.toml` 用 `[[example]]` 显式登记了全部探针
（`gen_icon` 另带 `required-features = ["icon-gen"]`，默认构建不编它）。
`cargo run --example <名字>` 即可运行。因此：

```text
cargo run --example shape_probe       # 形状渲染像素级判据（退出码 0 = 全部通过）
cargo run --example text_in_box_probe # 虚拟键盘图例：居中 + 放不下就缩字号
cargo run --example render_probe      # 标注 / 白板离屏渲染，产物写到 temp/render_probe/
cargo run --example gen_update_bat -- <程序目录> <zip 路径> <exe 文件名>  # 生成更新脚本
```

## 文件

共 42 个，全量清单以 `Cargo.toml` 的 `[[example]]` 为准；下面只列常驻判据用的，其余是一次性诊断探针。

- `shape_probe.rs`：箭头"一体成型"与序号"圆内居中"的像素判据（被 `src/modules/drawing/*`
  多处注释引用为验收标准）。
- `text_in_box_probe.rs`：`DrawCmd::TextInBox` 的像素判据 —— 图例墨迹是否在矩形里
  **水平且垂直**居中（容差 ±1.5px），以及**放不下时是否缩了字号**（对照组用不缩放的
  `TextCentered` 证明"这段文字本来放不下"）。实测：居中偏移 `(+0.10, -0.10)px`，
  而模块层自己凑坐标的旧算法是 `(-6.90, +0.90)px` —— 用户报的"Ctrl 靠左"就是这 6.9px。
  产物写到 `temp/probe_out/`。
- `render_probe.rs`：标注 / 白板模式的离屏渲染验收，绕过窗口与输入链路，直接驱动真实
  `DrawingController` 产出 `DrawList` 再经生产翻译层渲染，产物写到 `temp/render_probe/`。
- `cursorx_preview.rs`：CursorX 扩展包 24 个脚本的离屏预览，各跑 90 帧后渲染到合成桌面，
  产物写到 `temp/cursorx_preview/`（单图 + `contact.png` 联系表）。`Difference Blend` /
  `Fluid Glass` 在探针里走静态回退分支（没有覆盖层窗口可采样）。
- `mfcmouse_preview.rs`：MFCMouseEffect 扩展包 25 个脚本的离屏预览，按通道触发
  （Click=抬起 / Trail=移动 / Scroll=滚轮 / Hold=按住 500ms / Hover=静止 1.6s /
  Cursor=常驻），产物写到 `temp/mfcmouse_preview/`。
- `gen_update_bat.rs`：复用线上同一份 `bat_script`，把更新脚本写到任意沙箱目录，便于手工 /
  自动化验证更新流程。
- `crash_probe.rs`：**故意触发一次访问冲突**，验证 `platform/crash.rs` 真的落盘。
  会崩掉进程（预期行为），勿放进 `cargo test`。
- `frame_cost_probe.rs`：把一帧拆成【清屏 / 推进 / 光栅 / 换序】四段计时
  （各开/关组合：拖尾+聚光灯、只聚光灯、只小圆点悬浮标、全关），定位卡顿主因。
  只读、不开窗、不改系统状态，手动 `cargo run --release --example frame_cost_probe` 跑。
- `spotlight_partial_probe.rs`：聚光灯**整窗 vs 增量**路径的一帧成本对比（三档分辨率）。
  走生产同一套 `detect_spotlight_partial`，增量帧跳过整窗清屏、R/B 换序只做脏区。
  只读、不开窗、不改系统状态。
- `window_title_probe.rs`：**动态标题栏**的真机判据（裁剪窗那句"文档名 - 软件名"）。
  建一个绑了 `Signal<String>` 标题的子窗，每 400ms 改一次标题，并用系统的 `FindWindowW`
  （只认完整标题，正是按标题关窗 / 重画用的同一个 API）验证能按**新**标题命中；
  命中退 0，落空退 1。会开两个窗、约 1.5s 自动退出。
- `mp4_probe.rs`：MP4 预览解码与裁剪的端到端探针（时长 / 逐时刻解帧 / 裁剪产物自检）。
  跑法见文件头；`MP4_PROBE_DUMP_RAW=<目录>` 落原始 RGBA 供 PIL 转 PNG 人眼核对行序与颜色。
- `panel_width_preview.rs`：把**同一棵生产内容树**在三档客户区宽度下拍 PNG，量化
  "窗变宽后多出来的宽度有没有被用起来"（判据是最右有墨的列号）——面板限宽居中的取证。
- `vk_border_probe.rs`（/）：键帽描边「四边等厚」的像素探针，与
  `tests/vk_border_pixels.rs` 共用同一套几何，另出 PNG 与逐边颜色序列供肉眼核对。
- `vk_map_probe.rs`：地图图（map-ddnet）切图位置的离屏验收——`Config.virtual_keyboard` →
  生产 `DrawList` → 生产翻译层 → PNG，产物写到 `temp/vk_map_probe/`。★ cwd 必须是 `main/`。
- `vk_style_probe.rs`（/）：出厂风格的**控件表**离屏探针。风格 JSON 里的 `overall`
  不等于面板实际出的行（还要过"被角色级同名盖住就不出""没有侧壁色就不出厚度"两道过滤），
  所以"每个风格的 UI 设置是否统一"只能用生成的控件表回答；同时打印每行的 `default` 与
  生产取值口 `VkConfig::value_of`。
- `panel_cost_probe.rs`：控制面板常驻成本的**归因探针**（常驻判据，不是一次性诊断）。
  同一进程内三轮「开面板 → 关面板」，每轮记私有工作集 / 私有提交 / 图像缓存 / 桌宠位图，
  并数**同标题窗口有几扇**（治"看着只有一扇、其实叠了两扇"）。面板的开关走生产代码的
  关窗路径与单实例 argv 转交，**不改生产代码**。它量出来的结论已写进
  `docs/DESIGN.md` §9.2：面板常驻 ≈7.4MB 真实内存（windui 两块整窗缓冲 2.11MB ＋
  七页控件树 ≈6MB，每页 ≈1.0MB）；反复开关**无无界泄漏**。★ 同 `mem_probe`：
  cwd 必须是 crate 根（资产按「exe 目录 → CWD」解析）。
- `panel_page_cost_probe.rs`：把上面那"每页 ≈1.0MB"的除法变成**逐页实数**。
  ★ **一页一个进程**：Windows 堆按段提交，同进程里逐页相减会看到一堆 0.000MB 与一个
  突兀的 0.7MB——那是分配器的块状行为，不是这一页花了 0.7MB。独立进程后基线与终点都在
  同一块新鲜堆上，差值才是这一页的真身；同时给出每页**节点数**（与 `size_of::<Node>()`
  对账，节点 arena 是控件树的大头）。跑法：`cargo run --release --example
  panel_page_cost_probe -- 键盘`。它量出来的结论：面板 ≈6.4MB ≈ 节点 arena 2.8MB ＋
  「关于」页两张二维码的解码位图 2.1MB ＋ 整窗缓冲 1.1MB。
- `panel_lazy_page_probe.rs`：「**七页同挂**」vs「**只挂当前页**」的对照探针——按页惰性
  能省多少，量了才算。跑法：`cargo run --release --example panel_lazy_page_probe -- all 0`
  与 `-- one 0`（**各起一个进程**：Windows 堆按段提交，同进程相减会被分配器块状行为污染）。
  它量出来的结论：七页同挂 = 401 个节点、≈0.7~1.2MB；只挂当前页 = 51~98 个节点、
  ≈0.07~0.37MB ⇒ 按页惰性（**访问过才建、访问过的留着**）能省掉"从没去过的那几页"。
