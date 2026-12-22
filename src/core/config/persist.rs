//! 配置的读写与旧值迁移：`Config::load` / `save` / `reset_to_defaults`，
//! 以及一串 `migrate_*`（旧结构 → 新结构，逐个幂等，重复启动不会叠加改写）。
//!
//! ★ 三条不变量：老配置能读（缺字段补默认、未知键忽略）、迁移只做一次、写盘失败要带路径与操作名。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::core::error::{CurSeenError, Result};

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::defaults::*;
use super::sections::*;
use super::*;

// ─── 读写逻辑 ───

impl Config {
    /// 配置目录 = **程序目录**（便携化，见 `core::paths` 的模块说明）。
    ///
    /// 配置只认这一处；`%APPDATA%` 等任何外部位置一概不读不写。
    pub fn config_dir() -> PathBuf {
        crate::core::paths::data_dir()
    }

    pub fn config_path() -> PathBuf {
        crate::core::paths::config_path()
    }

    /// `main.rs` 启动分支专用的**轻量**读取：只关心 `general.admin_launch` 一个键。
    ///
    /// 刻意不走 `Config::load()`——那套迁移/落盘有副作用，而"要不要提权"的判定
    /// 必须发生在一切副作用之前（提权路径里本进程随即退出，落了盘也是白动）。
    /// 文件不存在 / 解析失败 / 键缺失一律 `false`（= 出厂默认：普通权限启动）。
    pub fn read_admin_launch_flag() -> bool {
        let path = Self::config_path();
        let Ok(s) = fs::read_to_string(&path) else {
            return false;
        };
        serde_json::from_str::<Value>(&s)
            .ok()
            .and_then(|v| v.get("general")?.get("admin_launch")?.as_bool())
            .unwrap_or(false)
    }

    /// 悬浮标是否有实际在显示的内容（帧门判据，多开改造）。
    ///
    /// 总闸开着但**一个启用脚本都没有** = 空转，不该让覆盖层保持唤醒。
    /// （旧版单选语义下"总闸开 = 必有 hover_type"，不存在这个中间态。）
    pub fn hover_running(&self) -> bool {
        self.trail.hover_enabled && !self.trail.hover_active_list().is_empty()
    }

    /// 鼠标特效模块是否有任一功能在用。
    ///
    /// ★ 开关架构（2.0 起）：鼠标特效页四张卡片（拖尾效果/悬浮标/点击效果/点击声音）
    /// 各自标题栏的开关就是唯一开关，运行时的帧门/输入门/休眠判定一律以本判据为准。
    /// 历史上这里只看 `global.enabled_trail`，导致悬浮标等三张卡片的开关是「死开关」
    /// （开了没反应，覆盖层始终休眠）。
    /// ★★ 波纹/声音加了总开关（AND 闸），这里的贡献也要跟着乘上——
    /// 总开关关着时，即使某键 enabled=true 也不该让覆盖层保持唤醒。
    /// 唯一键盘是否可见（总开关）。
    pub fn keyboard_active(&self) -> bool {
        self.virtual_keyboard.enabled
    }

    /// 当前键盘类型是否为「键盘桌宠 - Tee」（与虚拟键盘二选一；只在键盘可见时生效）。
    pub fn pet_layer_active(&self) -> bool {
        self.virtual_keyboard.enabled && self.keyboard_pet.enabled
    }

    pub fn trail_module_active(&self) -> bool {
        self.trail_visual_active()
            // ★ 复合脚本：宿主住在 TrailModule 里，运行列表非空 = 模块
            // 有活干。漏了这条 = 其它功能全关时只开复合脚本，覆盖层 park、帧门与
            // 鼠标输入门全关（桥接线程把 MouseMove 整条丢弃）→「勾了没反应」。
            // ★★ 只按"列表非空"给的是**配置侧**的粗判据：运行期还得问一句这些脚本
            // 到底要不要覆盖层的帧（见 `runtime::frame` 的 `composite_needs_frame`）。
            || self.lua_ext.composite_running()
    }

    /// 只算**四张视觉卡片**（拖尾 / 悬浮标 / 点击效果 / 点击声音），不含复合脚本。
    ///
    /// ★ 拆分的原因（内存归因）：复合脚本里有一类是**一次性 / 开窗脚本**
    /// （如 `scripts/AI/ai_chat`，只声明 `schema()` + `run()`，不碰覆盖层）。它们进了
    /// `composite_active` 就会把 [`Self::trail_module_active`] 顶成 true —— 覆盖层
    /// 于是**整屏缓冲常驻 + 60fps 整屏重绘**（1920×1080 实测私有工作集 +8.8 MB），
    /// 而那条链路上一个像素都没画。
    ///
    /// 所以帧门 / 输入门改用「本判据 ‖ 运行期确认过"真要用帧"的复合脚本」；本函数
    /// 保留给只拿得到配置的场合（状态快照等），语义不变。
    pub fn trail_visual_active(&self) -> bool {
        self.trail.trail_enabled
            || self.hover_running()
            || (self.trail.ripple_enabled && self.trail.ripple_bindings.values().any(|b| b.enabled))
            || (self.trail.sound_enabled
                && (self.trail.sound_bindings.values().any(|s| s.enabled)
                    // 迁移尚未执行/新表为空时，旧左右字段仍可点亮；但必须服从总开关，
                    // 否则用户关掉声音后旧字段会让覆盖层永远无法休眠。
                    || (self.trail.sound_bindings.is_empty()
                        && (self.trail.sound_left_enabled
                            || self.trail.sound_right_enabled))))
    }

    /// 老配置 → 每键波纹绑定的一次性迁移：ripple_* 旧字段 → ripple_bindings。
    /// 只在 `ripple_bindings` 为空时执行（幂等，不覆盖用户已调好的参数）。
    /// 颜色归一化为 6 位 `#RRGGBB`（与面板颜色选择器写回格式一致，避免首开面板伪落盘）。
    ///
    /// 缺失的键用 [`seeded_ripple_bindings`] 里的条目补（**不是** `Default::default()`）：
    /// 出厂条目已带 `script: "disc"`，这样迁移完的配置就是面板 `apply_to` 的固定点，
    /// 第一次开面板不会因 `script: "" → "disc"` 而伪落盘。
    pub fn migrate_ripple_bindings(&mut self) {
        if !self.trail.ripple_bindings.is_empty() {
            return;
        }
        // /波纹颜色出厂统一 #FF0000，不再继承 1.0 的 ripple_*_color（黄/蓝）——
        // 脚本颜色参数由各 lua 的 schema 默认接管，此字段仅剩 Rust Ripple 兜底外观用。
        let size = self.trail.ripple_size;
        let duration = self.trail.ripple_duration;
        let mut seeded = seeded_ripple_bindings();
        let mut left = seeded.remove("left").unwrap_or_default();
        left.enabled = self.trail.ripple_left_enabled;
        left.size = size;
        left.duration = duration;
        left.color = "#FF0000".into();
        self.trail.ripple_bindings.insert("left".to_string(), left);
        let mut right = seeded.remove("right").unwrap_or_default();
        right.enabled = self.trail.ripple_right_enabled;
        right.size = size;
        right.duration = duration;
        right.color = "#FF0000".into();
        self.trail
            .ripple_bindings
            .insert("right".to_string(), right);
        // 中键/侧键：老配置无对应字段，出厂默认关闭（防误触）。
        for key in ["middle", "x1", "x2"] {
            self.trail
                .ripple_bindings
                .entry(key.to_string())
                .or_insert_with(|| seeded.remove(key).unwrap_or_default());
        }
    }

