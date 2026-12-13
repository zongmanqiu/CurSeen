# 第三方组件许可与说明（THIRD-PARTY-NOTICES.md）

> 随发布包分发。CurSeen 自身以 **GNU AGPL-3.0** 授权（见 `Cargo.toml` 的 `license` 字段）。
> 本文件列出随包分发涉及的第三方组件、它们的许可证、**从哪里取到**，以及 CurSeen 对其中
> 一部分所做的 **本地修改**——AGPL-3.0 要求分发时保留这些声明。

完整、权威的依赖树与版本见 `Cargo.lock`；本文件登记需要署名 / 有分发
义务 / 被本地修改过的部分。新增或移除依赖时必须同步本文件（见 `目录结构说明.md` §九）。

## 关于许可证栏里的「OR」

「MIT OR Apache-2.0」这类写法**不是含糊，而是精确**——它是 **SPDX 许可表达式**
（SPDX License List，ISO/IEC 5962 标准），与上游 crate 在 `Cargo.toml` / crates.io 里
声明的 `license` 字段**逐字一致**，本文件不做任何改写。含义是：该组件的作者同时按
两个许可证授权，**使用者任选其一**满足条款即可。本包对这类组件同时附上两份全文
（直接依赖是 `licenses/<包名>-LICENSE-*.txt`，传递依赖汇总在 `licenses/THIRD-PARTY-LICENSES.txt`），
所以按任何一个都拿得到需要的文本。
把「OR」自行删改成单一许可证反而是**错误**的——那会谎报上游的授权意图。
CurSeen 自身是单一许可证（AGPL-3.0），不存在这个问题。

## 一、本地修改过的依赖（重点）

| 组件 | 版本 | 许可证 | 位置 | 修改 |
|---|---|---|---|---|
| `windui` | 0.35.0 | MIT OR Apache-2.0 | `.3rdParty/wind-ui-rust-0.35.0`（path 依赖，**不在仓库内**） | 有，逐条登记在 **`patches/wind-ui-rust-0.35.0/PATCHES.md`**；源码里每处用 `★ CurSeen 补丁 0NN` 标注 |

**我们的修改在哪里可以取到**：`patches/wind-ui-rust-0.35.0/` 存放的是**修改后的完整文件**
（不是 diff），与 `PATCHES.md` 的逐条说明一一对应——这就是 AGPL-3.0 / MIT 所要求的
"提供修改"的落点。上游原始归档 + 本仓库的 `patches/`，两者合起来构成可分发的对应源码。

 `windui` 自带 `LICENSE-MIT` 与 `LICENSE-APACHE` 两份许可文本，本程序按 MIT OR Apache-2.0
的条款使用该库；两份原文随发布包分发（见第四节）。

### 上游源码的获取方式

唯一的本地 path 依赖不在 git 仓库内，且**不是** crates.io 上的原样版本（本项目用的是打了补丁
的上游源码）。它们的上游地址登记在 `main/build/deps.txt`，构建时自动取回：

| 组件 | 版本 | 上游地址 |
|---|---|---|
| `wind-ui-rust` | 0.35.0 | <https://codeload.github.com/huanfeng/wind-ui-rust/tar.gz/refs/tags/v0.35.0> |

> `nnnoiseless` 曾经也是 path 依赖，2026-09-28 起直接用 crates.io 版（与本仓 vendored
> 版逐字一致，实测确认），故从本表与 `.3rdParty/` 中移除。

## 二、依赖清单（未本地修改）

