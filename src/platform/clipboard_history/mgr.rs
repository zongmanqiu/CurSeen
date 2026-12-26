//! `ClipboardMgr`：历史条目、去重与容量淘汰、JSONL 落盘、缩略图与图标缓存。

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use windows::core::PCWSTR;

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::api::*;
use super::panel::*;
use super::*;

impl ClipboardMgr {
    pub(crate) fn new() -> Self {
        // ★ 数据目录 = `temp/clipboard`（用户口径："既然 temp 默认不删，
        // 剪贴板文件还是移回 temp，全放外面太麻烦"）。上一版曾搬到 `<exe>/clipboard/`，
        // 这里做一次**反向迁移**把数据搬回来，用户历史不丢。
        let dir = module_temp_dir("clipboard");
        let stray = crate::core::paths::data_dir().join("clipboard");
        if stray.is_dir() {
            let _ = std::fs::create_dir_all(&dir);
            for name in ["history.jsonl", "panel.json"] {
                let old = stray.join(name);
                let new = dir.join(name);
                if old.is_file() && !new.exists() {
                    let _ = std::fs::rename(&old, &new);
                }
            }
            let old_thumbs = stray.join("thumbs");
            let new_thumbs = dir.join("thumbs");
            if old_thumbs.is_dir() && !new_thumbs.exists() {
                let _ = std::fs::rename(&old_thumbs, &new_thumbs);
            }
            let old_texts = stray.join("texts");
            let new_texts = dir.join("texts");
            if old_texts.is_dir() && !new_texts.exists() {
                let _ = std::fs::rename(&old_texts, &new_texts);
            }
            // 搬空后删掉外面的残留目录（搬不动的就不强求）。
            let _ = std::fs::remove_dir(&stray);
        }
        let thumbs_dir = dir.join("thumbs");
        let _ = std::fs::create_dir_all(&thumbs_dir);
        // 超限大文本的落盘目录（条目里只留预览，全文在这里）。
        let texts_dir = dir.join("texts");
        let _ = std::fs::create_dir_all(&texts_dir);
        // ★ 全尺寸图片原件目录（`images/`）：`thumbs/` 之外单独放一处，一个是给眼睛看的
        // 降采样副本、一个是给粘贴用的原件，两者同名（内容哈希）但不相干，分目录便于
        // 各自清点，也让"这两个目录里的东西都是我们自己写的"在磁盘上一眼可辨。
        let images_dir = dir.join("images");
        let _ = std::fs::create_dir_all(&images_dir);
        let self_fmt = unsafe {
            RegisterClipboardFormatW(PCWSTR(
                wide(crate::platform::screenshot::SELF_SHIELD_FORMAT).as_ptr(),
            ))
        };
        // ★ opt-out 标记（用户拍板）：密码管理器（KeePass/1Password 等）复制时
        // 会额外放一个"请勿记录我"的标记格式，Windows 自带剪贴板历史也尊重它。我们只认
        // 信号、不读内容——这与"扫内容猜密码"（已永久否决）是两回事。注册名大小写不敏感。
        let optout_fmts: [u32; 2] = [
            unsafe {
                RegisterClipboardFormatW(PCWSTR(
                    wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr(),
                ))
            },
            unsafe { RegisterClipboardFormatW(PCWSTR(wide("Clipboard Viewer Ignore").as_ptr())) },
        ];
        // Windows 10+ 的本地历史排除标记：DWORD=0 才拒绝收录；只禁云同步的
        // `CanUploadToCloudClipboard` 刻意不认（本地离线历史照常收）。
        let optout_history_flag = unsafe {
            RegisterClipboardFormatW(PCWSTR(wide("CanIncludeInClipboardHistory").as_ptr()))
        };
        let (font, font_sm, sym_font) =
            unsafe { (make_ui_font(16), make_ui_font(14), make_sym_font(17)) };
        // panel.json：**已废除**（用户口径，窗口记忆并入 config.json 的
        // `clipboard.panel`）。旧文件的迁移见 `migrate_legacy_panel_state`（lib.rs 启动
        // 时调用）；这里只留安全的空初值，真实值经 `apply_config` 首次送达。
        let (pos_saved, pinned) = (None, false);
        // ★ 浅灰主题（用户定案）。色值全在文件末尾那组常量里，画刷只是一层
        // 包装——改主题改常量即可，别在这儿写字面量。
        // ★ 四档必须**拉得开**：旧版 hover 与 bg 只差 13/255，鼠标划过几乎看不出变化
        // （用户直接报"没有 hover 变色"）；现在底 240 → 行 250 → 悬停 226 → 选中 200。
        let btn_hover = mix(C_BG, C_TEXT, BTN_HOVER_MIX);
        let (
            bg_brush,
            sel_brush,
            hover_brush,
            row_brush,
            edit_bg_brush,
            tab_brush,
            track_brush,
            thumb_brush,
            btn_hover_brush,
            thumb_drag_brush,
            border_brush,
        ) = unsafe {
            (
                CreateSolidBrush(RGB(C_BG.0, C_BG.1, C_BG.2)),
                CreateSolidBrush(RGB(C_SEL.0, C_SEL.1, C_SEL.2)),
                CreateSolidBrush(RGB(C_HOVER.0, C_HOVER.1, C_HOVER.2)),
                CreateSolidBrush(RGB(C_ROW.0, C_ROW.1, C_ROW.2)),
                CreateSolidBrush(RGB(C_EDIT_BG.0, C_EDIT_BG.1, C_EDIT_BG.2)),
                CreateSolidBrush(RGB(C_TAB.0, C_TAB.1, C_TAB.2)),
                CreateSolidBrush(RGB(C_TRACK.0, C_TRACK.1, C_TRACK.2)),
                CreateSolidBrush(RGB(C_THUMB.0, C_THUMB.1, C_THUMB.2)),
                CreateSolidBrush(RGB(btn_hover.0, btn_hover.1, btn_hover.2)),
                CreateSolidBrush(RGB(C_THUMB_DRAG.0, C_THUMB_DRAG.1, C_THUMB_DRAG.2)),
                CreateSolidBrush(RGB(C_BORDER.0, C_BORDER.1, C_BORDER.2)),
            )
        };
        // ★ 缩略图解码：面板线程只**懒加载可见行**的图片（见 `ensure_visible_thumbs`）。
        // 通道在构造期建好、worker 独立线程常驻；worker 经 `CMD_HWND` 静态量取命令窗
        // 句柄回传唤醒（命令窗创建晚于本闭包，但任务只在面板可见后才投递，届时已就绪）。
        let (job_tx, job_rx) = mpsc::channel::<CapJob>();
        let (thumb_tx, thumb_rx) = mpsc::channel::<CapMsg>();
        let worker_dir = images_dir.clone();
        // ★ 命名理由同上（崩溃报告标注出错线程）。
        let spawned = std::thread::Builder::new()
            .name("clip-thumb".into())
            .spawn(move || {
                // 上一次捕获缓存：同一张图反复捕获（每次开面板 / 每次复制都投任务）时，
                // get_image 的解码与哈希判定仍要做，但缩略 + PNG 编码 + 写盘只在哈希
                // 变化时重跑——重复开面板不再反复编码同一张大图（后台线程，不挡消息泵）。
                let mut last_cap: Option<(u64, CapturedImg)> = None;
                // 原件目录占用账：起手先数一次，覆盖"上次运行就已经很大"的情况。
                let mut budget = ImgBudget::new(&worker_dir);
                // ★ COM 与 WIC 工厂都先于循环建好：`CoCreateInstance` 每 decode 一次都重做是纯浪费，
                // 而 WIC 工厂本身线程内复用是安全的。**先声明的后 drop**，所以 `_com` 写在最前
                // —— 保证 WIC 工厂在 `CoUninitialize` 之前先析构。
                let _com = ComGuard::new();
                let wic: Option<IWICImagingFactory> = unsafe {
                    CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()
                };
                while let Ok(job) = job_rx.recv() {
                    let msg = match job {
                        CapJob::Thumb {
                            id,
                            path,
                            icon_path,
                        } => {
                            // 解码失败（文件丢了）也回传空 `Shot` 占位，避免面板对这条反复重试。
                            let shot = shot_from_png(&path).unwrap_or_default();
                            // ★ 图标落盘：worker 有 WIC/COM，顺手把 ≤24px
                            // 图标写成小 PNG——下次会话/重启后滚动零 720px 解码。
                            let icon = if shot.w > 0 && shot.h > 0 {
                                if let Some(ip) = &icon_path {
                                    let icon = downscale_to_icon(&shot, ICON_W);
                                    let _ = std::fs::create_dir_all(
                                        ip.parent().unwrap_or(std::path::Path::new(".")),
                                    );
                                    let _ = save_png(&icon, ip);
                                    icon
                                } else {
                                    downscale_to_icon(&shot, ICON_W)
                                }
                            } else {
                                Shot::default()
                            };
                            CapMsg::Thumb(id, shot, icon)
                        }
                        CapJob::Icon(id, path) => {
                            // 小图标解码（~1-2KB PNG，亚毫秒级）：面板线程没 COM，只能在这里解。
                            CapMsg::Icon(id, shot_from_png(&path).unwrap_or_default())
                        }
                        CapJob::Capture {
                            self_fmt,
                            dir,
                            full_dir,
                        } => {
                            let (cap, n) = capture_image_bg(
                                self_fmt,
                                &dir,
                                full_dir.as_deref(),
                                &mut last_cap,
                            );
                            // 只在真的写入了原件时才过账（重复捕获同一张图 n=0，不必重数目录）。
                            if n > 0 && budget.add(n, &worker_dir) {
                                let total = budget.known + budget.pending;
                                let _ = thumb_tx.send(CapMsg::StorageWarn(total));
                            }
                            CapMsg::Captured(cap)
                        }
                        CapJob::FileThumb { id, path, dir } => {
                            CapMsg::FileThumb(id, capture_file_thumb_bg(wic.as_ref(), &path, &dir))
                        }
                        CapJob::TextCapture {
                            kind,
                            text,
                            html,
                            dir,
                        } => CapMsg::TextCaptured(capture_text_bg(kind, text, html, &dir)),
                    };
                    let _ = thumb_tx.send(msg);
                    if let Some(a) = CMD_HWND.get() {
                        let h = HWND(a.load(Ordering::Relaxed) as *mut c_void);
                        let _ = unsafe {
                            PostMessageW(Some(h), WM_APP_THUMB_WAKE, WPARAM(0), LPARAM(0))
                        };
                    }
                }
            });
        if let Err(e) = spawned {
            log::error!("剪贴板: 缩略图 worker 启动失败: {e}");
        }
        ClipboardMgr {
            cfg: ClipCfg {
                enabled: false,
                max_entries: 500,
                panel: None,
            },
            entries: Vec::new(),
            thumbs: HashMap::new(),
            thumb_icons: HashMap::new(),
            icons_order: VecDeque::new(),
            thumbs_order: VecDeque::new(),
            job_tx,
            thumb_rx,
            in_flight: HashSet::new(),
            vis_cache: None,
            rewrite_pending: false,
            rewrite_due: None,
            next_id: 1,
            dir,
            jsonl: PathBuf::new(),
            thumbs_dir,
            texts_dir,
            images_dir,
            top_notice: None,
            clip_retry: 0,
            self_fmt,
            optout_fmts,
            optout_history_flag,
            seq_tracker: SequenceTracker::new(sequence_number(), CAP_RETRY_MAX as u8 + 1),
            panel: HWND::default(),
            preview: HWND::default(),
            edit: HWND::default(),
            last_foreground: HWND::default(),
            saved_focus: HWND::default(),
            query: String::new(),
            tab: TabKind::All,
            selected: 0,
            scroll: 0,
            hover: None,
            hover_btn: None,
            hover_act: None,
            pinned,
            collapsed: false,
            pos_saved,
            font,
            font_sm,
            sym_font,
            bg_brush,
            sel_brush,
            hover_brush,
            row_brush,
            edit_bg_brush,
            tab_brush,
            track_brush,
            thumb_brush,
            btn_hover_brush,
            thumb_drag_brush,
            border_brush,
            scroll_drag: None,
            preview_entry: None,
            preview_shot: None,
        }
    }

    pub(crate) fn load(&mut self) {
        self.jsonl = self.dir.join("history.jsonl");
        let (entries, next_id) = read_jsonl_sorted(&self.jsonl);
        self.entries = entries;
        self.next_id = next_id;
        // ★ 缩略图**不在这里解码**（用户报"首次打开转圈好几秒"）：
        // 历史里每张图片缩略图都是一次 PNG 解码，几百条图片历史若一次性全解 =
        // 卡死数秒。只载元数据，像素由 `ensure_visible_thumbs` 懒加载——只解当前
        // **可见行**，经 worker 线程解码后 `WM_APP_THUMB_WAKE` 回传刷面板。
        // 载入即同步贴图镜像：重启后按贴图键就能翻到上次运行留下的图文（这正是用户
        // 报的"重启后只能重复同一段文字"的正面修复）。
        sync_pin_mirror(&self.entries);
    }