    /// ★ 一次性清洗：清空全部波纹绑定的 `script_params`（见字段注释）。
    /// 幂等靠 `ripple_params_reset` 标记：只执行一次，之后用户调参照常持久化。
    ///
    /// 返回**本次是否真的执行了重置**（`true` = 标记从 false 翻成 true，需要落盘）。
    /// 调用方（`load()`）必须把返回值 OR 进"changed"再决定 save——否则标记不落盘，
    /// 下次启动又以 flag=false 重跑一遍、把 AI 通过 MCP 写进 `config.json` 的
    /// `script_params` 反复清空（字段注释承诺的"只执行一次"就不成立）。
    pub fn reset_ripple_script_params(&mut self) -> bool {
        if self.trail.ripple_params_reset {
            return false;
        }
        for b in self.trail.ripple_bindings.values_mut() {
            b.script_params.clear();
        }
        self.trail.ripple_params_reset = true;
        true
    }

    /// 老配置 → 每键声音绑定的一次性迁移：`sound_left_*` / `sound_right_*` / 全局
    /// `sound_volume` → `sound_bindings`。
    ///
    /// 只在 `sound_bindings` 为空时执行（幂等，不覆盖用户已调好的参数）。老配置里只有
    /// 左右两键，中键 / 侧键按出厂默认补上（关闭 + 预置声音）。
    pub fn migrate_sound_bindings(&mut self) {
        if !self.trail.sound_bindings.is_empty() {
            return;
        }
        let volume = self.trail.sound_volume;
        let mut seeded = seeded_sound_bindings();
        for (key, enabled, file) in [
            (
                "left",
                self.trail.sound_left_enabled,
                &self.trail.sound_left_file,
            ),
            (
                "right",
                self.trail.sound_right_enabled,
                &self.trail.sound_right_file,
            ),
        ] {
            let entry = seeded.entry(key.to_string()).or_default();
            entry.enabled = enabled;
            entry.volume = volume;
            if !file.is_empty() {
                entry.file = file.clone();
            }
        }
        // 中键 / 侧键：老配置没有对应字段，只继承音量。
        for key in ["middle", "x1", "x2"] {
            seeded.entry(key.to_string()).or_default().volume = volume;
        }
        self.trail.sound_bindings = seeded;
    }

    /// 老配置 → 新悬浮标架构的一次性迁移：cursor_* 旧字段 → hover_enabled/hover_type/
    /// hover_params。只在 `hover_params` 为空时执行（幂等，不覆盖用户已调好的参数）。
    ///
    /// 迁移规则（对齐用户要求的三套参数）：
    /// - cursor_mode：0 → 关；1 → solid；2 → ring；3 → png（hover_enabled 同步）
    /// - solid/ring：颜色=旧颜色**含 alpha 折成 8 位 #RRGGBBAA**（修正：
    /// 现行 schema 的透明度在颜色里，独立的 opacity 参数已删除——旧迁移播种
    /// 6 位色 + opacity 键，脚本两者都不读，`hex_to_rgb` 对 6 位色取 a=255，
    /// 于是每次启动都"复活"一个不透明的 #FF0000 实心圆）
    /// - png：缩放=1.0（旧迁移写的 size 键 schema 里根本没有）、透明度沿用
    pub fn migrate_hover_settings(&mut self) {
        if !self.trail.hover_params.is_empty() {
            return;
        }
        let (opacity, color8) = match crate::core::color::Argb::parse_hex(&self.trail.cursor_color)
        {
            Some(c) => {
                let op = (c.a() as f32 / 255.0 * 100.0).round() / 100.0;
                // 8 位 #RRGGBBAA：透明度随颜色一起走，这是现行脚本的唯一透明度来源。
                (
                    op,
                    format!("#{:02X}{:02X}{:02X}{:02X}", c.r(), c.g(), c.b(), c.a()),
                )
            }
            None => (0.5, "#FF000080".to_string()),
        };
        let outer = self.trail.cursor_outer.clamp(4, 1000);
        let arc = self.trail.cursor_arc.clamp(1, 999);
        let solid = HashMap::from([
            ("diameter".to_string(), serde_json::json!(outer)),
            ("color".to_string(), serde_json::json!(color8)),
        ]);
        let ring = HashMap::from([
            ("outer".to_string(), serde_json::json!(outer)),
            ("arc".to_string(), serde_json::json!(arc)),
            ("color".to_string(), serde_json::json!(color8)),
        ]);
        let png = HashMap::from([
            ("scale".to_string(), serde_json::json!(1.0)),
            ("opacity".to_string(), serde_json::json!(opacity)),
        ]);
        self.trail.hover_params = HashMap::from([
            ("solid".to_string(), solid),
            ("ring".to_string(), ring),
            ("png".to_string(), png),
        ]);
        // ★ cursor_mode 只在**非零**（老配置真的开了悬浮标）时才接管开关与类型。
        // 新架构落盘的配置里 cursor_mode 是不再更新的遗留快照（UI 从不写它，
        // 见 ui/model/tests_more.rs 的架构注记），拿它覆盖 hover_enabled 会把用户开着的悬浮标
        // 在每次启动时静默关掉（磁盘 true → 内存 false，日志里"enabled=false"）。
        match self.trail.cursor_mode {
            3 => {
                self.trail.hover_type = "png".to_string();
                self.trail.hover_enabled = true;
            }
            2 => {
                self.trail.hover_type = "ring".to_string();
                self.trail.hover_enabled = true;
            }
            1 => {
                self.trail.hover_type = "solid".to_string();
                self.trail.hover_enabled = true;
            }
            _ => {}
        }
    }

