//! 游戏官方表情精灵（emoticons）。
//!
//! 素材：`assets/Keyboard/emotes/default.png`（DDNet 客户端数据，512×512，4×4 格）。
//! 格位与名字逐条对照 `ddnet-master/datasrc/content.py:410-425`，行优先：
//! row0: oop / exclamation / hearts / drop；row1: dotdot / music / sorry / ghost；
//! row2: sushi / splattee / deviltee / zomg；row3: zzz / wtf / eyes / question。
//!
//! 渲染参数照抄 `players.cpp:908-936`（官方口径，不自创缓动）：
//! - 周期 2 秒（`2 × GameTickSpeed`，tick=50/s）；
//! - 前 **0.1 秒**（`GameTickSpeed / 10` = 5 tick）高度从 0 线性长到 1（底部锚定向上长出）；
//! - 末 **0.2 秒**（`GameTickSpeed / 5` = 10 tick）alpha 线性淡出；
//! - 前 **0.2 秒**摆动 `π/6 × sin(2π × since/0.2s)`；
//! - 满尺寸 64 游戏单位（= BaseSize，桌宠里按 `anim_scale` 换算成 base 大小）。
//!
//! ⚠️ 曾把 `GameTickSpeed / 10` 当成 0.5 秒、`/5` 当成 0.4/0.8 秒（实际 50/10=5 tick=0.1s、
//! 50/5=10 tick=0.2s），气泡长出和淡出都比官方慢 2~5 倍。
//!
//! 垂直位置：中心 = `Position.y - 23 - 32·h`，配合高度 `64·h` 可得**底部固定在 -23**，
//! 即"从头顶往上长"而不是整体上移。
//!
//! 引擎 `DrawCmd::Image` 支持旋转（补丁 101）：平面视角下摆动走
//! `Canvas::draw_image_rotated`，内容矩形先设为"宽 64、高 64h"再按摆动角旋转，
//! 不再每帧预烘；3D 视角仍用 `rotate_scaled_bitmap` 预烘后再透视 warp。
//! 两条路径都保持"先缩放、后旋转"，**不能**先把整张 128² 精灵转进正方画布再按 h
//! 压扁——那是"先旋转再缩放"，与官方 `QuadContainerAddSprite(64, 64h)` →
//! `QuadsSetRotation` 顺序相反。

use std::path::Path;
use std::rc::Rc;

use super::RgbaBitmap;

/// 表情种类（顺序 = 图集格位行优先）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Emote {
    Oop,
    Exclamation,
    Hearts,
    Drop,
    DotDot,
    Music,
    Sorry,
    Ghost,
    Sushi,
    Splattee,
    Deviltee,
    Zomg,
    Zzz,
    Wtf,
    Eyes,
    Question,
}

impl Emote {
    /// 全部 16 枚（含名字，供切图测试对照 content.py）。
    pub(super) const ALL: [(Emote, &str, u32, u32); 16] = [
        (Emote::Oop, "oop", 0, 0),
        (Emote::Exclamation, "exclamation", 1, 0),
        (Emote::Hearts, "hearts", 2, 0),
        (Emote::Drop, "drop", 3, 0),
        (Emote::DotDot, "dotdot", 0, 1),
        (Emote::Music, "music", 1, 1),
        (Emote::Sorry, "sorry", 2, 1),
        (Emote::Ghost, "ghost", 3, 1),
        (Emote::Sushi, "sushi", 0, 2),
        (Emote::Splattee, "splattee", 1, 2),
        (Emote::Deviltee, "deviltee", 2, 2),
        (Emote::Zomg, "zomg", 3, 2),
        (Emote::Zzz, "zzz", 0, 3),
        (Emote::Wtf, "wtf", 1, 3),
        (Emote::Eyes, "eyes", 2, 3),
        (Emote::Question, "question", 3, 3),
    ];

