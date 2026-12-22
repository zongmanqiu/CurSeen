//! 游戏道具精灵与状态机：武器（P2）+ 钩锁（P3）。
//!
//! 素材：`assets/Keyboard/weapons/default.png`（DDNet 客户端数据，32×16 逻辑格；随包
//! 1024×512 = 32px/格，自定义高清/异形像素图集按同一网格归一，不按固定 32px 硬切）。
//! 格位逐条对照 `ddnet-master/datasrc/content.py:355-385`；网格整除/归一口径对齐原版
//! `graphics_threaded.cpp::CheckImageDivisibility`（32×16）与 `skins.cpp` 的 canonical
//! 32px/格：渲染比例由逻辑格跨度决定，不能随 PNG 分辨率或源像素宽高比漂移。
//!
//! 官方渲染口径锚点（写代码时的对照，不自创数值）：
//! - 武器 quad = 官方 `m_VisualSize` **对角线**装箱（96/64/92 分武器，不是统一 64；
//! `players.cpp:1094-1100`，见 `Weapon::visual_size`）；
//! - 握武器手 = 20×20 单位（`players.cpp:1103-1108`）；
//! - 枪口 = 武器位 + Direction×MuzzleOffsetX，alpha `mix(2,0,t)`（`players.cpp:810-842`）；
//! **gun / shotgun 才有 muzzle**（官方 `m_NumSpriteMuzzles`）；
//! - 钩头 64 单位（2:1 纹理）、链条每 **24 单位**一节、旋转 = `angle(Dir)+π`、
//! 从钩头向人铺（`players.cpp:515-556`）；钩住时手沿钩向偏 `(20,0)`（`:562`）。
//!
//! 桌宠适配（偏离处均在此注明）：攻击/钩锁只在站立（Idle）时抽中触发；
//! 武器朝向用**水平** Dir（官方 Direction 是二维瞄准向量 = 鼠标位置
//! `m_Controls.m_aMousePos`，可带 y；桌宠取水平分量是拍板的桌宠化——不能拿
//! "朝键盘"的斜下方向当武器朝向，
//! 否则枪会从身体下方伸出来像叼着）；锤子挥击走官方 `hammer_swing` attach 轨道
//! （见 `ANIM_HAMMER_SWING`），不是自创缓动。

use std::cell::OnceCell;
use std::path::Path;
use std::rc::Rc;

use super::tee::AnimTrack;
use super::RgbaBitmap;

/// 武器种类（顺序 = 官方 WEAPON_ 枚举的子集，ninja 的特效体系不在桌宠范围）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Weapon {
    Hammer,
    Gun,
    Shotgun,
    Grenade,
    Laser,
    /// 官方第六把 `WEAPON_NINJA`（手里剑）；渲染是独立分支，不是枪械管线。
    Ninja,
}

impl Weapon {
    /// 下一把武器（切枪动作/默认循环共用）：锤→枪→散弹→榴弹→激光→手里剑→锤。
    pub(super) fn next(self) -> Self {
        match self {
            Weapon::Hammer => Weapon::Gun,
            Weapon::Gun => Weapon::Shotgun,
            Weapon::Shotgun => Weapon::Grenade,
            Weapon::Grenade => Weapon::Laser,
            Weapon::Laser => Weapon::Ninja,
            Weapon::Ninja => Weapon::Hammer,
        }
    }

    /// (格位 x, y, w, h)（content.py:357-385）。锤 4×3 / 枪 4×2 / 散弹 8×2 /
    /// 榴弹 7×2 / 激光 7×3。
    const CELLS: [(Weapon, u32, u32, u32, u32); 6] = [
        (Weapon::Hammer, 2, 1, 4, 3),
        (Weapon::Gun, 2, 4, 4, 2),
        (Weapon::Shotgun, 2, 6, 8, 2),
        (Weapon::Grenade, 2, 8, 7, 2),
        (Weapon::Laser, 2, 12, 7, 3),
        (Weapon::Ninja, 2, 10, 8, 2),
    ];

    /// 枪口三连帧（仅 gun / shotgun，官方 m_NumSpriteMuzzles）。None = 无枪口。
    fn muzzle_cells(self) -> Option<[(u32, u32, u32, u32); 3]> {
        match self {
            Weapon::Gun => Some([(8, 4, 4, 2), (12, 4, 4, 2), (16, 4, 4, 2)]),
            Weapon::Shotgun => Some([(12, 6, 4, 2), (16, 6, 4, 2), (20, 6, 4, 2)]),
            // 官方 ninja 的 hadoken 三帧（content.py:376-378）。
            Weapon::Ninja => Some([(25, 0, 7, 4), (25, 4, 7, 4), (25, 8, 7, 4)]),
            _ => None,
        }
    }