    /// 虚拟键盘方案迁移。
    ///
    /// 1. 旧配置里方案名 `"default"`（改名前的默认方案）一律 → `"ansi_104_dark"`：该方案只是
    /// 改了配色的纯样式方案；该 id 已被 `vk_config::migrate_style` 续迁到
    /// 布局 `ansi_104` + 风格 `ansi_dual`，不再依赖内嵌兜底（注记）。
    /// 2. 只保留**当前所选方案**的一整套控件值：老配置若累积了多套（每个用过的方案都记了
    /// 一组），这里把非当前方案的键全部清掉 —— 配置只留"哪种方案 + 一整套该方案的配置"，
    /// 不出现字段爆炸（见请求 2）。落盘端 `PanelModel::apply_to` 也只会写当前方案那一个键。
    pub fn migrate_vk_layout(&mut self) {
        // 四套外来样式方案按「几何前缀_样式」规则改名（文件名即方案 id），
        // 旧配置里的旧方案名在这里迁到新名（部分新名方案的文件已退役出 assets，由 registry 的内置 legacy 承接）。
        let mut old_layout_name = None;
        if let Some(new) = match self.virtual_keyboard.layout.as_str() {
            "default" => Some("ansi_104_dark"),
            "kiosk_dark" => Some("ansi_104_kiosk_dark"),
            "kb_double" => Some("ansi_104_kb_double"),
            "vhand_dark" => Some("ansi_104_vhand_dark"),
            "zh_light" => Some("ansi_104_zh_light"),
            _ => None,
        } {
            old_layout_name = Some(self.virtual_keyboard.layout.clone());
            self.virtual_keyboard.layout = new.to_string();
        }
        // ★ 不能无条件 `retain(|k| k == cur)` 会在**每次启动**
        // 删掉所有非当前布局的 params 桶——与 `VirtualKeyboardSettings::params`
        // 字段注释的承诺（"每个布局各存一桶、互不干涉，切换布局不重置别的布局"）
        // 直接冲突：用户切到 B、重启、切回 A 时 A 的窗口项已经没了。
        // 只需清掉**本次真正改过名的旧方案桶**（legacy rename 一次性的）。
        // ★★ 二次修正：改名时不能把旧桶**一删了之**——
        // 下游 `migrate_style`（lib.rs 在 Config::load 之后调用）读的是
        // `params[layout]`（改名后的新 ID）。旧桶里 2.2 用户改过的配色若在此丢掉，
        // migrate_style 读到空桶，配色静默回退。正确做法：把旧桶的值**搬进新桶**
        // 再删旧桶；新桶已有同名键时以新桶为准（幂等，且新值优先于 migration 残留）。
        if let Some(old) = old_layout_name {
            if let Some(old_bucket) = self.virtual_keyboard.params.remove(&old) {
                let new_id = self.virtual_keyboard.layout.clone();
                let new_bucket = self.virtual_keyboard.params.entry(new_id).or_default();
                for (key, value) in old_bucket {
                    new_bucket.entry(key).or_insert(value);
                }
            }
        }
    }

    /// 降噪配置迁移：把**旧的「模式 + 强度」两档**并成新的**单一下拉**。
    ///
    /// 旧配置里降噪是 `mic_denoise`（`off`/`gate`/`spectral`/`rnnoise`）+ `mic_denoise_level`
    /// （0=弱 1=中 2=强）两个字段。新配置只有一个 `mic_denoise`，取值
    /// `off`/`weak`/`medium`/`strong`。这里把遗留模式规整成 RNNoise 中等强度：
    ///
    /// - `off` → `off`（原样）。
    /// - `spectral` / `rnnoise` → `medium`（RNNoise 默认强度；旧强度字段已并入取值，这里不再
    /// 区分，避免引入一个只在迁移时用的临时字段）。
    /// - `gate` → `medium`：噪声门已被删除，其「切掉说话间隙」的能力本就被 RNNoise 覆盖，
    /// 直接并入中等强度最贴近用户原意（想降噪，而不是想完全关掉）。
    /// - 其它（手滑写错、未来未知值）→ `off`，安全兜底。
    ///
    /// 删除的 `noise_gate` 字段在反序列化时被忽略（本结构体没开 `deny_unknown_fields`），
    /// 不会让旧配置崩。
    pub fn migrate_denoise(&mut self) {
        let s = std::mem::take(&mut self.record.mic_denoise);
        self.record.mic_denoise = match s.as_str() {
            "off" | "weak" | "medium" | "strong" => s,
            "spectral" | "rnnoise" | "gate" => "medium".to_string(),
            _ => "off".to_string(),
        };
    }

    /// 录屏分辨率档**显示顺序**调整的一次性迁移：
    /// 旧顺序 `原始 / 1080p / 720p / 1440p / 2160p`（下标 0/1/2/3/4）→
    /// 新顺序 `原始 / 720p / 1080p / 1440p / 2160p`。
    ///
    /// `record.resolution` 存的是下标，且新顺序里 1440p / 2160p 的下标（3/4）与旧顺序一致，
    /// 只有中间的 `1` 与 `2` 互换（1080p ↔ 720p）。所以映射只动这两档：
    ///
    /// - 旧 `1`（1080p）→ 新 `2`（仍是 1080p）
    /// - 旧 `2`（720p）→ 新 `1`（仍是 720p）
    /// - 旧 `0 / 3 / 4` 不变；越界值夹回 `<5`。
    ///
    /// ★ 幂等靠 [`Config::resolution_order_v2`] 标记：迁移过就置位、立刻落盘，下次启动
    /// 不再映射。否则"已迁移的 `2`（1080p）"会被再次映射成 `1`（720p），用户改回 720p 又变 1080p。
    pub fn migrate_resolution_order(&mut self) {
        let old = self.record.resolution;
        let new = match old {
            1 => 2,
            2 => 1,
            other => other,
        };
        self.record.resolution = new.min(RECORD_RESOLUTION_LABELS.len() as u32 - 1);
    }

    /// Lua 出厂脚本 id 的一次性迁移：脚本最终归档在 **`assets/lua/scripts/`**
    /// （通用扩展脚本统一放这一个文件夹，id = `scripts/<英文文件名>`）。当天先后迭代过
    /// 四版形态（裸中文名、中文功能文件夹、`script/<名>/<名>` 双层、根目录平铺），
    /// 四者的存量 id 都要能迁移到终态。
    ///
    /// 配置里按 id 记的东西有三处：击键音效当前脚本 [`KeySoundSettings::script`]、
    /// 击键音效每脚本参数 `key_sound.params[id]`、扩展脚本每脚本参数 `lua_ext.params[id]`。
    /// 三处的旧 id 一并改成新 id，幂等（改名后旧键不复存在，下次调用零改动）。
    /// 只认**出厂脚本**的旧名；用户自己放的自定义脚本 id 不动（没有标准答案）。
    pub fn migrate_lua_script_folders(&mut self) {
        /// (旧 id, 新 id) —— 出厂脚本归档对照表（终态 = `scripts/<名>`）。
        const RENAMES: [(&str, &str); 18] = [
            // 出厂最初的裸中文名。
            ("统一音效", "KeySound/unified_sound"),
            ("分类音效", "KeySound/class_sound"),
            ("图片体检", "scripts/image_report"),
            ("平均颜色", "scripts/avg_color"),
            // 当天中间版①：中文功能文件夹。
            ("击键音效/统一音效", "KeySound/unified_sound"),
            ("击键音效/分类音效", "KeySound/class_sound"),
            ("脚本/图片体检", "scripts/image_report"),
            ("脚本/平均颜色", "scripts/avg_color"),
            // 当天中间版②：script/ 双层英文目录。
            (
                "script/unified_sound/unified_sound",
                "KeySound/unified_sound",
            ),
            ("script/class_sound/class_sound", "KeySound/class_sound"),
            ("script/image_info/image_info", "scripts/image_report"),
            ("script/avg_color/avg_color", "scripts/avg_color"),
            // 当天中间版③：根目录平铺裸名。
            ("unified_sound", "KeySound/unified_sound"),
            ("class_sound", "KeySound/class_sound"),
            // 从通用 scripts/ 迁到键音专属目录；旧终态 id 也要接力。
            ("scripts/unified_sound", "KeySound/unified_sound"),
            ("scripts/class_sound", "KeySound/class_sound"),
            ("image_info", "scripts/image_report"),
            ("avg_color", "scripts/avg_color"),
        ];
        let map = |id: &str| {
            RENAMES
                .iter()
                .find(|(old, _)| *old == id)
                .map(|(_, new)| new.to_string())
                .unwrap_or_else(|| id.to_string())
        };
        let mut n = 0usize;
        let old_script = self.key_sound.script.clone();
        let new_script = map(&old_script);
        if new_script != old_script {
            self.key_sound.script = new_script;
            n += 1;
        }
        // params 的键是脚本 id：旧裸名键整段搬到新名下（内容原样保留）。
        let remap = |params: &mut HashMap<String, HashMap<String, Value>>, n: &mut usize| {
            for (old, new) in RENAMES {
                if let Some(v) = params.remove(old) {
                    params.entry(new.to_string()).or_insert(v);
                    *n += 1;
                }
            }
        };
        remap(&mut self.key_sound.params, &mut n);
        remap(&mut self.lua_ext.params, &mut n);
        if n > 0 {
            log::info!(
                "Lua 出厂脚本已定稿归档到 assets/lua/scripts/，配置里的 {n} 处脚本 id 已同步改写"
            );
        }
    }

