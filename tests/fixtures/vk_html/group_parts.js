// 布局器「整只鼠标成组」：三条加入路径都必须成组、组内等比缩放不变形、导出仍是官方扁平 JSON。
// 跑法（cwd 任意，Node ≥ 18）：node tests/fixtures/vk_html/group_parts.js
const fs = require('fs'), vm = require('vm');
// 校验对象：随包的布局器 HTML。默认相对本夹具自定位；CURSEEN_VK_HTML 可指向 build 目录那份。
// 读不到就直接失败——夹具跑不起来不等于通过。
const HTML = process.env.CURSEEN_VK_HTML
  || require('path').resolve(__dirname, '../../../assets/VirtualKeyboards/虚拟键鼠布局器.html');
if (!require('fs').existsSync(HTML)) { console.log('FAIL 布局器 HTML 不存在 ' + HTML); process.exit(2); }
const html = fs.readFileSync(HTML, 'utf8');
const code = html.match(/<script>([\s\S]*)<\/script>/)[1];
const cache = {};
function el(id) {
  if (id && cache[id]) return cache[id];
  const o = {
    id, value: '', checked: true, innerHTML: '', textContent: '', style: {}, className: '', dataset: {}, disabled: false, hidden: true,
    appendChild() {}, setPointerCapture() {}, focus() {}, click() {}, querySelectorAll: () => [],
    addEventListener(type, fn) { if (id === 'stage') { (o._ev || (o._ev = {}))[type] = fn; } },
    getBoundingClientRect() { return { left: 0, top: 0, width: 900, height: 600 } },
    parentElement: { getBoundingClientRect() { return { width: 900, height: 600 } }, clientHeight: 600 },
    getContext() { return ctx }, clientWidth: 900, clientHeight: 600
  };
  if (id) cache[id] = o; return o;
}
const ctx = new Proxy({}, { get(t, k) { if (k === 'isPointInPath') return () => false; if (k === 'measureText') return t => ({ width: String(t).length * 7 }); if (k in t) return t[k]; return () => { }; }, set(t, k, v) { t[k] = v; return true; } });
const sb = {
  document: { getElementById: el, createElement: () => el(), createTextNode: t => ({ textContent: t }), addEventListener() {}, querySelectorAll: () => [] },
  window: { devicePixelRatio: 1, addEventListener() {} }, navigator: { clipboard: { writeText: async () => { } } }, console, Math, JSON, Number, String, Array, Object,
  Blob: function (p) { this.size = Buffer.byteLength(p[0] || '', 'utf8') }, URL: { createObjectURL: () => 'x', revokeObjectURL() { } }, FileReader: function () { }, setTimeout, clearTimeout, Infinity
};
vm.createContext(sb);
vm.runInContext(code.replace(/buildLib\(\);loadPreset\([^)]*\);resize\(\);window\.addEventListener\([^)]*\);/, ''), sb);
const R = s => vm.runInContext(s, sb);
let fails = 0;
const ok = (l, c, x) => { console.log((c ? 'OK   ' : 'FAIL ') + l + (x ? ' ' + x : '')); if (!c) fails++; };
const near = (a, b, e) => Math.abs(a - b) <= (e === undefined ? 1e-3 : e);
// 组属性面板只有「选中组内任一零件」时才建，先选中再取输入框
const selectGroup = () => R(`(()=>{const i=S.items.findIndex(x=>x.grp&&S.groups[x.grp]);S.multi=[];S.sel=i;renderProps();return i<0?null:S.items[i].grp;})()`);

// 1) 三条加入路径都成组
R(`loadPreset('mouse_1')`);
const g1 = R(`(()=>{const i=S.items.findIndex(x=>x.grp&&S.groups[x.grp]);return i<0?null:{grp:S.items[i].grp,n:groupItems(S.items[i].grp).length,
  names:groupItems(S.items[i].grp).map(o=>o.it.name),b:groupBounds(S.items[i].grp)};})()`);
