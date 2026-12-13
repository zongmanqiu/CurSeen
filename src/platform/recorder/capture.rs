//! `Session`：一次 DXGI Desktop Duplication 采集会话——建设备与复制对象、按节拍抓帧、
//! 选框裁剪、光标合成、BGRA 回读。MP4 与 GIF 两条通路共用它。

use std::time::Instant;

use windows::core::Interface;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::core::gif_enc::{self};
use crate::platform::capture_share;

// 兄弟子模块同属 recorder 命名空间，glob 互引（未用不告警）。
use super::util::*;
use super::*;

// ─────────────────────────── 采集会话（MP4 / GIF 共用） ───────────────────────────

impl Session {
    pub(super) unsafe fn open(opts: &RecOptions) -> std::result::Result<Self, String> {
        // ── 1. 顶层枚举：Factory → 选定（适配器, 显示器） ──
        // ★ 先跨全部适配器挑目标屏，再把 D3D 设备建在那块屏所属的卡上：
        // 混合显卡上选副屏时不会找不到显示器或录错屏。指定适配器时 DriverType
        // 必须是 UNKNOWN。
        let factory: IDXGIFactory1 = CreateDXGIFactory1::<IDXGIFactory1>()
            .map_err(|e| format!("创建 DXGI Factory 失败: {e}"))?;
        let cursor = current_cursor_pos();
        let (adapter, target) = pick_output(&factory, opts.area, cursor, opts.crop)?;
        let adapter_hw: IDXGIAdapter =
            adapter.cast().map_err(|e| format!("适配器转型失败: {e}"))?;

        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let levels = [
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_10_0,
        ];
        // windows crate 0.62：首参直接收 `&IDXGIAdapter`（无需手动转 IUnknown）。
        D3D11CreateDevice(
            Some(&adapter_hw),
            D3D_DRIVER_TYPE_UNKNOWN,
            windows::Win32::Foundation::HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(|e| format!("创建 D3D11 设备失败: {e}"))?;
        let device = device.ok_or_else(|| "创建 D3D11 设备失败（无返回）".to_string())?;
        let context = context.ok_or_else(|| "创建 D3D11 上下文失败".to_string())?;

        // ★ 这里**不建** D3D 设备管理器了：采集侧不碰 MF，管理器归编码线程（见
        // `create_d3d_and_mgr`，编码线程用它绑自己的那台设备）。

        // ── 2. 建 Desktop Duplication ──
        let output_desc = target
            .GetDesc()
            .map_err(|e| format!("取显示器描述失败: {e}"))?;
        let output1: IDXGIOutput1 = target
            .cast()
            .map_err(|e| format!("取 IDXGIOutput1 失败: {e}"))?;
        let mut dupl: Option<IDXGIOutputDuplication> = None;
        duplicate_with_retry(&output1, &device, &mut dupl)?;
        let dupl = dupl.ok_or_else(|| "建立桌面复制失败".to_string())?;
        let desc = dupl.GetDesc();
        // ★ HDR 屏（高级色输出）下桌面复制给
        // 的是 R16G16B16A16_FLOAT，而整条管线（纹理/转换器/编码器）固定 BGRA，
        // `CopyResource` 跨格式直接失败 → 整段录制中止。一期方案**不硬扛**：
        // 帧格式不是 BGRA 就明确拒绝并提示用户关 HDR，绝不静默产出坏文件。
        // （二期=按帧格式建纹理 + D2D HDR→SDR 色调映射，另行立项。）
        if desc.ModeDesc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(format!(
                "该显示器输出格式为 {:?}（通常因为开了 HDR）。本工具暂不支持 HDR 输出，请先在系统显示设置中关闭 HDR 再录制",
                desc.ModeDesc.Format
            ));
        }
        let full_w = desc.ModeDesc.Width.max(2);
        let full_h = desc.ModeDesc.Height.max(2);
        // ── 2b. 选框 → 相对这块显示器左上角的裁剪矩形 ──
        //
        // ★ 必须**夹进这块显示器**：选框拖到跨屏时，超出部分在这块屏上没有像素可拷，
        // `CopySubresourceRegion` 会直接失败。取交集而不是报错——"跨屏那半没录上"
        // 比"整段录不出来"好解释得多。
        //
        // ★ 夹完退化成 0（选框整块落在另一块屏上）→ 退回整屏：宁可多录也别产出 0 字节。
        let dc = output_desc.DesktopCoordinates;
        let (crop, src_w, src_h) = match opts.crop {
            Some(c) => {
                // 用 i64 求真实交集：损坏/程序化传入的 i32 极值不能在 debug 构建里
                // 溢出，也不能在 release 回绕后选出错误的 GPU copy box。
                let l = i64::from(dc.left);
                let t = i64::from(dc.top);
                let r = l + i64::from(full_w);
                let b = t + i64::from(full_h);
                let cx0 = i64::from(c.x);
                let cy0 = i64::from(c.y);
                let cx1 = cx0.saturating_add(i64::from(c.w.max(0)));
                let cy1 = cy0.saturating_add(i64::from(c.h.max(0)));
                let x0 = (cx0.max(l).min(r) - l) as i32;
                let y0 = (cy0.max(t).min(b) - t) as i32;
                let x1 = (cx1.max(l).min(r) - l) as i32;
                let y1 = (cy1.max(t).min(b) - t) as i32;
                if x1 - x0 < 2 || y1 - y0 < 2 {
                    (None, full_w, full_h)
                } else {
                    (
                        Some((x0 as u32, y0 as u32)),
                        (x1 - x0) as u32,
                        (y1 - y0) as u32,
                    )
                }
            }
            None => (None, full_w, full_h),
        };
        let (out_w, out_h) = output_size(src_w, src_h, opts.max_long_edge);

        // ── 3. 采集纹理 ──
        // 保留 GDI_COMPATIBLE 标志；实际 GDI 只写 clean/work，不写这张活跃纹理。
        let acq = create_texture(
            &device,
            src_w,
            src_h,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
            D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32,
        )?;

        // ★ 首帧兜底（实测踩过）：DXGI 只在"屏幕有变化"时才给帧。用户按下录屏后如果一动
        // 不动地看一段静态内容，到他动第一下之前一帧都收不到，产物会是个 0 字节的空文件。
        // 所以先用 GDI 抓一张铺进采集纹理当初始内容。
        //
        // ★ 裁了就抓**裁剪后那块**（`origin` 已含裁剪偏移）：抓整屏再裁也一样，但 GDI
        // 白抓了框外的像素，而首帧兜底是在 UI 线程之外抢时间做的。
        let have_frame = prime_with_gdi(
            &context,
            &acq,
            &windows::Win32::Foundation::RECT {
                left: dc.left + crop.map(|(x, _)| x as i32).unwrap_or(0),
                top: dc.top + crop.map(|(_, y)| y as i32).unwrap_or(0),
                right: dc.left + crop.map(|(x, _)| x as i32).unwrap_or(0) + src_w as i32,
                bottom: dc.top + crop.map(|(_, y)| y as i32).unwrap_or(0) + src_h as i32,
            },
            src_w,
            src_h,
        );
        // ★ 首帧兜底失败（极少：奇数宽显示器、或 GDI 抓取瞬时失败）→ 把采集纹理清成黑底，
        // 仍按节奏出帧。绝不走「一直没变化就没首帧 → 整段录不出」的老路：DXGI 只在屏幕
        // 真变化时给帧，若首帧没兜住、且用户录的是静态内容，每一 tick 都会因为没画面被
        // 跳过，最后帧数远少于 tick 数、实际帧率对不上设定（实测 10 设 → 约 6 成片）。
        if !have_frame {
            clear_acq_black(&device, &context, &acq);
        }

        // ── 3b. clean / work 双纹理（光标闪烁修复）──
        // clean：无光标底图；work：GDI 合成目标。见字段注释。
        // ★★ clean 也必须带 GDI_COMPATIBLE（补）：放大镜/画中画面板的
        // 合成（composite_pip_frames→blit_pip_frame）就画在 clean 上，走
        // IDXGISurface1::GetDC —— 该调用要求目标纹理带此标志，缺了每帧报
        // DXGI_ERROR_INVALID_CALL（日志 1654 次 "pip blit 失败"），面板从此
        // 录不进视频。show_cursor=false 时 read_tex 读的正是 clean，只给
        // work 加标志覆盖不了这条分支。
        let clean = create_texture(
            &device,
            src_w,
            src_h,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
            D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32,
        )?;
        let work = create_texture(
            &device,
            src_w,
            src_h,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
            D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32,
        )?;
        // 首帧兜底内容同步进 clean（此后 fresh 帧会持续覆盖它）。
        context.CopyResource(&clean, &acq);

        let s = Self {
            device,
            context,
            output1,
            dupl,
            acq,
            src_w,
            src_h,
            crop,
            out_w,
            out_h,
            origin: POINT {
                // ★ 裁了就把裁剪偏移加进来：`draw_cursor` 用「光标屏幕坐标 − origin」定位，
                // 而纹理现在是**裁剪后**的画面，原点就是选框左上角。
                x: dc.left + crop.map(|(x, _)| x as i32).unwrap_or(0),
                y: dc.top + crop.map(|(_, y)| y as i32).unwrap_or(0),
            },
            show_cursor: opts.show_cursor,
            clean,
            work,
            t_acquire_us: 0,
            t_copy_us: 0,
            t_cursor_us: 0,
        };
        // 录制会话存活期间打开面板发布通道（GIF 与 MP4 共用此处，见 `capture_share`）。
        capture_share::set_enabled(true);
        Ok(s)
    }