    /// 官方 `m_VisualSize`（content.py:596-650）：quad 的**对角线长**，精灵按
    /// `w/hypot(w,h) : h/hypot(w,h)` 等比装箱（players.cpp:1096-1101 +
    /// graphics_threaded_sprites.cpp:57-63）。不是精灵高度，更不是统一常数。
    pub(super) fn visual_size(self) -> f32 {
        match self {
            Weapon::Hammer | Weapon::Shotgun | Weapon::Grenade => 96.0,
            Weapon::Gun => 64.0,
            Weapon::Laser => 92.0,
            Weapon::Ninja => 96.0,
        }
    }

    /// 官方 `offsetx/offsety`（content.py:596-650）：相对 tee `Position`（脚底中心）
    /// 的武器中心偏移，游戏单位。枪类沿 Direction 走 Offsetx，y 再加 Offsety。
    pub(super) fn offsets(self) -> (f32, f32) {
        match self {
            Weapon::Hammer => (4.0, -20.0),
            Weapon::Gun => (32.0, 4.0),
            Weapon::Shotgun | Weapon::Grenade | Weapon::Laser => (24.0, -2.0),
            Weapon::Ninja => (0.0, 0.0),
        }
    }

    /// 官方 RenderHand 参数 `(AngleOffset, PostRotOffset)`（players.cpp:846-848）。
    /// None = 该武器没有握手（hammer 与 laser 官方不画手）。
    pub(super) fn hand_pose(self) -> Option<(f32, (f32, f32))> {
        const PI: f32 = std::f32::consts::PI;
        match self {
            Weapon::Gun => Some((-3.0 * PI / 4.0, (-15.0, 4.0))),
            Weapon::Shotgun => Some((-PI / 2.0, (-5.0, 4.0))),
            Weapon::Grenade => Some((-PI / 2.0, (-4.0, 7.0))),
            Weapon::Hammer | Weapon::Laser | Weapon::Ninja => None,
        }
    }

    /// 枪口/特效的起始时刻（ms，相对攻击起手）。
    ///
    /// 官方 `AttackTicksPassed = AttackTime × GameTickSpeed`，而 `AttackTime` 从
    /// `m_AttackTick`（按下攻击的那一 tick）起算——**枪口在起手帧就出现**，不是
    /// 等到挥击/抬手之后；`LastAttackTime` 才是驱动 hammer/ninja attach 轨道的平滑量。
    /// 旧实现给 gun/shotgun 填 200 ms，等于把枪口推迟到后坐结束之后，与官方不符。
    /// ninja 的 hadoken 同样是起手即出（`AttackTime <= 1/6 s`）。
    pub(super) fn fire_at(self) -> f64 {
        match self {
            // 锤子没有枪口精灵；保留"挥击落点"的语义值，绘制处不使用。
            Weapon::Hammer => 260.0,
            _ => 0.0,
        }
    }

    /// 官方 `muzzleoffsetx/muzzleoffsety`（content.py:612-630，游戏单位）：
    /// 枪口相对**武器中心**，沿 Dir 走 offsetx；垂直方向朝上 `muzzleoffsety`。
    /// 只有 gun/shotgun 有枪口精灵（grenade/laser 官方无）。
    ///
    /// 注：content.py 里的 `50 + 8.8752` / `70 + 13.3128` 是"枪口图比精灵大 32 px，
    /// 折半补偿"的写法，直接用和值。
    pub(super) fn muzzle_offsets(self) -> Option<(f32, f32)> {
        match self {
            Weapon::Gun => Some((58.8752, 6.0)),
            Weapon::Shotgun => Some((83.3128, 6.0)),
            // 官方 ninja hadoken：Position − HadokenDir×40（不使用 y 偏移）。
            Weapon::Ninja => Some((40.0, 0.0)),
            _ => None,
        }
    }
}

