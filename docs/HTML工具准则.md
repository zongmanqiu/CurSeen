# CurSeen 随包 HTML 工具准则

> 本文件是**所有随包 HTML 工具的唯一样式正本**。新增 / 改造任何随包 HTML 工具
> （用面板「打开」、以 `file://` 起在系统浏览器的那种页面）都必须遵守本准则；
> 已有工具在改动时顺手对齐，别再各写一套。目标是**按钮颜色、状态提示、布局骨架全统一**
> ——不再出现白底 / 浅蓝 / 深蓝混用、状态条一会儿压顶部一会儿压底部。

## 一、适用范围与现成工具

- 适用：`assets/` 下、由面板工具卡「打开」的纯前端 HTML 页面。
- 现成两把（改样式时以它们互相对照）：
  - `assets/Keyboard/虚拟键鼠布局器.html`
  - `assets/Keyboard/DDNet.html`（DDNet 资源：地图 + 武器/粒子/表情/皮肤浏览、裁切与下载）
- 不适用：`assets/docs/操作手册.html`（那是文档，有自己的排版），也不是给开发者看的本地探针。
- **单文件独立**：每个工具必须是一个自包含 HTML——CSS、JS、内嵌清单全部在文件内，不引用同目录
  的脚本/样式/图片/模板；复制到任意目录、脱离 CurSeen 进程也能打开使用。联网能力只能依赖公开
  网络接口与浏览器允许的能力，离线/无宿主时应有内嵌数据或明确的可降级提示，不能白屏或强制要求宿主。
- 随包发行：HTML 放对应资产目录，面板侧在 `paths.rs` 加路径函数、配一个工具卡入口打开。
  CurSeen 自己的「增强会话」只能用**临时副本注入随机令牌**（`tool_proxy::open_tool_page`），
  原文件不写端口、地址或令牌；`platform/tool_proxy` 只作可选增强（只绑 127.0.0.1、白名单、
  每请求验令牌、连接数/时限封顶），不是页面可用的前提。

## 二、配色令牌（照抄这一段，不要写死颜色）

```css
:root{
  --bg:#f5f5f1;        /* 页面底 */
  --panel:#fff;        /* 卡片 / 按钮底 */
  --line:#d8d8d0;      /* 描边 / 分隔线 */
  --ink:#222;          /* 主文字 */
  --muted:#666;        /* 次文字 / 状态 */
  --accent:#185fa5;    /* 强调蓝：primary 按钮、hover、链接 */
  --accentbg:#eaf2fb;  /* 强调浅底：选中行 */
  --mono:ui-monospace,Consolas,"Courier New",monospace
}
```

- 强调色**只有** `--accent` 一个蓝。禁止再写 `#0c447c` 之类的深蓝硬编码做 hover——
  统一用 `filter:brightness(1.1)`，这样深浅只需改一处令牌。
- 语义色固定：警告 `#a05a00`、错误 `#b3261e`、成功用 `--accent`。

## 三、按钮：四态统一（照抄这一段）

```css
button{font:14px system-ui;padding:6px 12px;border:1px solid var(--line);background:var(--panel);color:var(--ink);border-radius:6px;cursor:pointer}
button:hover:not(:disabled){border-color:var(--accent);color:var(--accent)}
button:disabled{opacity:.45;cursor:default}
button.primary{background:var(--accent);border-color:var(--accent);color:#fff}
button.primary:hover:not(:disabled){color:#fff;filter:brightness(1.1)}
```

四态口径：

| 态 | 外观 | 规则 |
|---|---|---|
| 普通 | 白底描边、深字 | `button` 默认 |
| 普通 hover | 描边与字变强调蓝 | `button:hover:not(:disabled)` |
| 主操作 | 蓝底白字 | `class="primary"` |
| 主操作 hover | 同色微亮 | `brightness(1.1)`，**不换深蓝色值** |
| 禁用 | 半透明、默认光标 | `opacity:.45`，不要给 disabled 单独写 hover 恢复 |

