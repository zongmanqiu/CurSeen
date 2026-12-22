// DDNet 资源页单文件独立运行：无宿主注入时零网络探测；有会话时只带着令牌走代理。
// 跑法：node tests/fixtures/vk_html/ddnet_standalone.js
const fs = require('fs'), vm = require('vm');
const HTML = process.env.CURSEEN_DDNET_HTML || require('path').resolve(__dirname, '../../../assets/Keyboard/DDNet.html');
if (!fs.existsSync(HTML)) { console.log('FAIL DDNet HTML 不存在 ' + HTML); process.exit(2); }
const html = fs.readFileSync(HTML, 'utf8');
let fails = 0;
const ok = (label, cond, extra) => { console.log((cond ? 'OK   ' : 'FAIL ') + label + (extra ? ' ' + extra : '')); if (!cond) fails++; };
const block = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)].map(m => m[1]).find(s => s.includes('const PROXY_PORTS'));
ok('DDNet 主脚本为内联单文件', !!block);
if (!block) process.exit(1);
const from = block.indexOf('const PROXY_PORTS');
const to = block.indexOf('function skinUrls');
const code = block.slice(from, to);
ok('代理桥接函数可从页面脚本中定位', from >= 0 && to > from && code.includes('toolApiBase') && code.includes('imgUrl'));

async function load(windowObj, fetchImpl) {
  const calls = [];
  const sb = {
    window: windowObj || {}, location: { protocol: 'file:' }, console, URL,
    AbortController, setTimeout, clearTimeout, Promise, encodeURIComponent,
    fetch: (...args) => { calls.push(args); return fetchImpl(...args); },
  };
  vm.createContext(sb);
  vm.runInContext(code, sb);
  return { calls, run: expr => vm.runInContext(expr, sb) };
}

(async () => {
  {
    const { calls, run } = await load({}, async () => { throw new Error('不应发起请求'); });
    const base = await run('toolApiBase()');
    ok('无宿主会话：不扫描本机端口', base === null && calls.length === 0, 'calls=' + calls.length);
    const raw = 'https://up.muui.cn/DDNet/assets/x.png';
    ok('无宿主会话：资源图保持原始 https URL', run('imgUrl(' + JSON.stringify(raw) + ')') === raw);
  }
  {
    const token = '0123456789abcdef0123456789abcdef';
    const win = { __CURSEEN_PROXY__: { port: 39418, token } };
    const { calls, run } = await load(win, async url => {
      if (String(url).startsWith('http://127.0.0.1:39418/health?token=' + token)) return { ok: true };
      throw new Error('refused');
    });
    const base = await run('toolApiBase()');
    ok('有宿主会话：返回注入的代理地址', base === 'http://127.0.0.1:39418', JSON.stringify(base));
    ok('健康检查携带会话令牌', calls.length === 1 && calls[0][0] === 'http://127.0.0.1:39418/health?token=' + token, JSON.stringify(calls.map(c => c[0])));
    await run('toolApiBase()');
    ok('代理地址缓存：第二次不重复探测', calls.length === 1, 'calls=' + calls.length);
    const raw = 'https://up.muui.cn/DDNet/assets/x.png';
    const got = run('imgUrl(' + JSON.stringify(raw) + ')');
    ok('受限 CDN 图片经带令牌代理', got === 'http://127.0.0.1:39418/asset-img?token=' + token + '&url=' + encodeURIComponent(raw), got);
    const skin = 'https://ddnet.org/skins/x.png';
    ok('本就允许跨域的官方图片仍直连', run('imgUrl(' + JSON.stringify(skin) + ')') === skin);
  }
  {
    const { calls, run } = await load({ __CURSEEN_PROXY__: { port: 39418, token: 'not-hex' } }, async () => { throw new Error('不应发起请求'); });
    const base = await run('toolApiBase()');
    ok('非法宿主会话被忽略且不探测', base === null && calls.length === 0, 'calls=' + calls.length);
  }
  ok('不再把无代理当作错误、要求必须从面板打开', !html.includes('请从 CurSeen 面板的「DDNet 资源」打开本页') && !html.includes('请从 CurSeen 打开本页'));
  ok('预览具备去 CORS 属性的纯显示回退', /if\(pass===0\)im2\.crossOrigin='anonymous'/.test(html) && /pass=1;i=0/.test(html));
  console.log(fails ? 'FAILED ' + fails : 'ALL PASS');
  process.exit(fails ? 1 : 0);
})();
