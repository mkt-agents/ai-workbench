import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { transformSync } from 'esbuild';

const cache = new Map();
function load(path) {
  if (cache.has(path)) return cache.get(path);
  const url = new URL(`../src/${path}`, import.meta.url);
  const { code } = transformSync(readFileSync(url, 'utf8'), { loader:'ts',format:'cjs',target:'es2020' });
  const module = {exports:{}};
  new Function('module','exports','require',code)(module,module.exports,name => {
    const resolved = new URL(name,url).pathname.split('/src/')[1];
    return load(`${resolved}.ts`);
  });
  cache.set(path,module.exports);
  return module.exports;
}
globalThis.window = globalThis;
globalThis.ResizeObserver = class { observe() {} disconnect() {} };
globalThis.addEventListener = () => {};
globalThis.removeEventListener = () => {};
const storage = new Map();
globalThis.localStorage = {getItem:key => storage.get(key) ?? null,setItem:(key,value) => storage.set(key,value)};
const {clampSplitRatio,parkedPhase,buildDirectory} = load('components/desktopApps/workspaceState.ts');
const {saveSplitRatio,loadSplitRatio,appIdForProcess,loadCustomApps} = load('lib/desktopApps.ts');
const names = ['记事本', '计算器', '工具 A', '工具-A', 'foo_bar', 'foo-bar'];
assert.equal(new Set(names.map(appIdForProcess)).size,names.length,'distinct executable names must have independently selectable tabs');
assert.equal(appIdForProcess(' Foo '),appIdForProcess('FOO'));
storage.set('desktop-embed-apps',JSON.stringify(names.slice(0,2).map(processName => ({id:'proc-app',processName,matchNames:[]}))));
const repaired = loadCustomApps();
assert.equal(repaired[0].id,'proc-app','keep references to the first previously selectable app');
assert.notEqual(repaired[0].id,repaired[1].id,'a previously shadowed saved tab becomes selectable');
assert.deepEqual(loadCustomApps(),repaired,'stable after reopening');
assert.deepEqual([-1,.4,2,NaN,Infinity].map(clampSplitRatio),[.3,.4,.7,.5,.5]);
assert.equal(parkedPhase('polling'),'idle');
assert.equal(parkedPhase('attached'),'attached');
saveSplitRatio(.65); assert.equal(loadSplitRatio(),.65);
storage.set('desktop-embed-split-ratio','corrupted'); assert.equal(loadSplitRatio(),.5);
const app={id:'one',processName:'launcher',label:'One',matchNames:[]};
const directory=buildDirectory([app],[
  {exe_path:'C:\\Apps\\Actual.exe',display_name:'One'},
  {exe_path:'C:\\Apps\\ACTUAL.exe',display_name:'Duplicate'},
],[{processName:'ACTUAL',title:'One',pid:1}],{one:'Actual'});
assert.equal(directory.length,1);
assert.equal(directory[0].running.pid,1);
assert.equal(directory[0].installed.display_name,'One');

const {enqueueWindowOperation,parkHostedHide,cancelPendingHostedHide,flushPendingHostedHides,pendingHostedHides,relayoutQueues,attachmentQueues,registerDesktopPanes,hideUnusedPane,parkOnRouteExit}=load('components/desktopApps/windowOperations.ts');
const deferred=() => { let resolve; const promise=new Promise(done => {resolve=done;}); return {resolve,promise}; };
const gate=deferred();
const sequence=[];
const queues=new Map();
const first=enqueueWindowOperation(queues,' APP ',async () => {sequence.push('start');await gate.promise;sequence.push('finish');throw Error('expected');});
const second=enqueueWindowOperation(queues,'app',async () => sequence.push('next'));
const independent=enqueueWindowOperation(queues,'other',async () => sequence.push('other'));
await independent;
assert.deepEqual(sequence,['start','other']);
gate.resolve(); await first.catch(() => {}); await second;
assert.deepEqual(sequence,['start','other','finish','next']);
assert.equal(queues.size,0);
let hides=0;
parkHostedHide('one',() => hides++); cancelPendingHostedHide('one'); flushPendingHostedHides(); assert.equal(hides,0);
parkHostedHide('one',() => hides++); parkHostedHide('two',() => hides++);
flushPendingHostedHides('two'); assert.equal(hides,1); assert.equal(pendingHostedHides.size,1);
flushPendingHostedHides(); assert.equal(hides,2);

for (const returnImmediately of [false, true]) {
  const placement = deferred();
  const events = [];
  const leave = registerDesktopPanes(key => key === 'magpie');
  enqueueWindowOperation(relayoutQueues, 'MAGPIE', async () => { await placement.promise; events.push('placed'); });
  leave();
  const hide = hideUnusedPane('Magpie', async () => events.push('hidden'));
  await Promise.resolve();
  const leaveAgain = returnImmediately ? registerDesktopPanes(key => key === 'magpie') : () => {};
  placement.resolve(); await hide;
  assert.deepEqual(events, returnImmediately ? ['placed'] : ['placed','hidden'], 'route changes win over a delayed native placement');
  leaveAgain();
}

for (const returnImmediately of [false, true]) {
  const adoption = deferred();
  const events = [];
  enqueueWindowOperation(attachmentQueues, 'Harness', async () => { await adoption.promise; events.push('attached'); });
  const parked = parkOnRouteExit('HARNESS', async () => events.push('on desktop'));
  await Promise.resolve();
  const leave = returnImmediately ? registerDesktopPanes(key => key === 'harness') : () => {};
  adoption.resolve(); await parked;
  assert.deepEqual(events, returnImmediately ? ['attached'] : ['attached','on desktop'], 'a late adoption belongs to the current route');
  leave();
}

const {observePaneGeometry}=load('components/desktopApps/paneSession.ts');
let rect={x:0,y:0,width:300,height:500,dpr:1};
const layouts=[]; const results=[]; const pending=[];
const geometry=observePaneGeometry({element:null,current:() => true,attached:() => true,rect:() => rect,
  relayout:box => { layouts.push(box);const gate=deferred();pending.push(gate);return gate.promise; },
  onResult:result => results.push(result),
});
geometry.sync(); rect={...rect,width:400}; geometry.sync(); rect={...rect,width:600}; geometry.sync();
assert.equal(layouts.length,1,'single native placement in flight');
pending[0].resolve({state:'ok'}); await new Promise(done => setTimeout(done,0));
assert.equal(layouts.length,2); assert.equal(layouts[1].width,600,'intermediate rectangles coalesced');
assert.equal(results.length,0,'superseded native response ignored');
geometry.dispose(); pending[1].resolve({state:'lost'}); await new Promise(done => setTimeout(done,0));
assert.equal(results.length,0,'disposed pane cannot reset a new session');
console.log('Quick Apps: directory aliases, split persistence, native queues and pane geometry passed');
