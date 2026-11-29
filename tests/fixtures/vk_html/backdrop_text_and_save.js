// 布局器机身与移动指示不画文字、「另存为…」可选位置、底部「请保存到」提示。
// 跑法（cwd 任意，Node ≥ 18）：node tests/fixtures/vk_html/backdrop_text_and_save.js
const fs = require('fs'), vm = require('vm');
// 校验对象：随包的布局器 HTML。默认相对本夹具自定位；CURSEEN_VK_HTML 可指向 build 目录那份。
// 读不到就直接失败——夹具跑不起来不等于通过。
const HTML = process.env.CURSEEN_VK_HTML
  || require('path').resolve(__dirname, '../../../assets/VirtualKeyboards/虚拟键鼠布局器.html');
if (!require('fs').existsSync(HTML)) { console.log('FAIL 布局器 HTML 不存在 ' + HTML); process.exit(2); }
const html = fs.readFileSync(HTML, 'utf8');
const code = html.match(/<script>([\s\S]*)<\/script>/)[1];
const texts = [];            // ctx.fillText 的调用记录（判"画面上有没有字"）
const cache = {};
function el(id) {
  if (id && cache[id]) return cache[id];
  const o = {
    id, value: '', checked: true, innerHTML: '', textContent: '', style: {}, className: '', dataset: {}, disabled: false, hidden: true,
    appendChild() {}, remove() {}, setPointerCapture() {}, focus() {}, click() {}, querySelectorAll: () => [],
    addEventListener(type, fn) { if (id === 'stage') { (o._ev || (o._ev = {}))[type] = fn; } },
    getBoundingClientRect() { return { left: 0, top: 0, width: 900, height: 600 } },
    parentElement: { getBoundingClientRect() { return { width: 900, height: 600 } }, clientHeight: 600 },
    getContext() { return ctx }, clientWidth: 900, clientHeight: 600
  };
  if (id) cache[id] = o; return o;
}
const ctx = new Proxy({}, {
  get(t, k) {
    if (k === 'isPointInPath') return () => false;
    if (k === 'measureText') return s => ({ width: String(s).length * 7 });
    if (k === 'fillText') return (s, x, y) => { texts.push(String(s)); };
    if (k in t) return t[k];
    return () => { };
  },
  set(t, k, v) { t[k] = v; return true; }
});
const sb = {
  texts,
  document: { getElementById: el, createElement: () => el(), createTextNode: t => ({ textContent: t }), addEventListener() {}, querySelectorAll: () => [], body: { appendChild() {}, removeChild() {} } },
  window: { devicePixelRatio: 1, addEventListener() {} }, navigator: { clipboard: { writeText: async () => { } } }, console, Math, JSON, Number, String, Array, Object, Set,
  Blob: function (p) { this.size = Buffer.byteLength(p[0] || '', 'utf8') }, URL: { createObjectURL: () => 'x', revokeObjectURL() { } }, FileReader: function () { }, setTimeout, clearTimeout, Infinity
};
vm.createContext(sb);
vm.runInContext(code.replace(/buildLib\(\);loadPreset\([^)]*\);resize\(\);window\.addEventListener\([^)]*\);/, ''), sb);
const R = s => vm.runInContext(s, sb);
let fails = 0;
const ok = (l, c, x) => { console.log((c ? 'OK   ' : 'FAIL ') + l + (x ? ' ' + x : '')); if (!c) fails++; };

// ── 1. 机身 / 移动指示不画文字，键盘键照旧画 ─────────────────────────────
R('texts.length=0;loadPreset("mouse_3");draw();');
const mouseTexts = texts.slice();
ok('鼠标布局画布上没有任何文字', mouseTexts.length === 0, JSON.stringify(mouseTexts));
R('texts.length=0;loadPreset("ansi_104");draw();');
const kbTexts = texts.slice();
ok('键盘键仍画图例（对照臂）', kbTexts.length > 100 && kbTexts.includes('Esc'), 'n=' + kbTexts.length);
R('loadPreset("mouse_3");ungroup(S.items[S.sel].grp);var bi=S.items.findIndex(x=>x.code===null&&x.kind!=="indicator");S.multi=[];S.sel=bi;renderProps();');
const bodyPanel = el('props').innerHTML;
ok('机身属性行「按键文本」禁用（与 code 同款）', /id="pText"[\s\S]*?disabled/.test(bodyPanel) && /id="pCode"[\s\S]*?disabled/.test(bodyPanel), bodyPanel.slice(0, 60));
R('loadPreset("ansi_104");S.multi=[];S.sel=0;renderProps();');
ok('普通键的「按键文本」不禁用（对照臂）', !/id="pText"[\s\S]*?disabled/.test(el('props').innerHTML));

