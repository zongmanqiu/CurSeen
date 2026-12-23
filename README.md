# CurSeen 可寻：键鼠所至 · 屏幕所书 · 不止所见

> 小而美的教学演示辅助工具 (Win10 2004+)

**⬇️ 下载 2.5.2: [Gitee](https://gitee.com/qiuzongman/curseen/releases/download/2.5.2/CurSeen_2.5.2.zip) | [GitHub](https://github.com/zongmanqiu/CurSeen/releases/download/2.5.2/CurSeen_2.5.2.zip)**

> 仓库: [Gitee](https://gitee.com/qiuzongman/curseen) | [GitHub](https://github.com/zongmanqiu/CurSeen)

> 视频: [B站](https://www.bilibili.com/video/BV18pp46QEkk/)

## 功能一览
- **鼠标轨迹**：鼠标拖尾、悬浮标、点击波纹与特效。
- **键盘呈现**：点击声音、击键回显与虚拟键盘。
- **键盘桌宠 - Tee**：待在键盘上的小 tee——打字时双手落键、按手速冒情绪符号，闲时走动 / 跳跃 / 挥武器，累了打盹；形象 / 布局 / 行为方案均可换，概率与情绪强度可在 JSON 深度定制。
- **屏幕标注**：透明 / 白板画笔，截图后可进编辑态标注。
- **截图与贴图**：截图进剪贴板或钉到桌面，贴图按「剪贴板」历史顺序取图文。
- **录制**：MP4 视频录制 + GIF 录制 + 仅录音，支持裁剪。
- **辅助**：放大镜（画中画 / 全屏）、计时器、便签与剪贴板历史。
- **可扩展**：支持 Lua 脚本扩展，脚本 API 见 `assets/lua/API.md`。
- **AI 写脚本（MCP）**：`curseen.exe --mcp` 起本地 stdio 服务器，外部 AI 可直接完成
  「写脚本 → 体检 → 离屏判据 → 出图 → 启用」的闭环；也可单用
  `--lua-check` / `--lua-trace` / `--lua-shot` 命令行验收。接入方式与工具说明见随包分发的
  `assets/docs/接入指南.md`、`assets/docs/MCP说明.md`。

> 操作方式、产物位置与固定快捷键见随包分发的 **`assets/docs/操作手册.html`**（安装目录 `assets/docs/` 内，也可从设置页「帮助」打开）。

## 构建

需要 Windows 10 2004+、Rust ≥ 1.94、Python（构建脚本）、网络（首次拉取依赖）。

在仓库根目录运行：

```bat
tools\build\full.bat
```

它把仓库的上一级当项目根（本仓通常放在 `<项目根>\main\`），`.3rdParty/`、`temp/target/`
与产物 `build/` 都在仓库之外。六步流水线，任一步失败即停：
环境体检 → 下载第三方源码 → 重放补丁 → 编译 → 测试 → 部署。
单步用 `tools\build\4_build.bat`（只编译）与 `tools\build\5_test.bat`（提交前必跑的真门禁）。

> 仓库里的 `tools/build/` 是构建脚本（源码，随仓库走）；产物在 `<项目根>\build\`。
> **对外分发的是 `python tools/build/pack_release.py` 产出的 zip**，不是 `build/` 整目录——
> 那里有使用者的配置与日志。

## 设计要点

- **分层**：`core → platform → scripting → modules → update → app → ui → runtime`，
  只允许低层不知道高层，逆向依赖视为缺陷。
- **配置即面板**：面板控件直接解析回配置，出厂默认值就是解析结果；配置写在程序目录
  `config.json`，删目录即卸载干净。
- **目录即来源**：Lua 脚本、声音素材、键盘布局与风格都是「丢文件即出现」，扩展不重编译。

技术栈：Rust（edition 2021）+ windui（本地补丁）+ Lua 5.4；CPU 软渲染，解压即用、无外部运行时。

## 文档地图

| 想找什么 | 去哪 |
|---|---|
| 构建细节与常见坑 | `tools/build/build_readme.md` |
| 目录职责 / 分层规则 | `docs/目录结构说明.md` |
| 硬约束（AI 与人都看） | `AGENTS.md` |
| 改完代码要核对什么 | `docs/开发指南.md` + `docs/目录结构说明.md`（§九 文档登记表） |
| 架构与取舍 | `docs/DESIGN.md` + `docs/DESIGN_ADOPTION.md` |
| Win32 实测结论 | `docs/PLATFORM_NOTES.md` |
| 发版流程 | `docs/RELEASE_CHECKLIST.md` |
| 面板组件 / UI 与 Lua API | `docs/UI_COMPONENTS.md` |
| 写 Lua 脚本 | `assets/docs/接入指南.md` + `assets/lua/API.md` |
| 键盘桌宠 - Tee 怎么配（AI / modder） | `assets/docs/键盘桌宠.md`（+ `assets/Keyboard/README.md` 资产版图） |
| 版本历史 / 踩坑与教训 | `docs/HISTORY.md` + `docs/pitfalls/踩坑记录*.md` |

## License

Copyright © 2026 邱宗满 <qiuzongman@foxmail.com>

CurSeen 以 [GNU AGPL-3.0](assets/licenses/LICENSE) 授权。第三方组件的许可与 CurSeen 对它们的修改说明见
[THIRD-PARTY-NOTICES.md](assets/licenses/THIRD-PARTY-NOTICES.md)；补丁明细见 `tools/patches/wind-ui-rust-0.35.0/PATCHES.md`。