/// 官方枪口 quad 尺寸（players.cpp:1133/1148）：`GetSpriteScaleImpl(96,64)` 写死，
/// `SWidth = VisualSize*ScaleX*4/3`、`SHeight = VisualSize*ScaleY`，gun ≈ 71.00×35.50。
/// 不是正方形，也**不是**按 muzzle 精灵自己的格数算（精灵恰好也是 2:1）。
pub(super) fn muzzle_quad_size(visual_size: f32) -> (f32, f32) {
    let f = 96.0f32.hypot(64.0);
    (
        visual_size * (96.0 / f) * (4.0 / 3.0),
        visual_size * (64.0 / f),
    )
}

/// 官方 ninja hadoken quad（players.cpp:1145）：按精灵自身尺寸取 scale，
/// `160×ScaleX` × `160×ScaleY`，精灵 7×4 格 = 224×128 px（content.py:376-378）。
pub(super) fn ninja_muzzle_quad_size() -> (f32, f32) {
    let f = 224.0f32.hypot(128.0);
    (160.0 * 224.0 / f, 160.0 * 128.0 / f)
}

/// 官方 `muzzleduration`（content.py:101 默认 5 tick）换算成 ms：5 tick @ 50 Hz。
/// 这是枪口的**显示窗口**：`AlphaMuzzle = mix(2,0,t)`（players.cpp:814）只作显隐
/// 门槛（t<1 才 >0），绘制颜色是块首的 `(1,1,1,Alpha)`——窗口内满 alpha 直显、
/// 到点直接消失，没有淡出（曾误把 mix 当绘制 alpha 做了渐隐）。
pub(super) const MUZZLE_MS: f64 = 100.0;

/// 官方 hadoken 的显示窗口：`AttackTime <= 1.0f / 6.0f`（players.cpp:749）。
/// 与枪口不同，它不按 `muzzleduration` 淡出，而是整段保持满 alpha。
pub(super) const NINJA_HADOKEN_MS: f64 = 1000.0 / 6.0;

/// 官方枪械后坐时间轴：`AttackTicksPassed / 5`（players.cpp:787）→ 5 tick = 100 ms。
pub(super) const RECOIL_MS: f64 = 100.0;

/// 官方后坐位移上限（players.cpp:789 `- Direction * Recoil * 10.0f`，游戏单位）。
pub(super) const RECOIL_U: f32 = 10.0;

/// 官方锤子挥击的 attach 轨道（content.py:579-585 `hammer_swing`），单位**转数**。
///
/// ```text
/// t=0.0 → -0.10 t=0.3 → +0.25 t=0.4 → +0.30 t=0.5 → +0.25 t=1.0 → -0.10
/// ```
///
/// 时间轴由 `LastAttackTime * HammerAnimationTimeScale(5.0)` clamp 到 [0,1] 驱动
/// （players.cpp:677-679），即整段挥击在 1/5 秒 = **200 ms** 内完成。
/// 姿态值 -0.10 转正是常态锤角 `-90° ∓ 36°`（-126° / -54°）的来源。
pub(super) const ANIM_HAMMER_SWING: AnimTrack = AnimTrack {
    frames: &[
        (0.0, 0.0, 0.0, -0.10),
        (0.3, 0.0, 0.0, 0.25),
        (0.4, 0.0, 0.0, 0.30),
        (0.5, 0.0, 0.0, 0.25),
        (1.0, 0.0, 0.0, -0.10),
    ],
};

/// `hammer_swing` 的官方时长（ms）。
pub(super) const HAMMER_SWING_MS: f64 = 200.0;

/// 官方 ninja 挥击 attach 轨道（content.py:587-593 `ninja_swing`），单位转数。
/// 官方用 `LastAttackTime * 2.0`（players.cpp:679）驱动 → 整段 500 ms。
pub(super) const ANIM_NINJA_SWING: AnimTrack = AnimTrack {
    frames: &[
        (0.00, 0.0, 0.0, -0.25),
        (0.10, 0.0, 0.0, -0.05),
        (0.15, 0.0, 0.0, 0.35),
        (0.42, 0.0, 0.0, 0.40),
        (0.50, 0.0, 0.0, 0.35),
        (1.00, 0.0, 0.0, -0.25),
    ],
};

/// `ninja_swing` 的官方时长（ms）。
pub(super) const NINJA_SWING_MS: f64 = 500.0;

/// 常驻武器轮换周期（ms）。桌宠按时间槽把 6 种武器都亮一遍。
pub(super) const WEAPON_ROTATE_MS: u64 = 15_000;