    /// 符号对应的眼睛表情——DDNet 官方关联，逐条照抄
    /// `gamecontext.cpp:2955-2989`（`SvEmotionalTees && EyeEmoteEnabled` 时，
    /// 收到头顶 emoticons 会 `pChr->SetEmote(EmoteType, ...)`）。这是"心情符号→
    /// 表情"的唯一真源，调用方不再各自硬编码眼睛状态。
    ///
    /// - `Some(state)` = 切到该眼图（皮肤缺图时渲染端回退 normal）。
    /// - `None` = 官方映射到 `EMOTE_BLINK`，即**压扁普通眼**而非换眼图；
    ///   我们的眼睛压扁由 `eyes_closed` 管，这里返回 None 让调用方设 blink_until。
    pub(super) fn eye_state(self) -> Option<&'static str> {
        match self {
            // EXCLAMATION / GHOST / QUESTION / WTF → EMOTE_SURPRISE（:2960-2964）
            Emote::Exclamation | Emote::Ghost | Emote::Question | Emote::Wtf => Some("surprise"),
            // EYES / HEARTS / MUSIC → EMOTE_HAPPY（:2971-2974）
            Emote::Eyes | Emote::Hearts | Emote::Music => Some("happy"),
            // OOP / SORRY / SUSHI → EMOTE_PAIN（:2976-2979）
            Emote::Oop | Emote::Sorry | Emote::Sushi => Some("pain"),
            // DEVILTEE / SPLATTEE / ZOMG → EMOTE_ANGRY（:2981-2984）
            Emote::Deviltee | Emote::Splattee | Emote::Zomg => Some("angry"),
            // DOTDOT / DROP / ZZZ → EMOTE_BLINK（:2966-2969），压扁眼
            Emote::DotDot | Emote::Drop | Emote::Zzz => None,
        }
    }

    /// 按 JSON 里的名字取表情（`actions[].emote`）。未知名字静默忽略——
    /// 表情是锦上添花，写错一个词不该让整条动作失效。
    pub(super) fn from_name(name: &str) -> Option<Emote> {
        Self::ALL
            .iter()
            .find(|(_, n, _, _)| *n == name)
            .map(|(e, _, _, _)| *e)
    }
}

/// 表情周期（毫秒）。官方 = 2 × GameTickSpeed。
pub(super) const EMOTE_DURATION_MS: f64 = 2000.0;
/// 高度长出的窗口：官方 `GameTickSpeed / 10` = 5 tick = 100 ms。
pub(super) const EMOTE_POP_MS: f64 = 100.0;
/// 淡出窗口（末段）：官方 `GameTickSpeed / 5` = 10 tick = 200 ms。
pub(super) const EMOTE_FADE_MS: f64 = 200.0;
/// 摆动窗口：官方 `GameTickSpeed / 5` = 10 tick = 200 ms。
pub(super) const EMOTE_WIGGLE_MS: f64 = 200.0;
/// 头顶锚点（游戏单位，相对脚底 Pos）。
pub(super) const EMOTE_LIFT_U: f32 = 23.0;
/// 表情可见宽度 = `EMOTE_SIZE × base`（固定倍率，不再随皮肤 body_fill 变）。
///
/// 用户口径（2026-12-14）：表情大小不要随皮肤自动适配——不同皮肤的圆球占格/切割
/// 都不一样，换肤就变大小很怪。固定为老版默认皮肤 default 的 body_fill≈0.625，
/// 观感回到 2.4.0 的偏小而稳定的样子。注意游戏字面的固定 64 单位相当于倍率 1.0，
/// 反而更大，故取 0.62 而非照抄字面。
pub(super) const EMOTE_SIZE: f32 = 0.62;

/// 整张表情图集切好的 16 枚精灵。
pub(super) struct EmoteSheet {
    bits: Vec<Rc<RgbaBitmap>>,
}

impl EmoteSheet {
    /// 从图集 PNG 切出全部表情。图集缺失/损坏返回 None（调用方静默跳过表情）。
    pub(super) fn load(path: &Path) -> Option<EmoteSheet> {
        Self::from_bitmap(super::load_file(path).ok()?)
    }