    /// 拆开「截图」与「截图并贴图」的**撞弦**。
    ///
    /// 见 `runtime::resolve_snap_hotkey`：判定是"本体优先"，所以当 `hotkey`
    /// 恰好等于 `with_ctrl(hotkey_pin)` 时，"截图并贴图"的 Ctrl 变体被截图本体整条抢走
    /// —— 用户怎么按都落到"纯截图"，而他想要的编辑态一次都拿不到。这种组合不可能是本意，
    /// 一律把截图键清空停用（并记日志），让「截图并贴图」的两条路都通。
    ///
    /// ★ 起出厂快捷键全留空，出厂配置不再可能撞弦；这里只处理**用户自己配出来**
    /// 的撞弦（典型病例：`hotkey = Ctrl+F3` + `hotkey_pin = F3`）。还原目标也顺势从
    /// "出厂键位"改成"清空停用"——出厂已无键位可还原，且替用户硬塞一把键同样是不打招呼的改动。
    pub fn migrate_snap_hotkey_shadowing(&mut self) {
        let shot = self.screenshot.hotkey.trim().to_string();
        if shot.is_empty() {
            return;
        }
        let pin_variant = crate::core::hotkeys::with_ctrl(&self.screenshot.hotkey_pin);
        if pin_variant.is_empty() {
            // 「截图并贴图」自己就含 Ctrl（或为空）→ 它本来就没有变体，谈不上被抢。
            return;
        }
        if crate::core::hotkeys::normalize(&pin_variant) != crate::core::hotkeys::normalize(&shot) {
            return;
        }
        let fallback = String::new();
        log::warn!(
            "截图键 {shot} 正好是「截图后贴图」({}) 的 Ctrl 变体，两者撞弦 —— \
             「截图后贴图」永远进不了编辑态；已停用截图键（清空），需要的话请改一把别的键",
            self.screenshot.hotkey_pin
        );
        self.screenshot.hotkey = fallback;
    }

    /// ★ 全局热键的**裸键清洗**：加载后把不合 `global_safe` 的全局键位
    /// 清空停用并留 warn。捕获路径（面板）已经拦住新值，这里兜住**手改 config.json**
    /// 的存量——用户拿记事本把截图键写成 `A`，重启后那把键必须失效而不是"打字就截图"。
    ///
    /// 标注态工具键（`drawing.hotkeys` 里的 `1`..`9`/`0`）**不清洗**——它们只在标注
    /// 开着时生效，裸键是设计意图；两把 toggle（`draw_hk_screen`/`draw_hk_white`）
    /// 标注没开也要能按，属于全局语义，照清。脚本热键参数同清（与面板捕获同一判据）。
    ///
    /// 与 [`Self::migrate_snap_hotkey_shadowing`] 同一套纪律：无条件、幂等、清空即停用
    /// （不给用户硬塞新键位），每次启动都跑。
    pub fn sanitize_global_hotkeys(&mut self) {
        let fields: [(&'static str, &mut String); 16] = [
            ("截图", &mut self.screenshot.hotkey),
            ("截图后贴图", &mut self.screenshot.hotkey_pin),
            ("贴图", &mut self.screenshot.hotkey_pin_clipboard),
            ("长截图", &mut self.screenshot.hotkey_scroll),
            ("宽截图", &mut self.screenshot.hotkey_scroll_wide),
            ("视频录制", &mut self.record.hotkey),
            ("选区录屏", &mut self.record.region_hotkey),
            ("视频裁剪", &mut self.record.trim_hotkey),
            ("录音", &mut self.record.audio.hotkey),
            ("GIF 录制", &mut self.gif.hotkey),
            ("GIF 裁剪", &mut self.gif.trim_hotkey),
            ("剪贴板", &mut self.clipboard.hotkey),
            ("便签", &mut self.sticky_note.hotkey),
            ("计时器", &mut self.global.timer.hotkey),
            ("全屏放大", &mut self.magnifier_fullscreen.hotkey),
            ("画中画放大", &mut self.magnifier_pip.hotkey),
        ];
        for (name, field) in fields {
            let spec = field.trim();
            if !spec.is_empty() && !crate::core::hotkeys::global_safe(spec) {
                log::warn!(
                    "{name} 的快捷键 {spec} 是无修饰键的裸键，全局生效会在打字时每次按下\
                     都误触发 —— 已清空停用，请在面板里重配（加 Ctrl/Alt/Shift/Win，或用 \
                     F 键区/PrintScreen 等功能键）"
                );
                *field = String::new();
            }
        }
        // 面板键 + 标注两把 toggle（路径不同，无法进上面的表）。
        let panel = self.global.panel_hotkey.trim().to_string();
        if !panel.is_empty() && !crate::core::hotkeys::global_safe(&panel) {
            log::warn!(
                "面板快捷键 {panel} 是无修饰键的裸键，全局生效会在打字时每次按下都误触发 \
                 —— 已清空停用，请在面板里重配"
            );
            self.global.panel_hotkey = String::new();
        }
        for (name, spec) in [
            ("屏幕标注开关", &mut self.drawing.hotkeys.draw_hk_screen),
            ("白板开关", &mut self.drawing.hotkeys.draw_hk_white),
        ] {
            let t = spec.trim().to_string();
            if !t.is_empty() && !crate::core::hotkeys::global_safe(&t) {
                log::warn!(
                    "{name}的快捷键 {t} 是无修饰键的裸键，全局生效会在打字时每次按下\
                     都误触发 —— 已清空停用，请在面板里重配"
                );
                *spec = String::new();
            }
        }
        // 脚本热键参数：`params[scripts/<id>]["hotkey"]`。
        for (id, params) in self.lua_ext.params.iter_mut() {
            if !id.starts_with("scripts/") {
                continue;
            }
            let Some(v) = params.get_mut("hotkey") else {
                continue;
            };
            let spec = v.as_str().unwrap_or("").trim().to_string();
            if !spec.is_empty() && !crate::core::hotkeys::global_safe(&spec) {
                log::warn!(
                    "脚本 {id} 的快捷键 {spec} 是无修饰键的裸键，全局生效会在打字时每次按下\
                     都误触发 —— 已清空停用，请在脚本卡里重配"
                );
                params.insert("hotkey".into(), serde_json::Value::String(String::new()));
            }
        }
    }

    /// 「截图 / 截图并贴图」里**规格已含 Ctrl** 的那几把（返回给日志用的中文键名）。
    ///
    /// 含 Ctrl ⇒ [`crate::core::hotkeys::with_ctrl`] 拼不出变体 ⇒ 这把键**没有**
    /// "按住 Ctrl 进编辑态"这一路。函数本身不修正（怎么改键是用户的事），只负责让这件事
    /// **不再静默** —— 从前它唯一的症状是"按住 Ctrl 没反应"，用户只能把它归因成
    /// "这功能没做"，然后绕道去改快捷键（把自己绕进 [`Self::migrate_snap_hotkey_shadowing`]
    /// 那种撞弦里）。
    pub fn snap_keys_missing_ctrl_variant(&self) -> Vec<&'static str> {
        [
            ("截图", &self.screenshot.hotkey),
            ("截图后贴图", &self.screenshot.hotkey_pin),
        ]
        .into_iter()
        .filter(|(_, spec)| {
            !spec.trim().is_empty() && crate::core::hotkeys::with_ctrl(spec).is_empty()
        })
        .map(|(name, _)| name)
        .collect()
    }