    /// ★ 历史文件脏标记：删除/收藏/淘汰/重排类变更不立刻全表重写，
    /// 记脏 + 开防抖计时器；窗口内后续变更直接合并（沿用最早到期时间）。窗口到
    /// 点 / 关板 / 窗销毁三处收口落盘。例外：面板还没建（无窗口可挂计时器）时
    /// 立即重写——这条路径只在监控刚启用时走一次，不在性能热路上。
    pub(crate) fn note_rewrite(&mut self) {
        if self.rewrite_pending {
            return; // 已有待落盘的：继续合并，不重排到期时间（风暴只落一次盘）。
        }
        self.rewrite_pending = true;
        self.rewrite_due = Some(
            std::time::Instant::now()
                + std::time::Duration::from_millis(REWRITE_DEBOUNCE_MS as u64),
        );
        if self.panel.is_invalid() {
            self.persist();
        } else {
            unsafe {
                SetTimer(Some(self.panel), REWRITE_TIMER, REWRITE_DEBOUNCE_MS, None);
            }
        }
    }

    /// 到期/强制落盘（防抖收口）。`force` = 关板/窗销毁，不等到期。
    pub(crate) fn flush_rewrite(&mut self, force: bool) {
        if !self.rewrite_pending {
            return;
        }
        let due = self
            .rewrite_due
            .map(|d| std::time::Instant::now() >= d)
            .unwrap_or(true);
        if force || due {
            self.persist();
        }
    }

    /// 原子重写 JSONL（临时文件 → rename）。★ **流式写**（BufWriter 逐条
    /// `to_writer`），不再先把全表拼成一个大 String——万条历史的保存瞬时内存尖峰
    /// 从 ~全表字节（~3MB 级分配）降到 ~一行；调用点只剩防抖收口，不再每次变更都跑。
    pub(crate) fn persist(&mut self) {
        let tmp = self.dir.join("history.jsonl.tmp");
        match write_jsonl_streaming(&tmp, &self.entries) {
            Ok(()) => match std::fs::rename(&tmp, &self.jsonl) {
                Ok(()) => {
                    // 只有真正落盘成功才清脏标记（CL1）：过去 rename 失败被 `let _ =`
                    // 吞掉，而脏标记在入口就已清成 false，本次变更永久丢失（内存里还在，
                    // 下次退出若没有新变更就不再 persist）。失败就留着待下次重试。
                    self.rewrite_pending = false;
                    self.rewrite_due = None;
                }
                Err(e) => {
                    log::warn!("剪贴板历史替换失败（保留脏标记待重试）: {e}");
                    self.rewrite_pending = true;
                    self.rewrite_due =
                        Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
                }
            },
            Err(e) => {
                log::warn!("剪贴板历史重写失败（保留脏标记待重试）: {e}");
                self.rewrite_pending = true;
                self.rewrite_due =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
            }
        }
    }

    pub(crate) fn refresh_panel(&mut self) {
        // ★ 可见索引只在这里算一次（#2）：draw / 滚动 / 命中 / 懒加载全读
        // `vis_cache`——成本随历史线性涨的点（搜索态每条 to_lowercase）从每帧 4 次
        // 降到每刷新 1 次。
        let vis = visible(&self.entries, self.tab, &self.query);
        self.vis_cache = Some((self.tab, self.query.clone(), vis.clone()));
        // ★ 懒加载收口：每次重绘前确保**可见行**的图片已投递 worker 解码。幂等
        // （已解码 `thumbs` / 已投递 `in_flight` 跳过），滚动 / 切页 / 搜索后新进入
        // 视野的行会在这里被补解——首开只解屏幕上那 ~20 行，面板始终即时响应。
        self.ensure_visible_thumbs(&vis);
        self.recheck_visible_files(&vis);
        unsafe {
            if IsWindowVisible(self.panel).as_bool() {
                // ★ `erase = false`：`WM_ERASEBKGND` 由 `panel_proc` 直接吞掉（返回 1），
                // 绘制走双缓冲——"先擦一遍再画一遍"那一趟中间态是闪烁的一半来源。
                let _ = InvalidateRect(Some(self.panel), None, false);
            }
        }
    }

    /// 只把**当前可见行**的图片缩略图投递给 worker 解码（懒加载）。
    ///
    /// ★ 彻底修复「首开转圈」：历史可能有成百上千条图片，若一次性全解码，哪怕在 worker
    /// 线程，成百上千次 `PostMessageW` + 重绘也会把面板线程饿到抽不动消息（光标转圈）。
    /// 只解屏幕上那 ~20 行，滚动 / 切页 / 搜索时再补解新进入视野的行；已解码或已投递
    /// 的绝不重复。同类工具有的把缩略图在**捕获时**就生成好小尺寸
    /// RGBA 存进条目，打开历史只直接 blit——我们落盘的是整图 PNG，故改用"按需懒解码
    /// 可见行"达到同样"打开零解码等待"的效果。
    pub(crate) fn ensure_visible_thumbs(&mut self, vis: &[usize]) {
        let rows = visible_rows() as usize;
        let end = (self.scroll + rows).min(vis.len());
        // 直接切片迭代可见段的全局下标，避免 `vi` 仅作索引（clippy: needless_range_loop）。
        let s = self.scroll.min(vis.len());
        for &gi in &vis[s..end] {
            // 先把需要的字段拷出来（后面要 &mut self，不能带着 entries 的借用走完全程）。
            let (id, hash, thumb_rel) = {
                let e = &self.entries[gi];
                (e.id, e.hash, e.thumb.clone())
            };
            // ★ 判据是"这条有没有缩略图"而不是"是不是 Kind::Image"：复制单个图片文件时
            // 也会给它补一张预览，那种条目挂在 `Kind::File` 下——用 kind 当门会静默漏掉。
            let Some(p) = thumb_rel.as_deref() else {
                continue;
            };
            if self.in_flight.contains(&id) {
                continue;
            }
            // ★ 图标快路径：列表只需要 ≤24px 图标——
            // ① 内存里已有 → 什么都不用做；
            // ② 图标已落盘（上次会话写过）→ 让 worker 解那张 ~1-2KB 的小 PNG，
            // 不再碰 720px（面板线程没有 COM，解码必须在 worker）；
            // ③ 都没有 → 才解 720px 缩略图，worker 顺手把图标写盘（下次走②）。
            if self.thumb_icons.contains_key(&id) {
                continue;
            }
            let icon_path = self.icon_png_path(hash);
            if icon_path.is_file() {
                self.in_flight.insert(id);
                let _ = self.job_tx.send(CapJob::Icon(id, icon_path));
                continue;
            }
            if self.thumbs.contains_key(&id) {
                // 720px 已在内存（老路径/刚捕获）：纯代码补图标即可，不必过 worker。
                if let Some(shot) = self.thumbs.get(&id) {
                    let icon = downscale_to_icon(shot, ICON_W);
                    self.thumb_icons.insert(id, icon);
                }
                continue;
            }
            self.in_flight.insert(id);
            let path = from_app_relative(p);
            let _ = self.job_tx.send(CapJob::Thumb {
                id,
                path,
                icon_path: Some(icon_path),
            });
        }
    }

    /// 懒校验**可见的 File 行**：外部引用是否还在原处，结果写进运行态 `missing`。
    ///
    /// ★ 刻意不做的事：不监听文件系统、不后台轮询全表。失效发现得晚一点没关系
    /// （反正粘贴那一刻还有一道权威校验兜底），为它常驻一个 ReadDirectoryChangesW
    /// 或定时 stat 全表，与"空载零成本"的产品底线不成比例。这里只在列表刷新时
    /// 对可见的 ~20 行各问一次 `exists()`——微秒级，且不发生在绘制帧里。
    pub(crate) fn recheck_visible_files(&mut self, vis: &[usize]) {
        let rows = visible_rows() as usize;
        let end = (self.scroll + rows).min(vis.len());
        let s = self.scroll.min(vis.len());
        for &gi in &vis[s..end] {
            let e = &mut self.entries[gi];
            if e.kind != Kind::File || e.files.is_empty() {
                continue;
            }
            let m = files_all_missing(&e.files);
            if m != e.missing {
                e.missing = m;
            }
        }
    }

    /// 顶栏告知条亮相一轮（借用计数槽位，[`WARN_SHOW_MS`] 毫秒后 WARN_TIMER 自毁）。
    pub(crate) fn show_top_notice(&mut self, n: TopNotice) {
        self.top_notice = Some(n);
        unsafe {
            SetTimer(Some(self.panel), WARN_TIMER, WARN_SHOW_MS, None);
        }
        self.refresh_panel();
    }

    /// 只重画**列表那一块**（含右边滚动条那一列）。
    ///
    /// ★ 用户第 1 点"鼠标一动就闪"的主因之一：hover 一变就整窗 `InvalidateRect`，顶栏
    /// （含原生 EDIT 搜索框）和页签条跟着一起重画，看上去就是整片在抖。hover 只影响
    /// 列表 → 只脏列表。
    pub(crate) fn invalidate_list(&self) {
        unsafe {
            if IsWindowVisible(self.panel).as_bool() {
                let r = RECT {
                    left: GAP,
                    top: LIST_TOP,
                    right: PANEL_W - GAP,
                    bottom: PANEL_H - GAP,
                };
                let _ = InvalidateRect(Some(self.panel), Some(&r), false);
            }
        }
    }

    /// 只重画顶栏（顶栏按钮悬停底纹变化用这个，别惊动下面整片列表）。
    pub(crate) fn invalidate_top(&self) {
        unsafe {
            if IsWindowVisible(self.panel).as_bool() {
                let r = RECT {
                    left: 0,
                    top: 0,
                    right: PANEL_W,
                    bottom: TOP_B,
                };
                let _ = InvalidateRect(Some(self.panel), Some(&r), false);
            }
        }
    }

