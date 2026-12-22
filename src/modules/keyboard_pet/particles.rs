//! DDNet 粒子系统（对齐 `datasrc/content.py:288-322` + `effects.cpp`）。
//!
//! 图集：`particles.png` 8×8 格、每格 64px（512×512）。格位逐条照 content.py：
//! slice(0,0) / ball(1,0) / splat(2..4,0) / smoke(0,1) / shell(0,2,2×2) /
//! expl(0,4,4×4) / airjump(2,2,2×2) / hit(4,1,2×2)。
//! 粒子与皮肤、武器、表情图集一样按 id 独立替换，动作触发只发请求、不读图集名。

use std::path::Path;
use std::rc::Rc;

use crate::core::image::RgbaBitmap;

use super::foot_bake::rotate_scaled_bitmap;
use super::paint::Painter;

/// 官方粒子精灵。顺序固定，存进 `Particle::sprite` 的 usize。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Sprite {
    Slice,
    Ball,
    Smoke,
    Expl,
    AirJump,
    Hit,
}

impl Sprite {
    /// (gx, gy, gw, gh)：SpriteSet("particles", 8, 8) 的格位。
    fn cell(self) -> (u32, u32, u32, u32) {
        match self {
            Self::Slice => (0, 0, 1, 1),
            Self::Ball => (1, 0, 1, 1),
            Self::Smoke => (0, 1, 1, 1),
            Self::Expl => (0, 4, 4, 4),
            Self::AirJump => (2, 2, 2, 2),
            Self::Hit => (4, 1, 2, 2),
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Slice => 0,
            Self::Ball => 1,
            Self::Smoke => 2,
            Self::Expl => 3,
            Self::AirJump => 4,
            Self::Hit => 5,
        }
    }
}

/// 切好的粒子图集；外层 Some(None) 由调用方做负缓存。
pub(super) struct ParticleSheet {
    sprites: [Rc<RgbaBitmap>; 6],
}

impl ParticleSheet {
    /// 本图集持有的位图像素字节（内存归因用，见 `runtime::mem_stats`）。
    pub(super) fn bytes(&self) -> usize {
        self.sprites.iter().map(|b| b.rgba.len()).sum()
    }
    pub(super) fn load(path: &Path) -> Option<Self> {
        Self::from_bitmap(super::load_file(path).ok()?)
    }

    /// 对齐原版 `CheckImageDivisibility(8×8)` + 归一化 UV：自定义高清/非方像素图集先按
    /// 8×8 逻辑网格取样，再缩回 canonical 64px/格。随包 512×512 原样通过，不走重采样。
    fn from_bitmap(raw: Rc<RgbaBitmap>) -> Option<Self> {
        let raw = super::modular::normalize_atlas_grid(raw, 8, 8)?;
        let cw = raw.w / 8;
        let ch = raw.h / 8;
        let cut = |s: Sprite| -> Option<Rc<RgbaBitmap>> {
            let (gx, gy, gw, gh) = s.cell();
            let piece = raw.crop(
                gx as i32 * cw as i32,
                gy as i32 * ch as i32,
                gw as i32 * cw as i32,
                gh as i32 * ch as i32,
            )?;
            super::modular::resize_box(&piece, gw * 64, gh * 64).map(Rc::new)
        };
        Some(Self {
            sprites: [
                cut(Sprite::Slice)?,
                cut(Sprite::Ball)?,
                cut(Sprite::Smoke)?,
                cut(Sprite::Expl)?,
                cut(Sprite::AirJump)?,
                cut(Sprite::Hit)?,
            ],
        })
    }

    fn sprite(&self, s: Sprite) -> &RgbaBitmap {
        &self.sprites[s.index()]
    }
}

/// 单个粒子。量纲沿用 DDNet 的游戏单位（64 = tee BaseSize），绘制时统一乘 anim_scale。
#[derive(Clone, Copy)]
struct Particle {
    sprite: Sprite,
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    lifespan: f32,
    size0: f32,
    size1: f32,
    rot: f32,
    rotspeed: f32,
    gravity: f32,
    friction: f32,
    alpha: f32,
}

impl Particle {
    /// 对应 `CParticle::SetDefault()`（effects.cpp 各函数的公共底色）。
    fn new(sprite: Sprite, x: f32, y: f32) -> Self {
        Self {
            sprite,
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            life: 0.0,
            lifespan: 0.5,
            size0: 16.0,
            size1: 0.0,
            rot: 0.0,
            rotspeed: 0.0,
            gravity: 0.0,
            friction: 0.7,
            alpha: 1.0,
        }
    }
}

