// 线稿刷新必须覆盖 addPart / pasteParts 两条内容变更路径（清空画布后拖入机身、粘贴整只鼠标）
// 跑法（cwd 任意，Node ≥ 18）：node tests/fixtures/vk_html/outline_refresh_paths.js
const fs = require('fs'), vm = require('vm');
// 校验对象：随包的布局器 HTML。默认相对本夹具自定位；CURSEEN_VK_HTML 可指向 build 目录那份。
// 读不到就直接失败——夹具跑不起来不等于通过。
const HTML = process.env.CURSEEN_VK_HTML
  || require('path').resolve(__dirname, '../../../assets/VirtualKeyboards/虚拟键鼠布局器.html');
if (!require('fs').existsSync(HTML)) { console.log('FAIL 布局器 HTML 不存在 ' + HTML); process.exit(2); }
const html = fs.readFileSync(HTML, 'utf8');
const code = html.match(/<script>([\s\S]*)<\/script>/)[1];
const texts = [];
const cache = {};
function el(id) {
  if (id && cache[id]) return cache[id];
  const o = {
    id, value: '', checked: true, innerHTML: '', textContent: '', style: {}, className: '', dataset: {}, disabled: false, hidden: true,
    appendChild() {}, remove() {}, setPointerCapture() {}, focus() {}, click() {}, querySelectorAll: () => [],
    addEventListener(type, fn) { if (id === 'stage') { (o._ev || (o._ev = {}))[type] = fn; } },
    getBoundingClientRect() { return { left: 0, top: 0, width: 900, height: 600 }; },
    parentElement: { getBoundingClientRect() { return { width: 900, height: 600 }; }, clientHeight: 600 },
    getContext() { return ctx; }, clientWidth: 900, clientHeight: 600
  };
  if (id) cache[id] = o; return o;
}
const ctx = new Proxy({}, {
  get(t, k) {
    if (k === 'isPointInPath') return () => false;
    if (k === 'measureText') return s => ({ width: String(s).length * 7 });
    if (k === 'fillText') return (s) => { texts.push(String(s)); };
    if (k in t) return t[k];
    return () => { };
  }, set(t, k, v) { t[k] = v; return true; }
});
const sb = {
  texts,
  document: { getElementById: el, createElement: () => el(), createTextNode: t => ({ textContent: t }), addEventListener() {}, querySelectorAll: () => [], body: { appendChild() {}, removeChild() {} } },
  window: { devicePixelRatio: 1, addEventListener() {} }, navigator: {}, console, Math, JSON, Number, String, Array, Object, Set,
  Blob: function (p) { this.size = Buffer.byteLength(p[0] || '', 'utf8'); }, URL: { createObjectURL: () => 'x', revokeObjectURL() { } }, FileReader: function () { }, setTimeout, clearTimeout, Infinity
};
vm.createContext(sb);
vm.runInContext(code.replace(/buildLib\(\);loadPreset\([^)]*\);resize\(\);window\.addEventListener\([^)]*\);/, ''), sb);
const R = s => vm.runInContext(s, sb);
let fails = 0;
const ok = (l, c, x) => { console.log((c ? 'OK   ' : 'FAIL ') + l + (x ? ' ' + x : '')); if (!c) fails++; };

// 前置：纯键盘布局线稿关
R('loadPreset("ansi_60");');
ok('纯键盘 → 线稿关（前置）', R('S.doc.outline') === false);
// 路径 1：零件库/画布拖入「机身」
R('addPart("body")');
ok('零件库拖入机身 → 线稿开（m114 修）', R('S.doc.outline') === true, 'outline=' + R('S.doc.outline'));

// 路径 2：复制整只鼠标 → 粘贴到空画布
R('loadPreset("game"); var g=S.items.find(x=>x.grp).grp; S.multi=groupItems(g).map(o=>o.i); copyParts();');
R('loadPreset("ansi_60");pasteParts();');
ok('粘贴整只鼠标到空画布 → 线稿开（m114 修）', R('S.doc.outline') === true,
  'items=' + R('S.items.length') + ' outline=' + R('S.doc.outline'));

console.log(fails ? fails + ' FAILED' : 'ALL PASS');
process.exitCode = fails ? 1 : 0;
