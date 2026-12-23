# Win32 实测结论（PLATFORM_NOTES.md）

> 这一文件只收**本机实测过的** Win32 行为：每条都写明"怎么测出来的"。
> 目的很实在——这些结论每一条都是踩过坑才得到的，散落在提交记录和对话里等于没有。
>
> **纪律**：凡要拿 Win32 的某个行为当依据（写判据、写修复），先照这里的条目核对；
> 若这里没有，**先写一个探针测出来**，再写进本文件。凭印象下结论在本项目里已翻车多次。

## 一、抓屏与分层窗

| 结论 | 依据 |
|---|---|
| 不带 `CAPTUREBLT` **也能**抓到分层窗 | 实测：GDI `BitBlt` 抓屏可见 CurSeen 自己的覆盖层 |
| 想从抓屏里可靠排除自己的窗，**只有** `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` | 实测；其它做法（换 Z 序、隐藏再抓）都有竞态 |
| `PipWindow` 设了 `WDA_EXCLUDEFROMCAPTURE` ⇒ **抓屏里恒不可见**（红占比 0.00%） | 「用抓屏证明放大镜没出现」是**错判据**。位置 / topmost 用 `EnumWindows` 查，内容只由离屏单测覆盖 |
| GDI 抓屏**拿不到半透明**：`alpha` 恒 255，RGB 已是混色 | 实测（抓一个半透明窗后读像素）。所以"直接读出来就是本色"是错的，需要反解（见第二节） |

## 二、窗口外框（贴边推荐）

| 结论 | 依据 |
|---|---|
| 窗口可见外框的**唯一权威**是 `DWMWA_EXTENDED_FRAME_BOUNDS`（下称 EXT） | `GetWindowRect` 含不可见缩放边框，本机 `INSET = L7 T0 R7 B7` |
| 不能用 `WindowFromPoint` 找窗口 | 选区窗铺满整屏时恒返回自己 → 改用 `EnumWindows` + 半开区间 |
| **绝不内缩**：EXT 取到什么就用什么 | 用户两次实测把"内缩 1px"也推翻：不内缩 = 边框线向外多 1px；内缩 = 边框线向内少 1px、连边框线都没有——两句指的是**同一圈像素** |
| 那圈半透明像素就是 DWM 画给窗口的边框线：**灰 118、不透明度 40%**（`obs = 0.6*bg + 0.4*118`） | 三处独立实测都得到 117.5–118：纯绿底 (47,200,47)、Chrome 黑底 (47,47,47)、第三方脚本 |
| **反解已删（2026-09-28 定案）：边框像素一律原样保留** | 边框后面的真实背景本来就被边框盖住、不可见；外侧 1px 常是 DWM 阴影/相邻窗，`bg` 一错反解就产出屏幕上不存在的颜色（用户先后报"灰边变黑""依然有问题"）。成熟截图工具同样只定框不反解。实现 `core::image::RgbaBitmap::crop_frame_opaque` = 收环 + 裁剪，`alpha` 参数仅留签名兼容 |
| 开关 `window_probe::rect_is_window_frame` / `window_at_rect` 依旧：**逐值相等、不许容差**；自窗按白名单放行（2026-11-30 修正） | 决定要不要走 WGC / 收环裁剪。**此前无条件排除本进程**，导致截 CurSeen 自己的设置窗（标题恰为 `"CurSeen"`）永远走 GDI——四角不透明、边框脏。现判据收在 `is_capture_target`：`is_selectable` 的自窗白名单（控制面板 / 贴图 / 便签 / 画中画）**再收紧一条**——分层自窗仍排除（GDI 抓"屏幕上看到的样子"含背后内容，WGC 只拿窗自身表面，语义不同）。区域选择窗标题 `"CurSeen 截图区域"` 不在白名单，截全屏仍不会被误判 |
| EXT 在水平方向本身不稳定（同一窗此刻 707 宽，产物日志 704） | 故还需要像素收边。`crop_frame_opaque` 两级策略**只取其一不叠加**（叠加会双重修正把边框吃掉）：① `RgbaBitmap::edge_snap`（2026-11-30，移植 Opal `SnapToEdges`）——中段采样 + 颜色突变评分（R+G+B 距离 >12）+ 高分候选取离 rough 最近 + 向外含边框，`EDGE_SNAP_BAND=24`、minScore=0.45；② 判不出来时回退 `RgbaBitmap::frame_trim`：外圈与外侧同色即收环，`FRAME_TRIM_MAX=2`、每边 90% 像素成立、**一次边界都没数到就一点都不动** |
| ★ 贴窗产物改走 **WGC `CreateForWindow`** 抓窗口本体（2026-11-30 真机对拍定案） | GDI `BitBlt` 抓 DWM 合成后像素：边框被压进桌面混色、alpha 写死 255、四角实色。WGC 抓本体 → 边框本色 + 逐像素 alpha + 圆角羽化。 Win10 2004+（项目最低要求已高于 WGC 1903 门槛）；复用已有 WinRT/D3D11 feature 零体积增量。失败/尺寸不符回退 GDI。基建见 `tests/probes/wgc_proto.rs`，生产见 `platform/wgc_capture.rs` |
| ★ WGC 帧**不带**圆角（2026-11-30 核实，纠正早前误判）：alphashot WGC 后端单独调 `alpha::finish(..., corner_radius)`，CaptureGraphicsWin2D 用 `CreateRoundedRectangle + CreateLayer` 补裁 | 我们的 `wgc_capture::apply_corner_mask` 移植 alphashot `alpha.rs:304-313`：`α=min(α,coverage)` 的 **cap**（绝不能 multiply，否则已有抗锯齿边缘二次变黑——单测逮到过这个 bug）+ 1px feather；半径 = `DWMWA_WINDOW_CORNER_PREFERENCE` 8/4/0 DIP × `GetDpiForWindow`/96，Win10（attribute 不存在）/最大化/贴靠/远程桌面 → 0 |
| 圆角 alpha 的产物链降级仍待解 | WGC 给真实逐像素 alpha，PNG 留档直接受益；但剪贴板 `CF_DIB + BI_RGB` 被 Word/微信忽略 alpha（透明角变黑）。贴图窗是**非分层窗**（透明区实际是黑）——2026-11-30 起补偿：位图四角全透明时给窗口设 `DWMWA_WINDOW_CORNER_PREFERENCE=ROUND`，由 **DWM 做窗口级裁剪**（stackshot 浮窗同款，`Loomy-18` §1.1 实证：`SetLayeredWindowAttributes` + 该 attribute 可同时用），方形截图保持方角 |