ok('整只鼠标模板载入自动成组', !!g1 && g1.n >= 8, JSON.stringify(g1 && { n: g1.n, names: g1.names }));
ok('组名取自预设 id', g1 && R(`S.groups['${g1.grp}'].name`) === '鼠标 1', g1 && R(`S.groups['${g1.grp}'].name`));
ok('组元数据不再存倍率', g1 && R(`S.groups['${g1.grp}'].scale`) === undefined);
R(`loadPreset('ansi_104')`);
ok('键盘预设不产生组', Object.keys(R('S.groups')).length === 0);
R(`loadPreset('ansi_104');addFullMouse("mouse_2")`);
const g2 = R(`(()=>{const i=S.items.findIndex(x=>x.grp&&S.groups[x.grp]);return i<0?null:{grp:S.items[i].grp,n:groupItems(S.items[i].grp).length,keys:S.items.length};})()`);
ok('左侧「＋ 整只鼠标」成组且键盘键留在组外', g2 && g2.n === 8 && g2.keys === 104 + g2.n, JSON.stringify(g2));
R(`loadDoc({schema:1,kind:'layout',id:'mix_custom',rows:[{keys:[{code:'a',w:1,h:1,at:[0,0]},{code:'MouseLeft',w:1,h:1,at:[9,0],role:'mouse.button.left'},{code:'MouseRight',w:1,h:1,at:[10,0],role:'mouse.button.right'}]}]})`);
const g3 = R(`(()=>{const i=S.items.findIndex(x=>x.grp&&S.groups[x.grp]);return i<0?null:{grp:S.items[i].grp,n:groupItems(S.items[i].grp).length};})()`);
ok('导入 JSON 的鼠标键也成组、普通键不成组', g3 && g3.n === 2 && R('S.items.length') === 3 && R('S.items[0].grp') === undefined, JSON.stringify(g3));

// 2) 输入组宽 → 整组等比
R(`loadPreset('mouse_1');var i0=S.items.findIndex(x=>x.grp&&S.groups[x.grp]);S.multi=[];S.sel=i0;renderProps();var G=S.items[i0].grp;var B0=groupBounds(G);var M0=groupItems(G).map(o=>({i:o.i,x:o.it.x,y:o.it.y,w:o.it.w,h:o.it.h}));`);
ok('选中组后面板出宽/高两格', /id="gW"/.test(el('props').innerHTML) && /id="gH"/.test(el('props').innerHTML) && !/id="gScale"/.test(el('props').innerHTML));
R(`$('gW').onchange({target:{value:'12'}})`);
const w12 = R(`(()=>{const B=groupBounds(G);return {b:B,aspect:B.w/B.h,
  cx:B.x+B.w/2,cy:B.y+B.h/2,items:groupItems(G).map(o=>({w:o.it.w,h:o.it.h,x:o.it.x,y:o.it.y}))};})()`);
ok('组宽 = 输入值 12', near(w12.b.w, 12), 'w=' + w12.b.w);
ok('组高按比例跟随', near(w12.aspect, R('B0.w/B0.h'), 1e-3), w12.aspect.toFixed(4) + ' vs ' + R('(B0.w/B0.h).toFixed(4)'));
ok('组中心不动', near(w12.cx, R('B0.x+B0.w/2')) && near(w12.cy, R('B0.y+B0.h/2')), w12.cx.toFixed(3) + ',' + w12.cy.toFixed(3));
const f = R('12/B0.w');
ok('每件 w/h 同因子缩放', w12.items.every((o, i) => near(o.w, R(`M0[${i}].w*${f}`), 2e-3) && near(o.h, R(`M0[${i}].h*${f}`), 2e-3)));
ok('每件长宽比不变', w12.items.every((o, i) => near(o.w / o.h, R(`M0[${i}].w/M0[${i}].h`), 1e-3)));
ok('成员间距同因子放大', near(w12.items[1].x - w12.items[0].x, (R(`M0[1].x`) - R(`M0[0].x`)) * f, 2e-3));

// 3) 输入组高 → 同样等比；两格读数互相同步
const h0 = R('groupBounds(G).h');
R(`$('gH').onchange({target:{value:'10'}})`);
const afterH = R('(()=>{const B=groupBounds(G);return {w:B.w,h:B.h,a:B.w/B.h};})()');
ok('改高整组等比', near(afterH.h, 10) && near(afterH.a, R('B0.w/B0.h'), 1e-2), JSON.stringify(afterH));
const panel = el('props').innerHTML;
ok('面板读回当前宽/高（不再是倍率）', /id="gW"[^>]*value="[\d.]+"/.test(panel) && /id="gH"/.test(panel) && !/id="gScale"/.test(panel));
ok('面板宽读数 == 几何宽', near(parseFloat((panel.match(/id="gW"[\s\S]*?value="([\d.]+)"/) || [])[1]), afterH.w, 2e-3), (panel.match(/id="gW"[\s\S]*?value="([\d.]+)"/) || [])[1] + ' vs ' + afterH.w);
ok('旧「缩放」行已消失', !/缩放<\/label>/.test(panel) && !/整只鼠标 ·/.test(panel));

