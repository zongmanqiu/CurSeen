//! 每个 Lua VM 自己的脚本身份（目录 + 脚本 id）。
//!
//! 不能退化成线程级“最后加载者”：同一 UI 线程并存多个特效/复合脚本时，加载 B 会让
//! 仍存活的 A 读到 B 的目录与数据 ID。生产 VM 从自己的 globals 取身份
//! （`engine::load_script` 写入 `__curseen_script_id` / `__curseen_script_dir`）；
//! 直接注册 `ExtApi::default()` 的测试/旧宿主则回落到线程级默认值。

use std::cell::RefCell;

use mlua::Lua;

/// 一个脚本的身份：所在目录（拼外部程序路径时用）与数据目录 id。
#[derive(Clone, Debug, Default)]
pub struct ScriptIdentity {
    pub dir: Option<std::path::PathBuf>,
    pub id: Option<String>,
}

impl ScriptIdentity {
    pub fn new(dir: &std::path::Path, id: &str) -> Self {
        Self {
            dir: Some(dir.to_path_buf()),
            id: Some(id.to_string()),
        }
    }
}

// 测试/一次性宿主的线程级默认身份；生产 VM 从自己的 globals 取身份。
thread_local! {
    static CURRENT_IDENTITY: RefCell<Option<ScriptIdentity>> = const { RefCell::new(None) };
}

pub fn set_script_dir(dir: &std::path::Path) {
    CURRENT_IDENTITY.with(|c| {
        let mut c = c.borrow_mut();
        let id = c.as_ref().and_then(|c| c.id.clone());
        *c = Some(ScriptIdentity {
            dir: Some(dir.to_path_buf()),
            id,
        });
    });
}

pub fn set_script_id(id: &str) {
    CURRENT_IDENTITY.with(|c| {
        let mut c = c.borrow_mut();
        let dir = c.as_ref().and_then(|c| c.dir.clone());
        *c = Some(ScriptIdentity {
            dir,
            id: Some(id.to_string()),
        });
    });
}

/// 取当前 VM 的身份：优先 globals，缺失时回落到线程级默认。
pub fn identity_of(lua: &Lua) -> ScriptIdentity {
    // 每个 VM 的 globals 独立，加载 B 不会改写 A 的身份。
    if let Ok(id) = lua.globals().get::<String>("__curseen_script_id") {
        let dir = lua
            .globals()
            .get::<String>("__curseen_script_dir")
            .ok()
            .map(std::path::PathBuf::from);
        return ScriptIdentity { dir, id: Some(id) };
    }
    CURRENT_IDENTITY.with(|c| c.borrow().clone().unwrap_or_default())
}