判据写法：**真窗口三方对照**（推荐框 == EXT 且带 vs `GetWindowRect` 的差值）。
只把 EXT 喂给 `clip_to_desktop` 的单测是**假绿**，捉不到"在它之前又插一次内缩"。

## 三、光标

| 结论 | 依据 |
|---|---|
| 全局隐藏鼠标只能 `SetSystemCursor(全透明)`（**销毁句柄**）；恢复用 `SystemParametersInfoW`。2026-10-26 起只换 `OCR_NORMAL`，保留 I 形/手形/缩放提示 | 实测；恢复必须显式挂在 `app.run()` 返回后（`Rc` 闭环可能让 `Drop` 不执行），并保留 Drop / panic / SEH 三处兜底；首实例启动时无条件 `SPI_SETCURSORS` 一次，保证被强杀后下次启动一定恢复 |

## 四、输入注入 / UIPI

| 结论 | 依据 |
|---|---|
| CurSeen 的提权是**用户配置项**（2026-10-07 起）：出厂普通权限，设置页「系统 > 管理员权限启动」勾选后下次启动走 UAC（`general.admin_launch`）。提权进程（High 完整性）下，**普通权限**脚本的 `SetCursorPos + mouse_event` 被 UIPI **静默丢弃**（键鼠钩子里连日志都没有），键盘注入能进 | 真机实测；启动分支见 `main.rs` |
| 本机 `ShellExecuteW(None, 'runas', …)` **静默成功**（不弹 UAC） | 故验收脚本可自提权后注入鼠标；`taskkill` 仍被挡 |
| 执行环境按 **Job Object** 回收派生进程：父进程一 `return`，整棵子进程树被杀 | 全部验收步骤必须在**同一个**提权子进程里跑完；父进程等 `=== DONE ===` 标记，而不是"报告文件存在" |
| **真机自动化必须独占机器**：有人同时动键鼠时，注入的坐标会被真人鼠标覆盖（想点 (803,1025) 实际落在 (1012,1016)） | 判据必须**三方对照**：脚本注入值 ↔ 应用日志（`[diag] on_click`）↔ 像素实测值。只有三方一致，才允许把差异归因给产品代码 |

## 五、面板截图（分层窗）