// 4) 非法输入不动几何
const beforeBad = R('JSON.stringify(groupBounds(G))');
R(`$('gW').onchange({target:{value:''}})`);
R(`$('gH').onchange({target:{value:'0'}})`);
ok('空值 / 0 值回读当前尺寸且不改几何', R('JSON.stringify(groupBounds(G))') === beforeBad);

// 5) 撤销回到改高之前（＝「组宽 12」那一步）
const wBeforeUndo = R('groupBounds(G).w');
R('undo()');
ok('撤销一步回到「组宽 12」', near(R('groupBounds(G).w'), w12.b.w, 2e-3) && near(R('groupBounds(G).h'), w12.b.h, 2e-3),
  'w=' + R('groupBounds(G).w') + ' (undo 前 ' + wBeforeUndo + '，目标 ' + w12.b.w + ')');

// 6) 右下角手柄拖动等比缩放（走真实 pointer 监听器）
R(`loadPreset('mouse_1');var G2=S.items.find(x=>x.grp).grp;S.sel=S.items.findIndex(x=>x.grp===G2);renderProps();var HB=groupBounds(G2);`);
const pd = el('stage')._ev.pointerdown, pm = el('stage')._ev.pointermove, pu = el('stage')._ev.pointerup;
ok('画布 pointer 监听器已注册', typeof pd === 'function' && typeof pm === 'function' && typeof pu === 'function');
if (typeof pd === 'function') {
  const b = R('HB');
  R('updateView()');
  const hx = R('sx(HB.x+HB.w)'), hy = R('sy(HB.y+HB.h)');
  pd({ clientX: hx, clientY: hy, pointerId: 1, ctrlKey: false, metaKey: false, shiftKey: false });
  const dragMode = R('drag&&drag.mode');
  ok('点右下角手柄进入整组缩放', dragMode === 'scale', 'mode=' + dragMode);
  pm({ clientX: hx + 60, clientY: hy + 60, pointerId: 1 });
  const dragging = R('(()=>{const B=groupBounds(G2);return {w:B.w,a:B.w/B.h};})()');
  ok('拖动中整组仍等比', near(dragging.a, R('HB.w/HB.h'), 1e-2), JSON.stringify(dragging));
  ok('拖动中右侧宽读数跟着走', near(parseFloat(el('gW').value), dragging.w, 2e-3), el('gW').value + ' vs ' + dragging.w.toFixed(3));
  pu({ pointerId: 1 });
  ok('松手后组元数据里没有被写回的倍率', R('S.groups[G2].scale') === undefined && R('S.groups[G2].name') === '鼠标 1');
}

// 7) 导出把新尺寸写进 JSON（indicator / backdrop / 键 w h）
R(`loadPreset('mouse_1');var j=S.items.findIndex(x=>x.grp&&S.groups[x.grp]);S.multi=[];S.sel=j;renderProps();var G3=S.items[j].grp;var W0=groupBounds(G3).w;
   var BD0=MOUSE_WHOLE.mouse_1.doc.backdrop.w,IND0=MOUSE_WHOLE.mouse_1.doc.indicator.size;
   $('gW').onchange({target:{value:String(W0*2)}});`);
const exp = R(`(()=>{const d=buildDoc();return {bd:d.backdrop&&d.backdrop.w,ind:d.indicator&&d.indicator.size,
  ws:(d.rows||[]).flatMap(r=>r.keys).map(k=>k.w),BD0:BD0,IND0:IND0};})()`);
ok('导出 backdrop.w = 原值 ×2', near(exp.bd, exp.BD0 * 2, 2e-2), exp.BD0 + ' -> ' + exp.bd);
ok('导出 indicator.size = 原值 ×2', near(exp.ind, exp.IND0 * 2, 2e-2), exp.IND0 + ' -> ' + exp.ind);
ok('导出鼠标键 w 全部翻倍', exp.ws.every(w => w > 0) && near(Math.max(...exp.ws), R(`Math.max(...MOUSE_WHOLE.mouse_1.doc.rows[0].keys.map(k=>k.w))*2`), 2e-2), exp.ws.join(','));
ok('导出仍不含组概念（官方扁平 JSON）', !('groups' in JSON.parse(R('JSON.stringify(buildDoc())'))));

// 8) 源码残留扫描
ok('无 setGroupScale / startScale / gScale 残留', !/setGroupScale|startScale|lastFactor|gScale/.test(html));
ok('提示语指向「解散组」单独编辑', /解散组/.test(html) && /要单独动某件先/.test(html));

console.log(fails ? fails + ' FAILED' : 'ALL PASS');
process.exitCode = fails ? 1 : 0;