**用 `primary` 的判据**：把内容**保存到本地 / 导出 / 下载**的主操作按钮用蓝底 primary
（布局器「另存为」、DDNet 资源的「保存 / 下载」）；搜索、刷新、切换、取消等辅助操作用普通描边按钮。
同一页面里主操作可以有多个（例：皮肤工具「保存选区 / 保存皮肤 / 保存全部」都 primary），
不要为了"只蓝一个"把其余做成白底——那正是历史上被反复指出的不一致。

- 底部成组操作按钮统一高度：`{height:38px;font-size:14px}`（用 `.saves button` / `.center-foot button`
  这类容器选择器加，不要改按钮四态本身）。
- 小按钮用 `button.mini{...}`，仍是这套配色，只是 padding 更小。

## 四、状态条（四级）统一

状态用标题旁的 `#status`，**不放底部**（底部空间留给预览画布）。四级颜色：

```css
#status{font:12px/1.4 var(--mono);color:var(--muted);margin-left:12px;font-weight:400;opacity:0;transition:opacity .18s}
#status.show{opacity:1}
#status.warn{color:#a05a00}
#status.err{color:#b3261e}
#status.ok{color:var(--accent)}
```

- `<header><h1>标题<span id="status" role="status" aria-live="polite"></span></h1></header>`
- `status(t, level)`：`level` 只认 `warn` / `err` / `ok`，默认 info；info / warn / ok 几秒后淡出，
  **err 不自动消失**（要用户处理的事不能闪一下就没）。`document.title` 同步带上状态，便于无焦点时排查。
- 工具若有长期提示（如布局器的操作说明），单独用 `.status` 文本区，不走这套闪显状态条，两者不冲突。

## 五、布局骨架

- `header` 固定 48px、垂直居中、页面不整体滚动（`overflow:hidden`）；内容区 `flex:1;height:0;min-height:0`
  自己滚。资源/列表工具：左侧可滚列表 + 右侧详情/预览两栏（`.wrap` grid）。
- 列表用表格式行：列头可点排序、带 ▲/▼ 指示；列表三列口径固定为 **名称 / 作者 / 日期**，
  其它元信息（许可、来源、下载数、社区/高清标记）放右侧信息区，不往列表塞第四列。
- 缩放徽标 `.zoom-badge` 浮在预览右下角，纯百分比文字。

## 六、预览与图片加载（跨域）

- 预览支持滚轮缩放、拖动平移、双击复位；缩略图用 IntersectionObserver 懒加载 + LRU 缓存
  （缩略图缓存**合成后的小图**，原图不进长驻缓存，避免翻几百张就几百 MB）。
- 图片跨域分两类：带 `Access-Control-Allow-Origin:*` 的（如 ddnet.org 官方皮肤图/地图）可 `file://` 直连；
  只认 `*.ddrace.cn` 的商店 CDN（`up.muui.cn`）在独立模式不能读像素：预览先带 CORS 加载，
  失败后去掉 `crossOrigin` 重试，只展示原图并明确标「仅预览」；单张下载退化为新标签打开原图由用户另存，
  批量下载按钮给出能力边界提示。只有从 CurSeen 打开、临时页携带宿主注入会话令牌时才走
  `tool_proxy` 的 `/asset-img`、`/skins` 等白名单路由获得完整能力。不要把无代理当报错阻断页面。
- `showSaveFilePicker` 自选保存位置，`<a download>` 兜底；zip 用页面内 `zipStore`（store 模式 + crc32），
  不引外部库；导出 PNG 写 `Software / Author / Source` 文本块保留署名。

## 七、新增工具自检清单

1. 配色令牌是否照抄 §二、没有写死其它蓝色值？
2. 按钮四态是否照抄 §三、导出/保存按钮是否 `class="primary"`？
3. 状态条是否 §四 结构、err 是否不自动消失？
4. 列表列头是否「名称/作者/日期」、其它信息是否在右侧？
5. 图片跨域是否按 §六 选对直连 / 代理？
6. LF 行尾（Windows 文本模式写会把 LF 变 CRLF，见踩坑记录）、浏览器实测布局通过？