/// 按时间槽轮换常驻武器：锤 → 枪 → 散弹 → 榴弹炮 → 激光 → 手里剑，6 种循环。
pub(super) fn auto_weapon(now_ms: f64) -> Weapon {
    match (now_ms.max(0.0) as u64 / WEAPON_ROTATE_MS) % 6 {
        0 => Weapon::Hammer,
        1 => Weapon::Gun,
        2 => Weapon::Shotgun,
        3 => Weapon::Grenade,
        4 => Weapon::Laser,
        _ => Weapon::Ninja,
    }
}

/// 按名字取武器（JSON `actions[].weapon`）。未知名字返回 None，回落常驻武器。
pub(super) fn weapon_from_name(name: &str) -> Option<Weapon> {
    match name {
        "hammer" => Some(Weapon::Hammer),
        "gun" => Some(Weapon::Gun),
        "shotgun" => Some(Weapon::Shotgun),
        "grenade" => Some(Weapon::Grenade),
        "laser" => Some(Weapon::Laser),
        "ninja" => Some(Weapon::Ninja),
        _ => None,
    }
}

/// 一次武器攻击的状态（Copy，取用时直接拷贝）。
#[derive(Clone, Copy, Debug)]
pub(super) struct AttackState {
    pub weapon: Weapon,
    pub start: f64,
    /// 枪口帧（官方每 tick 随机三选一；桌宠按"每次攻击固定一帧"近似）。
    pub muzzle_frame: usize,
}

/// 攻击总时长（ms）。含抬手—开火—收武器三段。
pub(super) const ATTACK_MS: f64 = 620.0;
/// 攻击结束后到允许自动轮换武器的"后摇缓冲"（ms）：让开火/后坐/挥击的收尾
/// 完整播完、不要攻击一停就瞬间切成下一把（用户实测"榴弹炮后摇没结束就变激光枪"）。
pub(super) const WEAPON_ROT_LOCK_TAIL_MS: f64 = 700.0;
/// 忍者突进（官方 `CCharacter::HandleNinja`：`m_Vel = ActivationDir × m_Velocity`，
/// `MoveTime=200ms`）。桌宠按人物尺度折成约 120px：600px/s × 200ms。
pub(super) const NINJA_DASH_MS: f64 = 200.0;
pub(super) const NINJA_DASH_SPEED: f64 = 600.0;
/// 突进期间按 Run 步态推进（步幅周期沿用 run_period 口径附近的 55px）。
pub(super) const NINJA_DASH_PERIOD: f64 = 55.0;

/// 钩锁动画状态。
#[derive(Clone, Copy, Debug)]
pub(super) struct HookState {
    pub start: f64,
    /// 钩点（场景坐标，窗口上缘）。
    pub target: (f32, f32),
}

/// 钩锁三段时长：发射 → 悬挂摆动 → 收回。
pub(super) const HOOK_FLY_MS: f64 = 320.0;
pub(super) const HOOK_HANG_MS: f64 = 930.0;
pub(super) const HOOK_RETRACT_MS: f64 = 350.0;
pub(super) const HOOK_TOTAL_MS: f64 = HOOK_FLY_MS + HOOK_HANG_MS + HOOK_RETRACT_MS;
/// 摆荡幅度上限（场景 px）：实际幅度取"起钩时身体到钩点的水平距离"
/// （`start_hook` 固定 130px，终点 = 距离 × 1.55 ≈ 200px，越过钩点到另一侧），
/// 这里只兜底防止别的皮肤/触发路径给出过远钩点。
pub(super) const HOOK_SWING_MAX_AMP: f32 = 180.0;

/// 链条每 24 单位一节（players.cpp:552）。
pub(super) const CHAIN_SPACING_U: f32 = 24.0;
/// 链节绘制宽度在官方 24 上多 4 单位：链环拼缝处有暗描边+透明边，缩放后
/// 会连成明显的暗带。离屏探针实测 1 单位几乎看不出变化，4 单位才把暗缝压窄
/// 且链环形状不变形（亮像素覆盖 +4%）；官方 quad 常量 CHAIN_W_U 仍保留 24。
pub(super) const CHAIN_OVERLAP_U: f32 = 4.0;
/// 钩头与链节的 quad（players.cpp:1111-1114 `QuadContainerAddSprite(-12,-8,24,16)`）。
/// 官方是 **24×16 游戏单位**，不是精灵像素尺寸（hook_head 2×1 格 = 64×32 px）。
pub(super) const HOOK_HEAD_W_U: f32 = 24.0;
pub(super) const HOOK_HEAD_H_U: f32 = 16.0;
pub(super) const CHAIN_W_U: f32 = 24.0;
pub(super) const CHAIN_H_U: f32 = 16.0;
/// 钩住时手沿钩向的偏移（官方 RenderHand PostRotOffset (20,0)）。
pub(super) const HAND_REACH_U: f32 = 20.0;