    /// 读盘。文件不存在 → 用默认值并立刻写盘。
    /// 解析失败 → 先把坏文件重命名为 `.bak-<时间戳>`，确认备份成功后才用默认值并落盘；
    /// 备份失败则返回错误，由调用方进入只读模式，绝不能用默认值覆盖未备份的原文件。
    /// 老口径 `#AARRGGBB` → 新口径 `#RRGGBBAA`（首字节的 alpha 移到末尾）。
    ///
    /// 只接受 8 位纯 hex；6 位 `#RRGGBB` 在两种口径下等价，返回 None（不改动）。
    pub(crate) fn rotate_color_hex(s: &str) -> Option<String> {
        let h = s.strip_prefix('#')?;
        if h.len() != 8 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(format!("#{}{}", &h[2..], &h[..2]))
    }

    /// 键名是否表示一个颜色值。
    ///
    /// 判据是"含 color"而不是精确名单：`script_params` 里由脚本自己声明的颜色参数
    /// （`color` / `fill_color` / `border_color`…）也要一起迁，写死名单必漏。
    pub(crate) fn is_color_key(k: &str) -> bool {
        k.to_ascii_lowercase().contains("color")
    }

    /// `live.enabled` / `live.browser`（两个布尔）→ `live.mode`（三选一）。
    ///
    /// 只在 `live.mode` 不存在时迁移；旧键一并删掉（新结构已不认它们，留着只是噪音）。
    /// 返回是否改动——改动过就要落盘，否则下次启动还得再迁一遍。
    pub(crate) fn migrate_live_mode(v: &mut Value) -> bool {
        let Some(live) = v.get_mut("live").and_then(Value::as_object_mut) else {
            return false;
        };
        if live.contains_key("mode") {
            return false;
        }
        let take = |live: &mut serde_json::Map<String, Value>, k: &str| {
            live.remove(k).and_then(|x| x.as_bool()).unwrap_or(false)
        };
        let browser = take(live, "browser");
        let window = take(live, "enabled");
        let mode = if browser {
            LiveMode::Browser
        } else if window {
            LiveMode::Window
        } else {
            LiveMode::Desktop
        };
        let name = serde_json::to_value(mode).unwrap_or(Value::String("desktop".into()));
        live.insert("mode".into(), name);
        log::info!("config.json 的 live 呈现方式已迁移为 mode={mode:?}");
        true
    }

    /// 统一键盘迁移（一次性，JSON 层）：旧版桌宠启用时是“第二块键盘”，有自己的
    /// 布局/视角/板级参数。合并后这些都属于唯一键盘——按桌宠层是否启用把它们搬进
    /// `virtual_keyboard.*`（桌宠启用 = 用户当时看到的键盘就是桌宠那块）。
    /// 返回是否改动；幂等由调用方用 `unified_keyboard_v1` 标记锁住。
    pub(crate) fn migrate_unified_keyboard(v: &mut Value) -> bool {
        let Some(obj) = v.as_object_mut() else {
            return false;
        };
        let pet = obj.get("keyboard_pet").and_then(Value::as_object).cloned();
        let pet_enabled =
            pet.as_ref().and_then(|p| p.get("enabled")).and_then(Value::as_bool) == Some(true);
        if !pet_enabled {
            // ★ P1-1：2.4.0 只有虚拟键盘时 `layout:"game"` 是「大鼠标」；现在 `game`
            // 是「小鼠标」，旧值对应 `game_large`（旧 game 被拆成这两个布局）。
            // 桌宠启用时不能走这条：旧桌宠的 game 本来就是小鼠标（见下面的字段搬移）。
            // 幂等由调用方的 `unified_keyboard_v1` 标记保证（只在标记缺失时执行）。
            let Some(vk) = obj.get_mut("virtual_keyboard") else {
                return false;
            };
            return Self::migrate_vk_only_game_layout(vk);
        }
        let Some(pet) = pet else {
            return false;
        };
        let vk = obj
            .entry("virtual_keyboard")
            .or_insert_with(|| Value::Object(Default::default()));
        let Some(vko) = vk.as_object_mut() else {
            return false;
        };
        let mut changed = false;
        // ★ 审查项 7：2.4.0 的 VK 若也是 `game`（大鼠标），而桌宠布局是 `game`
        // （新小鼠标），统一后活跃 `game` 会被小鼠标接管；旧 VK 的 `params["game"]`
        // 是大鼠标参数，不迁走就被整桶误用。必须在下面的字段搬移覆盖 layout 之前判断。
        if vko.get("layout").and_then(Value::as_str) == Some("game")
            && pet.get("layout").and_then(Value::as_str) == Some("game")
        {
            if let Some(params) = vko.get_mut("params").and_then(Value::as_object_mut) {
                changed |= Self::move_legacy_game_params(params);
            }
        }
        // 字符串/数值键：桌宠启用时以桌宠侧为“用户正在用的那块键盘”。
        for (src, dst) in [
            ("layout", "layout"),
            ("view_rot_x", "view_rot_x"),
            ("view_rot_y", "view_rot_y"),
            ("view_rot_z", "view_rot_z"),
        ] {
            if let Some(val) = pet.get(src) {
                if vko.get(dst) != Some(val) {
                    vko.insert(dst.to_string(), val.clone());
                    changed = true;
                }
            }
        }
        // ★ H5：旧版桌宠是独立的第二块键盘，位置读 `keyboard_pet.placement`；
        // 统一后绘制端只读 `virtual_keyboard.placement` + 四向偏移，不搬就变成
        // 只写不读的遗留键（用户自定义过角落的升级后跳到别的角）。
        if let Some(val) = pet.get("placement") {
            if vko.get("placement") != Some(val) {
                vko.insert("placement".into(), val.clone());
                changed = true;
            }
        }
        // ★ 旧桌宠 `margin` 是距屏幕边的像素；新偏移字段是百分比，无法在纯 JSON 迁移中
        // 无屏幕尺寸地换算。把它落到独立整数字段，由绘制端在已知屏幕尺寸时消费；
        // 只迁旧配置，新装默认值保持 0。
        if let Some(margin) = pet
            .get("margin")
            .and_then(Value::as_i64)
            .map(|v| v.clamp(0, 4096) as i32)
        {
            let want = Value::from(margin);
            if vko.get("legacy_margin_px") != Some(&want) {
                vko.insert("legacy_margin_px".into(), want);
                changed = true;
            }
        }
        changed
    }