| 结论 | 依据 |
|---|---|
| `PrintWindow` 抓这块分层窗 **全黑** | 只能走屏幕抓 |
| 非前台进程调 `SetForegroundWindow` **静默被拒** | 先敲一下 ALT 解锁前台锁，再置顶 |
| `FindWindowW` 会撞上一个同名的 160×28 **隐藏窗** | 必须 `EnumWindows` 后挑「可见 + 在屏 + 面积最大」 |
| 截完要**验像素**（面板正文三点够亮）再决定是否重截 | 否则会拿到一张"成功"的黑图 |

## 六、其它

| 结论 | 依据 |
|---|---|
| exe **不可复现**：PE 头 `TimeDateStamp` 写的是构建时刻 | MD5 跨构建不可比。判"代码有没有变"要抹掉 PE 头那 4 字节再比哈希；`deploy.py` 的 `MD5_MATCH=True` 只证明"部署的就是刚编出来的那个文件" |
| `build.rs` 的 `rerun-if-changed` 指向**不存在**的路径 ⇒ cargo 判"永远脏"，每次全量重编 | 新增前先确认目标存在（现有那行已按存在性下发） |
| 编译成本结构：测试本身只跑几秒，慢的全是编译（改一个 `.rs` ≈ 1m25s） | 攒一批改动再编一次 |

## 七、窗口最小 / 最大跟踪尺寸收口（贴图缩放，2026-10-24）

> 用户报"贴图长图，放大之后图片并没有放大，只是外部的边框在放大；复制很多行文字再贴图
> 就能看出来"。根因在这一节，修法是 windui 补丁 095（贴图窗建窗即 `WS_POPUP`）。

| 结论 | 依据 |
|---|---|
| 非 `WS_POPUP` 的顶层窗（`WS_OVERLAPPEDWINDOW` 一族）在 `CreateWindowExW` **与** `SetWindowPos` 两处都被按 `WM_GETMINMAXINFO` 的跟踪尺寸收口 | `tests/probes/pin_zoom_clamp_probe.rs` 四变体对照；本机 `SM_CXMINTRACK=136` `SM_CYMINTRACK=39` |
| **宽下限 136 是硬下限**，`ptMinTrackSize` 压不到更低：写 (1,1) 仍得 136，写 200 才变 200 | 同上（变体 2 = 只写 min=(1,1) 且不调 `DefWindowProcW`，结果与默认完全一致，仍被钳） |
| **高上限约一屏**（本机 1100），来自 `DefWindowProcW` 预填的 `ptMaxTrackSize`：只写 `ptMinTrackSize` 不调 `DefWindowProcW` 时高仍被钳到 1100；显式写 `ptMaxTrackSize=16384` 才解除 | 同上（变体 1 vs 变体 2 的差集） |
| `Window::min_size()` **治不了**这个病（只写 `ptMinTrackSize`，且 136 是硬下限） | 变体 2 实测 |
| **换成 `WS_POPUP` 后两项收口全部消失**：2×80 / 3000×80 / 60×4000 原样授予 | 同上（变体 3：建窗后 `SetWindowLongPtrW(GWL_STYLE, WS_POPUP\|WS_VISIBLE)` + `SWP_FRAMECHANGED`） |
| 换了样式，frameless 的其余机制**不受影响**：`WM_NCCALCSIZE` 读宿主状态（非样式位）、`WM_NCHITTEST` 的缩放热区判据是 `WS_THICKFRAME`（新旧样式都没有它）、`WM_GETMINMAXINFO` 在本窗 `min_w/min_h` 恒 0 时落到 `DefWindowProcW` 而 popup 无收口 | 读 windui `platform/win32/mod.rs` + e2e 探针实测 |
| 症状与根因的对应：窄长条图（多行短文字栅格化出来的，12:1）窗口被顶宽 ⇒ `fit_aspect` 把图居中、两侧黑边；长图放大到窗高越过上限 ⇒ **图片高度被钉死**而另一维还在长 ⇒ "图片没放大、只是边框在放大" | `pin_zoom_e2e_probe`：撤掉 `.popup(true)` 复现 136×724 + 品红只占 60；修后 64×724 + 品红铺满 (2,2,60,720)，3 格 ×1.30 |

判据写法：**平台级四变体对照探针**（默认 / 接管 minmax 写满 / 只写 min / 换 `WS_POPUP`）
定修法，**端到端探针**（真 exe + 剪贴板放极端宽高比纯品红 CF_DIB + 截屏量品红包围盒）
定验收。两者都必须能自己红一次。

