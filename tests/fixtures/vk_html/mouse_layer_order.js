// 布局器图层判据（2026-11-28 用户口径）：侧键 / 滚轮 / 移动指示必须压在左右键与机身上面。
//
// 三条：
//   1) `orderMouseParts` 的叠放次序与预设里的原始顺序无关（机身 → 左右键 → 滚轮/侧键 → 指示）；
//   2) 「＋ 整只鼠标」落地后 S.items 的顺序符合上述次序（数组末尾 = 最上层）；
//   3) 画布 `draw()` **最后画的是指示器**——即使它在数组中被挪到最前（用户自己拖过图层）。
//      运行时也是最后画（`virtual_keyboard/mod.rs::draw`），编辑器必须跟它一致，否则
//      "画布看着被挡住、真机却在最上面"。
//
// 跑法（cwd 任意，Node ≥ 18）：node tests/fixtures/vk_html/mouse_layer_order.js
const fs = require('fs');
const vm = require('vm');
const HTML = process.env.CURSEEN_VK_HTML
  || require('path').resolve(__dirname, '../../../assets/VirtualKeyboards/虚拟键鼠布局器.html');
if (!fs.existsSync(HTML)) {
  console.log('FAIL 布局器 HTML 不存在 ' + HTML);
  process.exit(2);
}
const html = fs.readFileSync(HTML, 'utf8');
const code = html.match(/<script>([\s\S]*)<\/script>/)[1];

// 画布调用记录：只记方法名，用来判断"最后画的是谁"。
const calls = [];
const cache = {};
function el(id) {
  if (id && cache[id]) return cache[id];
  const o = {
    id, value: '', checked: true, innerHTML: '', textContent: '', style: {}, className: '', dataset: {}, disabled: false, hidden: true,
    appendChild() {}, setPointerCapture() {}, focus() {}, click() {}, querySelectorAll: () => [],
    addEventListener(type, fn) { if (id === 'stage') { (o._ev || (o._ev = {}))[type] = fn; } },
    getBoundingClientRect() { return { left: 0, top: 0, width: 900, height: 600 }; },
    parentElement: { getBoundingClientRect() { return { width: 900, height: 600 }; }, clientHeight: 600 },
    getContext() { return ctx; }, clientWidth: 900, clientHeight: 600,
  };
  if (id) cache[id] = o;
  return o;
}
const ctx = new Proxy({}, {
  get(t, k) {
    if (k === 'isPointInPath') return () => false;
    if (k === 'measureText') return s => ({ width: String(s).length * 7 });
    if (k === 'canvas') return el('stage');
    if (k in t) return t[k];
    return (...a) => { calls.push(k); };
  },
  set(t, k, v) { t[k] = v; return true; },
});
const sb = {
  document: { getElementById: el, createElement: () => el(), createTextNode: t => ({ textContent: t }), addEventListener() {}, querySelectorAll: () => [] },
  window: { devicePixelRatio: 1, addEventListener() {} },
  navigator: { clipboard: { writeText: async () => { } } },
  console, Math, JSON, Number, String, Array, Object,
  Blob: function (p) { this.size = Buffer.byteLength(p[0] || '', 'utf8'); },
  URL: { createObjectURL: () => 'x', revokeObjectURL() { } },
  FileReader: function () { }, setTimeout, clearTimeout, Infinity,
};
vm.createContext(sb);
vm.runInContext(code.replace(/buildLib\(\);loadPreset\([^)]*\);resize\(\);window\.addEventListener\([^)]*\);/, ''), sb);
const R = s => vm.runInContext(s, sb);

let fails = 0;
const ok = (l, c, x) => {
  console.log((c ? 'OK   ' : 'FAIL ') + l + (x !== undefined ? ' ' + x : ''));
  if (!c) fails++;
};

// 1) 排序函数：与输入顺序无关，且同档内保持稳定
const sorted = R(`orderMouseParts(['moveInd','sideF','body','right','left','wheelUp','wheelDn','sideB','left'])`);
ok('叠放次序固定为 机身→左右键→滚轮/侧键→指示',
  JSON.stringify(sorted) === JSON.stringify(['body', 'left', 'left', 'right', 'wheelUp', 'wheelDn', 'sideF', 'sideB', 'moveInd']),
  JSON.stringify(sorted));
ok('排序不改原数组', JSON.stringify(R(`(()=>{const a=['moveInd','body'];orderMouseParts(a);return a;})()`)) === '["moveInd","body"]');

// 2) 「＋ 整只鼠标」落地顺序
R(`loadPreset('ansi_104');addFullMouse('mouse_1')`);
const order = R(`(()=>{const n=S.items.length;return S.items.slice(n-8).map(x=>x.kind==='indicator'?'moveInd':(x.code||'body'));})()`);
ok('整只鼠标：机身在最底、指示在最顶',
  order[0] === 'body' && order[order.length - 1] === 'moveInd', JSON.stringify(order));
const iLeft = order.indexOf('MouseLeft');
const iWheel = order.indexOf('WheelUp');
const iSide = order.indexOf('MouseX1');
ok('滚轮 / 侧键都在左键之上', iWheel > iLeft && iSide > iLeft, `left=${iLeft} wheel=${iWheel} side=${iSide}`);

// 3) 导出仍只有一份机身 + 一份指示，且键的顺序保住"先左右键"
const doc = R('buildDoc()');
ok('导出含 backdrop（机身）', !!doc.backdrop && doc.backdrop.role === 'mouse.body');
ok('导出含 indicator', !!doc.indicator);
const flat = [].concat(...(doc.rows || []).map(r => r.keys || [])).map(k => k.code);
ok('导出键序：左右键在滚轮/侧键之前',
  flat.indexOf('MouseLeft') < flat.indexOf('WheelUp') && flat.indexOf('MouseRight') < flat.indexOf('MouseX1'),
  JSON.stringify(flat));

// 4) 画布绘制：把指示器挪到数组最前（用户自己拖过图层），它仍必须最后画
R(`(()=>{const i=S.items.findIndex(x=>x.kind==='indicator');const [ind]=S.items.splice(i,1);S.items.unshift(ind);})()`);
ok('夹具前提：指示器已在数组最前', R(`S.items[0].kind`) === 'indicator');
R('S.sel=-1;S.multi=[]'); // 去掉选中框这类"画布 UI"，只比内容件
calls.length = 0;
R('draw()');
const lastArc = calls.lastIndexOf('arc');
const lastLine = calls.lastIndexOf('lineTo');
ok('画布最后画的是指示器（arc 晚于所有多边形）', lastArc > lastLine,
  `arc=${lastArc} lineTo=${lastLine}`);

console.log(fails ? `FAILED ${fails}` : 'ALL PASS');
process.exit(fails ? 1 : 0);
