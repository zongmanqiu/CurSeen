//! `keyboard_pet` 的纯辅助查询/换算：从 `mod.rs` 拆出，守住单文件行数门禁。
//!
//! 只放不持有状态、由 `&self` + 配置即可推导的方法；状态字段、tick/绘制流程
//! 与生命周期仍在 `mod.rs`。方法可见性放开到 `pub(super)`，供 `keyboard_pet`
//! 子树（含各 tests_*.rs）继续调用。

use super::{
    KeyboardPetAction, KeyboardPetModule, APPROACH_EPS, COMPACT_DEFAULT_VIEW_X, SIT_AFTER_MS,
};
use crate::core::config::Config;

impl KeyboardPetModule {
    /// 键盘板是否该画：只有"真在用键盘"的状态才画（打字 / 松手后的滞留 / 站在键盘前待机）。
    ///
    /// 判定不挂在 `action` 上，而是挂在 [`Self::free_roam`] 上——它一旦因为抽到走动/跑/跳/
    /// 攻击/钩锁而置真，就一直粘着，中间无论跳起来、落地站着还是坐下都不再让键盘回来；
    /// 只有真实键鼠输入（`interacting`）才把它清掉。`Wander/Run/Jump` 再兜一层，保证
    /// "正走回键盘"的途中也不画（那时人还没到位，摆一块键盘在面前是割裂的）。
    pub(super) fn keyboard_visible(&self) -> bool {
        // ★ 键盘只在"打字工作态"出现——非按键状态一律收起（2026-12-12 用户口径）。
        // 睡眠/旁观/走动/跑跳/攻击/钩锁都不该有键盘；之前只看 free_roam+action，
        // 睡眠时 action=Idle 且 wander_x=0 → 键盘仍显示，用户实测 sleep_back 方案发现。
        if self.sleeping.get() || self.free_roam.get() {
            return false;
        }
        // 人还没回到键盘前（wander_x 偏离中心）也别画，避免往回走途中闪键盘。
        if self.wander_x.get().abs() > APPROACH_EPS {
            return false;
        }
        // 只有打字态（含松手滞留）或鼠标活跃才算工作态；旁观/坐姿待机不画键盘。
        self.action.get() == KeyboardPetAction::Type
            || self.typing_held()
            || self.mouse_work_active()
    }

    /// 第一大类"旁观坐姿"：无键鼠交互超过 [`SIT_AFTER_MS`] 且行为停在 Idle。
    /// 睡眠一律坐着打盹（比站着睡自然）；走动/跑动/跳跃/打字都不坐。
    /// 这是**只属于第一大类**的姿态，与第二大类键盘桌宠的轴对称坐姿无关。
    pub(super) fn resting_sit(&self) -> bool {
        let now = self.now_ms.get();
        if self.front_sitting_at(now) || self.unarmed.get() {
            return false;
        }
        // 恢复期先站着：醒来/起立的那几帧不算坐。
        if now < self.recover_until.get() {
            return false;
        }
        // 为下一次决策刚站起来：决策落地前不再坐下（否则"站 300ms 又坐"死循环）。
        if self.stood_for_decision.get() {
            return false;
        }
        // JSON 强制坐姿：`FOREVER` 表示一直坐到有输入（由 `begin_recover` 清掉）。
        let forced = self.force_sit_until.get();
        if forced > 0.0 && now < forced {
            return true;
        }
        if self.jump_start.get() > 0.0 {
            return false;
        }
        // 攻击/钩锁是主动作，必须站着做。
        if self.attack.borrow().is_some() || self.hook.borrow().is_some() {
            return false;
        }
        if self.sleeping.get() {
            return true;
        }
        if self.typing_held() || self.mouse_work_active() {
            return false;
        }
        matches!(self.action.get(), KeyboardPetAction::Idle)
            && self.sit_allowed.get()
            && self.now_ms.get() - self.last_activity.get() > SIT_AFTER_MS
    }