## 八、剪贴板图像格式（2026-11-09）

> 用户报"RStudio 右键 `Copy Image`，别处都能粘，只有我们不进剪贴板历史"。根因是**格式
> 覆盖面**，不是时序或权限。详见《踩坑记录》§27。

| 结论 | 依据 |
|---|---|
| Chromium 系（Chrome / Edge / Electron，含 RStudio Desktop）复制图片时**只写** `PNG`（注册名）+ `CF_DIBV5`(17) | Chromium `ui/base/clipboard/clipboard_win.cc::WriteBitmap`：先 `PngType()` 再 `BitmapType()`（Windows 上 `BitmapType` = DIBV5）；RStudio 桌面版 `context-menu.ts` 的「Copy Image」就是 `webContents.copyImageAt` |
| 板上有 `CF_DIBV5` 时，`IsClipboardFormatAvailable(CF_DIB)` **返回真**（系统声称可合成），但 `GetClipboardData(CF_DIB)` **不保证给得出数据**（实测既有 NULL 也有成功，合成结果不稳定） | 探针 `tests/probes/clip_png_dibv5.rs` 诊断行两次运行分别为 `GetClipboardData(CF_DIB)=false` / `=true`。★ "按格式判存在"与"真去取"必须分开验证，且不能把合成结果当数据源 |
| 只有 `PNG` 没有 `CF_DIB` 时，`IsClipboardFormatAvailable(8)` 为假 ⇒ 只认 CF_DIB 的实现连"要不要读"都判成否 | 同上（PNG-only 用例在旧实现下红，修复后绿） |
| `CF_DIBV5` 的 α 可当真，但必须三项同时成立：`biSize>=108` + `bV5AlphaMask != 0` + 像素真有非零 α。`CF_DIB` 一律刷 255 | 截图工具写 32bpp 时 α 位全 0（"未定义"），当真就整张透明；判据是纯函数 `honor_alpha` |

## 九、透明 GPU 直播窗与 OBS WGC 捕获（2026-12-23）

> 结论均来自本机 OBS 33.0.3 + Windows 10 25H2 实测与 OBS 源码
> `plugins/win-capture/window-capture.c`、`libobs/util/windows/window-helpers.c`；
> 不外推到其它版本/显卡。

| 结论 | 依据 |
|---|---|
| OBS 窗口列表过滤不可见、`WS_EX_TOOLWINDOW`、`WS_CHILD`、最小化/cloaked/0 客户区；`WS_EX_LAYERED/TOPMOST/NOACTIVATE/TRANSPARENT` **不在过滤名单** | `window-helpers.c:292-311`、`window-capture.c:535`。旧 DComp 原型找不到窗口是挂了 `WS_EX_TOOLWINDOW`，不是“DComp 窗不能抓” |
| 独立窗口透明 GPU 用普通顶层样式（`WS_OVERLAPPED\|WS_CAPTION\|WS_SYSMENU\|WS_MINIMIZEBOX`）+ `WS_EX_NOREDIRECTIONBITMAP`，客户区交 DComp，不挂 toolwindow | `runtime/layer/transparent_live.rs`；实测 OBS 立即列出窗口 |
| `CreateSwapChainForComposition` + `DXGI_ALPHA_MODE_PREMULTIPLIED` + `DCompositionCreateDevice/Target/Visual` 的预乘 alpha 后缓冲，Window Capture `method=2`（WGC）能保留逐像素 alpha；BitBlt 是不透明 `OBS_EFFECT_OPAQUE`，不能用于透明路线 | OBS `window-capture.c:113-169`、`libobs-winrt/winrt-capture.cpp:592-599`；本机 WGC RGBA 源截图与棋盘背景合成、实际 MKV 回放均验证 |
| 缩小高分辨率像素画必须在 CPU 先 Lanczos3 预缩再上传 GPU，否则点采样/2×2 双线性会跳过纹素，曲线黑边出阶梯 | 桌面 CPU 路径 `runtime/render.rs::scaled_image` 对照 `platform/gpu_sprite.rs::texture_srv`；局部放大对照见 `.plan/2026-12-23-透明GPU小窗验证报告.md` §11 |
| 切走浏览器源时释放共享 `Runtime.web_gpu` D3D11 设备与帧复用缓冲；透明小窗自带直呈设备，不占这个槽 | `runtime/layer/web_out.rs::release_unused_gpu_slot`；同进程 UI 切换 USS 65.19→17.84MiB、private 215.38→33.86MiB |