/// game.png 切好的全部道具精灵（武器 body + muzzle + 钩头/链）。
pub(super) struct GameSheet {
    bodies: Vec<Rc<RgbaBitmap>>,
    muzzles: Vec<Option<[Rc<RgbaBitmap>; 3]>>,
    hook_head: Rc<RgbaBitmap>,
    hook_chain: Rc<RgbaBitmap>,
    /// 左向武器需要的垂直翻转体：按需第一次使用时烘好并缓存。
    /// 以前每帧 `flip_v()` 一次；平面视角改走源图旋转后，翻转体也应保持稳定指针，
    /// 才能命中 `runtime/render` 的预缩放缓存（E2）。
    flipped_bodies: Vec<OnceCell<Rc<RgbaBitmap>>>,
}

impl GameSheet {
    /// 从 game.png 切图。缺失/损坏返回 None（道具静默关闭）。
    pub(super) fn load(path: &Path) -> Option<GameSheet> {
        Self::from_bitmap(super::load_file(path).ok()?)
    }

    /// 纯位图入口（先按原版规则归一到 32×16 合法网格，再切图并缩到 canonical
    /// 32px/逻辑格）。这样自定义 2048×1024 等高清图只是提高取样精度，不会改变
    /// 各武器/枪口/钩锁的相对比例；非方像素图集也被拉回逻辑格的形状，与原版一致。
    fn from_bitmap(raw: Rc<RgbaBitmap>) -> Option<GameSheet> {
        let raw = super::modular::normalize_atlas_grid(raw, 32, 16)?;
        let cell_w = raw.w / 32;
        let cell_h = raw.h / 16;
        let cut = |gx: u32, gy: u32, gw: u32, gh: u32| -> Option<RgbaBitmap> {
            let piece = raw.crop(
                (gx * cell_w) as i32,
                (gy * cell_h) as i32,
                (gw * cell_w) as i32,
                (gh * cell_h) as i32,
            )?;
            super::modular::resize_box(&piece, gw * 32, gh * 32)
        };
        let fallback = RgbaBitmap::new(1, 1, vec![0; 4])?;
        let mut bodies = Vec::new();
        let mut muzzles = Vec::new();
        for &(w, gx, gy, gw, gh) in &Weapon::CELLS {
            bodies.push(Rc::new(
                cut(gx, gy, gw, gh).unwrap_or_else(|| fallback.clone()),
            ));
            muzzles.push(w.muzzle_cells().map(|cells| {
                cells.map(|(mx, my, mw, mh)| {
                    Rc::new(cut(mx, my, mw, mh).unwrap_or_else(|| fallback.clone()))
                })
            }));
        }
        // hook_chain (2,0,1×1) / hook_head (3,0,2×1)（content.py:373-374）。
        let hook_chain = Rc::new(cut(2, 0, 1, 1).unwrap_or_else(|| fallback.clone()));
        let hook_head = Rc::new(cut(3, 0, 2, 1).unwrap_or_else(|| fallback.clone()));
        let flipped_bodies = (0..bodies.len()).map(|_| OnceCell::new()).collect();
        Some(GameSheet {
            bodies,
            muzzles,
            hook_head,
            hook_chain,
            flipped_bodies,
        })
    }

    pub(super) fn body(&self, w: Weapon) -> &Rc<RgbaBitmap> {
        &self.bodies[w as usize]
    }

    /// 左向武器的垂直翻转原图（官方 `QuadsSetSubset(0,1,1,0)` 口径）。
    /// 懒生成：右向/不使用该武器时不多占一份图集内存。
    pub(super) fn body_flipped(&self, w: Weapon) -> &Rc<RgbaBitmap> {
        self.flipped_bodies[w as usize]
            .get_or_init(|| Rc::new(self.bodies[w as usize].flip_v()))
    }

    /// 枪口帧（无 muzzle 的武器返回 None）。
    pub(super) fn muzzle(&self, w: Weapon, frame: usize) -> Option<&Rc<RgbaBitmap>> {
        self.muzzles[w as usize]
            .as_ref()
            .and_then(|m| m.get(frame % 3))
    }