    /// 与 DDNet `CheckImageDivisibility(4×4)` 同口径：任意合法分辨率按 4×4 逻辑网格
    /// 取样为 16 枚精灵；绘制处固定映射到 `64×64·h` 的逻辑 quad，源 PNG 是高清或非方形
    /// 像素格都不会改变官方表情的比例。
    fn from_bitmap(raw: Rc<RgbaBitmap>) -> Option<EmoteSheet> {
        let raw = super::modular::normalize_atlas_grid(raw, 4, 4)?;
        let cw = raw.w / 4;
        let ch = raw.h / 4;
        let mut bits = Vec::with_capacity(16);
        for &(_, _, gx, gy) in &Emote::ALL {
            // 单格裁切失败时兜底 1×1 透明图：一枚坏格不拖垮整张图集（渲染处按透明图处理）。
            let fallback = RgbaBitmap::new(1, 1, vec![0; 4])?;
            let cropped = raw
                .crop((gx * cw) as i32, (gy * ch) as i32, cw as i32, ch as i32)
                .unwrap_or(fallback);
            bits.push(Rc::new(cropped));
        }
        Some(EmoteSheet { bits })
    }

    pub(super) fn sprite(&self, e: Emote) -> Rc<RgbaBitmap> {
        let idx = Emote::ALL.iter().position(|(k, ..)| *k == e).unwrap_or(0);
        Rc::clone(&self.bits[idx])
    }

    /// 本图集持有的位图像素字节（内存归因用，见 `runtime::mem_stats`）。
    pub(super) fn bytes(&self) -> usize {
        self.bits.iter().map(|b| b.rgba.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 心情符号 → 眼睛表情的映射逐条对齐 DDNet 官方
    /// `gamecontext.cpp:2955-2989`（SvEmotionalTees），不自创。
    #[test]
    fn eye_state_matches_official_emotional_tees() {
        // EXCLAMATION/GHOST/QUESTION/WTF → surprise
        for e in [Emote::Exclamation, Emote::Ghost, Emote::Question, Emote::Wtf] {
            assert_eq!(e.eye_state(), Some("surprise"), "{e:?}");
        }
        // EYES/HEARTS/MUSIC → happy
        for e in [Emote::Eyes, Emote::Hearts, Emote::Music] {
            assert_eq!(e.eye_state(), Some("happy"), "{e:?}");
        }
        // OOP/SORRY/SUSHI → pain
        for e in [Emote::Oop, Emote::Sorry, Emote::Sushi] {
            assert_eq!(e.eye_state(), Some("pain"), "{e:?}");
        }
        // DEVILTEE/SPLATTEE/ZOMG → angry
        for e in [Emote::Deviltee, Emote::Splattee, Emote::Zomg] {
            assert_eq!(e.eye_state(), Some("angry"), "{e:?}");
        }
        // DOTDOT/DROP/ZZZ → EMOTE_BLINK（压扁眼，非换图）→ None
        for e in [Emote::DotDot, Emote::Drop, Emote::Zzz] {
            assert_eq!(e.eye_state(), None, "{e:?}");
        }
        // 16 枚全覆盖，无遗漏。
        assert_eq!(Emote::ALL.len(), 16);
    }

    /// 自定义表情图集与官方一样按 4×4 逻辑网格取样：高清/非方像素只提高细节，
    /// 每枚表情仍由绘制端映射到固定方形逻辑 quad，不随 PNG 分辨率改变比例或错格。
    #[test]
    fn custom_emote_atlas_is_sampled_by_logical_grid() {
        let (w, h) = (2048u32, 1024u32);
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[(x / 512) as u8, (y / 256) as u8, 99, 255]);
            }
        }
        let sheet = EmoteSheet::from_bitmap(Rc::new(
            RgbaBitmap::new(w, h, rgba).expect("合成表情图集尺寸合法"),
        ))
        .expect("高清异形像素格表情图集应加载");
        for &(kind, _, gx, gy) in &Emote::ALL {
            let bmp = sheet.sprite(kind);
            assert_eq!((bmp.w, bmp.h), (512, 256), "{kind:?} 应按实际 4×4 格切出");
            for (x, y) in [(0, 0), (511, 255), (257, 128)] {
                let i = ((y * bmp.w + x) * 4) as usize;
                assert_eq!(
                    &bmp.rgba[i..i + 4],
                    &[gx as u8, gy as u8, 99, 255],
                    "{kind:?} 像素({x},{y})取自错误格"
                );
            }
        }
    }
}