/// 事件请求：tick 阶段只记"要发什么"，draw 阶段拿到 tee 几何再换算成粒子。
#[derive(Clone, Copy)]
pub(super) enum Burst {
    /// 榴弹炮开炮：官方 `Explosion` 的 1 张 expl + 24 张 smoke（effects.cpp:341-391）。
    Grenade,
    /// 跳跃：官方 `AirJump` 的 2 张 airjump（effects.cpp:26-46）。
    Jump,
    /// 跑动脚步烟：官方 `SkidTrail` 的 smoke（effects.cpp:147-163）。
    RunSmoke,
    /// 锤子命中：`HammerHit` 的 hit（effects.cpp:394-404）。
    HammerHit,
    /// 枪口：`BulletTrail` 的 ball（effects.cpp:176-191）。
    Muzzle,
    /// 子弹本体：gun/shotgun 开火时沿瞄准方向飞出的快速小球（官方游戏内子弹是
    /// 世界实体，桌宠这里用长寿命直线粒子模拟"有子弹飞出去"）。
    Bullet,
}

/// 轻量粒子池（上限 256，溢出丢弃最老的一颗）。
pub(super) struct Particles {
    items: Vec<Particle>,
    seed: u64,
    pending: Vec<Burst>,
    /// 跑动烟节流（ms）。
    last_run_smoke_ms: f64,
    /// 摩擦计时余数（秒）：跨帧累积，每够 0.05s 才摩擦一次。沿用 DDNet
    /// `CParticles::m_FrictionFraction`（particles.cpp:77-87）——不能用每帧
    /// `floor(dt/0.05)`，否则 60fps(dt≈16.7ms) 下恒为 0、烟雾永不衰减飞满屏。
    friction_fraction: f32,
}

impl Particles {
    pub(super) fn new() -> Self {
        Self {
            items: Vec::new(),
            seed: 0x9E37_79B9_7F4A_7C15,
            pending: Vec::new(),
            last_run_smoke_ms: 0.0,
            friction_fraction: 0.0,
        }
    }

    pub(super) fn clear(&mut self) {
        self.items.clear();
        self.pending.clear();
        self.friction_fraction = 0.0;
    }