| 组件 | 版本 | 许可证 | 用途 |
|---|---|---|---|
| `windows` | 0.62.x | MIT OR Apache-2.0 | Win32 API 绑定（截图 / DXGI 录屏 / Media Foundation 编码 / 剪贴板 / 音频） |
| `mlua`（Lua 5.4, vendored） | 0.12.x | MIT | 鼠标拖尾 / 点击效果等特效脚本引擎 |
| Lua | 5.4 | MIT | 由 `mlua` 的 `vendored` feature 静态编入 |
| `nnnoiseless`（RNNoise 的纯 Rust 移植） | 0.5.2 | BSD-3-Clause | 麦克风降噪（crates.io，`default-features = false`；2026-09-28 前 vendor 于 `.3rdParty/`，未修改过） |
| `tiny-skia`（经  `windui` 引入） | 0.12.x | BSD-3-Clause | CPU 软渲染光栅化（★ 2026-09-28 实测 registry `Cargo.toml` 勘误：此前误写为 MIT OR Apache-2.0；其上游 Skia 祖源是 zlib 风格，但本 crate 自身按 BSD-3-Clause 授权） |
| `serde` / `serde_json` | 1.0.x | MIT OR Apache-2.0 | 配置持久化 |
| `log` / `env_logger` | 0.4 / 0.11 | MIT OR Apache-2.0 | 日志 |
| `png` | 0.18.x | MIT OR Apache-2.0 | 图标产物编码；关于页二维码、悬浮标图片解码 |
| `resvg` | 0.48.x | Apache-2.0 OR MIT | **默认构建、编进 exe**：虚拟键盘「皮肤图」的 SVG 键帽由它在运行期光栅化（`src/modules/virtual_keyboard/skin.rs`），构建期图标产物（`examples/gen_icon.rs`）也用同一份代码。★ 此前本节把它写成"optional、既不进 exe 也不随包分发"——那是 2026-11-24 之前的状态，皮肤改成 SVG 实时渲染后已不成立，故其原文现在随包（`licenses/resvg-LICENSE-*.txt`） |
| `gif` | 0.13.x | MIT OR Apache-2.0 | 悬浮标「图片」类型的 GIF 动画帧解码 |
| `ureq`（native-tls + gzip） | 3.x | MIT OR Apache-2.0 | 更新检查与下载 |
| `native-tls`（Windows 侧落到 `schannel`） | 0.2.x | MIT OR Apache-2.0 | `ureq` 的 TLS 后端；加解密与信任链实际由**系统** Schannel 完成（2026-10-08 起取代 `rustls` + `ring`，理由见 `Cargo.toml` 注释） |
| `chrono` | 0.4.x | MIT OR Apache-2.0 | 时间戳（日志 / 产物命名） |
| `rand` | 0.8.x | MIT OR Apache-2.0 | 特效随机量 |
| `flate2` | 1.x | MIT OR Apache-2.0 | PNG / GIF / 压缩包的 deflate；显式直接依赖（见 `Cargo.toml` 注释） |
| `windows-core` | 0.62.x | MIT OR Apache-2.0 | `windows` 0.62 的 `#[implement]` 宏生成 `::windows_core::*` 绝对路径，须作直接依赖 |

> 版本号以 `Cargo.lock` 为准；上表记录的是本文件最后更新时的取值。
>
> 上表以 `curseen-ui` 在 `Cargo.toml` 里**主动声明**的直接依赖为主，另列 `native-tls`
> 这一条需单独说明的传递依赖（TLS 后端）。`Lua`（mlua vendored）、`usvg`（经 resvg）、
> `tiny-skia` / `toml`（经 windui）、`easyfft` / `once_cell`（经 nnnoiseless）等是传递
> 依赖，也随二进制分发许可义务，这里一并列出备查。
>
> ★ **`toml` 虽是传递依赖，但确实编进了产物**（ `windui` 的正常依赖，用来读主题配置，
> 不是构建期工具），因此同样有署名义务——**别因为"不是直接依赖"就把它删掉**。
>
> ★★ **许可全文随包分发，分两桶放**：上表是**索引**（组件 / 版本 / 许可 / 上游），
> 正文是文件，两桶各管各的、互不重复：
>
> * **直接依赖**（我们主动用的每一个库，含本地 path 依赖 `windui`）：
>   `licenses/<包名>-<上游文件名>.txt`，一包一份或两份（MIT 与 Apache-2.0 并存就收全）。
>   正本在源码仓 `main/licenses/`，由 `build/gen_direct_dep_licenses.py` **从 `Cargo.toml`
>   派生**（不是手抄名单），并与 cargo registry 的上游原件逐字节核对——缺一份、漂一个
>   字节、多一个孤儿，部署当场失败。
> * **传递依赖**（本文件点名的那几个）：合并进 `licenses/THIRD-PARTY-LICENSES.txt`，
>   由 `build/gen_third_party_licenses.py` 从 `Cargo.lock` + cargo registry 收集（部署时
>   自动跑，见 `gen_licenses.py`）。
>
> 为什么不能只写索引、也不能只靠一份手写名单：MIT / Apache-2.0 / BSD-3-Clause 都要求
> **许可全文随副本一起分发**，"原文在 cargo registry 缓存里"对没有 Rust 工具链的接收者
> 不成立；而名单与 `Cargo.toml` 之间若没有机器在读，就会像 2026-11-28 查出的那样——
> 随包文本悄悄漏掉 6 个已编进 exe 的组件。权威全集是随包的 `licenses/Cargo.lock`。