    /// VK-only 旧配置的 `game` 语义反转迁移：2.4.0 的 `game` = 大鼠标，现 `game` = 小鼠标，
    /// 旧值对应 `game_large`；`params["game"]` 整桶跟随。目标桶已存在时保留新桶，旧桶
    /// 隔离为 `game.legacy` 并 WARN（绝不放回活跃 `game`），用户仍可手工取回。
    fn migrate_vk_only_game_layout(vk: &mut Value) -> bool {
        let Some(vk) = vk.as_object_mut() else {
            return false;
        };
        if vk.get("layout").and_then(Value::as_str) != Some("game") {
            return false;
        }
        vk.insert("layout".into(), Value::String("game_large".into()));
        if let Some(params) = vk.get_mut("params").and_then(Value::as_object_mut) {
            Self::move_legacy_game_params(params);
        }
        true
    }

    /// 2.4.0 的 `params["game"]` 是大鼠标参数桶（现在 `game` 是小鼠标）：整桶交给
    /// `game_large`。目标已有（用户在新布局上调过值）时保留新桶，旧桶隔离为
    /// `game.legacy` 并 WARN——绝不覆盖用户值，也绝不放回活跃 `game`。
    fn move_legacy_game_params(params: &mut serde_json::Map<String, Value>) -> bool {
        let Some(bucket) = params.remove("game") else {
            return false;
        };
        if params.contains_key("game_large") {
            let key = Self::isolate_legacy_game_bucket(params, bucket);
            log::warn!(
                "config.json 同时存在 virtual_keyboard.params 的 game 与 game_large：\
                 旧 game 桶未覆盖、已隔离为 params[\"{key}\"]"
            );
        } else {
            params.insert("game_large".into(), bucket);
        }
        true
    }

    /// 冲突桶的隔离键：`game.legacy`，被占用就顺延 `.1` / `.2`…（绝不覆盖已有数据）。
    fn isolate_legacy_game_bucket(
        params: &mut serde_json::Map<String, Value>,
        bucket: Value,
    ) -> String {
        let mut key = String::from("game.legacy");
        let mut seq = 0u32;
        while params.contains_key(&key) {
            seq += 1;
            key = format!("game.legacy.{seq}");
        }
        params.insert(key.clone(), bucket);
        key
    }