    /// 确定性伪随机（不用 rand crate，便于单测复现）。
    fn rnd(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed as f32 / u64::MAX as f32).abs()
    }

    fn symmetric(&mut self) -> f32 {
        self.rnd() * 2.0 - 1.0
    }

    fn emit(&mut self, p: Particle) {
        if self.items.len() >= 256 {
            self.items.remove(0);
        }
        self.items.push(p);
    }

    pub(super) fn push_request(&mut self, burst: Burst) {
        if self.pending.len() < 64 {
            self.pending.push(burst);
        }
    }

    /// 跑动烟节流：返回是否本帧真的请求了（避免每帧几十颗烟）。
    pub(super) fn run_smoke(&mut self, now_ms: f64, gap_ms: f64) -> bool {
        if now_ms - self.last_run_smoke_ms < gap_ms.max(1.0) {
            return false;
        }
        self.last_run_smoke_ms = now_ms;
        self.push_request(Burst::RunSmoke);
        true
    }

    /// 在 draw 阶段把请求展开成具体粒子。x/y = tee Pos（脚底中心，画布 px），
    /// scale = 当前 BaseSize/64，dir = ±1 朝向。
    pub(super) fn flush(&mut self, x: f32, y: f32, scale: f32, dir: f32) {
        let reqs = std::mem::take(&mut self.pending);
        for burst in reqs {
            match burst {
                Burst::Grenade => {
                    let mut p = Particle::new(Sprite::Expl, x + dir * 24.0 * scale, y - 2.0 * scale);
                    p.lifespan = 0.4;
                    // DDNet 官方 150 单位；桌宠 BaseSize 更小，按用户此前口径
                    // "特效相对人物太大"收在 96，观感仍是同一张 expl 精灵。
                    p.size0 = 96.0 * scale;
                    p.rot = self.rnd();
                    self.emit(p);
                    for _ in 0..24 {
                        let mut s = Particle::new(
                            Sprite::Smoke,
                            x + dir * 24.0 * scale,
                            y - 2.0 * scale,
                        );
                        let ang = self.rnd() * std::f32::consts::TAU;
                        let spd = (1.0 + self.rnd() * 0.2) * 1000.0 * scale;
                        s.vx = ang.cos() * spd;
                        s.vy = ang.sin() * spd;
                        s.lifespan = 0.5 + self.rnd() * 0.4;
                        s.size0 = (20.0 + self.rnd() * 8.0) * scale;
                        s.gravity = -800.0 * scale;
                        s.friction = 0.4;
                        s.alpha = 0.5 + self.rnd() * 0.25;
                        self.emit(s);
                    }
                }
                Burst::Jump => {
                    for side in [-1.0f32, 1.0] {
                        let mut p = Particle::new(
                            Sprite::AirJump,
                            x + side * 6.0 * scale,
                            y + 16.0 * scale,
                        );
                        p.vy = -200.0 * scale;
                        p.lifespan = 0.5;
                        p.size0 = 48.0 * scale;
                        p.rot = self.rnd();
                        p.rotspeed = std::f32::consts::TAU;
                        p.gravity = 500.0 * scale;
                        p.friction = 0.7;
                        self.emit(p);
                    }
                }
                Burst::RunSmoke => {
                    let mut p = Particle::new(
                        Sprite::Smoke,
                        x - dir * 6.0 * scale,
                        y + 12.0 * scale,
                    );
                    p.vx = -dir * 100.0 * scale + self.symmetric() * 50.0 * scale;
                    p.vy = -50.0 * scale + self.symmetric() * 50.0 * scale;
                    p.lifespan = 0.5 + self.rnd() * 0.5;
                    p.size0 = (24.0 + self.rnd() * 12.0) * scale;
                    p.gravity = -self.rnd() * 500.0 * scale;
                    p.friction = 0.7;
                    p.alpha = 0.75;
                    self.emit(p);
                }
                Burst::HammerHit => {
                    let mut p = Particle::new(Sprite::Hit, x + dir * 24.0 * scale, y - 2.0 * scale);
                    p.lifespan = 0.3;
                    p.size0 = 120.0 * scale;
                    p.rot = self.rnd();
                    self.emit(p);
                }
                Burst::Muzzle => {
                    let mut p = Particle::new(Sprite::Ball, x + dir * 58.0 * scale, y + 4.0 * scale);
                    p.lifespan = 0.25 + self.rnd() * 0.25;
                    p.size0 = 8.0 * scale;
                    p.friction = 0.7;
                    self.emit(p);
                }
                Burst::Bullet => {
                    // 直线快飞的小球：无重力无摩擦，寿命内基本匀速，看着像一发子弹。
                    // ★ 轻量弹道光尾（2026-12-12）：头部 + 2 颗后置的小/暗尾迹，同速
                    // 飞行保持固定间距 → 一条彗尾，不引入弹丸实体/碰撞（桌宠无世界）。
                    let head_x = x + dir * 70.0 * scale;
                    for i in 0..3u32 {
                        let mut p = Particle::new(Sprite::Ball, head_x - dir * (i as f32) * 9.0 * scale, y + 2.0 * scale);
                        p.vx = dir * 1400.0 * scale;
                        p.lifespan = 0.3;
                        p.size0 = (12.0 - i as f32 * 3.0) * scale;
                        p.friction = 1.0;
                        p.alpha = 1.0 - i as f32 * 0.3;
                        self.emit(p);
                    }
                }
            }
        }
    }

    /// 官方 `Update`（particles.cpp:72-112）：重力 + 每累计 0.05s 一次摩擦。
    /// 摩擦用跨帧累积的 `friction_fraction` 记账（DDNet m_FrictionFraction），
    /// 不能用每帧 floor(dt/0.05)——那样 60fps 下恒 0，烟雾不衰减飞满整屏。
    pub(super) fn update(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        // 累积摩擦时间，每够 0.05s 记一次；>2s 的异常值兜底清零（官方同款）。
        self.friction_fraction += dt;
        if self.friction_fraction > 2.0 {
            self.friction_fraction = 0.0;
        }
        let mut friction_count = 0u32;
        while self.friction_fraction > 0.05 {
            friction_count += 1;
            self.friction_fraction -= 0.05;
        }
        self.items.retain_mut(|p| {
            p.vy += p.gravity * dt;
            for _ in 0..friction_count {
                p.vx *= p.friction;
                p.vy *= p.friction;
            }
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.life += dt;
            p.rot += dt * p.rotspeed;
            p.life < p.lifespan
        });
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.items.len()
    }

    /// 待展开请求数（单测钉"事件 → 请求"的解耦链路）。
    #[cfg(test)]
    pub(super) fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// 画在人物/武器之后。alpha 按生命周期线性淡出（官方粒子默认行为）。
    pub(super) fn draw(&self, p: &mut Painter, sheet: &ParticleSheet) {
        for pt in &self.items {
            let t = (pt.life / pt.lifespan).clamp(0.0, 1.0);
            let size = pt.size0 + (pt.size1 - pt.size0) * t;
            if size < 0.5 {
                continue;
            }
            let (bmp, rw, rh) = rotate_scaled_bitmap(sheet.sprite(pt.sprite), pt.rot, size, size);
            let bmp = Rc::new(bmp);
            p.image_live(
                &bmp,
                crate::core::geometry::Rect::new(pt.x - rw / 2.0, pt.y - rh / 2.0, rw, rh),
                pt.alpha * (1.0 - t),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particles_spawn_update_and_expire() {
        let mut ps = Particles::new();
        ps.push_request(Burst::Jump);
        ps.flush(100.0, 200.0, 1.0, 1.0);
        assert_eq!(ps.len(), 2, "AirJump 官方是两颗");
        ps.update(0.1);
        assert_eq!(ps.len(), 2, "0.1s 内还没死");
        ps.update(0.5);
        assert!(ps.items.is_empty(), "寿命到了必须收掉");
    }

    #[test]
    fn grenade_burst_matches_official_counts() {
        let mut ps = Particles::new();
        ps.push_request(Burst::Grenade);
        ps.flush(0.0, 0.0, 1.0, 1.0);
        assert_eq!(ps.len(), 25, "1 张 expl + 24 张 smoke（effects.cpp:341-391）");
    }

    #[test]
    fn run_smoke_throttled() {
        let mut ps = Particles::new();
        assert!(ps.run_smoke(1000.0, 120.0));
        assert!(!ps.run_smoke(1050.0, 120.0));
        assert!(ps.run_smoke(1130.0, 120.0));
    }

    /// ★ 摩擦跨帧累积（2026-12-12 用户实测"榴弹粒子飞满整屏"）：60fps(dt≈16.7ms)
    /// 下烟雾速度应按 0.4 每 0.05s 快速衰减，不能每帧 floor(dt/0.05)=0 永不衰减。
    #[test]
    fn smoke_friction_accumulates_across_frames_at_60fps() {
        let mut ps = Particles::new();
        ps.push_request(Burst::Grenade);
        ps.flush(0.0, 0.0, 1.0, 1.0);
        // 找一颗 smoke 的初速。
        let initial = ps
            .items
            .iter()
            .find(|p| p.sprite == Sprite::Smoke)
            .map(|p| p.vx.hypot(p.vy))
            .expect("应有 smoke 粒子");
        assert!(initial > 0.0);
        // 以 60fps 推进 18 帧（0.3s）：约 6 次摩擦，0.4^6≈0.004，速度应骤降。
        for _ in 0..18 {
            ps.update(1.0 / 60.0);
        }
        let after = ps
            .items
            .iter()
            .filter(|p| p.sprite == Sprite::Smoke)
            .map(|p| p.vx.hypot(p.vy))
            .fold(f32::MIN, f32::max);
        assert!(
            after < initial * 0.3,
            "60fps 下烟雾应明显衰减：初速 {initial:.0} → {after:.0}"
        );
    }

    /// 高清及非方像素的自定义 particles.png：必须按 8×8 逻辑网格切、归一到 canonical
    /// 64px/格；旧实现取 min(w,h)/8 方形格，矩形源图会切错位并被拉歪。
    #[test]
    fn custom_particle_atlas_uses_eight_by_eight_logical_grid() {
        let (w, h) = (2048u32, 1024u32);
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[(x / 256) as u8, (y / 128) as u8, 55, 255]);
            }
        }
        let sheet = ParticleSheet::from_bitmap(Rc::new(
            RgbaBitmap::new(w, h, rgba).expect("合成粒子图集尺寸合法"),
        ))
        .expect("高清、异形像素格的粒子图集应加载");
        for s in [Sprite::Slice, Sprite::Ball, Sprite::Smoke, Sprite::Expl, Sprite::AirJump, Sprite::Hit] {
            let (gx, gy, gw, gh) = s.cell();
            let bmp = sheet.sprite(s);
            assert_eq!((bmp.w, bmp.h), (gw * 64, gh * 64), "{s:?} 应归一到 64px/逻辑格");
            for y in 0..bmp.h {
                for x in 0..bmp.w {
                    let i = ((y * bmp.w + x) * 4) as usize;
                    assert_eq!(
                        &bmp.rgba[i..i + 4],
                        &[(gx + x / 64) as u8, (gy + y / 64) as u8, 55, 255],
                        "{s:?} 像素({x},{y})取自错误格"
                    );
                }
            }
        }
    }
}

    #[test]
    fn bullet_burst_flies_along_dir() {
        let mut ps = Particles::new();
        ps.push_request(Burst::Bullet);
        ps.flush(0.0, 0.0, 1.0, -1.0); // scale=1, dir=-1 面左开火
        assert_eq!(ps.len(), 3, "一发子弹 = 头部 + 2 颗光尾");
        let items = &ps.items;
        assert!(items[0].vx < 0.0, "子弹应沿瞄准方向（左）飞：{}", items[0].vx);
        // 尾迹在头部后方（面左时 x 更大）且更小更暗。
        assert!(items[1].x > items[0].x, "尾迹应落在头部后方");
        assert!(items[1].size0 < items[0].size0, "尾迹应比头部小");
    }
