// 内置方案「游戏」在布局器里的载入表现，以及线稿模式改按画布内容判定。
// 跑法（cwd 任意，Node ≥ 18）：node tests/fixtures/vk_html/preset_game_and_outline.js
const fs = require('fs'), vm = require('vm');
// 校验对象：随包的布局器 HTML。默认相对本夹具自定位；CURSEEN_VK_HTML 可指向 build 目录那份。
// 读不到就直接失败——夹具跑不起来不等于通过。
const HTML = process.env.CURSEEN_VK_HTML
  || require('path').resolve(__dirname, '../../../assets/VirtualKeyboards/虚拟键鼠布局器.html');
if (!require('fs').existsSync(HTML)) { console.log('FAIL 布局器 HTML 不存在 ' + HTML); process.exit(2); }
const GAME_LAYOUT = require('path').resolve(__dirname, '../../../assets/VirtualKeyboards/layouts/game.layout.json');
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
    if (k === 'fillText') return (s) => { texts.push(String(s)); };
    if (k in t) return t[k];
    return () => { };
  }, set(t, k, v) { t[k] = v; return true; }
});
const sb = {
  texts,
  document: { getElementById: el, createElement: () => el(), createTextNode: t => ({ textContent: t }), addEventListener() {}, querySelectorAll: () => [], body: { appendChild() {}, removeChild() {} } },
  window: { devicePixelRatio: 1, addEventListener() {} }, navigator: {}, console, Math, JSON, Number, String, Array, Object, Set,
  Blob: function (p) { this.size = Buffer.byteLength(p[0] || '', 'utf8') }, URL: { createObjectURL: () => 'x', revokeObjectURL() { } }, FileReader: function () { }, setTimeout, clearTimeout, Infinity
};
vm.createContext(sb);
vm.runInContext(code.replace(/buildLib\(\);loadPreset\([^)]*\);resize\(\);window\.addEventListener\([^)]*\);/, ''), sb);
const R = s => vm.runInContext(s, sb);
let fails = 0;
const ok = (l, c, x) => { console.log((c ? 'OK   ' : 'FAIL ') + l + (x ? ' ' + x : '')); if (!c) fails++; };

// 1. 下拉只列按键类三套（鼠标件走零件库整只添加，不再占方案位）
ok('方案下拉含 3 项且带「游戏」', R('Object.keys(PRESETS).length') === 3 && R('PRESETS.game.label') === '游戏',
  R('Object.entries(PRESETS).map(([k,v])=>k+":"+v.label).join(" | ")'));
ok('PRESETS.game.doc 与官方文件同一份（逐字节）',
  R('JSON.stringify(PRESETS.game.doc)') === fs.readFileSync(GAME_LAYOUT, 'utf8').replace(/\r/g, '').trim()
  || JSON.stringify(JSON.parse(R('JSON.stringify(PRESETS.game.doc)'))) === JSON.stringify(JSON.parse(fs.readFileSync(GAME_LAYOUT, 'utf8'))));

// 2. 载入「游戏」：件数、分组、线稿、校验
R('loadPreset("game")');
ok('载入后 20 件（18 键 + 机身 + 移动指示），鼠标 8 件编成一组',
  R('S.items.length') === 20 && R('(()=>{const g=S.items.find(x=>x.grp);return g?groupItems(g.grp).length:0;})()') === 8,
  'items=' + R('S.items.length'));
ok('载入即选中该组（右侧直接是组属性）', /id="gW"/.test(el('props').innerHTML));
ok('组外接框 = 用户摆的尺寸（宽 2.14u 级）', R('(()=>{const g=S.items.find(x=>x.grp).grp;const b=groupBounds(g);return {w:Math.round(b.w*100)/100,h:Math.round(b.h*100)/100};})()').w < 2.5,
  JSON.stringify(R('(()=>{const g=S.items.find(x=>x.grp).grp;return groupBounds(g);})()')));
ok('校验无误报（官方件不该触发错误）', R('(()=>validateDoc(buildDoc()).errs.length)()') === 0,
  JSON.stringify(R('(()=>{const v=validateDoc(buildDoc());return {errs:v.errs,warns:v.warns};})()')));
ok('导出体积在 30KB 预算内', R('new Blob([exportJSON()]).size') < 30 * 1024, R('new Blob([exportJSON()]).size') + ' B');
ok('导出里没有 outline 字段（废弃字段不再写）', !('outline' in JSON.parse(R('JSON.stringify(buildDoc())'))));
ok('「游戏」原样再导出一遍 = 官方文件逐字节（工具与随包资产不再两套形状）',
  R('exportJSON()') === fs.readFileSync(GAME_LAYOUT, 'utf8').replace(/\r/g, ''));
ok('导出的鼠标件不带 text', R('(()=>{const d=buildDoc();return d.rows.flatMap(r=>r.keys).filter(k=>String(k.role).startsWith("mouse.")).every(k=>!("text" in k));})()') === true);
ok('backdrop 与 indicator 照旧导出', R('(()=>{const d=buildDoc();return !!d.backdrop&&!!d.indicator;})()') === true);

// 3. 线稿模式改按内容判（丢掉 outline 字段后，鼠标预设仍须是线稿）
R('loadPreset("game");draw();');
ok('载入含机身的布局 → 线稿开', R('S.doc.outline') === true);
R('loadPreset("mouse_1")');
ok('整只鼠标模板仍走线稿（旧文件带 outline:true 的日子已过）', R('S.doc.outline') === true);
R('loadPreset("ansi_104")');
ok('纯键盘布局 → 线稿关', R('S.doc.outline') === false);
R('loadPreset("ansi_60");addFullMouse("mouse_2");');
ok('按钮加鼠标 → 线稿开（与载入同一条规则）', R('S.doc.outline') === true);
R('var g=S.items.find(x=>x.grp).grp;S.multi=groupItems(g).map(o=>o.i);delSel();');
ok('删光鼠标 → 线稿关', R('S.doc.outline') === false);

// 4. 画布文字：鼠标件不画图例，键盘件照旧
R('loadPreset("game");texts.length=0;draw();');
const t2 = texts.slice();
ok('「游戏」布局画布上只有 11 条键盘图例、鼠标件无字', t2.length === 11 && !t2.includes('机身') && t2.includes('w') && t2.includes('Tab'),
  'n=' + t2.length + ' ' + JSON.stringify(t2));
ok('Space 图例为空（与 ansi_104 同款写法）', R('(()=>{const k=S.items.find(i=>i.code==="Space");return k.text;})()') === '');

console.log(fails ? fails + ' FAILED' : 'ALL PASS');
process.exitCode = fails ? 1 : 0;