    /// 是否闭眼（把普通眼睛压扁到 15%）。
    ///
    /// 官方口径：**AFK / 旁观者用 `EMOTE_BLINK`**（`players.cpp:1044`、`menus_browser.cpp:1349`
    /// 的 `m_Afk ? EMOTE_BLINK : EMOTE_NORMAL`），而 blink 的实现是**压扁普通眼睛**
    /// （`render.cpp:554`：`h = Emote == EMOTE_BLINK ? BaseSize * 0.15f : EyeScale`），
    /// 不是换成 `happy`/`dead` 之类另一张表情图。
    ///
    /// 桌宠对应三种情形：睡眠、旁观坐姿（= 游戏 AFK 的 sit 动画）、主动眨眼。
    pub(super) fn eyes_closed(&self) -> bool {
        self.sleeping.get() || self.resting_sit() || self.now_ms.get() < self.blink_until.get()
    }

    /// 按键归哪只手：取可见中心离它更近的手（鼠标键同样按可见位置判；
    /// 鼠标件整体随光标平移，所以命中鼠标角色时先扣 `mouse_shift`）。
    pub(super) fn hand_side_for(&self, code: &str) -> usize {
        let Some(skin) = self.skin.as_ref() else {
            return 1;
        };
        let Some(kb) = skin.kb_layout.as_ref() else {
            return 1;
        };
        let Some(k) = kb
            .keys
            .iter()
            .find(|k| k.held_name.as_deref() == Some(code))
        else {
            return 1;
        };
        let kb_x = (skin.scene.0 as f32 - kb.width) / 2.0;
        let mut visible_x = kb_x + kb.width - (k.rect.x + k.rect.w / 2.0);
        if k.role.starts_with("mouse") {
            visible_x -= self.mouse_shift().0;
        }
        self.pick_hand_for_x(visible_x, Some(code))
    }

    /// 按着鼠标左/右键（且在板上）：光标移动的悬停跟随要避让，由落键手接管。
    pub(super) fn mouse_button_held(&self) -> bool {
        self.held
            .keys()
            .any(|n| n.starts_with("Mouse") && self.on_board(n))
    }

    /// 这个键名是否出现在**当前键盘板**上。
    ///
    /// 桌宠只对"键盘里真实画出来的键"负责：布局没设 R 却按了 R，键帽不会高亮，
    /// 手也没地方落，不该算键盘事件（不能把人叫回来打字）。
    /// 皮肤 / 布局缺失时分不清"键盘内"，退回老口径全部算——宁可多响应，不要失联。
    pub(super) fn on_board(&self, name: &str) -> bool {
        match self.skin.as_ref().and_then(|s| s.kb_layout.as_ref()) {
            Some(kb) => kb.keys.iter().any(|k| k.held_name.as_deref() == Some(name)),
            None => true,
        }
    }

    /// 是否按着**键盘板上**的键（布局里没有的键不算）。
    ///
    /// 鼠标键同样算：三档下鼠标按键都是强互动——按住期间算工作态（把活动中的桌宠叫回
    /// 键盘前并保持），只是「仅手部跟随」档不驱动眼神/倾身/连点表情。
    pub(super) fn typing_held(&self) -> bool {
        self.held
            .iter()
            .any(|(name, (_, n))| *n > 0 && self.on_board(name))
    }

    /// 当前三维视角（度）。整场景共用：人物与键盘同步旋转。
    ///
    /// 紧凑样式给一个默认俯视角——KuroCat 那种立体观感主要来自相机俯视，
    /// 光靠键帽台体在正视角下不够明显。只在用户三个角度**全为 0**（从未调过）时
    /// 生效；用户一旦动过任一角度，完全尊重其配置，不悄悄覆盖。
    pub(super) fn view(
        &self,
        config: &Config,
    ) -> crate::modules::virtual_keyboard::projection::View {
        let pet = &config.keyboard_pet;
        let v = &config.virtual_keyboard;
        let untouched = v.view_rot_x == 0.0 && v.view_rot_y == 0.0 && v.view_rot_z == 0.0;
        let preset = if pet.compact_keyboard && untouched {
            COMPACT_DEFAULT_VIEW_X
        } else {
            0.0
        };
        crate::modules::virtual_keyboard::projection::View {
            rot_x: v.view_rot_x + preset,
            rot_y: v.view_rot_y,
            rot_z: v.view_rot_z,
        }
        .clamped()
    }
}