// ── 2. 另存为：按钮名、选位置通道、取消、回退下载 ────────────────────────
ok('右上角按钮改名「另存为…」', /id="btnExport"[^>]*>另存为…<\/button>/.test(html) && !/导出布局<\/button>/.test(html));
ok('中栏底部有「请保存到 …layouts」提示', /请保存到 <code>\.\\assets\\VirtualKeyboards\\layouts<\/code>（相对 exe 目录）/.test(html));
R('loadPreset("ansi_60")');
(async () => {
  let picked = null, written = null;
  sb.window.showSaveFilePicker = async (opt) => { picked = opt; return { name: opt.suggestedName, createWritable: async () => ({ write: async (s) => { written = s; }, close: async () => { } }) }; };
  await vm.runInContext(`$('btnExport').onclick()`, sb);
  ok('走 showSaveFilePicker 并带上建议名', picked && picked.suggestedName === 'ansi_60.layout.json', JSON.stringify(picked && picked.suggestedName));
  ok('选择器带 JSON 类型描述', picked && picked.types && picked.types[0].accept['application/json'].join() === '.json');
  ok('写入的是导出的 JSON', typeof written === 'string' && JSON.parse(written).id === 'ansi_60', written && written.slice(0, 40));
  ok('成功态提示「已保存」', /已保存 ansi_60\.layout\.json/.test(el('status').textContent), el('status').textContent);

  sb.window.showSaveFilePicker = async () => { const e = new Error('cancel'); e.name = 'AbortError'; throw e; };
  await vm.runInContext(`$('btnExport').onclick()`, sb);
  ok('取消不当失败：提示「已取消保存」', el('status').textContent === '已取消保存', el('status').textContent);

  sb.window.showSaveFilePicker = async () => { const e = new Error('nope'); e.name = 'NotAllowedError'; throw e; };
  let dl = 0; const realCreate = sb.document.createElement;
  sb.document.createElement = () => { const o = realCreate(); const oldClick = o.click; o.click = () => { dl++; }; return o; };
  await vm.runInContext(`$('btnExport').onclick()`, sb);
  ok('选择器不可用时落回下载并说明原因', dl === 1 && /已下载 .*请自己放进下方目录/.test(el('status').textContent), el('status').textContent);
  delete sb.window.showSaveFilePicker; sb.document.createElement = realCreate;

  // id 允许字母/数字/_/-，字母不限大小写、也支持中文；只拦路径分隔符等非法字符
  ok('大写/中文 id 合法', R(`validateDoc({schema:1,kind:'layout',id:'WASD_游戏',name:'x',rows:[{keys:[{code:'a',w:1,h:1,at:[0,0]}]}]}).errs.length`) === 0);
  R(`S.doc.id='a/b:c*d';S.custom=true;`);
  await vm.runInContext(`$('btnExport').onclick()`, sb);
  ok('非法 id 先被校验拦住，压根到不了文件名', /已阻止保存/.test(el('status').textContent) && /id 只能/.test(el('status').textContent), el('status').textContent);
  ok('代码里没有洗文件名的死分支', !/safeName/.test(html));

  // 校验仍然阻断保存
  R('loadPreset("ansi_60");S.items[1].code=S.items[0].code;');
  await vm.runInContext(`$('btnExport').onclick()`, sb);
  ok('坏布局仍阻止保存', /已阻止保存/.test(el('status').textContent) && /重复/.test(el('status').textContent), el('status').textContent);
  console.log(fails ? fails + ' FAILED' : 'ALL PASS');
  process.exitCode = fails ? 1 : 0;
})();