    /// `desk_pet` → `keyboard_pet`（含 `ui.expanded` 里的两张卡 id）。
    ///
    /// ★ 在 **JSON 层**做而不是只靠 serde alias：alias 能把旧键读进来，但下一次
    /// `save()` 会写出新键、旧键残留成"看着还在用其实没人读"的噪音；展开态的
    /// 两张卡 id 是 `CARD_IDS` 的落盘键，serde 根本不认识"改名前的 id"，不迁
    /// 就会静默丢掉用户的折叠现场。两个都在这里一次搬完，返回是否改动。
    pub(crate) fn migrate_keyboard_pet_namespace(v: &mut Value) -> bool {
        let Some(obj) = v.as_object_mut() else {
            return false;
        };
        let mut changed = false;
        if let Some(old) = obj.remove("desk_pet") {
            // 两边都在时以新键为准：用户/手工改配置造成的冲突不该反过来被旧键覆盖。
            obj.entry("keyboard_pet").or_insert(old);
            changed = true;
        }
        if let Some(expanded) = obj
            .get_mut("ui")
            .and_then(Value::as_object_mut)
            .and_then(|ui| ui.get_mut("expanded"))
            .and_then(Value::as_object_mut)
        {
            for (old, new) in [
                ("desk_pet", "keyboard_pet"),
                ("desk_pet.parts", "keyboard_pet.parts"),
            ] {
                if let Some(val) = expanded.remove(old) {
                    expanded.entry(new).or_insert(val);
                    changed = true;
                }
            }
        }
        // 资产统一改名 `default`（2026-12-09）：老配置里的随包 id 换成同名新 id，
        // 用户自己放的第三方文件名一个不动。空串是历史"跟随包"口径，也归到 default。
        // 只认**确切的旧随包名**，不碰用户自建的同名之外方案。
        if let Some(pet) = obj.get_mut("keyboard_pet").and_then(Value::as_object_mut) {
            for (key, old) in [
                ("skin", "tee-default"),
                ("layout", "game"),  // 随包 game 布局：2026-12-09 恢复为桌宠出厂方案，空串归到它
                ("behavior", "calm"),
                ("weapon_sheet", "ddnet"),
                ("emote_sheet", "ddnet"),
                ("particle_sheet", "ddnet"),
            ] {
                let is_old = pet
                    .get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|v| v.is_empty() || v == old);
                if is_old {
                    let new: &str = if key == "layout" { "game" } else { "default" };
                    // 同值不置 changed：幂等要求第二次迁移不再报告改动（命名空间测试钉这条）。
                    // 2026-12-09 定稿：layout 的随包 id 仍是 `game`（桌宠出厂方案），
                    // 空串归一到它；game→game 同值，不触发写盘。
                    if pet.get(key).and_then(Value::as_str) != Some(new) {
                        pet.insert(key.to_string(), Value::String(new.to_string()));
                        changed = true;
                    }
                }
            }
        }
        if changed {
            log::info!("config.json 的键盘桌宠配置已迁移（命名空间 / 随包资产 id → default）");
        }
        changed
    }

    /// 递归轮转 JSON 里的颜色串，返回改动处数。
    pub(crate) fn migrate_color_hex_in_value(v: &mut Value, n: &mut usize) {
        match v {
            Value::Object(m) => {
                for (k, val) in m.iter_mut() {
                    if Self::is_color_key(k) {
                        if let Some(t) = val.as_str() {
                            if let Some(fixed) = Self::rotate_color_hex(t) {
                                *val = Value::String(fixed);
                                *n += 1;
                                continue;
                            }
                        }
                    }
                    Self::migrate_color_hex_in_value(val, n);
                }
            }
            Value::Array(a) => {
                for val in a.iter_mut() {
                    Self::migrate_color_hex_in_value(val, n);
                }
            }
            _ => {}
        }
    }

    /// JSON 层的旧配置迁移链（`Config::load` 解析成功后、反序列化之前执行）。
    ///
    /// 返回是否有改动需要立刻落盘。抽成独立函数是为了让"新装配置会不会被二次迁移"
    /// 能在纯 JSON 层验证，不必写用户目录。
    pub(crate) fn migrate_json(v: &mut Value) -> bool {
        // ★ 一次性迁移：8 位颜色串 #AARRGGBB → #RRGGBBAA。
        // 在 **JSON 层**做，只动文件里真实存在的键 —— serde 为缺字段补的
        // 出厂默认值（已是新口径）不会经过这里，不会被误轮转。
        let mut migrated = if v.get("color_hex_v2").and_then(Value::as_bool) == Some(true) {
            false
        } else {
            let mut n = 0usize;
            Self::migrate_color_hex_in_value(v, &mut n);
            if let Some(obj) = v.as_object_mut() {
                obj.insert("color_hex_v2".into(), Value::Bool(true));
            }
            if n > 0 {
                log::warn!(
                    "config.json 里的 8 位颜色串已按 #RRGGBBAA 重排（{n} 处）：\
                     旧口径 #AARRGGBB 会让颜色悄悄变错（如 #FF000040 被读成深蓝）"
                );
            }
            n > 0
        };
        // ★ 三选一迁移：旧的 live.enabled / live.browser 两个布尔 →
        // live.mode。只在 `mode` 键**不存在**时做（幂等靠这个键）；两个都开着
        // 的（面板曾允许）按更"隐形"的浏览器源收口——它不在桌面上出现任何窗。
        migrated |= Self::migrate_live_mode(v);
        migrated |= Self::migrate_keyboard_pet_namespace(v);
        if v.get("unified_keyboard_v1").and_then(Value::as_bool) != Some(true) {
            let _ = Self::migrate_unified_keyboard(v);
            if let Some(obj) = v.as_object_mut() {
                obj.insert("unified_keyboard_v1".into(), Value::Bool(true));
            }
            migrated = true;
        }
        migrated
    }

    /// 解析失败时先备份原文件。备份失败必须向上返回，不能继续默认落盘。
    fn backup_unreadable(path: &Path) -> Result<PathBuf> {
        let ts = chrono::Local::now().format("%Y%m%d%H%M%S");
        let mut bak = path.with_extension(format!("json.bak-{ts}"));
        // 同一秒内连续坏文件不应互相覆盖备份；极端碰撞再追加序号。
        let mut seq = 0u32;
        while bak.exists() {
            seq += 1;
            bak = path.with_extension(format!("json.bak-{ts}-{seq}"));
        }
        fs::rename(path, &bak)
            .map_err(|e| CurSeenError::io_at(path, "备份坏配置（rename 到 .bak）", e))?;
        log::warn!("坏配置已备份到 {}", bak.display());
        Ok(bak)
    }

    /// 统一键盘二次迁移：桌宠是键盘的呈现类型，不再是独立开关。
    ///
    /// 只在标记缺失时执行；标记已置位（新装配置）时绝不动总开关，否则用户
    /// "只选了桌宠类型、没开键盘"的选择会在下一次启动被悄悄抬开。
    pub(crate) fn migrate_unified_keyboard_v2(cfg: &mut Config) -> bool {
        if cfg.unified_keyboard_v2 {
            return false;
        }
        // 类型模型迁移：旧版「桌宠开 + 虚拟键盘关」= 用户只看到桌宠，
        // 现在桌宠依附键盘 ⇒ 把键盘总开关抬开；桌宠开关保留为类型。
        if cfg.keyboard_pet.enabled && !cfg.virtual_keyboard.enabled {
            cfg.virtual_keyboard.enabled = true;
        }
        cfg.unified_keyboard_v2 = true;
        true
    }

    /// 带新口径迁移标记的出厂配置。新装 / 坏配置恢复 / 手动恢复默认三条路共用。
    ///
    /// ★ 标记必须齐全：缺 `unified_keyboard_v1` 时下次启动会把用户刚选的 `game`
    /// （小鼠标）当 2.4.0 的旧语义迁成 `game_large`；缺 v2 时「只选桌宠类型、
    /// 没开键盘」会被误抬成键盘开。
    pub(crate) fn fresh_default() -> Config {
        Config {
            color_hex_v2: true,
            resolution_order_v2: true,
            unified_keyboard_v1: true,
            unified_keyboard_v2: true,
            ..Config::default()
        }
    }

    pub fn load() -> Result<Config> {
        let path = Self::config_path();
        if !path.exists() {
            // 新建的配置本就是新口径：标记直接置位，免得下次 load 又把它轮转一遍。
            let cfg = Self::fresh_default();
            cfg.save()?;
            return Ok(cfg);
        }
        // ★ 读取重试（CP1）：同步盘 / 杀软短暂独占文件时 `read_to_string` 会失败。
        // 读取失败与"解析失败"是两回事——后者已有备份+回落出厂值的完整处理，前者若
        // 直接冒泡到 `lib.rs` 的 `unwrap_or_default()`，回落出的**无标记**默认值会被
        // 后续任何一次 `save()` 写回，覆盖用户的原配置且不留备份。重试 3 次（100ms）
        // 覆盖短暂独占；仍失败由调用方决定是否置只读模式（见 `set_config_read_only`）。
        let mut text = None;
        let mut last_err = None;
        for attempt in 0..3 {
            match fs::read_to_string(&path) {
                Ok(s) => {
                    text = Some(s);
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt + 1 < 3 {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                }
            }
        }
        let s = match text {
            Some(s) => s,
            None => {
                // 循环跑满 3 次仍失败 ⇒ last_err 必为 Some；这里仍不写 `expect`
                // （生产数据路径上禁 panic），缺错对象时给一个明确的 IO 错误。
                let err = last_err.unwrap_or_else(|| std::io::Error::other("配置读取重试耗尽"));
                return Err(CurSeenError::io_at(&path, "read（已重试 3 次）", err));
            }
        };
        match serde_json::from_str::<Value>(&s) {
            Ok(mut v) => {
                let migrated = Self::migrate_json(&mut v);
                match serde_json::from_value::<Config>(v) {
                    Ok(mut cfg) => {
                        // 老配置迁移：cursor_* → 悬浮标；ripple_* → 每键波纹；sound_* → 每键声音
                        cfg.migrate_hover_settings();
                        cfg.migrate_ripple_bindings();
                        cfg.migrate_sound_bindings();
                        cfg.migrate_vk_layout();
                        cfg.migrate_denoise();
                        // 脚本归档：出厂脚本搬进功能子文件夹，旧裸名 id 改写。
                        cfg.migrate_lua_script_folders();
                        // 波纹脚本参数一次性重置（清除历史播种的毒值，见字段注释）。
                        // ★ 捕获返回值：标记从 false→true 也是一次"脏"，必须落盘，
                        // 否则每次启动都重跑、把直写进 config.json 的参数反复清空。
                        let ripple_reset = cfg.reset_ripple_script_params();
                        // ★ 截图两把键的"按住 Ctrl 进编辑态"这一路：撞弦的拆开，没有变体的报一句。
                        // 两者都只影响这一个效果，症状又恰好是"没反应"，不在这里说一声，
                        // 就再也没有别的地方会说了。
                        cfg.migrate_snap_hotkey_shadowing();
                        // ★ 全局热键的裸键清洗：手改 config.json 塞进来的
                        // 裸键在这里兜住（面板捕获路径另有拦截，见 try_capture_hotkey）。
                        cfg.sanitize_global_hotkeys();
                        for name in cfg.snap_keys_missing_ctrl_variant() {
                            log::warn!(
                                "{name} 的规格里已含 Ctrl，拼不出 Ctrl 变体 —— \
                                 这把键进不了截图编辑态（按住 Ctrl 不会多出任何效果）。\
                                 想用它编辑，换一个不含 Ctrl 的键即可（如出厂值）"
                            );
                        }
                        // ★ 迁移过就必须立刻落盘：幂等靠文件里的标记（color_hex_v2 /
                        // resolution_order_v2）。分辨率档顺序调整只在老配置
                        // （无 `resolution_order_v2` 标记）上做一次，避免把新口径的 `1`(720p)
                        // 误映射成 `2`(1080p)。
                        // 旧版第二路桌宠直播设置退役：若 pet_live 曾开启而 live 仍桌面，
                        // 把它并入唯一 live 路由，再把 pet_live 收回 desktop（幂等）。
                        let mut legacy_live_moved = false;
                        if cfg.pet_live.mode != crate::core::config::LiveMode::Desktop {
                            if cfg.live.mode == crate::core::config::LiveMode::Desktop {
                                cfg.live = cfg.pet_live.clone();
                            }
                            cfg.pet_live.mode = crate::core::config::LiveMode::Desktop;
                            legacy_live_moved = true;
                        }
                        let mut changed = migrated || ripple_reset || legacy_live_moved;
                        if !cfg.resolution_order_v2 {
                            cfg.migrate_resolution_order();
                            cfg.resolution_order_v2 = true;
                            changed = true;
                        }
                        changed |= Self::migrate_unified_keyboard_v2(&mut cfg);
                        if changed {
                            let _ = cfg.save();
                        }
                        Ok(cfg)
                    }
                    Err(e) => {
                        log::error!("config.json 解析失败: {e}");
                        Self::backup_unreadable(&path)?;
                        // 备份成功后才允许出厂默认值落盘；保存失败只影响本次默认配置，
                        // 原坏文件已经安全改名，不会再被覆盖。
                        let cfg = Self::fresh_default();
                        if let Err(save_err) = cfg.save() {
                            log::error!("坏配置已备份，但默认配置写盘失败：{save_err}");
                        }
                        Ok(cfg)
                    }
                }
            }
            Err(e) => {
                log::error!("config.json 不是合法 JSON: {e}");
                Self::backup_unreadable(&path)?;
                let cfg = Self::fresh_default();
                if let Err(save_err) = cfg.save() {
                    log::error!("坏配置已备份，但默认配置写盘失败：{save_err}");
                }
                Ok(cfg)
            }
        }
    }

    /// 写盘。**耐久原子写**：临时文件 → 文件 fsync → 原子替换 → 父目录 fsync。
    ///
    /// 四步缺一不可（设计总纲）：
    /// ① 写临时文件——直接覆写的话，写到一半断电就留下一个 0 字节的 `config.json`；
    /// ② **文件 fsync**——`rename` 只保证"目录项原子切换"，不保证数据已落盘，
    /// 少了这步断电后可能读到新名字 + 旧内容/半截内容；
    /// ③ `rename` 覆盖（同分区原子替换，Windows 上即 `MoveFileEx(REPLACE_EXISTING)`）；
    /// ④ **父目录 fsync**——让 ③ 这个目录项本身也落盘。
    ///
    /// ★ 第 ④ 步由 [`set_dir_sync`] 注入：`core` 不得碰 Win32（分层硬规则），而目录
    /// fsync 必须 `CreateFileW` + `GENERIC_WRITE`。**未注册时跳过**——目录项丢了
    /// 只是"回到上一版配置"，而第 ①② 步保证了它永远是**完整的一版**，不会损坏。
    pub fn save(&self) -> Result<()> {
        // ★ 只读模式（CP1）：`Config::load()` 读取失败且重试耗尽时由调用方置位。
        // 此时内存里可能是回落的出厂值，写回去会覆盖用户原配置且不留备份——
        // 宁可本次会话不落盘（改动只活在内存、退出即失），也不毁用户的文件。
        if super::config_read_only() {
            log::warn!("配置处于只读模式（读取失败），本次 save 跳过写盘以保护原配置");
            return Ok(());
        }
        let dir = Self::config_dir();
        let path = Self::config_path();
        let json = serde_json::to_string_pretty(self)?;
        Self::write_durable(&dir, &path, json.as_bytes())
    }

    /// 耐久原子写（四步见 [`Config::save`] 的文档）。
    ///
    /// 抽成独立函数是为了**可测**：`Config::save()` 的路径由 `core::paths` 决定
    /// （exe 相对，测试里改不动，也不该在测试里真写一次用户配置），而这条序列
    /// 必须在临时目录里被真的跑一遍。
    pub(crate) fn write_durable(dir: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
        fs::create_dir_all(dir).map_err(|e| CurSeenError::io_at(dir, "create_dir_all", e))?;
        let tmp = path.with_extension("json.tmp");
        // ① + ②：同一个句柄写完立刻 fsync（`File::sync_all` 需要写权限，
        // 所以这里用 `OpenOptions::write` 而不是 `fs::write`）。
        {
            use std::io::Write;
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&tmp)
                .map_err(|e| CurSeenError::io_at(&tmp, "write", e))?;
            f.write_all(bytes)
                .map_err(|e| CurSeenError::io_at(&tmp, "write", e))?;
            f.sync_all()
                .map_err(|e| CurSeenError::io_at(&tmp, "fsync", e))?;
        }
        // ③
        fs::rename(&tmp, path).map_err(|e| CurSeenError::io_at(path, "rename", e))?;
        // ④：失败只告警——"锦上添花的目录 fsync"绝不许反过来毁掉整条保存路径。
        if let Some(sync) = DIR_SYNC.get() {
            if !sync(dir) {
                log::warn!("父目录 fsync 失败（{}）：本次保存可能不耐久", dir.display());
            }
        }
        Ok(())
    }

    /// 恢复默认。
    pub fn reset_to_defaults() -> Result<Config> {
        let path = Self::config_path();
        if path.exists() {
            fs::remove_file(&path)?;
        }
        // ★ 与 `load()` 新建配置同一纪律：出厂值本身就是新口径，迁移标记必须
        // 置位，否则下次 load 会把 8 位颜色当旧口径再轮转一遍（画笔 1 变全透明），
        // 键盘布局/总开关也会被旧迁移再解释一遍。
        let cfg = Self::fresh_default();
        cfg.save()?;
        Ok(cfg)
    }
}