    /// 写入一条新内容（去重上浮 + 容量淘汰）。
    // ★ clippy::too_many_arguments：一条剪贴项的全部字段（类型/文本/文件/缩略图/宽高/
    // 截图/富文本），9 个参数在唯一写入口一次给齐；拆 struct 反而多一道包装。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push(
        &mut self,
        kind: Kind,
        text: String,
        files: Vec<String>,
        thumb: Option<String>,
        w: i32,
        h: i32,
        shot: Option<Shot>,
        full: Option<String>,
        html: Option<String>,
    ) {
        // ★ hash 掺入 `full`（全文落盘路径，路径名本身含全文内容哈希）：超限文本的
        // `text` 只剩预览，不同全文若共用同一段前 400 字节，预览相同——不掺入的话
        // 会被误判成同一条而丢更新。`html` 同理（路径名含 CF_HTML 内容哈希：
        // 同文字不同排版的两次复制必须各成一条，否则富文本会被纯文本覆盖）。
        let hash = compute_sig(kind, &text, &files, w, h, shot.as_ref())
            ^ full_hash(&full)
            ^ full_hash(&html);
        if let Some(pos) = self.entries.iter().position(|e| e.hash == hash) {
            let mut e = self.entries.remove(pos);
            e.ts = now_secs();
            self.entries.insert(0, e);
            sync_pin_mirror(&self.entries);
            // 重排/改 ts：记脏防抖，不再每次全表重写。
            self.note_rewrite();
            self.refresh_panel();
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let entry = ClipEntry {
            id,
            kind,
            text,
            files,
            thumb,
            w,
            h,
            full,
            html,
            fav: false,
            ts: now_secs(),
            hash,
            missing: false,
        };
        self.entries.insert(0, entry);
        // ★ （用户报"剪贴板一开内存很大"）：这里原先把刚捕获的缩略图像素
        // 无条件塞进 `thumbs` 常驻缓存。探针实测：本会话捕获 100 张 800–2200px 的图 =
        // 私有内存 +112MB，关面板、静置 2 分钟都不回落（同 100 条从盘重载只有 30MB）；
        // 「不限量」档位下 1000 条就是 ~1.4GB——这正是用户看到的"别的剪贴板软件不会这样"。
        // 缩略图已在盘上（`thumb` 相对路径），面板展示与悬停预览都有"盘上兜底"懒加载
        // （见 `thumbnail_of` 的盘上分支 / `ensure_visible_thumbs`），行可见时毫秒级补解；
        // 缓存改由 `hide_panel` 统一清空，只在面板开着期间持有可见行的像素。
        let evicted = self.evict();
        // ★ 淘汰也要反映进贴图镜像（`evict` 只动 `entries`），所以同步放在它之后。
        sync_pin_mirror(&self.entries);
        // ★ 新条目 **O(1) 追加一行**（万条历史下连续复制不再每条全表 IO）；
        // 追写失败退回全量重写兑底；有淘汰时文件里残留陈旧行，记脏标记防抖落盘。
        if append_jsonl_line(&self.jsonl, &self.entries[0]).is_err() {
            self.persist();
        } else if evicted {
            self.note_rewrite();
        }
        self.refresh_panel();
    }

    /// 超出容量：删除最旧的非收藏条目。
    ///
    /// ★ 用户档「不限」= `usize::MAX`（见 `core/config` 的 `CLIP_ENTRIES_VALUES`），
    /// 淘汰判据 `len() > max` 恒不成立 → **真·不淘汰**（用户口径：
    /// "要允许真无限"，此前加的 10_000 硬上限按该口径拆除）。每条文本本身有
    /// `MAX_TEXT_BYTES` 上限、缩略图有尺寸上限，单条体积有界；条目数的增长由
    /// 用户自己负责（收藏在「收藏」页，不受淘汰影响）。
    /// 返回本次是否真的淘汰了条目（决定要不要记历史文件脏标记）。
    pub(crate) fn evict(&mut self) -> bool {
        let cap = self.cfg.max_entries;
        let mut evicted = false;
        while self.entries.len() > cap {
            // 从尾部找第一个非收藏。
            if let Some(pos) = self.entries.iter().rposition(|e| !e.fav) {
                let e = self.entries.remove(pos);
                evicted = true;
                self.thumbs.remove(&e.id);
                self.thumb_icons.remove(&e.id);
                self.icons_order.retain(|&x| x != e.id);
                self.thumbs_order.retain(|&x| x != e.id);
                // 图标落盘那份也随条目走（hash 命名，与 thumb 同名）。
                let _ = std::fs::remove_file(self.icon_png_path(e.hash));
                // 淘汰条目的盘上文件一并清：`full`（超限文本全文 / 全尺寸原件）**和** `thumb`
                // （列表缩略图）——两者必须一起动手。以前这里只清 `full`，而单个图片文件
                // 的条目**只有 `thumb` 没有 `full`**，不补这一刀，被淘汰的那种预览图会
                // 永久堆在 `thumbs/` 里（`clear`/`delete_entry` 两条路径早就两个都清了）。
                if let Some(rel) = &e.full {
                    if !self
                        .entries
                        .iter()
                        .any(|o| o.full.as_deref() == Some(rel.as_str()))
                    {
                        let _ = std::fs::remove_file(from_app_relative(rel));
                    }
                }
                if let Some(rel) = &e.html {
                    let _ = std::fs::remove_file(from_app_relative(rel));
                }
                if let Some(rel) = &e.thumb {
                    if !self
                        .entries
                        .iter()
                        .any(|o| o.thumb.as_deref() == Some(rel.as_str()))
                    {
                        let _ = std::fs::remove_file(from_app_relative(rel));
                    }
                }
            } else {
                break; // 全是收藏，不再淘汰。
            }
        }
        evicted
    }

    /// 单个图片文件：投递一张列表缩略图的补做任务（worker 解好后回填，**不动条目顺序**）。
    ///
    /// 为什么只管"单个"文件：`files` 是一次拷贝里的一批路径，多于一张时画哪张都会误导
    /// （看着是那张图，粘出去却是一批）。多文件仍走原来的矢量图标，第二行文件名说得清楚。
    pub(crate) fn request_file_thumb(&mut self, files: &[String]) {
        if files.len() != 1 || !is_image_ext(&files[0]) {
            return;
        }
        let Some(e) = self
            .entries
            .iter()
            .find(|e| e.kind == Kind::File && e.files == files)
        else {
            return;
        };
        // 已经有预览（`thumb` 有值 = 这张预览图已经落盘了）或正在跑，都跳过——
        // 同一个文件反复复制不该反复解码。解不出来的情况（缺 WebP 解码器之类）
        // 会保持 `None`，下次再复制时才重试。
        if e.thumb.is_some() || self.in_flight.contains(&e.id) {
            return;
        }
        self.in_flight.insert(e.id);
        let _ = self.job_tx.send(CapJob::FileThumb {
            id: e.id,
            path: std::path::PathBuf::from(&files[0]),
            dir: self.thumbs_dir.clone(),
        });
    }

    // ── 捕获 ──
    pub(crate) fn capture(&mut self) {
        if !self.cfg.enabled {
            return;
        }
        let seq_before = sequence_number();
        unsafe {
            // 自写屏蔽：见到命名格式即跳过（这是我们粘贴写回触发的 WM_CLIPBOARDUPDATE）。
            if self.self_fmt != 0 && IsClipboardFormatAvailable(self.self_fmt).is_ok() {
                self.seq_tracker
                    .record(seq_before, sequence_number(), ClipCaptureOutcome::Settled);
                return;
            }
            // ★ 源程序 opt-out：密码管理器等复制时放"请勿记录我"标记，尊重之。
            // 含 Windows 10+ 的 CanIncludeInClipboardHistory(DWORD=0)；与自写屏蔽
            // 同待遇——直接 return，不进重试判定（不是"读不到"，是"不要"）。
            if optout_marker_blocked(
                &self.optout_fmts,
                &|f| IsClipboardFormatAvailable(f).is_ok(),
                self.optout_history_flag,
                &read_dword_format,
            ) {
                self.seq_tracker
                    .record(seq_before, sequence_number(), ClipCaptureOutcome::Settled);
                return;
            }
        }
        let (handled, wanted) = self.capture_inner();
        let (retry, again) = retry_decision(handled, wanted, self.clip_retry);
        self.clip_retry = retry;
        self.seq_tracker.record(
            seq_before,
            sequence_number(),
            if again {
                ClipCaptureOutcome::Retryable
            } else {
                ClipCaptureOutcome::Settled
            },
        );
        if again {
            unsafe {
                // ★ 重试也走 SetTimer：这条消息泵线程不能睡（卡住面板 = 悬停转圈老路）。
                SetTimer(Some(self.panel), RETRY_TIMER, CAP_RETRY_MS, None);
            }
        }
    }

    /// 实际读取一次。返回 `(handled, wanted)`：
    /// `handled` = 这次内容已入账/已投递/本来就没东西可存；`wanted` = 剪贴板上**有**
    /// 我们认识的格式。两者都 false 才值得重试——"有格式却读不到"（多半是别的
    /// 监听程序正握着剪贴板）才是要救的场景。
    pub(crate) fn capture_inner(&mut self) -> (bool, bool) {
        let mut wanted = false;
        unsafe {
            if IsClipboardFormatAvailable(CF_HDROP_U).is_ok() {
                wanted = true;
                if let Some(files) = read_files_opened() {
                    let files = if files.is_empty() {
                        return (true, true);
                    } else {
                        files
                    };
                    // ★ 条目**先照旧入账**，预览图交给 worker 补：解码一张上千像素的图片
                    // 不该在消息泵线程上跑（用户报"悬停转圈好几秒"就是这么来的）。
                    // 这样即使 worker 慢，列表也已经有一条完整的记录可用。
                    self.push(
                        Kind::File,
                        String::new(),
                        files.clone(),
                        None,
                        0,
                        0,
                        None,
                        None,
                        None,
                    );
                    self.request_file_thumb(&files);
                    return (true, true);
                }
            }
            if crate::platform::clipboard::image_available() {
                // ★ 8 = CF_DIB。重活（DIB→RGBA 解码 + 缩略 + PNG 编码 + 写盘）全在
                // worker 线程（`capture_image_bg`），面板线程只投递——消息泵不停转，
                // 悬停不再转圈（用户报）。入账在 `run` 消息循环收到
                // `CapMsg::Captured` 后走同一个 `push`（哈希去重语义不变）。
                // ★ 投递失败（worker 起不来/已退出）**不许静默**：图片解码依赖 worker
                // 的 WIC 工厂，泵线程没有 COM 就地补不了，但至少留一条错误日志——
                // 否则用户看到的是"复制了图片、历史里没有"，日志里一个字都没有
                // （与文本路径的静默丢同一类，复核补；文本那边已就地兜底）。
                if self
                    .job_tx
                    .send(CapJob::Capture {
                        self_fmt: self.self_fmt,
                        dir: self.thumbs_dir.clone(),
                        full_dir: Some(self.images_dir.clone()),
                    })
                    .is_err()
                {
                    log::error!("剪贴板历史: 缩略图 worker 不在，本次图片捕获未入账（内容已丢失）");
                }
                return (true, true);
            }
            if IsClipboardFormatAvailable(CF_TEXT_U).is_ok() {
                wanted = true;
                let seq_text_before = sequence_number();
                if let Some(text) = get_text() {
                    if text.is_empty() {
                        return (true, true);
                    }
                    // ★ 错位乱码自愈：CF_HTML / CF_LOCALE 字节被误当 UTF-16LE 解码时
                    // 不把乱码入库，按"有格式却没读到"触发重试，等下一次一致快照。
                    if detect_corrupted_windows_plain_text(&text, read_dword_format(CF_LOCALE_U)) {
                        return (false, true);
                    }
                    let kind = if is_url(&text) {
                        Kind::Link
                    } else {
                        Kind::Text
                    };
                    // ★ 超限大文本落盘（用户口径）：全文写到
                    // `texts/<内容哈希>.txt`，条目只留 `TEXT_PREVIEW_BYTES` 预览
                    // —— 内存里不再抱着一整篇大文本。旧实现直接截断到 100KB，
                    // 全文后半段无声丢失，还埋着 `&text[..n]` 撞字符边界的 panic。
                    // ★ 大文本写盘下放（照 `capture_image_bg` 同构）：全文落盘与
                    // html 落盘都搬进 worker（原先两次 `fs::write` 同步跑在消息泵
                    // 线程，一次上 MB 的复制会把面板泵卡住一个写盘周期）。这里只
                    // 投递 `CapJob::TextCapture`——投递即视为 handled（与图片路径
                    // 同一口径）；入账在收到 `CapMsg::TextCaptured` 后走同一个
                    // `push`（哈希去重语义不变，判据在 worker 侧逐行对齐旧路径）。
                    // ★ 富文本保真（CF_HTML）：浏览器/Office 复制时剪贴板上同时有
                    // "HTML Format"，原样字节落盘（零解析零失真，见 `clipboard_html`
                    // 模块头）。纯文本源（记事本）没有这个格式，read() 即 None，零开销。
                    // 超限不存（粘贴回落纯文本）；落盘路径掺进条目哈希（见 `push`）。
                    // ★ 读取留在泵线程（剪贴板访问语义），字节随任务一并下放、
                    // 不设暂存队列：一条任务带齐 text + html。
                    let html = crate::platform::clipboard_html::read().filter(|b| {
                        crate::platform::clipboard_html::plausible(b)
                            && b.len() <= crate::platform::clipboard_html::MAX_HTML_BYTES
                    });
                    // ★ 读文本/HTML 期间板上又变了：不把半旧半新的内容入库，
                    // 交给看门狗/重试抓下一次一致快照。
                    if seq_text_before != 0 && sequence_number() != seq_text_before {
                        return (false, true);
                    }
                    let texts_dir = self.texts_dir.clone();
                    match self.job_tx.send(CapJob::TextCapture {
                        kind,
                        text,
                        html,
                        dir: texts_dir,
                    }) {
                        Ok(()) => {}
                        // ★ 兜底：worker 不在了（`new()` 里 spawn 失败已记 error）——
                        // 下放是"别卡消息泵"的优化，不是"可以让内容消失"的理由。
                        // 这里退回下放前的同步行为：就地写盘 + 就地入账。
                        Err(e) => {
                            if let CapJob::TextCapture {
                                kind,
                                text,
                                html,
                                dir,
                            } = e.0
                            {
                                let t = capture_text_bg(kind, text, html, &dir);
                                self.push(
                                    t.kind,
                                    t.body,
                                    Vec::new(),
                                    None,
                                    0,
                                    0,
                                    None,
                                    t.full,
                                    t.html_rel,
                                );
                            }
                        }
                    }
                    return (true, true);
                }
            }
        }
        (false, wanted)
    }

    // ── 配置 ──
    pub(crate) fn apply_config(&mut self, cfg: ClipCfg) {
        let max_changed = cfg.max_entries != self.cfg.max_entries;
        let was_enabled = self.cfg.enabled;
        // ★ 面板窗口记忆：只在**首次**送达（`self.cfg.panel` 还是空）时采纳。之后不再
        // 回灌——面板线程自己的（更新的）置顶/位置态不允许被一次迟到的 set_config
        // 覆盖回旧值；运行时侧的最新值走 pending 槽位（见 `take_pending_panel_state`）。
        if self.cfg.panel.is_none() {
            if let Some(g) = cfg.panel {
                self.pos_saved = Some((g.x, g.y));
                self.pinned = g.pinned;
            }
        }
        self.cfg = cfg;
        // ★ 从关到开的瞬间补采当前系统剪贴板一条（与 `show_panel` 同一动机：
        // 模块关着期间复制的内容，开启时把"当前这一条"接进来）。
        if cfg.enabled && !was_enabled {
            self.capture();
        }
        if max_changed {
            let evicted = self.evict();
            if evicted {
                self.note_rewrite();
            }
        }
        self.refresh_panel();
    }

    pub(crate) fn clear(&mut self) {
        // ★ 收藏（★）不被清空（用户口径）：收藏是用户主动标记的长期保留
        // 内容，"清空"清的是临时复制流。收藏条目与其缩略图、全文文件原样保留。
        let fav_ids: std::collections::HashSet<u64> = self
            .entries
            .iter()
            .filter(|e| e.fav)
            .map(|e| e.id)
            .collect();
        // ★ 保留集合按**文件名**判定，而不是从文件名倒推条目 id：缩略图与原件都按**内容
        // 哈希**命名（`"images/{hash}.png"` / `"thumbs/{hash}.png"`），十六进制名里只要
        // 出现 `a–f`，`file_stem().parse::<u64>()` 就失败，旧实现据此判"不保留"，于是
        // 连收藏条目的图也被删掉——而它旁边那条注释偏偏写着"收藏的原样保留"。
        // 同名即同图：`thumb` 与 `full` 共用同一个哈希，因此一个文件名对这对文件同时生效。
        let keep: std::collections::HashSet<String> = self
            .entries
            .iter()
            .filter(|e| fav_ids.contains(&e.id))
            // ★ 必须把 `html` 也算进保留集：富文本的 CF_HTML 原件落在 `texts/<hash>.html`，
            // 漏掉它会让"清空历史"把收藏条目的富文本文件一起删掉，再粘贴只剩纯文本。
            .flat_map(|e| {
                [e.thumb.as_ref(), e.full.as_ref(), e.html.as_ref()]
                    .into_iter()
                    .flatten()
            })
            .flat_map(|rel| {
                std::path::Path::new(rel)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .collect();
        self.entries.retain(|e| e.fav);
        self.thumbs.retain(|id, _| fav_ids.contains(id));
        self.thumb_icons.retain(|id, _| fav_ids.contains(id));
        self.icons_order
            .retain(|id| self.thumb_icons.contains_key(id));
        self.thumbs_order.retain(|id| self.thumbs.contains_key(id));
        // 三个目录一起理：`thumbs/` `texts/` `images/`。旧逻辑只扫 `thumbs/`，非收藏条目
        // 一被清空，它的全文文件就永久留在盘上；新增的 `images/` 也会重蹈这处泄漏。
        // 顺带把"条目已不在、文件还留在盘上"的孤儿一并清掉。
        for d in [
            &self.thumbs_dir,
            &self.texts_dir,
            &self.images_dir,
            &self.thumbs_dir.join("icons"),
        ] {
            if let Ok(rd) = std::fs::read_dir(d.as_path()) {
                for p in rd.flatten() {
                    if p.path().is_dir() {
                        // `icons/` 子目录由下面那轮单独清（icon 文件名与 thumb 同名同 keep）。
                        continue;
                    }
                    let name = p.file_name().to_string_lossy().into_owned();
                    if !keep.contains(&name) {
                        let _ = std::fs::remove_file(p.path());
                    }
                }
            }
        }
        // 清空属于大变更：记脏防抖，2 秒内连删带清只落一次盘。
        self.note_rewrite();
        self.selected = 0;
        self.scroll = 0;
        sync_pin_mirror(&self.entries);
        self.refresh_panel();
    }

    // ── 面板显隐 ──
    pub(crate) fn save_panel_state(&mut self) {
        unsafe {
            let mut r = RECT::default();
            if GetWindowRect(self.panel, &mut r).is_ok() {
                self.pos_saved = Some((r.left, r.top));
            }
        }
        let (x, y) = match self.pos_saved {
            Some((x, y)) => (x, y),
            None => return,
        };
        // ★ 窗口记忆并入 config.json（用户口径）：不再写 panel.json，改投
        // 全局槽位，由帧循环取走并 `Config::save()`——config.json 保持单写者。
        // 代价：面板挪动/置顶后若程序一直 park（零帧）又直接退出，这次记忆会丢
        // （下次回退到更早的位置）——概率与代价都可接受，换来配置单文件。
        queue_panel_state(crate::core::config::ClipPanelGeom {
            x,
            y,
            pinned: self.pinned,
        });
    }

    pub(crate) fn show_panel(&mut self) {
        // ★ 打开面板时补采当前系统剪贴板（用户需求）。系统剪贴板只有
        // "当前一条"可读（没有可回溯的历史），所以能补的是开启瞬间的这一条：
        // 内容与最新条目相同则只是上浮刷新，不同则补录——面板关着期间复制的内容
        // 由此进入历史。`capture()` 自带自写屏蔽，不会把我们自己刚才的粘贴当新捕获。
        // ★ 修复「打开即转圈」：不在 show_panel 里同步跑 capture()（会
        // 同步解码当前剪贴板图片、把面板线程卡住），改投 `CMD_CAPTURE` 回消息循环
        // 异步执行——面板先即时显隐，capture 随后在消息泵里跑，光标不再转圈。
        if let Some(a) = CMD_HWND.get() {
            let h = HWND(a.load(Ordering::Relaxed) as *mut c_void);
            let _ =
                unsafe { PostMessageW(Some(h), WM_APP_CLIP_CMD, WPARAM(CMD_CAPTURE), LPARAM(0)) };
        }
        self.query.clear();
        unsafe {
            if !self.edit.is_invalid() {
                let _ = SetWindowTextW(self.edit, PCWSTR(wide("").as_ptr()));
            }
        }
        self.selected = 0;
        self.scroll = 0;
        self.hover = None;
        // ★ 收起态高度**必须**参与位置与夹取（旧版夹取写死 `PANEL_H`，收起态一打开
        // 就会被往上顶一截——收起时高度只有 `COLLAPSED_H`）。
        let h = if self.collapsed { COLLAPSED_H } else { PANEL_H };
        // 位置记忆：优先用上次的（[`Self::save_panel_state`] 落进 `panel.json`）；
        // 没有（首次 / 配置被删）→ **居中**（用户口径：旧版是跟着光标 +12，
        // 手不在屏幕上时开出来完全找不到窗口）。
        let (mut x, mut y) = match self.pos_saved {
            Some((x, y)) => (x, y),
            None => {
                let wr = work_rect_primary();
                (
                    wr.left + (wr.right - wr.left - PANEL_W) / 2,
                    wr.top + (wr.bottom - wr.top - h) / 2,
                )
            }
        };
        // 查询显示器必须用原始坐标：负原点副屏上把 x/y 截到 0 会选中主屏，
        // 随后 clamp 又把窗口从副屏拽回主屏。
        let wr = work_rect_at(x, y);
        if x + PANEL_W > wr.right {
            x = wr.right - PANEL_W;
        }
        if y + h > wr.bottom {
            y = wr.bottom - h;
        }
        x = x.clamp(wr.left, (wr.right - PANEL_W).max(wr.left));
        y = y.clamp(wr.top, (wr.bottom - h).max(wr.top));
        unsafe {
            self.last_foreground = GetForegroundWindow();
            // ★ 顺路保存目标线程的焦点控件（粘贴时恢复光标，见 do_paste）。
            self.saved_focus = thread_focus_of(self.last_foreground);
            let ok = SetWindowPos(
                self.panel,
                Some(HWND_TOPMOST),
                x,
                y,
                PANEL_W,
                h,
                SWP_SHOWWINDOW,
            );
            log::info!(
                "剪贴板: show_panel pos=({x},{y}) setpos_ok={} visible={}",
                ok.is_ok(),
                IsWindowVisible(self.panel).as_bool()
            );
            ShowWindow(self.panel, SW_SHOW);
            PANEL_VISIBLE.store(true, Ordering::Relaxed);
            // ★ 首开激活兜底（定案）：SetForegroundWindow 在「explorer
            // 启动 + 自提权重启」链路上首次调用会被前台锁**静默拒绝**（F4 热键不算
            // "用户刚给过输入"），面板悬在未激活态——系统把它当"还在启动的进程"，
            // 鼠标悬停在面板上就一直显示启动转圈（实测悬停 30s+；点一下标题栏真激活
            // 即消失）。这里照 do_paste 的同款手法：切不动就注入一次无害 Alt 抬落
            // （向系统证明"用户刚操作过"，换取前台切换许可）再切一次，并落日志。
            let _ = SetForegroundWindow(self.panel);
            if GetForegroundWindow() != self.panel {
                send_alt_tap();
                let _ = SetForegroundWindow(self.panel);
            }
            log::info!(
                "剪贴板: show_panel 激活 ok={}",
                GetForegroundWindow() == self.panel
            );
            // ★ 清除「应用启动中」锁存：激活（SetForegroundWindow）不解锁，只有真实
            // 输入事件才解锁（用户手点标题栏即消圈实证）。每进程只做一次。
            static LATCH_CLEAR: std::sync::atomic::AtomicBool =
                std::sync::atomic::AtomicBool::new(false);
            if !LATCH_CLEAR.swap(true, std::sync::atomic::Ordering::Relaxed) {
                clear_appstart_latch(self.panel);
            }
            if !self.edit.is_invalid() {
                let _ = SetFocus(Some(self.edit));
            }
            // ★ 粘贴目标轮询：面板活着期间每 500ms 刷新一次目标（见 [`TARGET_POLL_TIMER`]）。
            SetTimer(Some(self.panel), TARGET_POLL_TIMER, TARGET_POLL_MS, None);
        }
        self.refresh_panel();
    }

    /// 缩略图缓存的**唯一写入入口**（带 LRU 上限）。
    ///
    /// # 为什么要有上限（用户实测口径）
    ///
    /// "打开剪贴板，拖垂直滚动条滑块一拉到底，运行内存就上升"——每滚过一屏，
    /// 新可见行的缩略图就被解码进 `thumbs`，面板开着期间只进不出：600 条 × ~1.1MB
    /// ≈ 数百 MB，拉得越深涨得越多。上限 = 拖得再狠也只持有最近约三屏的行；
    /// 挤掉的行下次可见再解（毫秒级），配合 `hide_panel` 的整体清空，面板关闭归零。
    pub(crate) fn thumb_cache_put(&mut self, id: u64, shot: Shot, icon: Shot) {
        self.thumbs_order.retain(|&x| x != id);
        self.thumbs_order.push_back(id);
        // 图标走同一个 LRU 入口（两处各写一份必然漂移）。
        self.icon_cache_put(id, icon);
        self.thumbs.insert(id, shot);
        while self.thumbs.len() > THUMB_CACHE_CAP {
            match self.thumbs_order.pop_front() {
                Some(old) => {
                    self.thumbs.remove(&old);
                    // 图标表与缩略图表同生共死：挤缩略图时图标一起走。
                    self.thumb_icons.remove(&old);
                }
                None => break,
            }
        }
    }

    /// 图标位图缓存的**唯一写入入口**（带 LRU 上限）。
    ///
    /// ★ 揪出：消息泵里 `CapMsg::Icon`（图标快路径回传）原本直接
    /// `thumb_icons.insert`——不进 `icons_order`、不受 [`THUMB_ICON_CAP`] 约束，
    /// 万条历史滚一遍图标表无界（~23MB），的"有界"承诺落空。所有图标写入
    /// 都必须走这里；挤出的随时可从盘上 1–2KB 小图重解（亚毫秒），无 CPU 顾虑。
    pub(crate) fn icon_cache_put(&mut self, id: u64, icon: Shot) {
        self.thumb_icons.insert(id, icon);
        self.icons_order.retain(|&x| x != id);
        self.icons_order.push_back(id);
        while self.thumb_icons.len() > THUMB_ICON_CAP {
            match self.icons_order.pop_front() {
                Some(old) => {
                    self.thumb_icons.remove(&old);
                }
                None => break,
            }
        }
    }

    pub(crate) fn hide_panel(&mut self) {
        self.save_panel_state();
        self.hide_preview();
        // ★ 缩略图缓存只在面板开着时有意义（可见行才需要像素）。关板即清——
        // 这是"关闭剪贴板要回收内存"的用户口径在数据面上的落点；下次开板由
        // `ensure_visible_thumbs` 按可见行毫秒级补解，转圈嫌疑由 worker 通道兜住。
        self.thumbs.clear();
        self.thumb_icons.clear();
        self.icons_order.clear();
        self.thumbs_order.clear();
        unsafe {
            ShowWindow(self.panel, SW_HIDE);
            PANEL_VISIBLE.store(false, Ordering::Relaxed);
            KillTimer(Some(self.panel), SEARCH_TIMER);
            KillTimer(Some(self.panel), HOVER_TIMER);
            KillTimer(Some(self.panel), PASTE_TIMER);
            KillTimer(Some(self.panel), RETRY_TIMER);
            KillTimer(Some(self.panel), TARGET_POLL_TIMER);
            KillTimer(Some(self.panel), PASTE_SEND_TIMER);
            KillTimer(Some(self.panel), REWRITE_TIMER);
        }
        // 关板 = 自然检查点：待重写的历史立即落盘，不让删除/收藏跨会话漂。
        self.flush_rewrite(true);
    }

    pub(crate) fn toggle(&mut self) {
        unsafe {
            if IsWindowVisible(self.panel).as_bool() {
                self.hide_panel();
            } else {
                self.show_panel();
            }
        }
    }

    /// 置顶切换：置顶后失焦不再自动隐藏（关闭/快捷键/Esc 仍可收起）。
    pub(crate) fn toggle_pinned(&mut self) {
        self.pinned = !self.pinned;
        self.save_panel_state();
        self.refresh_panel();
    }

    /// 收起/展开：收起 = 只剩顶栏（拖动 / 搜索 / 三个按钮仍在）。
    pub(crate) fn toggle_collapsed(&mut self) {
        self.collapsed = !self.collapsed;
        self.hide_preview();
        unsafe {
            let _ = SetWindowPos(
                self.panel,
                None,
                0,
                0,
                PANEL_W,
                if self.collapsed { COLLAPSED_H } else { PANEL_H },
                SWP_NOMOVE | SWP_NOZORDER,
            );
        }
        self.refresh_panel();
    }

    /// 删除条目（缩略图文件一并清理）。
    pub(crate) fn delete_entry(&mut self, gi: usize) {
        if gi >= self.entries.len() {
            return;
        }
        let e = self.entries.remove(gi);
        if let Some(shot) = self.thumbs.remove(&e.id) {
            drop(shot);
        }
        self.thumb_icons.remove(&e.id);
        self.icons_order.retain(|&x| x != e.id);
        self.thumbs_order.retain(|&x| x != e.id);
        // 图标落盘那份也随条目走（hash 命名，与 thumb 同名）。
        let _ = std::fs::remove_file(self.icon_png_path(e.hash));
        if let Some(rel) = &e.thumb {
            // 相同像素的文件条目可能共享同一个缩略图路径；还有别的条目引用时不能删。
            let still_used = self
                .entries
                .iter()
                .any(|other| other.thumb.as_deref() == Some(rel.as_str()));
            if !still_used {
                let _ = std::fs::remove_file(from_app_relative(rel));
            }
        }
        if let Some(rel) = &e.full {
            let still_used = self
                .entries
                .iter()
                .any(|other| other.full.as_deref() == Some(rel.as_str()));
            if !still_used {
                let _ = std::fs::remove_file(from_app_relative(rel));
            }
        }
        if let Some(rel) = &e.html {
            let _ = std::fs::remove_file(from_app_relative(rel));
        }
        self.hover = None;
        self.selected = self.selected.min(self.entries.len().saturating_sub(1));
        sync_pin_mirror(&self.entries);
        self.note_rewrite();
        self.refresh_panel();
    }

    pub(crate) fn set_tab(&mut self, tab: TabKind) {
        self.tab = tab;
        self.selected = 0;
        self.scroll = 0;
        self.refresh_panel();
    }

    pub(crate) fn set_query(&mut self, q: String) {
        self.query = q;
        self.selected = 0;
        self.scroll = 0;
        self.refresh_panel();
    }

    /// 上一次 `refresh_panel` 算好的可见索引（输入事件路径用；未经刷新时为空表）。
    /// 克隆一份（10000 条 = 80KB memcpy）——远便宜于重算过滤，且借用立即释放。
    pub(crate) fn cached_vis(&self) -> Vec<usize> {
        self.vis_cache
            .as_ref()
            .map(|c| c.2.clone())
            .unwrap_or_default()
    }

    pub(crate) fn move_sel(&mut self, delta: isize) {
        let vis = self.cached_vis();
        if vis.is_empty() {
            return;
        }
        let cur = if self.selected >= vis.len() {
            0
        } else {
            self.selected
        };
        let nxt = (cur as isize + delta).clamp(0, (vis.len() as isize) - 1) as usize;
        self.selected = nxt;
        // 让选中行可见
        let rows = visible_rows() as usize;
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + rows {
            self.scroll = self.selected - rows + 1;
        }
        self.refresh_panel();
    }

    pub(crate) fn toggle_fav(&mut self, global_idx: usize) {
        if let Some(e) = self.entries.get_mut(global_idx) {
            e.fav = !e.fav;
            self.note_rewrite();
            self.refresh_panel();
        }
    }

    /// 这条图片条目该写回剪贴板的像素：**优先全尺寸原件**，取不到才退到显示用的缩略图。
    ///
    /// 次序不能反：`thumbs/` 里那份是 `thumbnail_of` 的降采样副本，用它写回等于把用户当初
    /// 截的分辨率永久抹掉——粘贴是整个模块里唯一"把像素交出去"的动作，必须给原件。
    /// 缺失原件有两种情况，都不是错误：这条是旧历史（落盘原件之前就已入库），或当初写盘
    /// 失过手；此时退回缩略图，至少还能粘出一张图，不至于整个粘贴动作失败。
    /// 内存缩略图也没加载（重启后还没滚到该行）时，直接从盘上解 `thumbs/<hash>.png`。
    pub(crate) fn paste_shot(&self, entry: &ClipEntry) -> Option<Shot> {
        if let Some(rel) = &entry.full {
            if let Some(s) = shot_from_png(&from_app_relative(rel)) {
                return Some(s);
            }
        }
        if let Some(s) = self.thumbs.get(&entry.id) {
            return Some(s.clone());
        }
        // ★ 盘上兜底：重启后该行还没滚进过视野时，内存缩略图尚未懒加载——直接解
        // `thumbs/<hash>.png`。旧实现在这里返回 None，"粘贴"这个唯一交像素的动作
        // 会因为没人看过列表而整个落空（点一下没反应，用户无从知道为什么）。
        entry
            .thumb
            .as_ref()
            .and_then(|rel| shot_from_png(&from_app_relative(rel)))
    }

    pub(crate) fn paste_selected(&mut self) {
        let vis = self.cached_vis();
        if self.selected >= vis.len() {
            return;
        }
        let idx = vis[self.selected];
        let entry = match self.entries.get(idx) {
            Some(e) => e.clone(),
            None => return,
        };
        match entry.kind {
            Kind::File => {
                // ★ 粘贴那一刻是权威校验：缓存可能已过期（U 盘刚插回来 / 刚被删）。
                // 只写存活的路径——往剪贴板里放一条明知指向不存在的 CF_HDROP，只会
                // 让目标程序弹一个更莫名其妙的"找不到项目"；全失效则干脆不写、不收
                // 面板（收了用户就看不到行上的标记和告知了），让顶栏告知条说明原因。
                let survivors: Vec<String> = entry
                    .files
                    .iter()
                    .filter(|p| std::path::Path::new(p).exists())
                    .cloned()
                    .collect();
                if survivors.is_empty() {
                    if let Some(e) = self.entries.get_mut(idx) {
                        e.missing = true;
                    }
                    self.show_top_notice(TopNotice::SrcMissing);
                    return;
                }
                if !unsafe { write_files(&survivors) } {
                    self.show_top_notice(TopNotice::PasteFailed);
                    return;
                }
            }
            Kind::Image => {
                if let Some(shot) = self.paste_shot(&entry) {
                    // ★ 图片也当文件交出去（用户口径）：从别的软件（RStudio/
                    // 浏览器…）复制的图，板上原本只有像素，粘进只认文件的目标（桌面/
                    // 资源管理器/网页上传框）就是"无法上传"。原件已按内容哈希落盘
                    // （`images/`，老条目退 `thumbs/`——窄图那份本就是全尺寸像素），
                    // 写回时同时放 CF_HDROP 文件引用：认位图的宿主照旧拿 CF_DIB，
                    // 认文件的宿主直接拿文件。引用前做存在性校验（与文件条目同一道
                    // 权威校验），不在就退纯像素，绝不往板上放坏引用。写回自带
                    // 自写屏蔽与 DropEffect=复制（见 `to_clipboard_with_files`）。
                    let files: Vec<String> = image_entry_file_rel(&entry)
                        .map(|rel| from_app_relative(&rel))
                        .filter(|p| p.is_file())
                        .map(|p| p.to_string_lossy().into_owned())
                        .into_iter()
                        .collect();
                    if let Err(e) = to_clipboard_with_files(&shot, &files) {
                        log::warn!("剪贴板: 粘贴写回图片失败：{e}");
                        self.show_top_notice(TopNotice::PasteFailed);
                        return;
                    }
                } else {
                    // ★ 取不到像素就**不能**继续走下面的"收起面板 + 补 Ctrl+V"：
                    // 板上还是上一次的内容，目标窗口会粘出一张完全无关的图（甚至敏感内容），
                    // 而用户看到的是"点了这条没反应/粘错了"。与 File 分支同款：
                    // 标记来源缺失、顶栏告知、直接返回，不碰剪贴板也不发键。
                    if let Some(e) = self.entries.get_mut(idx) {
                        e.missing = true;
                    }
                    self.show_top_notice(TopNotice::SrcMissing);
                    return;
                }
            }
            // ★ 超限大文本：条目里只有预览，粘贴时从 `texts/<hash>.txt` 读全文。
            // 富文本（CF_HTML）条目：同时把落盘的原样字节写回 "HTML Format" ——
            // 目标程序认 HTML 就粘富文本，不认就回落纯文本（双格式是保真前提）。
            _ => {
                let body = match &entry.full {
                    Some(rel) => match std::fs::read_to_string(from_app_relative(rel)) {
                        Ok(text) => text,
                        Err(e) => {
                            log::warn!("剪贴板：全文文件读取失败，已中止粘贴：{e}");
                            self.show_top_notice(TopNotice::PasteFailed);
                            return;
                        }
                    },
                    None => entry.text.clone(),
                };
                let html = match &entry.html {
                    Some(rel) => match std::fs::read(from_app_relative(rel)) {
                        Ok(bytes) => Some(bytes),
                        Err(e) => {
                            log::warn!("剪贴板：HTML 全文读取失败，改用纯文本：{e}");
                            None
                        }
                    },
                    None => None,
                };
                if !unsafe {
                    crate::platform::clipboard_html::write_text_and_html(&body, html.as_deref())
                } {
                    self.show_top_notice(TopNotice::PasteFailed);
                    return;
                }
            }
        }
        // ★ 面板处于「置顶」（pinned）时不自动收起（用户口径）：置顶意味着
        // "我要连续取用"，粘贴后消失是反的；收起只走手动关闭 / Esc / 快捷键。
        // 未置顶保持原行为：粘贴即收，不打断打字流。
        if !self.pinned {
            self.hide_panel();
        }
        unsafe {
            // 残留 Shift 先补 KEYUP（否则 Ctrl+V 变 Ctrl+Shift+V = 无格式粘贴）。
            if GetAsyncKeyState(VK_SHIFT_R as i32) < 0 {
                send_key(VK_SHIFT_R, true);
            }
            SetTimer(Some(self.panel), PASTE_TIMER, 150, None);
        }
    }

    pub(crate) fn do_paste(&self) {
        unsafe {
            let target = self.last_foreground;
            if !target.is_invalid() && IsWindow(Some(target)).as_bool() {
                // ── ① 前台切换 ──
                // 前台锁（探针实证 temp/probe/do_paste_probe.py）：面板「置顶」
                // 后不再先隐藏，本进程窗口仍是前台，直接 `SetForegroundWindow(目标)` 会被
                // 系统**静默拒绝**（返回成功但 `GetForegroundWindow` 不变）。解法：先直切；
                // 真没切成，注入一次无害的 Alt 按下+抬起（向系统证明"用户刚操作过"，
                // 换取本次前台切换许可）再切一次。老流程靠"粘贴即收"先隐藏面板、系统自动
                // 归还前台才侥幸没暴露。
                if GetForegroundWindow() != target {
                    // ★ 取证：记下是谁在「写回剪贴板 → do_paste」这 ~170ms 里抢了前台
                    // （嫌疑：TIM 自己的剪贴板助手气泡 / 我们面板被激活）。
                    let thief = GetForegroundWindow();
                    let mut cls = [0u16; 64];
                    let cls_len = GetClassNameW(thief, &mut cls);
                    let cls = String::from_utf16_lossy(&cls[..cls_len as usize]);
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(thief, Some(&mut pid));
                    let mine = pid == GetCurrentProcessId();
                    log::info!(
                        "剪贴板: do_paste 抢前台者 hwnd=0x{:x} class={cls:?} pid={pid} 本进程={mine}",
                        thief.0 as isize
                    );
                    let _ = SetForegroundWindow(target);
                    if GetForegroundWindow() != target {
                        send_alt_tap();
                        let _ = SetForegroundWindow(target);
                    }
                    log::info!(
                        "剪贴板: do_paste 前台切换 ok={}",
                        GetForegroundWindow() == target
                    );
                }
                // ★ 切完前台**就停**：QQ NT（Electron/Qt 系）这类应用要等自己消化完
                // WM_ACTIVATE、把内部焦点挂回输入框，键才落得进去（日志实证：
                // 切前台 ok、立刻 SetFocus+SendInput 相差 1ms ⇒ QQ 落空且报错误音；
                // textus 同场景只 sleep 50ms 不碰焦点 ⇒ 通吃）。发键走
                // [`PASTE_SEND_TIMER`] 二段（见 `do_paste_send`），绝不在消息泵上 sleep。
                SetTimer(
                    Some(self.panel),
                    PASTE_SEND_TIMER,
                    PASTE_SEND_DELAY_MS,
                    None,
                );
                return;
            }
            // 目标已失效：不能把所选内容盲目粘进后来获得焦点的无关窗口。
            log::warn!("剪贴板: 原粘贴目标已失效，已取消 Ctrl+V");
            send_alt_tap();
        }
    }

    /// 粘贴二段（`PASTE_SEND_TIMER` 到点）：目标应用已消化完激活，现在恢复焦点（仅
    /// 必要时）并发键。焦点恢复从"无条件执行"降级为**兜底**——目标自己会把焦点挂回
    /// 原控件（系统激活线程时本就归还焦点记忆），外部 `SetFocus` 只在它真没挂回去时
    /// 才插手，且尽量选 `saved_focus`（轮询 500ms 刷新的用户最后焦点控件）。
    pub(crate) fn do_paste_send(&mut self) {
        unsafe {
            let target = self.last_foreground;
            let mut fg = GetForegroundWindow();
            if !target.is_invalid() && IsWindow(Some(target)).as_bool() && fg != target {
                // 一段切换被系统回吐（60ms 内前台又变了）：再争取一次，真不行才认命。
                let _ = SetForegroundWindow(target);
                if GetForegroundWindow() != target {
                    send_alt_tap();
                    let _ = SetForegroundWindow(target);
                }
                fg = GetForegroundWindow();
            }
            if target.is_invalid() || !IsWindow(Some(target)).as_bool() || fg != target {
                log::warn!("剪贴板: do_paste_send 目标失效或前台漂移（fg≠target），取消 Ctrl+V");
                return;
            }
            // ── 发键：完全照抄 textus（src/paste.rs simulate_paste）──
            // QQ 实测结论：60ms 后 QQ 的控件焦点依然不在 Win32 意义的
            // "目标窗内"（CEF/Qt 内部焦点模型，GetGUIThreadInfo 看不懂），我们的
            // AttachThreadInput+SetFocus 手术救不了它、WM_PASTE 直发更摸不到它；
            // textus 对 QQ 通吃的全部秘密 = 什么都不做，只逐键发 Ctrl+V。
            // 发键挪到独立线程（内部有 10ms 间隔 sleep，不占面板消息泵）。
            log::info!(
                "剪贴板: do_paste_send 派发 Ctrl+V（fg=0x{:x}，发键前等前台稳定）",
                fg.0 as isize
            );
            // ★ HWND 是裸指针包装不带 Send，跨线程只传 isize，线程内再还原。
            let target_raw = target.0 as isize;
            // ★ 命名理由同上（崩溃报告标注出错线程）。
            let spawned = std::thread::Builder::new()
                .name("clip-paste-send".into())
                .spawn(move || {
                    // ★ 发键前等「前台==目标且连续稳定」：写回剪贴板后 TIM 的剪贴板助手
                    // 气泡会弹出抢前台/焦点（驱动实验实证），固定 60ms 是赌
                    // 运气。轮询至 fg==target 连续稳定 PASTE_STABLE_HOLD_MS 且总等待≥
                    // PASTE_STABLE_MIN_MS 再发；期间被抢就切回（80ms 节流）；
                    // PASTE_SEND_DEADLINE_MS 兜底：超时仍不是目标前台就取消，
                    // 绝不把剪贴板内容发进用户后来切换到的无关窗口。
                    let target = HWND(target_raw as *mut core::ffi::c_void);
                    let start = std::time::Instant::now();
                    let deadline =
                        start + std::time::Duration::from_millis(PASTE_SEND_DEADLINE_MS as u64);
                    let min_wait = std::time::Duration::from_millis(PASTE_STABLE_MIN_MS as u64);
                    let hold_need = std::time::Duration::from_millis(PASTE_STABLE_HOLD_MS as u64);
                    let mut hold_since: Option<std::time::Instant> = None;
                    let mut last_switch = start - std::time::Duration::from_secs(1);
                    let mut switches = 0usize;
                    loop {
                        let fg = GetForegroundWindow();
                        if !target.is_invalid() && fg == target {
                            match hold_since {
                                Some(t)
                                    if t.elapsed() >= hold_need && start.elapsed() >= min_wait =>
                                {
                                    break;
                                }
                                Some(_) => {}
                                None => hold_since = Some(std::time::Instant::now()),
                            }
                        } else {
                            hold_since = None;
                            if std::time::Instant::now() >= deadline {
                                break;
                            }
                            if std::time::Instant::now().duration_since(last_switch)
                                >= std::time::Duration::from_millis(80)
                            {
                                last_switch = std::time::Instant::now();
                                switches += 1;
                                if IsWindow(Some(target)).as_bool() {
                                    let _ = SetForegroundWindow(target);
                                    if GetForegroundWindow() != target {
                                        send_alt_tap();
                                        let _ = SetForegroundWindow(target);
                                    }
                                }
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    log::info!(
                        "剪贴板: 粘贴发键：等前台稳定 {}ms（重切 {} 次）",
                        start.elapsed().as_millis(),
                        switches
                    );
                    if !target.is_invalid()
                        && IsWindow(Some(target)).as_bool()
                        && GetForegroundWindow() == target
                    {
                        send_paste_keys_textus();
                    } else {
                        log::warn!("剪贴板: 等待结束时前台仍不是目标，已取消 Ctrl+V");
                    }
                });
            if let Err(e) = spawned {
                log::error!("剪贴板: 发键线程启动失败: {e}");
            }
        }
    }

    /// 把某条**重新写回剪贴板**（= 成为剪贴板第一条），不粘贴、不收面板。
    ///
    /// 用户要求：每条记录多一颗"↑"按钮 —— 点了之后这条内容重新成为剪贴板
    /// 当前内容，但不动光标焦点、不往任何窗口里粘贴。
    ///
    /// 写回走 `write_text` / `write_files` / `to_clipboard`，它们都会打自写屏蔽
    /// （`set_self_shield`）→ `capture()` 见到屏蔽格式会跳过，**不会**把这次写回当成
    /// 新捕获。所以"上浮到第一位"必须在这里亲手做（与 `push` 的去重上浮同一套动作：
    /// 摘出来 → 刷新时间戳 → 插回下标 0 → 落盘 + 刷新面板）。
    pub(crate) fn recopy_entry(&mut self, gi: usize) {
        let entry = match self.entries.get(gi) {
            Some(e) => e.clone(),
            None => return,
        };
        log::info!(
            "剪贴板: recopy 开始 gi={gi} kind={}",
            match entry.kind {
                Kind::Text => "Text",
                Kind::Link => "Link",
                Kind::Image => "Image",
                Kind::File => "File",
            }
        );
        match entry.kind {
            Kind::File => {
                // ★ 同 paste_selected：全失效就不写回（不往剪贴板放坏引用），只标行 +
                // 顶栏告知；有存活的则照常，但只写存活的那部分。
                let survivors: Vec<String> = entry
                    .files
                    .iter()
                    .filter(|p| std::path::Path::new(p).exists())
                    .cloned()
                    .collect();
                if survivors.is_empty() {
                    if let Some(e) = self.entries.get_mut(gi) {
                        e.missing = true;
                    }
                    self.show_top_notice(TopNotice::SrcMissing);
                    return;
                }
                if !unsafe { write_files(&survivors) } {
                    self.show_top_notice(TopNotice::PasteFailed);
                    return;
                }
            }
            Kind::Image => {
                if let Some(shot) = self.paste_shot(&entry) {
                    log::info!(
                        "剪贴板: recopy 写回图片 {}×{}（像素 {} 字节，声明需要 {}）",
                        shot.w,
                        shot.h,
                        shot.bgra.len(),
                        (shot.w as usize) * (shot.h as usize) * 4
                    );
                    // ★ 与 paste_selected 同款双格式（写回自带自写屏蔽与拖放语义，见
                    // `to_clipboard_with_files`）："复制"按钮交出去的东西同样要能被
                    // 桌面/上传框当文件用。
                    let files: Vec<String> = image_entry_file_rel(&entry)
                        .map(|rel| from_app_relative(&rel))
                        .filter(|p| p.is_file())
                        .map(|p| p.to_string_lossy().into_owned())
                        .into_iter()
                        .collect();
                    if let Err(e) = to_clipboard_with_files(&shot, &files) {
                        log::warn!("剪贴板: recopy 写回图片失败：{e}");
                        self.show_top_notice(TopNotice::PasteFailed);
                        return;
                    }
                } else {
                    self.show_top_notice(TopNotice::SrcMissing);
                    return;
                }
            }
            // ★ 超限大文本：从全文文件读回（同 `paste_selected`），并保留 CF_HTML。
            _ => {
                let body = match &entry.full {
                    Some(rel) => match std::fs::read_to_string(from_app_relative(rel)) {
                        Ok(text) => text,
                        Err(e) => {
                            log::warn!("剪贴板：全文文件读取失败，已中止复制置顶：{e}");
                            self.show_top_notice(TopNotice::PasteFailed);
                            return;
                        }
                    },
                    None => entry.text.clone(),
                };
                let html = entry
                    .html
                    .as_ref()
                    .and_then(|rel| std::fs::read(from_app_relative(rel)).ok());
                if !unsafe {
                    crate::platform::clipboard_html::write_text_and_html(&body, html.as_deref())
                } {
                    self.show_top_notice(TopNotice::PasteFailed);
                    return;
                }
            }
        }
        log::info!("剪贴板: recopy 写回完成");
        if let Some(pos) = self.entries.iter().position(|e| e.id == entry.id) {
            let mut e = self.entries.remove(pos);
            e.ts = now_secs();
            self.entries.insert(0, e);
            // 「重新复制」= 上浮到最新：贴图顺序与面板顺序必须一致，镜像跟着重排。
            sync_pin_mirror(&self.entries);
            // 重排：记脏防抖，不再每次全表重写。
            self.note_rewrite();
            self.refresh_panel();
        }
    }

    // ── 滚动（自绘滚动条）──
    /// 把"滑块顶端应落到的 y"换算成 `scroll`。
    pub(crate) fn drag_scroll_to(&mut self, thumb_top: i32) {
        let vis = self.cached_vis();
        let rows = visible_rows() as usize;
        let top = max_scroll(vis.len(), rows);
        if top == 0 {
            self.scroll = 0;
            return;
        }
        let t = scroll_track();
        let track_h = t.bottom - t.top;
        let (_ty, th) = scroll_thumb(vis.len(), rows, self.scroll);
        let span = (track_h - th).max(1);
        let dy = (thumb_top - t.top).clamp(0, span);
        self.scroll = ((dy as f64 * top as f64 / span as f64) as usize).min(top);
        self.refresh_panel();
    }

    /// 滚动条轨道被按下：滑块上方 / 下方 = 翻页，压在滑块上 = 开始拖动。
    /// 返回 `true` 表示这次点击已被滚动条吃掉（调用方别再当行点击处理）。
    pub(crate) fn on_scroll_down(&mut self, y: i32) -> bool {
        let vis = self.cached_vis();
        let rows = visible_rows() as usize;
        let top = max_scroll(vis.len(), rows);
        if top == 0 {
            return true;
        }
        let (ty, th) = scroll_thumb(vis.len(), rows, self.scroll);
        if y < ty {
            self.scroll = self.scroll.saturating_sub(rows);
            self.refresh_panel();
        } else if y > ty + th {
            self.scroll = (self.scroll + rows).min(top);
            self.refresh_panel();
        } else {
            // 抓滑块：记"按下处 − 滑块顶端"，拖动全程保持这个相对位置（不跳位）。
            self.scroll_drag = Some(y - ty);
            unsafe {
                SetCapture(self.panel);
            }
        }
        true
    }

    pub(crate) fn on_lbutton_up(&mut self) {
        if self.scroll_drag.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
    }

    // ── 预览 ──
    pub(crate) fn on_mouse_move(&mut self, lparam: LPARAM) {
        let x = lparam_x(lparam);
        let y = lparam_y(lparam);
        // 正在拖滚动条：只跟滑块走，不做 hover / 预览。
        if let Some(grab) = self.scroll_drag {
            self.drag_scroll_to(y - grab);
            return;
        }
        // ── 顶栏按钮悬停（用户第 2 点）：命中就记序号，底纹由 `draw_panel` 照便签画。
        let btn = top_btn_at(x, y);
        if btn != self.hover_btn {
            self.hover_btn = btn;
            self.invalidate_top();
        }
        // ── 列表行悬停：先算"应该是谁"，再跟旧值比一次，只重绘真正变了的那块。
        let mut next: Option<usize> = None;
        let mut next_act: Option<(usize, u8)> = None;
        if (GAP..=list_right()).contains(&x) && (LIST_TOP..=PANEL_H - GAP).contains(&y) {
            let row = (y - LIST_TOP) / ITEM_H;
            let vi = self.scroll as i32 + row;
            let vis = self.cached_vis();
            if row < visible_rows() && vi >= 0 && (vi as usize) < vis.len() {
                let gi = vis[vi as usize];
                next = Some(gi);
                // 行内三颗动作按钮（与 WM_LBUTTONDOWN / draw 三处同一份几何）：
                // 自右往左 ★ / 🗑 / ↑，命中哪颗记哪颗。
                let r = list_right();
                let act = if x > r - GAP - ACT_W {
                    2_u8
                } else if x > r - GAP - 2 * ACT_W - GAP {
                    1_u8
                } else if x > r - GAP - 3 * ACT_W - 2 * GAP {
                    0_u8
                } else {
                    u8::MAX // 行内但不在按钮上
                };
                if act != u8::MAX {
                    next_act = Some((gi, act));
                }
            }
        }
        if next != self.hover {
            self.hover = next;
            // ★ hover 变了必须自己触发重绘：`WM_MOUSEMOVE` 不会让窗口变脏，不刷新的话
            // "鼠标划过变色"根本不会出现在屏幕上（旧版正是只有选中态能看到变化）。
            // ★ 另外旧版在"移出列表"的两个分支里只把 `hover` 清成 `None` 就 `return`，
            // **没有重绘**——高亮会赖在屏幕上直到下一次别的重绘，也像在闪。
            self.invalidate_list();
        }
        if next_act != self.hover_act {
            self.hover_act = next_act;
            self.invalidate_list();
        }
        unsafe {
            // 重新计时 400ms
            KillTimer(Some(self.panel), HOVER_TIMER);
            SetTimer(Some(self.panel), HOVER_TIMER, 400, None);
        }
    }

    pub(crate) fn on_mouse_leave(&mut self) {
        let had = self.hover.take();
        let had_btn = self.hover_btn.take();
        let had_act = self.hover_act.take();
        // ★ 鼠标移出面板也要把"悬停高亮 / 按钮底纹"抹掉：`WM_MOUSELEAVE` 同样不会让窗口
        // 变脏，不重绘这两处高亮会一直留在屏上（看着就像随机闪了一下）。
        if had.is_some() {
            self.invalidate_list();
        }
        if had_btn.is_some() {
            self.invalidate_top();
        }
        if had_act.is_some() {
            self.invalidate_list();
        }
        unsafe {
            KillTimer(Some(self.panel), HOVER_TIMER);
        }
        self.hide_preview();
    }

    pub(crate) fn show_preview_for(&mut self, global_idx: usize) {
        let entry = match self.entries.get(global_idx) {
            Some(e) => e.clone(),
            None => return,
        };
        // 有缩略图就给预览（不论它是内存截图还是单个图片文件补出来的那张）。
        let shot = self.thumbs.get(&entry.id).cloned();
        self.preview_entry = Some(entry.clone());
        self.preview_shot = shot;
        // ★ 悬停预览的按需补解：图标落盘后，
        // 列表行只持有 ≤24px 图标，`ensure_visible_thumbs` 对"图标已在"的行直接跳过、
        // 不再解 720px —— 而本函数原先只读 `thumbs`，取不到就是空窗（早期里这些行
        // 会解 720px，预览正常）。这里补上发送端：预览需要大图而没有时，投一个
        // 解码任务（icon_path 照传，worker 顺手把缺失的盘上小图补齐）；回传侧
        // `refresh_preview_if_showing` 正好接住回挂。
        // ★ 不拿 in_flight 挡（二轮指出的竞态）：里面可能只是同 id 的 Icon 小图
        // 任务在途 —— 悬停要的是 720px，两任务互不冲突；为去重把悬停挡掉（要移出
        // 重进才补得上）得不偿失。预览同一时刻只挂一行，任务量天然有界。
        if self.preview_shot.is_none() {
            if let (Some(rel), Some(e)) = (entry.thumb.as_deref(), self.preview_entry.as_ref()) {
                let path = from_app_relative(rel);
                if path.is_file() {
                    self.in_flight.insert(e.id);
                    let _ = self.job_tx.send(CapJob::Thumb {
                        id: e.id,
                        path,
                        icon_path: Some(self.icon_png_path(e.hash)),
                    });
                }
            }
        }
        let (w, h) = self.preview_size();
        let (cx, cy) = unsafe { cursor_pos() };
        let wr = work_rect_at(cx, cy);
        // 默认放在光标右侧；越屏翻到左侧。
        let mut x = cx + 24;
        if x + w > wr.right {
            x = cx - 24 - w;
        }
        let mut y = cy;
        if y + h > wr.bottom {
            y = (wr.bottom - h).max(wr.top);
        }
        if y < wr.top {
            y = wr.top;
        }
        if x < wr.left {
            x = wr.left;
        }
        unsafe {
            let _ = SetWindowPos(
                self.preview,
                Some(HWND_TOPMOST),
                x,
                y,
                w,
                h,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
            ShowWindow(self.preview, SW_SHOWNA);
            let _ = InvalidateRect(Some(self.preview), None, true);
        }
    }

    /// 图标落盘路径：`thumbs/icons/<hash>.png`（~1-2KB）。
    /// key 用条目 **hash** 而不是 id：id 是会话内的，重启就变；hash 跟着内容走。
    pub(crate) fn icon_png_path(&self, hash: u64) -> std::path::PathBuf {
        self.thumbs_dir
            .join("icons")
            .join(format!("{hash:016x}.png"))
    }

    /// 悬停预览的懒解回传：这条的 720px 刚解好且预览正挂着它 → 补上大图并重绘预览窗。
    /// （图标快路径下列表不再解 720px，悬停要大图只能按需补。）
    pub(crate) fn refresh_preview_if_showing(&mut self, id: u64) {
        if self.preview_entry.as_ref().map(|e| e.id) != Some(id) || self.preview_shot.is_some() {
            return;
        }
        self.preview_shot = self.thumbs.get(&id).cloned();
        if self.preview_shot.is_some() {
            unsafe {
                let _ = InvalidateRect(Some(self.preview), None, true);
            }
        }
    }

    pub(crate) fn hide_preview(&mut self) {
        unsafe {
            ShowWindow(self.preview, SW_HIDE);
        }
        self.preview_entry = None;
    }

    /// 预览窗尺寸（按内容计算）。
    pub(crate) fn preview_size(&self) -> (i32, i32) {
        const MAX_W: i32 = 520;
        const MAX_H: i32 = 360;
        match &self.preview_entry {
            Some(e) if e.kind == Kind::Image => {
                if let Some(shot) = &self.preview_shot {
                    let scale = (MAX_W as f32 / shot.w as f32)
                        .min(MAX_H as f32 / shot.h as f32)
                        .min(1.0);
                    let w = ((shot.w as f32 * scale) as i32).max(1);
                    let h = ((shot.h as f32 * scale) as i32).max(1);
                    (w, h)
                } else {
                    (200, 120)
                }
            }
            Some(e) if e.kind == Kind::File => {
                let n = e.files.len().min(8);
                let w = e
                    .files
                    .iter()
                    .map(|f| (f.chars().count() * 8).min(MAX_W as usize) as i32)
                    .max()
                    .unwrap_or(200)
                    .clamp(200, MAX_W);
                (w + 20, (n as i32) * 22 + 16)
            }
            Some(e) => {
                // 文本/链接：宽 420，按 9 行截断。
                const PW: i32 = 420;
                let text = match e.kind {
                    Kind::Link => e.text.clone(),
                    _ => e.text.clone(),
                };
                let lines: Vec<&str> = text.lines().collect();
                let shown: Vec<&str> = lines.iter().take(9).copied().collect();
                let h = (((shown.len() as i32) * 20) + 16).min(9 * 20 + 16);
                (PW + 20, h.max(40))
            }
            None => (10, 10),
        }
    }

    // ── 绘制 ──

    /// 画一个符号字形。★ 结尾 NUL 绝不能带进 `DrawTextW`（见 [`text16`]）。
    ///
    /// `tilted` = 绕按钮中心转 −45°：**已置顶的图钉钉尖朝下**。与便签 `platform::sticky`
    /// 标题栏完全同款——📌 字形天生斜躺（针头朝左下），转 −45° 后立正；旋转走世界变换
    /// 绕中心做（`DrawTextW` 仍按未旋转的矩形排版，用 `lfEscapement` 会让字形整体漂出
    /// 按钮）；转之前先上移 3px，因为立正姿态的视觉重心比排版中心偏下（便签真机实测）。
    pub(crate) unsafe fn draw_sym(&self, dc: HDC, r: RECT, ch: char, tilted: bool) {
        let mut buf = [0u16; 2];
        let n = ch.encode_utf16(&mut buf).len();
        let old = SelectObject(dc, HGDIOBJ(self.sym_font.0));
        let mut rr = r;
        if !tilted {
            let _ = DrawTextW(
                dc,
                &mut buf[..n],
                &mut rr,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            SelectObject(dc, old);
            return;
        }
        rr.top -= 3;
        rr.bottom -= 3;
        let f = std::f32::consts::FRAC_1_SQRT_2;
        let (fw, fh) = ((rr.right - rr.left) as f32, (rr.bottom - rr.top) as f32);
        let (mx, my) = (rr.left as f32 + fw / 2.0, rr.top as f32 + fh / 2.0);
        let xf = XFORM {
            eM11: f,
            eM12: -f,
            eM21: f,
            eM22: f,
            eDx: mx - f * mx - f * my,
            eDy: my + f * mx - f * my,
        };
        SetGraphicsMode(dc, GM_ADVANCED);
        SetWorldTransform(dc, &xf);
        let _ = DrawTextW(
            dc,
            &mut buf[..n],
            &mut rr,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        let identity = XFORM {
            eM11: 1.0,
            eM12: 0.0,
            eM21: 0.0,
            eM22: 1.0,
            eDx: 0.0,
            eDy: 0.0,
        };
        SetWorldTransform(dc, &identity);
        SetGraphicsMode(dc, GM_COMPATIBLE);
        SelectObject(dc, old);
    }

    /// ★ 双缓冲：全部内容先拼进内存 DC，最后一次 `BitBlt` 上屏。
    ///
    /// 用户第 1 点"鼠标在界面移动经常闪烁"的另一半根因就在这儿——旧版是十几趟
    /// `FillRect` / `DrawTextW` **直接**落在窗口 DC 上，hover 一变就整窗重绘，这些中间
    /// 步骤肉眼是看得见的。内存里拼完再一次性贴，屏幕上永远只有"完整的一帧"。
    pub(crate) unsafe fn draw_panel(&self, hwnd: HWND) {
        let t0 = std::time::Instant::now();
        static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
        let first = FIRST.swap(false, std::sync::atomic::Ordering::Relaxed);
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let h = panel_h(self.collapsed);
        let mem = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, PANEL_W, h);
        let old_bmp = SelectObject(mem, HGDIOBJ(bmp.0));
        self.paint_into(mem);
        let _ = BitBlt(hdc, 0, 0, PANEL_W, h, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
        EndPaint(hwnd, &ps);
        let ms = t0.elapsed().as_millis();
        if first || ms >= 30 {
            log::warn!("剪贴板: draw_panel 耗时 {ms}ms（first={first}，≥30ms 上报）");
        }
    }

    /// 面板内容（画进任意 DC——`draw_panel` 传的是内存 DC，所以这里不碰 `BeginPaint`）。
    pub(crate) unsafe fn paint_into(&self, hdc: HDC) {
        // 背景（整客户区铺满——分层窗未上色区 = 真透明，便签铁律）
        let h = panel_h(self.collapsed);
        let bg = RECT {
            left: 0,
            top: 0,
            right: PANEL_W,
            bottom: h,
        };
        FillRect(hdc, &bg, self.bg_brush);
        SetBkMode(hdc, TRANSPARENT);
        // ★★ 1px 外框（用户第 5 点）。
        //
        // 画在最前面而不是最后面：列表段会 `IntersectClipRect` 把裁剪区收进列表，
        // 收完之后再画就只剩列表那一块了。外框占的是最外一圈（0 与 W-1 / H-1），
        // 所有内容都从 `GAP` 起画，谁也盖不到它。
        //
        // 颜色用**深灰** `C_BORDER` 而不是纯黑：面板底是 240 的浅灰，纯黑 1px 在上面
        // 太跳（而且跟内部那条 `C_LINE` 分隔线抢戏）；深灰既把边界交代清楚，又比内部
        // 线更深一档，形成"外框 > 内线"的层级。
        FrameRect(hdc, &bg, self.border_brush);

        // ── 顶栏 ──
        // 左：放大镜拖动区（NCHITTEST → HTCAPTION，原生拖动）
        let drag = RECT {
            left: GAP,
            top: TOP_Y,
            right: GAP + DRAG_W,
            bottom: TOP_B,
        };
        SetTextColor(hdc, RGB(C_ICON.0, C_ICON.1, C_ICON.2));
        self.draw_sym(hdc, drag, '\u{1F50D}', false);
        // 右：置顶 📌 / 收起 ▼▲ / 关闭 ✕
        //
        // ★★ 三颗按钮**占满 `TOP_H` 整高**（跟便签标题栏同款）：按钮自己就是这一行的
        // 高度，于是"顶栏上下那一圈"只剩外面那个 `GAP`——跟条目之间的间隔一模一样
        // （用户第 3 点）。旧版是"按钮 28×28 在 32 高的顶栏里居中"，上下各留 2px
        // 内边距，跟外面 2px 的 GAP 叠成 4px，一眼就看出来顶栏更松。
        let btn = |i: i32| RECT {
            left: PANEL_W - GAP - (i + 1) * BTN_W,
            top: TOP_Y,
            right: PANEL_W - GAP - i * BTN_W,
            bottom: TOP_B,
        };
        for i in [2, 1, 0] {
            let r = btn(i);
            // ★ 悬停底纹（用户第 2 点）：便签是"底色朝前景提 18%"的深色版，浅色主题
            // 下反过来按下压 14%（`C_BTN_HOVER`），同一套 [`mix`] 换个方向而已。
            if self.hover_btn == Some(i) {
                FillRect(hdc, &r, self.btn_hover_brush);
            }
            let (ch, tilted, col) = match i {
                2 => (
                    '\u{1F4CC}',
                    self.pinned,
                    if self.pinned { C_ICON_ON } else { C_ICON_OFF },
                ),
                1 => (
                    if self.collapsed {
                        '\u{25B2}'
                    } else {
                        '\u{25BC}'
                    },
                    false,
                    C_ICON,
                ),
                _ => ('\u{2715}', false, C_ICON),
            };
            SetTextColor(hdc, RGB(col.0, col.1, col.2));
            self.draw_sym(hdc, r, ch, tilted);
        }
        // 中：条目计数（用户第 7 点——**不新增底部状态栏**，就填在搜索框右边这条空里。
        // 顶栏本来就有这条空白：搜索框到三颗按钮之间，把计数塞进去一行都不多占）
        //
        // ★★ 用户第 2 点：计数**水平居中**在"搜索框 → 三颗按钮"这整条里（旧版是
        // 右对齐贴着按钮边框）。数字变长时从中心往两头长，永远碰不到按钮。
        // `DT_END_ELLIPSIS` 只是兜底：正常量级放得下（见单测），真到"9999万+ / 9999万+"
        // 这种不可能出现的规模时优雅截断，也不会画到按钮上去。
        let total = visible(&self.entries, self.tab, "").len();
        let shown = self.cached_vis().len();
        SelectObject(hdc, HGDIOBJ(self.font_sm.0));
        // ★ 存储告知条临时借用计数这条空位，到点自动还回去；不为此新增任何布局条——
        // `LIST_TOP` 牵着滚动与命中测试十几处引用，为一条偶现的告知去动它不值得。
        let warn = self.top_notice.as_ref().map(notice_text);
        let col = if warn.is_some() {
            C_WARN_TEXT
        } else {
            C_TEXT_DIM
        };
        SetTextColor(hdc, RGB(col.0, col.1, col.2));
        let mut cnt = text16(&warn.unwrap_or_else(|| count_text(total, shown)));
        let mut cr = count_rect();
        let _ = DrawTextW(
            hdc,
            &mut cnt,
            &mut cr,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        if self.collapsed {
            // 收起态：只剩顶栏（搜索框 / 计数 / 三颗按钮照旧可用）。
            return;
        }

        // ── 分类页签 ──
        let tab_w = (PANEL_W - 2 * GAP) / TABS.len() as i32;
        SelectObject(hdc, HGDIOBJ(self.font_sm.0));
        for (i, (label, kind)) in TABS.iter().enumerate() {
            let mut r = RECT {
                left: GAP + i as i32 * tab_w,
                top: TAB_Y,
                right: GAP + (i as i32 + 1) * tab_w,
                bottom: TAB_Y + TAB_H,
            };
            let active = *kind == self.tab;
            FillRect(
                hdc,
                &r,
                if active {
                    self.sel_brush
                } else {
                    self.tab_brush
                },
            );
            let c = if active { C_TAB_ON_TEXT } else { C_TAB_TEXT };
            SetTextColor(hdc, RGB(c.0, c.1, c.2));
            let mut t = text16(label);
            let _ = DrawTextW(hdc, &mut t, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }

        // ── 记录列表 ──
        // ★ 读刷新漏斗算好的缓存（#2）：draw 本身 &self，不能重算；面板可见前
        // refresh_panel 必已跑过，缓存必在（兑底空表）。
        let fallback: Vec<usize> = Vec::new();
        let vis: &Vec<usize> = self.vis_cache.as_ref().map(|c| &c.2).unwrap_or(&fallback);
        let rows = visible_rows();
        // 裁剪区带出滚动条那一列（它在列表右外侧，但属于同一条）。
        IntersectClipRect(hdc, GAP, LIST_TOP, PANEL_W - GAP, PANEL_H - GAP);

        for ri in 0..rows {
            let vi = self.scroll + ri as usize;
            if vi >= vis.len() {
                break;
            }
            let gi = vis[vi];
            let e = &self.entries[gi];
            let top = LIST_TOP + ri * ITEM_H;
            let row = RECT {
                left: GAP,
                top,
                right: list_right(),
                bottom: top + ROW_H,
            };
            let is_sel = self.selected == vi;
            let is_hov = self.hover == Some(gi);
            FillRect(
                hdc,
                &row,
                if is_sel {
                    self.sel_brush
                } else if is_hov {
                    self.hover_brush
                } else {
                    self.row_brush
                },
            );
            // 图标格：图片**直接画缩略图**（比任何矢量图标都直白，缩略图本来就在内存里），
            // 其余类型画矢量图标（见 [`draw_kind_icon`]）。
            let ix = row.left + 4;
            let iy = row.top + (ROW_H - ICON_W) / 2;
            let folder = entry_is_folder(e);
            // ★ 只看"这条有没有可用的缩略图"，不用 `Kind::Image` 当门：单个图片文件
            // 补做的预览挂在 `Kind::File` 下，按 kind 判的话它永远显示不出来。
            // ★ 先看**图标位图**（≤24px，入场时预缩好，性能）：每帧只读 ~2.3KB；
            // 没有才退回 ≤720px 缩略图的老路（读 ~1.5MB/行/帧，拖动时就是 CPU 大头）。
            let drew_thumb = match self.thumb_icons.get(&e.id) {
                Some(icon) if icon.w > 0 && icon.h > 0 => {
                    // 图标位图已经是适配过格子的尺寸（downscale_to_icon 双边适配），
                    // 居中贴上即可。
                    draw_shot_to(
                        hdc,
                        ix + (ICON_W - icon.w) / 2,
                        iy + (ICON_W - icon.h) / 2,
                        icon.w,
                        icon.h,
                        icon,
                    );
                    true
                }
                _ => match self.thumbs.get(&e.id) {
                    Some(shot) if shot.w > 0 && shot.h > 0 => {
                        // 等比缩进格子（短边留白），绝不拉伸变形。
                        let sc = (ICON_W as f32 / shot.w as f32).min(ICON_W as f32 / shot.h as f32);
                        let dw = ((shot.w as f32 * sc) as i32).clamp(1, ICON_W);
                        let dh = ((shot.h as f32 * sc) as i32).clamp(1, ICON_W);
                        draw_shot_to(
                            hdc,
                            ix + (ICON_W - dw) / 2,
                            iy + (ICON_W - dh) / 2,
                            dw,
                            dh,
                            shot,
                        );
                        true
                    }
                    _ => false,
                },
            };
            if !drew_thumb {
                draw_kind_icon(
                    hdc,
                    ix,
                    iy,
                    e.kind,
                    folder,
                    kind_color(e.kind, folder),
                    row_bg(is_sel, is_hov),
                );
            }
            // 右侧三颗动作按钮（自右往左：★ 收藏 / 🗑 删除 / ↑ 复制置顶）
            let act_y = row.top + (ROW_H - ACT_W) / 2;
            let mut star = RECT {
                left: row.right - GAP - ACT_W,
                top: act_y,
                right: row.right - GAP,
                bottom: act_y + ACT_W,
            };
            let mut trash = RECT {
                left: star.left - GAP - ACT_W,
                top: act_y,
                right: star.left - GAP,
                bottom: act_y + ACT_W,
            };
            let recopy = RECT {
                left: trash.left - GAP - ACT_W,
                top: act_y,
                right: trash.left - GAP,
                bottom: act_y + ACT_W,
            };
            let text_r = recopy.left - 4;
            let text_l = row.left + 4 + ICON_W + 4;
            // 第一行：时间 · 体积（小字）
            SelectObject(hdc, HGDIOBJ(self.font_sm.0));
            SetTextColor(hdc, RGB(C_TEXT_DIM.0, C_TEXT_DIM.1, C_TEXT_DIM.2));
            let mut m = text16(&meta_line(e));
            let mut r1 = RECT {
                left: text_l,
                top: row.top + 2,
                right: text_r,
                bottom: row.top + 22,
            };
            let _ = DrawTextW(
                hdc,
                &mut m,
                &mut r1,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            // 第二行：内容 / 文件名（★ 就两行，没有"N 字符"那第三行）
            // ★ 源文件不在原处：文件名转暖橙——第一行（meta）已说明原因，这里只换色不加字，
            // 行高与布局一概不动。
            SelectObject(hdc, HGDIOBJ(self.font.0));
            if e.missing {
                SetTextColor(hdc, RGB(C_WARN_TEXT.0, C_WARN_TEXT.1, C_WARN_TEXT.2));
            } else {
                SetTextColor(hdc, RGB(C_TEXT.0, C_TEXT.1, C_TEXT.2));
            }
            let mut c = text16(&content_line(e));
            let mut r2 = RECT {
                left: text_l,
                top: row.top + 22,
                right: text_r,
                bottom: row.top + 44,
            };
            let _ = DrawTextW(
                hdc,
                &mut c,
                &mut r2,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            // 删除 🗑 / 收藏 ★ / 复制置顶 📌
            // ★ 用户两点：① 图标太淡看不清 → C_ACT 加深；② 悬停要有底纹。
            // 底纹 = 命中按钮先铺一层 `btn_hover_brush`（与顶栏按钮同一档混色）。
            // ③ 置顶就是**向上箭头**（用户要的图形），但要抗锯齿：手绘 GDI `Polygon`
            // 零抗锯齿（用户报"全是锯齿"），字体字形在 17px 上又太细。最终方案是
            // 4×4 超采样自绘箭头，见 [`draw_arrow_up`]。
            let hover_act = self.hover_act.filter(|(g, _)| *g == gi).map(|(_, a)| a);
            if hover_act == Some(0) {
                FillRect(hdc, &recopy, self.btn_hover_brush);
            }
            if hover_act == Some(1) {
                FillRect(hdc, &trash, self.btn_hover_brush);
            }
            if hover_act == Some(2) {
                FillRect(hdc, &star, self.btn_hover_brush);
            }
            SelectObject(hdc, HGDIOBJ(self.sym_font.0));
            SetTextColor(hdc, RGB(C_ACT.0, C_ACT.1, C_ACT.2));
            let mut tl = text16("\u{1F5D1}");
            let _ = DrawTextW(
                hdc,
                &mut tl,
                &mut trash,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            // ★ 复制置顶 = **向上箭头**（用户点名要的图形）。底色必须按"这颗按钮此刻
            // 有没有被悬停"取：悬停时铺的是 `btn_hover_brush` 那一档，箭头边缘要按
            // **那一档**混，否则会看到一圈错色描边。
            let bg = if hover_act == Some(0) {
                mix(C_BG, C_TEXT, BTN_HOVER_MIX)
            } else if is_sel {
                C_SEL
            } else if is_hov {
                C_HOVER
            } else {
                C_ROW
            };
            draw_arrow_up(hdc, recopy, C_ACT, bg);
            let sc = if e.fav { C_STAR } else { C_STAR_OFF };
            SetTextColor(hdc, RGB(sc.0, sc.1, sc.2));
            let mut sl = text16("★");
            let _ = DrawTextW(
                hdc,
                &mut sl,
                &mut star,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        // ── 垂直滚动条 ──
        let t = scroll_track();
        FillRect(hdc, &t, self.track_brush);
        let (ty, th) = scroll_thumb(vis.len(), rows as usize, self.scroll);
        let thumb = RECT {
            left: t.left,
            top: ty,
            right: t.right,
            bottom: ty + th,
        };
        FillRect(
            hdc,
            &thumb,
            if self.scroll_drag.is_some() {
                self.thumb_drag_brush
            } else {
                self.thumb_brush
            },
        );
    }

    pub(crate) unsafe fn draw_preview(&self, hwnd: HWND) {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let _ = SelectObject(hdc, self.font.into());
        let mut bg = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        GetClientRect(hwnd, &mut bg);
        FillRect(hdc, &bg, self.bg_brush);
        // 边框
        let pen = CreatePen(PS_SOLID, 1, RGB(C_LINE.0, C_LINE.1, C_LINE.2));
        let old = SelectObject(hdc, pen.into());
        Rectangle(hdc, 0, 0, bg.right - 1, bg.bottom - 1);
        SelectObject(hdc, old);
        let _ = DeleteObject(pen.into());

        let e = match &self.preview_entry {
            Some(e) => e,
            None => {
                EndPaint(hwnd, &ps);
                return;
            }
        };
        match e.kind {
            Kind::Image => {
                if let Some(shot) = &self.preview_shot {
                    draw_shot_to(hdc, 0, 0, bg.right, bg.bottom, shot);
                }
            }
            Kind::File => {
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, RGB(C_TEXT.0, C_TEXT.1, C_TEXT.2));
                for (i, f) in e.files.iter().take(8).enumerate() {
                    let mut r = RECT {
                        left: 10,
                        top: 8 + i as i32 * 22,
                        right: bg.right - 10,
                        bottom: 8 + i as i32 * 22 + 20,
                    };
                    DrawTextW(
                        hdc,
                        &mut text16(f),
                        &mut r,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
            }
            _ => {
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, RGB(C_TEXT.0, C_TEXT.1, C_TEXT.2));
                let lines: Vec<&str> = e.text.lines().take(9).collect();
                let joined = lines.join("\n");
                let mut r = RECT {
                    left: 10,
                    top: 8,
                    right: bg.right - 10,
                    bottom: bg.bottom - 8,
                };
                DrawTextW(
                    hdc,
                    &mut text16(&joined),
                    &mut r,
                    DT_LEFT | DT_TOP | DT_WORDBREAK | DT_END_ELLIPSIS,
                );
            }
        }
        EndPaint(hwnd, &ps);
    }
}
