//! 数学工具：clamp、lerp、缓动、确定性 RNG。

pub fn clamp_f(v: f32, lo: f32, hi: f32) -> f32 {
    v.clamp(lo, hi)
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

pub fn ease_out_quad(t: f32) -> f32 {
    t * (2.0 - t)
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let t1 = t - 1.0;
    t1 * t1 * t1 + 1.0
}

pub fn ease_in_out_sine(t: f32) -> f32 {
    -((std::f32::consts::PI * t).cos() - 1.0) / 2.0
}

/// 确定性 RNG（xorshift64*）。粒子随机用它，保证同种子同结果。
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        // xorshift64* 不接受 0 种子
        Self(if seed == 0 { 1 } else { seed })
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545F4914F6CDD1D)
    }

    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / ((1u64 << 24) as f32)
    }

    pub fn range_f32(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }

    /// `[lo, hi)` 内的随机整数；`lo >= hi` 时返回 `lo`（空区间兜底，不 panic）。
    ///
    /// ★ 区间跨度用 `i64` 算：`hi - lo` 在 `i32::MIN..=i32::MAX` 这类极端入参会溢出
    ///   （debug 直接 panic、release 回绕），而这是暴露给脚本的 API 家族，不许 panic。
    pub fn range_i32(&mut self, lo: i32, hi: i32) -> i32 {
        if lo >= hi {
            return lo;
        }
        let span = (hi as i64 - lo as i64) as f64;
        (lo as i64 + (self.next_f32() as f64 * span) as i64) as i32
    }

    /// 单位圆上的随机方向。
    pub fn unit_vec(&mut self) -> (f32, f32) {
        let a = self.next_f32() * std::f32::consts::TAU;
        (a.cos(), a.sin())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_deterministic() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    /// 空区间的兜底与极宽区间不得 panic（`hi - lo` 用 i32 会溢出）。
    #[test]
    fn range_i32_handles_empty_and_wide_ranges() {
        let mut rng = Rng::new(7);
        assert_eq!(rng.range_i32(5, 5), 5);
        assert_eq!(rng.range_i32(9, 3), 9);
        for _ in 0..100 {
            let v = rng.range_i32(i32::MIN, i32::MAX);
            assert!((i32::MIN..i32::MAX).contains(&v));
        }
    }

    #[test]
    fn rng_range() {
        let mut rng = Rng::new(1);
        for _ in 0..1000 {
            let v = rng.range_f32(2.0, 5.0);
            assert!((2.0..5.0).contains(&v));
        }
    }
}
