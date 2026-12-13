// Windows browser regression. Uses the installed Edge and Vite; no external model or user data.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { mkdir, writeFile, access } from 'node:fs/promises';
import { resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { randomUUID } from 'node:crypto';

const root = resolve(import.meta.dirname,'..');
const scratch = resolve(root,'.build-tmp',`desktop-apps-ui-${randomUUID()}`);
const edgePath = process.env.EDGE_PATH || 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
await access(edgePath);
await mkdir(scratch,{recursive:true});
const freePort = () => new Promise((resolve,reject) => {
  const server = createServer();
  server.once('error',reject);
  server.listen(0,'127.0.0.1',() => { const port = server.address().port; server.close(() => resolve(port)); });
});
const port = await freePort();
const cdpPort = await freePort();
const html = resolve(scratch,'index.html');
await writeFile(html,'<!doctype html><html data-theme="glass"><head><title>Quick Apps fixture</title></head><body><div id="fixture"></div><script type="module" src="/scripts/fixtures/desktop-apps-ui.tsx"></script></body></html>');
let logs = '';
const vite = spawn(process.execPath,[resolve(root,'node_modules/vite/bin/vite.js'),'--host','127.0.0.1','--port',String(port),'--strictPort'],{cwd:root,windowsHide:true,stdio:['ignore','pipe','pipe']});
vite.stdout.on('data',data => { logs += data; });
vite.stderr.on('data',data => { logs += data; });
let edge;
let socket;
try {
  const url = `http://127.0.0.1:${port}/${html.slice(root.length+1).replaceAll('\\','/')}`;
  let ready = false;
  for (const deadline=Date.now()+20000;Date.now()<deadline;) {
    try { ready = (await fetch(url)).ok; } catch {}
    if (ready) break;
    if (vite.exitCode != null) throw new Error(logs);
    await delay(200);
  }
  assert(ready,`Vite did not start: ${logs}`);
  edge = spawn(edgePath,['--headless=new','--window-size=1600,1000','--disable-gpu','--no-first-run',`--remote-debugging-port=${cdpPort}`,`--user-data-dir=${resolve(scratch,'edge')}`,url],{windowsHide:true,stdio:'ignore'});
  let target;
  for (const deadline=Date.now()+45000;Date.now()<deadline;) {
    try { target=(await (await fetch(`http://127.0.0.1:${cdpPort}/json/list`)).json()).find(tab => tab.url === url); } catch {}
    if (/^(PASS|FAIL)/.test(target?.title || '')) break;
    await delay(250);
  }
  assert(target, `Browser fixture failed to load: ${logs}`);
  socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve,reject) => { socket.onopen=resolve; socket.onerror=reject; });
  let seq=0;
  const pending=new Map();
  socket.onmessage=({data}) => { const response=JSON.parse(data); const item=pending.get(response.id); if(item){pending.delete(response.id);clearTimeout(item.timer);response.error ? item.reject(new Error(JSON.stringify(response.error))) : item.resolve(response.result);} };
  const command=(method,params={}) => new Promise((resolve,reject) => {
    const id=++seq;
    const timer=setTimeout(() => { pending.delete(id); reject(new Error(`${method} timed out`)); },10000);
    pending.set(id,{resolve,reject,timer});
    socket.send(JSON.stringify({id,method,params}));
  });
  if (!target.title.startsWith('PASS')) {
    console.log((await command('Runtime.evaluate',{expression:'({body:document.body.innerText,calls:desktopFixture.calls,hosted:[...desktopFixture.hosted]})',returnByValue:true})).result.value);
    const shot=await command('Page.captureScreenshot',{format:'png'}); await writeFile(resolve(scratch,'failure.png'),Buffer.from(shot.data,'base64'));
    console.log(scratch); throw new Error(target.title);
  }
  const state = (await command('Runtime.evaluate',{expression:'({title:document.title, overlay:Boolean(document.querySelector("vite-error-overlay")), meaningful:document.querySelectorAll(".dapps-tab").length>=3})',returnByValue:true})).result.value;
  assert(state.meaningful && !state.overlay,'Fixture renders meaningful content without framework errors');
  await command('Emulation.setDeviceMetricsOverride',{width:1600,height:1000,deviceScaleFactor:1,mobile:false});
  const shot=await command('Page.captureScreenshot',{format:'png',captureBeyondViewport:true});
  const screenshot=resolve(scratch,'desktop-apps.png');
  await writeFile(screenshot,Buffer.from(shot.data,'base64'));
  const evaluate=async expression => {
    const response=await command('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});
    if(response.exceptionDetails) throw new Error(response.exceptionDetails.text + ' ' + JSON.stringify(response.exceptionDetails.exception));
    return response.result.value;
  };
  for(const theme of ['light','dark','glass','ice','silver']) {
    await evaluate(`document.documentElement.dataset.theme='${theme}'`);
    const result=await evaluate(`({overflow:document.body.scrollWidth>innerWidth, tabs:document.querySelectorAll('.dapps-tab').length})`);
    assert(!result.overflow && result.tabs>=3,`theme ${theme} fits`);
  }
  await evaluate(`document.documentElement.dataset.theme='dark'; desktopFixture.click('.dapps-split-btn'); desktopFixture.click('.dapps-library-button'); desktopFixture.delay(150)`);
  const dockShot=await command('Page.captureScreenshot',{format:'png'});
  await writeFile(resolve(scratch,'wide-library.png'),Buffer.from(dockShot.data,'base64'));
  await command('Emulation.setDeviceMetricsOverride',{width:800,height:560,deviceScaleFactor:1,mobile:false});
  await delay(250);
  const narrow=await evaluate(`({cover:!!document.querySelector('.dapps-library-panel.is-cover'),overflow:document.body.scrollWidth>innerWidth,search:document.activeElement===document.querySelector('.dapps-library-search input')})`);
  assert(narrow.cover && !narrow.overflow,'narrow library covers without page overflow');
  const selectedTabFits = `(() => { const tab = document.querySelector('.dapps-tab[aria-selected=true]').getBoundingClientRect(), bar = document.querySelector('.dapps-tabs').getBoundingClientRect(); return tab.left >= bar.left - 1 && tab.right <= bar.right + 1; })()`;
  assert(await evaluate(selectedTabFits), 'current app stays visible when narrowing the toolbar');
  assert(await evaluate(`document.querySelector('.dapps-detach span')?.getBoundingClientRect().width > 0`),'return to desktop keeps its label at narrow widths');
  const narrowShot=await command('Page.captureScreenshot',{format:'png'});
  await writeFile(resolve(scratch,'narrow-library.png'),Buffer.from(narrowShot.data,'base64'));
  await evaluate(`desktopFixture.key('.dapps-library-search input','Escape'); desktopFixture.click('button[title="专注"]'); desktopFixture.delay(150)`);
  assert.equal(await evaluate(`getComputedStyle(document.querySelector('.sidebar')).display`),'none','focus mode hides sidebar');
  await evaluate(`desktopFixture.click('button[title="退出专注"]')`);
  assert.notEqual(await evaluate(`getComputedStyle(document.querySelector('.sidebar')).display`),'none','focus mode has visible exit');
  await command('Emulation.setDeviceMetricsOverride',{width:1600,height:1000,deviceScaleFactor:1,mobile:false});
  await delay(200);
  await evaluate(`desktopFixture.click('.dapps-split-btn'); desktopFixture.delay(150)`);
  assert(await evaluate(`!!document.querySelector('.dapps-divider')`),'split starts at wide width');
  const divider=await evaluate(`(() => {const r=document.querySelector('.dapps-divider').getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2};})()`);
  await command('Input.dispatchMouseEvent',{type:'mousePressed',x:divider.x,y:divider.y,button:'left',clickCount:1});
  await command('Input.dispatchMouseEvent',{type:'mouseMoved',x:divider.x+180,y:divider.y,button:'left',buttons:1});
  await command('Input.dispatchMouseEvent',{type:'mouseReleased',x:divider.x+180,y:divider.y,button:'left',clickCount:1});
  assert(await evaluate(`Number(document.querySelector('.dapps-divider').getAttribute('aria-valuenow'))>50`),'pointer drag resizes panes');
  await evaluate(`document.querySelector('.dapps-divider').dispatchEvent(new MouseEvent('dblclick',{bubbles:true}))`);
  assert.equal(await evaluate(`document.querySelector('.dapps-divider').getAttribute('aria-valuenow')`),'50','double-click resets pane widths');
  await command('Emulation.setDeviceMetricsOverride',{width:800,height:560,deviceScaleFactor:1,mobile:false});
  await delay(150);
  assert(await evaluate(`!document.querySelector('.dapps-divider') && !!document.querySelector('.dapps-compact-note')`),'narrow window parks split layout');
  await command('Emulation.setDeviceMetricsOverride',{width:1600,height:1000,deviceScaleFactor:1,mobile:false});
  await delay(150);
  assert(await evaluate(`!!document.querySelector('.dapps-divider')`),'widening restores saved split');
  await evaluate(`desktopFixture.i18n.changeLanguage('en-US'); desktopFixture.click('.dapps-library-button'); desktopFixture.delay(100)`);
  assert(await evaluate(`document.body.innerText.includes('My apps') && document.body.scrollWidth<=innerWidth`),'English library fits');
  await command('Emulation.setDeviceMetricsOverride',{width:800,height:560,deviceScaleFactor:1,mobile:false});
  await delay(150);
  assert(await evaluate(selectedTabFits), 'current tab still visible with English actions at minimum width');
  await evaluate(`desktopFixture.key('.dapps-library-search input','Escape'); desktopFixture.i18n.changeLanguage('zh-CN')`);
  console.log(state.title);
  console.log('Five themes, both languages, 800x560 layout, split recovery and focus entry/exit passed');
  console.log(`Screenshots: ${scratch}`);
} finally {
  socket?.close();
  edge?.kill();
  vite.kill();
}