    pub(super) fn head(&self) -> &Rc<RgbaBitmap> {
        &self.hook_head
    }

    pub(super) fn chain(&self) -> &Rc<RgbaBitmap> {
        &self.hook_chain
    }

    /// 本图集持有的位图像素字节（内存归因用，见 `runtime::mem_stats`）。
    pub(super) fn bytes(&self) -> usize {
        let mut n = self.bodies.iter().map(|b| b.rgba.len()).sum::<usize>();
        n += self
            .flipped_bodies
            .iter()
            .filter_map(|b| b.get())
            .map(|b| b.rgba.len())
            .sum::<usize>();
        n += self
            .muzzles
            .iter()
            .flatten()
            .flatten()
            .map(|m| m.rgba.len())
            .sum::<usize>();
        n + self.hook_head.rgba.len() + self.hook_chain.rgba.len()
    }
}

/// ease-out（发射段减速）。
pub(super) fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造按逻辑格着色的合成图集：R=列号、G=行号、A=255。切错格子会立刻被断言发现。
    fn synthetic_atlas(w: u32, h: u32, cols: u32, rows: u32) -> RgbaBitmap {
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        for y in 0..h {
            let row = (y as u64 * rows as u64 / h as u64) as u8;
            for x in 0..w {
                let col = (x as u64 * cols as u64 / w as u64) as u8;
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[col, row, 77, 255]);
            }
        }
        RgbaBitmap::new(w, h, rgba).expect("合成图集尺寸合法")
    }

    fn assert_grid_pixels(bmp: &RgbaBitmap, gx: u32, gy: u32, label: &str) {
        for y in 0..bmp.h {
            for x in 0..bmp.w {
                let i = ((y * bmp.w + x) * 4) as usize;
                let want = [(gx + x / 32) as u8, (gy + y / 32) as u8, 77, 255];
                assert_eq!(&bmp.rgba[i..i + 4], &want, "{label} 像素({x},{y})取自错误格");
            }
        }
    }

    #[test]
    fn hd_custom_weapon_atlas_uses_logical_grid_not_fixed_32px() {
        // 2048×1024 是官方 game.png 的 2× 高清同构规格：每逻辑格 64px。旧实现固定按
        // 32px 切，会从左上角错切出别的格子，画面自然像被拉伸/裁坏。
        let sheet = GameSheet::from_bitmap(Rc::new(synthetic_atlas(2048, 1024, 32, 16)))
            .expect("合法高清武器图集应能加载");
        for &(weapon, gx, gy, gw, gh) in &Weapon::CELLS {
            let body = sheet.body(weapon);
            assert_eq!(
                (body.w, body.h),
                (gw * 32, gh * 32),
                "{weapon:?} 必须归一到 canonical 32px/逻辑格"
            );
            assert_grid_pixels(body, gx, gy, &format!("{weapon:?} body"));
        }
        let gun_muzzle = sheet.muzzle(Weapon::Gun, 0).expect("gun 应有枪口");
        assert_eq!((gun_muzzle.w, gun_muzzle.h), (128, 64));
        assert_grid_pixels(gun_muzzle, 8, 4, "gun muzzle0");
        assert_eq!((sheet.head().w, sheet.head().h), (64, 32));
        assert_grid_pixels(sheet.head(), 3, 0, "hook head");
        assert_eq!((sheet.chain().w, sheet.chain().h), (32, 32));
        assert_grid_pixels(sheet.chain(), 2, 0, "hook chain");
    }

    #[test]
    fn non_square_pixel_custom_atlas_keeps_official_sprite_aspect() {
        // 1024×1024 虽不是 2:1，但能被 32×16 网格整除；原版按归一化 UV 拉伸到逻辑
        // 格宽高。我们切完也必须回到 canonical 形状（如枪 128×64 = 2:1），不能按源
        // 像素变成正方体。这正对应“自定义 PNG 比例失衡”的另一种形态。
        let sheet = GameSheet::from_bitmap(Rc::new(synthetic_atlas(1024, 1024, 32, 16)))
            .expect("矩形像素格图集应能加载");
        for &(weapon, gx, gy, gw, gh) in &Weapon::CELLS {
            let body = sheet.body(weapon);
            assert_eq!(
                (body.w, body.h),
                (gw * 32, gh * 32),
                "{weapon:?} 应保持原版逻辑宽高比，不随源像素格变形"
            );
            assert_grid_pixels(body, gx, gy, &format!("{weapon:?} body"));
        }
    }
}