    /// 回读该读哪张：显示光标时是 `work`（带光标合成），否则 `clean`（底图，
    /// 已含面板合成）。**不再是 `acq`** —— 那是桌面复制的活跃纹理，GDI 不碰它。
    pub(super) fn read_tex(&self) -> ID3D11Texture2D {
        if self.show_cursor {
            self.work.clone()
        } else {
            self.clean.clone()
        }
    }

    /// 取一帧。返回"这次是否真的拿到了新帧"。
    ///
    /// 无论有没有新帧，`acq` 里都是可用的当前画面（见类型注释）。
    pub(super) unsafe fn pump(&mut self, timeout_ms: u32) -> std::result::Result<bool, String> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res: Option<IDXGIResource> = None;
        let t_acq = Instant::now();
        let acquired = self.dupl.AcquireNextFrame(timeout_ms, &mut info, &mut res);
        self.t_acquire_us = t_acq.elapsed().as_micros() as u64;
        // 拷贝单独计时：`AcquireNextFrame` 里也包含"等桌面变化"的超时，
        // 混在一起就分不清"等帧"和"搬像素"各占多少。
        let t_copy = Instant::now();
        // ★ 「Acquire 成功 ⇒ 必须 ReleaseFrame」与
        // 后续取纹理/拷贝是否成功**无关**（OBS `d3d11-duplicator.cpp:285-293` 同款
        // 防御：转型失败也还帧，只是这帧不产出）。旧代码在 `cast()` 失败时 `?`
        // 早退、已取到的帧没还；`res` 为 None 时也不还 —— 后者是"一旦发生就
        // 永久卡死"的形状（DXGI 契约：不还帧，下一次 Acquire 一直阻塞）。
        let acquired_ok = acquired.is_ok();
        // ★ 桌面复制攒了多帧（>1）说明取帧间隔里屏幕变了多次，我们只取最后一帧
        // （=最新画面，实时录屏语义）。记一笔 debug，排查"画面跳变"时有迹可循。
        if acquired_ok && info.AccumulatedFrames > 1 {
            log::debug!("桌面复制攒帧 {} 张，取最后一帧", info.AccumulatedFrames);
        }
        let fresh = match acquired {
            Ok(()) => {
                if let Some(r) = res.as_ref() {
                    match r.cast::<ID3D11Texture2D>() {
                        Ok(src) => {
                            let dst: ID3D11Resource =
                                self.acq.cast().map_err(|e| format!("纹理转型失败: {e}"))?;
                            let from: ID3D11Resource =
                                src.cast().map_err(|e| format!("纹理转型失败: {e}"))?;
                            match self.crop {
                                // 整屏：整资源拷贝（老路径）。
                                None => self.context.CopyResource(Some(&dst), Some(&from)),
                                // ★ 选框：只搬框内那块。源盒用**源纹理**坐标系（整块显示器），
                                // 目标落在 (0,0)，于是 `acq` 天生就是裁完的画面 —— 下游的缩放、
                                // 光标合成、封装器一行都不用知道"裁剪"这件事。
                                Some((cx, cy)) => self.context.CopySubresourceRegion(
                                    Some(&dst),
                                    0,
                                    0,
                                    0,
                                    0,
                                    Some(&from),
                                    0,
                                    Some(&D3D11_BOX {
                                        left: cx,
                                        top: cy,
                                        front: 0,
                                        right: cx + self.src_w,
                                        bottom: cy + self.src_h,
                                        back: 1,
                                    }),
                                ),
                            }
                            true
                        }
                        // 帧转型失败：还帧 + 这帧当没有，录制继续（不因单帧异常中止）。
                        Err(e) => {
                            log::warn!("帧转纹理失败，本帧跳过: {e}");
                            false
                        }
                    }
                } else {
                    false
                }
            }
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => false,
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                // 显示器重排 / 显卡驱动重置 / 分辨率变化会让 duplication 失效：重建即可。
                // 重建不了就体面收尾——已经写进文件的那部分仍在盘上。
                log::warn!("桌面复制失效，尝试重建");
                let mut new_dup: Option<IDXGIOutputDuplication> = None;
                duplicate_with_retry(&self.output1, &self.device, &mut new_dup)?;
                match new_dup {
                    Some(d) => self.dupl = d,
                    None => return Err("桌面复制失效且无法重建".to_string()),
                }
                false
            }
            Err(e) => return Err(format!("AcquireNextFrame 失败: {e:?}")),
        };
        self.t_copy_us = t_copy.elapsed().as_micros() as u64;
        if acquired_ok {
            // ★ 只看「Acquire 是否成功」，与 fresh 无关（超时那次没有帧可放，
            // 放了会返回 DXGI_INVALID_CALL，下一次 Acquire 直接卡死）。
            let _ = self.dupl.ReleaseFrame();
            if fresh {
                // 新桌面画面（不含光标）拷进 clean 底图。之后的 GDI 合成全部只碰
                // clean / work，与桌面复制的活跃纹理再无瓜葛。
                unsafe { self.context.CopyResource(&self.clean, &self.acq) };
            }
        }
        // ★ 放大镜面板合成（见 `capture_share` 模块头）：面板窗对捕获系统级排除
        // （防套娃），视频里这块画面由管线自己贴——面板窗发布最新位图到共享槽，
        // 这里取来贴进**底图**。贴在光标**之前**：屏幕上光标悬在放大窗上方，
        // 视频里保持同一层序。超时帧也照贴（面板 30FPS 自更新，不等桌面变化）。
        // ★ 同为 GDI 通道，必须画在自己的纹理上（闪烁修复，同 draw_cursor）。
        composite_pip_frames(&self.clean, self.origin, self.src_w, self.src_h);
        if self.show_cursor {
            // ★ 每帧从 clean 底图拷到 work 再画光标：GDI 绝不直接写 acq。
            // （旧实现 GDI 直写 acq，桌面持续更新时 ~1/3 帧光标丢失——
            // 实测 TIM 里 I-beam 闪烁 93/272 帧。）
            unsafe { self.context.CopyResource(&self.work, &self.clean) };
            // 失败不致命：少个光标也比整段录不出来好。
            let t_cur = Instant::now();
            let _ = draw_cursor(&self.work, self.origin);
            self.t_cursor_us = t_cur.elapsed().as_micros() as u64;
        } else {
            self.t_cursor_us = 0;
        }
        Ok(fresh)
    }

    pub(super) fn out_size(&self) -> (u32, u32) {
        (self.out_w, self.out_h)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // 录制会话结束（含任何错误路径的提前 return）：关掉面板发布通道并清空
        // 槽，别让过期面板画面留到下一次录制（见 `capture_share::set_enabled`）。
        capture_share::set_enabled(false);
    }
}

/// 输出尺寸决策：`max_long_edge == 0` 表示"原始分辨率"（只把奇数边向下取偶）。
///
/// H264 与 GIF 都要求偶数边长；纯函数，于是没有 GPU 也能钉住"720p 档产出 1280×720"。
pub(super) fn output_size(src_w: u32, src_h: u32, max_long_edge: u32) -> (u32, u32) {
    if max_long_edge == 0 {
        (src_w & !1, src_h & !1)
    } else {
        gif_enc::fit_within(src_w, src_h, max_long_edge)
    }
}