## 二b、随包分发的素材（非代码依赖）

| 素材 | 许可证 | 来源 |
|---|---|---|
| `assets/Sounds/*.wav`（出厂点击 / 悬停 / 开关音效，14 个文件） | CC0 1.0 | [Kenney UI Audio](https://github.com/Calinou/kenney-ui-audio)（Kenney 原 Zip 与本包所收版本一致口径，见 `assets/Sounds/README.md`） |
| `assets/VirtualKeyboards/styles/map-ddnet/Tutorial.png`（虚拟键盘「地图图」底图：DDNet 地图 `Tutorial` 的游戏截图） | CC-BY-SA（作者在地图信息项声明，未标版本） | 作者 **unique2 & Alisa**；地图页 <https://ddnet.org/maps/?map=Tutorial>；地图文件 <https://ddnet.org/mappreview/Tutorial.map>；许可 URI <https://creativecommons.org/licenses/by-sa/4.0/> |
| `assets/VirtualKeyboards/styles/map-ddnet/Pogo.png`（虚拟键盘「地图图」底图：DDNet 地图 `Pogo` 的游戏截图） | CC BY（作者在地图信息项声明，未标版本） | 作者 **Isera**；地图页 <https://ddnet.org/maps/?map=Pogo>；地图文件 <https://ddnet.org/mappreview/Pogo.map>；许可 URI <https://creativecommons.org/licenses/by/4.0/> |
| `assets/VirtualKeyboards/styles/map-ddnet/Redline Nade.png`（虚拟键盘「地图图」底图：DDNet 地图 `Redline Nade` 的游戏截图） | CC-BY（作者在地图信息项声明，未标版本） | 作者 **Cammodude**；地图页 <https://ddnet.org/maps/?map=Redline%20Nade>；地图文件 <https://ddnet.org/mappreview/Redline%20Nade.map>；许可 URI <https://creativecommons.org/licenses/by/4.0/> |
| `assets/VirtualKeyboards/styles/map-ddnet/run_sunsetcave.png`（虚拟键盘「地图图」底图：DDNet 地图 `run_sunsetcave` 的游戏截图） | (CC) BY-SA（作者在地图信息项原样声明，未标版本） | 作者 **SkizZ & Zatline**；地图页 <https://ddnet.org/maps/?map=run_sunsetcave>；地图文件 <https://ddnet.org/mappreview/run_sunsetcave.map>；许可 URI <https://creativecommons.org/licenses/by-sa/4.0/> |
| `assets/VirtualKeyboards/styles/skin-ddnet/froghat.svg`（虚拟键盘「皮肤图」键帽底图：DDNet 皮肤 `froghat` 的矢量件） | CC0 | 作者 **Meyumie**；皮肤页 <https://ddnet.org/skins/skin/community/froghat.png> |
| `assets/VirtualKeyboards/styles/skin-ddnet/generic.svg`（虚拟键盘「皮肤图」键帽底图：DDNet 皮肤 `generic` 的矢量件） | CC0 | 作者 **Themix**；皮肤页 <https://ddnet.org/skins/skin/community/generic.png> |
| `assets/VirtualKeyboards/styles/skin-ddnet/kitty_twintri.svg`（虚拟键盘「皮肤图」键帽底图：DDNet 皮肤 `kitty_twintri` 的矢量件） | CC0 | 作者 **Ravie**；皮肤页 <https://ddnet.org/skins/skin/kitty_twintri.png> |
| `assets/VirtualKeyboards/styles/skin-ddnet/kirby_yoshi.svg`（虚拟键盘「皮肤图」键帽底图：DDNet 皮肤 `kirby_yoshi` 的矢量件） | CC BY | 作者 **Matrose l_I**；皮肤页 <https://ddnet.org/skins/skin/community/kirby_yoshi.png>；许可 URI <https://creativecommons.org/licenses/by/4.0/> |
| `assets/VirtualKeyboards/styles/skin-ddnet/P_Panda_OneTwo.svg`（虚拟键盘「皮肤图」键帽底图：DDNet 皮肤 `P_Panda_OneTwo` 的矢量件） | CC BY | 作者 **宝娟我嗓zi**；皮肤页 <https://ddnet.org/skins/skin/community/P_Panda_OneTwo.png>；许可 URI <https://creativecommons.org/licenses/by/4.0/> |
| `assets/KeyboardPet/skins/froghat.png`（键盘桌宠形象：DDNet 皮肤 `froghat` 的原始 256×128 图集） | CC0 | 作者 **Meyumie**；皮肤页 <https://ddnet.org/skins/skin/community/froghat.png> |
| `assets/KeyboardPet/skins/generic.png`（键盘桌宠形象：DDNet 皮肤 `generic` 的原始 256×128 图集） | CC0 | 作者 **Themix**；皮肤页 <https://ddnet.org/skins/skin/community/generic.png> |
| `assets/KeyboardPet/skins/kirby_yoshi.png`（键盘桌宠形象：DDNet 皮肤 `kirby_yoshi` 的原始 256×128 图集） | CC BY | 作者 **Matrose l_I**；皮肤页 <https://ddnet.org/skins/skin/community/kirby_yoshi.png>；许可 URI <https://creativecommons.org/licenses/by/4.0/> |
| `assets/KeyboardPet/skins/P_Panda_OneTwo.png`（键盘桌宠形象：DDNet 皮肤 `P_Panda_OneTwo` 的原始 256×128 图集） | CC BY | 作者 **宝娟我嗓zi**；皮肤页 <https://ddnet.org/skins/skin/community/P_Panda_OneTwo.png>；许可 URI <https://creativecommons.org/licenses/by/4.0/> |
| `assets/KeyboardPet/skins/twintri.png`（键盘桌宠形象：DDNet 皮肤 `kitty_twintri` 的高清图集） | CC0 | 作者 **Ravie**；皮肤页 <https://ddnet.org/skins/skin/kitty_twintri.png> |
| `assets/KeyboardPet/skins/default.png`（键盘桌宠形象：DDNet 官方 `default` 图集） | zlib | 作者 **Magnus Auvinen**；随 DDNet 源码 `data/skins/default.png` 分发（`licenses/` 无单独文案，许可随 DDNet 客户端源码的 LICENSE） |

> CC0 1.0 不要求署名，但本包仍随附其全文（`licenses/CC0-1.0.txt`）与来源声明——
> 便于接收者核验素材出处。素材清单与格式说明见 `assets/Sounds/README.md`。
>
> 皮肤 5 件 SVG **各自**带 Dublin Core 署名元数据（`dc:creator` / `dc:rights` / `dc:source`，
> 值是 DDNet 线上索引原样给的串），拷走单个文件署名也不会丢。
>
> 键盘桌宠的 4 件 DDNet 皮肤 PNG（`KeyboardPet/skins/{froghat,generic,kirby_yoshi,P_Panda_OneTwo}.png`）
> 是**官方原图直接下载**的 256×128 图集，PNG 里没有可嵌的署名位——署名义务由本表承担
> （CC BY 的两件必须随包保留作者与许可 URI，见 `assets/KeyboardPet/README.md` 的皮肤表）。
>
> 两套 ddnet 主题的素材都是**按许可挑进项目**的：地图只收许可明确的**游戏画面截图**
> （不是地图源文件，仅用作键帽底图），皮肤只收 DDNet 官方皮肤库里 CC0 / CC BY 的矢量件；
> 许可未声明、或含 NC / ND 的一律不随包。逐件的作者 / 许可 / 来源、许可义务与换图方法见
> 同文件夹台账 `assets/VirtualKeyboards/styles/map-ddnet/素材来源.md` 与
> `.../skin-ddnet/素材来源.md`——上表是随包分发的**索引**，台账是全量记录。

## 二c、经脚本页在线安装的 Lua 扩展包（**不随包分发**）

这些包不在本发行包里，由用户在「脚本」页从官方仓库下载；此处登记来源与许可，
是因为它们的代码由 CurSeen 重写并署名。

| 扩展包 | 许可证 | 来源 | 说明 |
|---|---|---|---|
| `assets/lua/scripts/CursorFX/` | AGPL-3.0（CurSeen） | 参考与致谢：<https://github.com/devkancheti4-design/cursorfx>（上游 MIT） | 42 个效果的 CurSeen Lua 独立重实现；未复制原项目图片/音频/GIF。包内自带 `LICENSE` / `README.md`（随在线包一起下载）。 |
| `assets/lua/scripts/CursorX/` | AGPL-3.0（CurSeen） | 参考与致谢：<https://github.com/Felix-au/CursorX-Interactive-Cursor-Effects>（上游 MIT） | 24 个光标效果的 CurSeen Lua 独立重实现；未复制原项目图片/音频/其它素材。包内自带 `LICENSE` / `README.md`（随在线包一起下载）。 |
| `assets/lua/scripts/MFCMouseEffect/` | AGPL-3.0（CurSeen） | 参考与致谢：<https://github.com/sqmw/MFCMouseEffect>（上游 MIT） | 25 个效果的 CurSeen Lua 独立重实现；未复制原项目代码/图片/音频/3D 模型。包内自带 `LICENSE` / `README.md`（随在线包一起下载）。 |

> 这些脚本是 CurSeen 的独立 Lua 重实现（效果名保留原库原名），不是上游代码的
> 直接拷贝。这里提到 CursorFX / CursorX / MFCMouseEffect 是为了说明效果来源并致谢；
> 上游版权归其作者，不代表上游对本目录代码主张版权。`LICENSE` 与每个脚本头注释均保留
> 来源说明。

## 二d、随包 HTML 工具内嵌的 JS 库（非代码依赖）

键盘页「工具」卡的三把 HTML 工具是随包产品件；其中「地图-ddnet」内嵌了四个 JS 库，
按 MIT 许可要求声明如下。版本与版权行抄自各文件头注释，完整声明仍保留在
`assets/VirtualKeyboards/地图-ddnet.html` 的原位。

| 库 | 版本 | 许可证 | 版权 |
|---|---|---|---|
| jQuery | 1.10.2 | MIT | Copyright (c) 2005, 2013 jQuery Foundation, Inc. |
| jquery.mousewheel | 3.1.3 | MIT | Copyright (c) 2013 Brandon Aaron (http://brandonaaron.net) |
| gl-matrix | 2.2.0 | MIT | Copyright (c) 2013 Brandon Jones, Colin MacKenzie IV |
| zlib.js | 2012 | MIT | Copyright (c) 2012 imaya |

MIT 许可全文（四个库共用）：

```
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## 三、系统组件（不随程序分发，运行时调用）

CurSeen 不打包任何第三方 DLL，以下能力全部由 Windows 自带组件提供：

- **DXGI Desktop Duplication** —— 屏幕采集
- **Media Foundation** —— H.264 硬件编码 / 音频采集
- **Win32 / GDI / DWM** —— 窗口、抓屏、窗口外框探测
- **MCI** —— 非 WAV 音频播放（系统解码器）

## 四、随包分发的许可原文

发布用的 `licenses/` 目录里已包含全部许可文本，**跟着 `curseen.exe` 一起拷走即可**（无需事后补文件）。官方发行包由 `build/pack_release.py` 产出，已按此清单打全。
我们主动使用的每一个库，原文的**正本都在源码仓库的 `main/licenses/` 里**（不是构建时从
别处抓来的）：⑥ `gen_licenses.py` 把该目录整份同步进 `build/licenses/`，并先核对它与
cargo registry / `.3rdParty/` 里的上游原件逐字节一致——**上游改了许可，我们这里会红**，
而不是默默分发旧文本。

```
build/
├── curseen.exe
├── LICENSE                          ← CurSeen 自身：AGPL-3.0 全文
├── licenses/
│   ├── THIRD-PARTY-NOTICES.md       ← 本文件
│   ├── Cargo.lock                   ← 依赖全集（包名 / 版本 / 来源），核对许可覆盖范围用
│   ├── <包名>-<上游文件名>.txt       ← **每个直接依赖一~两份原文**（正本在 main/licenses/）
│   │     windui-LICENSE-{MIT,APACHE}.txt      本地 path 依赖（含我们的修改，见第一节）
│   │     nnnoiseless-COPYING.txt              麦克风降噪（BSD-3-Clause）
│   │     serde-LICENSE-{MIT,APACHE}.txt  windows-license-{mit,apache-2.0}.txt
│   │     mlua-LICENSE.txt  resvg-LICENSE-{MIT,APACHE}.txt  flate2-…  gif-…  png-…
│   │     chrono-LICENSE.txt  rand-…  log-…  env_logger-…  ureq-…  serde_json-…
│   │     （每个在 `Cargo.toml` 里声明的库都在，缺一即部署失败）
│   ├── CC0-1.0.txt                  ← 出厂声音素材（Kenney UI Audio）的 CC0 原文
│   └── THIRD-PARTY-LICENSES.txt     ← 传递依赖（lua-src / native-tls / usvg / tiny-skia /
│                                      toml / easyfft / once_cell）的许可全文（自动生成）
├── assets/
└── config.json                       ← 运行期数据，不进发行包
```

> 文件名 = 包名前缀 + **上游原名**照抄。上游极不统一：windui 叫 `LICENSE-MIT` /
> `LICENSE-APACHE`，`nnnoiseless` 叫 `COPYING`，`chrono` 叫 `LICENSE.txt`，`windows` 全小写
> 叫 `license-mit`。照抄原名的好处是：拿上游任意一份都能逐字节比，"我们是不是改过许可
> 文本"这个问题永远不需要靠人判断。
>
> 两个目录（`main/licenses/` 与 `build/licenses/`）之间由门禁钉住逐字节相同，见
> `tests/docs_consistency.rs` 的许可相关用例。

## 五、分发义务提示

- 分发 CurSeen 的二进制时，请连同 `LICENSE` 与整个 `licenses/` 目录一起分发
  （内含 `THIRD-PARTY-NOTICES.md`、每个直接依赖的许可原文、传递依赖全文合并、
  `Cargo.lock`）。**别把运行目录整份发出去**：程序会在自己所在目录留
  `config.json` / `log/` / `temp/`，那是使用者的配置与日志，不属于发行物。
- 对  `windui` 的本地修改必须可被获取：`patches/wind-ui-rust-0.35.0/PATCHES.md`
  与 `patches/wind-ui-rust-0.35.0/`（修改后完整文件）即为此而存在。
- 本程序为单 exe + `assets/` 的便携形态，配置、日志、运行期产物都留在程序目录。
