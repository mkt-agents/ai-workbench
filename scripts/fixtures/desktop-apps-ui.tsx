import React, { useState } from 'react';
import { createRoot } from 'react-dom/client';
import { flushSync } from 'react-dom';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import DesktopAppsPage from '../../src/components/DesktopAppsPage';
import { ConfirmDialogProvider } from '../../src/components/ConfirmModal';
import { useGlobalStore } from '../../src/core/store';
import i18n from '../../src/i18n/config';
import { buildDirectory } from '../../src/components/desktopApps/workspaceState';
import '../../src/styles/index.css';

mockWindows('main');
mockIPC(() => null, { shouldMockEvents: true });
const delay = (ms = 50) => new Promise(resolve => setTimeout(resolve, ms));
let assertions = 0;
const check = (condition: unknown, message: string) => { assertions++; if (!condition) throw new Error(message); };
const until = async (condition: () => unknown, message: string) => {
  for (let n = 0; n < 80; n++) { if (condition()) return; await delay(25); }
  throw new Error(message);
};
const query = <T extends Element = HTMLElement>(selector: string) => document.querySelector<T>(selector)!;
const click = (selector: string) => { const element = query<HTMLButtonElement>(selector); check(element && !element.disabled, `enabled: ${selector}`); flushSync(() => element.click()); };
const text = (selector: string) => query(selector)?.textContent ?? '';
const search = async (value: string) => {
  const input = query<HTMLInputElement>('.dapps-library-search input');
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
  flushSync(() => input.dispatchEvent(new Event('input', { bubbles: true })));
  await delay();
};
const key = (selector: string, value: string, composing = false) => flushSync(() => query(selector).dispatchEvent(new KeyboardEvent('keydown', { key: value, bubbles: true, isComposing: composing })));

const saved = [
  { id:'bird', label:'EchoBird', processName:'EchoBird', matchNames:['echobird'], exePath:'C:\\Apps\\EchoBird.exe', custom:true },
  { id:'magpie', label:'Magpie', processName:'Magpie', matchNames:['magpie'], exePath:'C:\\Apps\\Magpie.exe', custom:true },
];
const installed = [
  {display_name:'DeepSeek Harness',exe_path:'C:\\Apps\\DeepSeek Harness.exe',publisher:'DeepSeek'},
  ...saved.map(app => ({display_name:app.label,exe_path:app.exePath,publisher:'Local apps'})),
  {display_name:'Notepad',exe_path:'C:\\Apps\\Notepad.exe',publisher:'Microsoft'},
];
const info = (processName: string, attached = true) => ({processName,pid:42,title:`${processName} workspace`,class:'Chrome_WidgetWin_1',attached,warning:''});
const hosted = new Set<string>();
const visibleFrames = new Set<string>();
const running = new Set(['EchoBird', 'Magpie']);
const calls: Array<{op: string; name: string; visible?: boolean; reveal?: boolean}> = [];
const waits: Array<{requestId:string; name:string; finish:()=>void}> = [];
const cancelled: string[] = [];
let detachFails = false;
let trayOnly = '';
let detachGate: Promise<void> | undefined;
localStorage.clear();
localStorage.setItem('desktop-embed-apps', JSON.stringify(saved));
useGlobalStore.setState({
  invokeScanDesktopApps:async () => installed,
  invokeScanInstalledApps:async () => [...installed, installed[1]],
  invokeExtractAppIcon:async () => '',
  invokeDesktopEmbedList:async () => [...hosted].map(name => info(name)),
  invokeDesktopEmbedRunningApps:async () => [...running].map(processName => ({processName,pid:42,title:processName,visible:true,exePath:`C:\\Apps\\${processName}.exe`})),
  invokeDesktopEmbedFind:async name => hosted.has(name) ? info(name) : running.has(name) && name !== trayOnly ? info(name,false) : null,
  invokeIsAppRunning:async name => running.has(name),
  invokeDesktopEmbedProcessForExe:async () => null,
  invokeDesktopEmbedSetVeilBgr:async () => {},
  invokeDesktopEmbedRelayout:async args => { calls.push({op:'layout',name:args.processName}); return {state:'ok',warning:''}; },
  invokeDesktopEmbedShow:async (name,visible) => { calls.push({op:'show',name,visible}); if (hosted.has(name)) { if (visible) visibleFrames.add(name); else visibleFrames.delete(name); } },
  invokeDesktopEmbedFocus:async name => { calls.push({op:'focus',name}); },
  invokeDesktopEmbedAttach:async args => { calls.push({op:'attach',name:args.processName}); if (args.processName === trayOnly) throw Error('[NO_MAIN_WINDOW] Only a tray window remains'); hosted.add(args.processName); return info(args.processName); },
  invokeLaunchApp:async () => { calls.push({op:'launch',name:'DeepSeek Harness'}); running.add('DeepSeek Harness'); },
  invokeDesktopEmbedAttachWait:args => new Promise(resolve => { waits.push({requestId:args.requestId!,name:args.processName,finish:() => { hosted.add(args.processName); resolve(info(args.processName)); }}); }),
  invokeCancelRequest:async id => { cancelled.push(id); },
  invokeDesktopEmbedDetach:async (name, reveal) => { if (detachGate) await detachGate; if(detachFails) throw new Error('fixture detach failed'); hosted.delete(name); calls.push({op:'detach',name,reveal}); },
} as any);

function Fixture() {
  const [focused, setFocused] = useState(false);
  return <ConfirmDialogProvider><div className={`app-layout${focused ? ' is-desktop-focused' : ''}`} style={{height:'100vh'}}>
    <aside className="sidebar" style={{width:190,minWidth:190,padding:18}}>AI Workbench<br /><br />快捷应用</aside>
    <main style={{display:'flex',flex:1,minWidth:0,padding:12}}><DesktopAppsPage focused={focused} onFocusChange={setFocused} /></main>
  </div></ConfirmDialogProvider>;
}
const root = createRoot(query('#fixture'));
const tab = (name: string) => `.dapps-tab[data-app-id="${name}"]`;
const selectedId = () => query('.dapps-tab[aria-selected=true]')?.getAttribute('data-app-id');
const mount = () => flushSync(() => root.render(<Fixture />));
// Exported only in this isolated fixture so the browser runner can capture themes/layouts.
(window as any).desktopFixture = { calls, waits, hosted, running, key, search, click, delay, i18n };

async function run() {
  await i18n.changeLanguage('zh-CN');
  const rows = buildDirectory([{...saved[0],processName:'Launcher'}], installed, [
    {processName:'ECHOBIRD',title:'Alias',pid:1,visible:true},
  ] as any, {bird:'EchoBird'});
  check(rows.filter(row => row.running || row.app?.id === 'bird').length === 1, 'alias and installed/running sources merge');
  mount();
  await until(() => query('.dapps-hint-primary:not(:disabled)'), 'initial probe');
  check(!calls.some(call => ['launch','attach'].includes(call.op)), 'initial app is preview only');
  click(tab('bird'));
  await until(() => text('.dapps-hint-primary').trim() === '接入工作台', 'running preview');
  check(!calls.some(call => call.op === 'attach'), 'clicking running app does not attach');
  trayOnly = 'EchoBird';
  click('.dapps-app-actions button[aria-haspopup="menu"]');
  await until(() => query('[role="menuitem"]'), 'window actions open');
  click('[role="menuitem"]');
  await until(() => text('.dapps-error').includes('Only a tray window remains'), 'reattach retains failure detail for a still-running tray app');
  check(!text('.dapps-hint-primary').includes('启动') && !calls.some(c => c.op === 'launch'), 'missing frame does not become a launch prompt');
  check(text('.dapps-hint-primary').includes('等待主窗口'), 'offer to wait for the tray app main window');
  click('.dapps-hint-primary');
  await until(() => waits.length === 1 && text('.orbital-loading-text').includes('托盘'), 'tray recovery explains how to open the window');
  trayOnly = '';
  waits.shift()!.finish();
  await until(() => hosted.has('EchoBird') && query('.dapps-detach'), 'connect automatically once the user opens the main window');
  check(!calls.some(c => c.op === 'launch'), 'waiting for an existing main window never spawns a duplicate');
  // A previously hosted tab can still have a visible HWND independent of the DOM.
  hosted.add('Magpie'); visibleFrames.add('Magpie');
  flushSync(() => root.render(<main>工作待办</main>));
  await until(() => visibleFrames.size === 0, 'leaving Quick Apps hides every registered window, even a non-current tab');
  check(hosted.has('EchoBird') && hosted.has('Magpie'), 'route change keeps both windows attached');
  mount();
  await until(() => selectedId() === 'bird' && visibleFrames.has('EchoBird'), 'return reveals the current pane again');
  check(!visibleFrames.has('Magpie'), 'unselected pane stays hidden on return');
  hosted.delete('Magpie');
  const beforeLibrary = calls.length;
  click('.dapps-library-button');
  await until(() => query('.dapps-library-panel.is-docked'), 'wide library docks');
  await delay(100);
  check(!calls.slice(beforeLibrary).some(call => call.op === 'show' && call.visible === false), 'docked library keeps window visible');
  check(document.activeElement === query('.dapps-library-search input'), 'search keeps focus while docked');
  click('.dapps-library-views button:last-child');
  await search('notepad');
  check(document.querySelectorAll('.dapps-directory-row').length === 1, 'search renders one shared result');
  key('.dapps-library-search input','ArrowDown');
  key('.dapps-library-search input','Enter',true);
  check(document.querySelectorAll('.dapps-tab').length === 3, 'IME enter does not add');
  key('.dapps-library-search input','Enter');
  await delay();
  check(document.querySelectorAll('.dapps-tab').length === 4 && query('.dapps-library-panel'), 'keyboard add stays in library');
  check(selectedId() === 'bird', 'adding preserves current application');
  await search('');
  click('.dapps-library-views button:first-child');
  const orderBefore = [...document.querySelectorAll('.dapps-tab')].map(el => el.getAttribute('data-app-id'));
  click('.dapps-directory-row:last-child button[aria-label$="上移"]');
  await delay();
  const orderAfter = [...document.querySelectorAll('.dapps-tab')].map(el => el.getAttribute('data-app-id'));
  check(orderAfter[2] === orderBefore[3], 'accessible move controls reorder tabs');
  key('.dapps-library-search input','Escape');
  await delay();
  click(tab('dsh-desktop'));
  await until(() => text('.dapps-hint-primary').includes('启动'), 'idle preview');
  click('.dapps-hint-primary');
  await until(() => waits.length === 1, 'wait starts');
  check(!query<HTMLButtonElement>(tab('magpie')).disabled, 'navigation stays available while launching');
  click('[data-action="cancel"]');
  await until(() => cancelled.length === 1, 'cancel reaches backend request');
  await until(() => text('.dapps-hint-primary').trim() === '接入工作台', 'cancel restores running preview');
  click('.dapps-hint-primary');
  const beforeLate = calls.length;
  waits[0].finish();
  await until(() => query('.dapps-detach'), 'cancel followed by immediate retry succeeds');
  check(!calls.slice(beforeLate).some(call => call.op === 'show' && call.visible === false && call.name === 'DeepSeek Harness'), 'late cancelled result never hides newer ownership');
  detachFails = true;
  click('.dapps-detach');
  await until(() => text('.dapps-notices').includes('DeepSeek Harness') && query('.dapps-detach:not(:disabled)'), 'failed return reports the app and allows retry');
  check(hosted.has('DeepSeek Harness'), 'failure preserves hosted window');
  detachFails = false;
  let finishReturn!: () => void;
  detachGate = new Promise(resolve => { finishReturn = resolve; });
  click('.dapps-detach');
  await until(() => text('.dapps-wait-status').includes('正在送回桌面'), 'return has its own status');
  check(query<HTMLButtonElement>('.dapps-detach').disabled && !text('.dapps-wait').includes('正在关闭'), 'return is distinct from close and cannot be repeated');
  await delay(80);
  const handoff = calls.length;
  window.dispatchEvent(new Event('resize'));
  await delay(460);
  check(!calls.slice(handoff).some(c => c.name === 'DeepSeek Harness' && ['layout','focus','show'].includes(c.op)), 'resize and heartbeat leave a returning window alone');
  finishReturn(); detachGate = undefined;
  await until(() => text('.dapps-hint-primary').trim() === '接入工作台', 'detach restores preview');
  check(calls.slice(handoff).some(c => c.op === 'detach' && c.name === 'DeepSeek Harness' && c.reveal), 'return requests a visible standalone window');
  check(running.has('DeepSeek Harness') && hosted.has('EchoBird') && !hosted.has('DeepSeek Harness'), 'return leaves process and other pane running');
  check(!query('.dapps-notices'), 'successful retry clears the error');
  click('.dapps-hint-primary');
  await until(() => hosted.has('DeepSeek Harness') && query('.dapps-detach:not(:disabled)'), 'returned window can attach again');
  click('.dapps-detach');
  await until(() => !hosted.has('DeepSeek Harness'), 'reattached window can return again');
  hosted.delete('DeepSeek Harness'); running.delete('DeepSeek Harness');
  click(tab('bird'));
  await delay(75);
  click(tab('dsh-desktop'));
  await until(() => text('.dapps-hint-primary').trim() === '启动并接入', 'fresh start preview');
  click('.dapps-hint-primary');
  await until(() => waits.length === 2, 'second wait starts');
  click(tab('magpie'));
  await until(() => text('.dapps-hint-primary').trim() === '接入工作台', 'other app preview');
  const afterSwitch = calls.length;
  waits[1].finish();
  await delay(100);
  check(!calls.slice(afterSwitch).some(call => call.op === 'focus' && call.name === 'DeepSeek Harness' || call.op === 'show' && call.visible === true && call.name === 'DeepSeek Harness'), 'switching during wait ignores late reveal');
  click('.dapps-hint-primary');
  await until(() => hosted.has('Magpie'), 'second explicit attach');
  click('.dapps-split-btn');
  await until(() => query('.dapps-divider'), 'split view');
  click('.dapps-slot-wrap:not(.is-active-pane) .dapps-pane-actions button');
  await until(() => query('.dapps-library-panel.is-cover'), 'split library covers');
  click('.dapps-directory-main[aria-label^="EchoBird"]');
  await until(() => document.querySelectorAll('.dapps-pane-name').length === 2 && selectedId() === 'bird', 'assign other pane');
  await emit('desktop-embed-focused',{processName:'Magpie'});
  await until(() => selectedId() === 'magpie', 'native pane focus updates active app');
  check(query('.dapps-slot-area')?.classList.contains('active-left'), 'native focus preserves physical side');
  for(let i=0;i<20;i++) key('.dapps-divider','ArrowRight');
  check(query('.dapps-divider').getAttribute('aria-valuenow') === '70', 'split width clamps at 70 percent');
  key('.dapps-divider','Home');
  check(query('.dapps-divider').getAttribute('aria-valuenow') === '50', 'split reset');
  click('.dapps-library-button');
  await delay(100);
  const hidden = calls.filter(call => call.op === 'show' && call.visible === false).map(call => call.name);
  check(hidden.includes('Magpie') && hidden.includes('EchoBird'), 'cover library hides both native windows');
  key('.dapps-library-search input','Escape');
  await delay();
  // Failed native detach must preserve the entry and restore its hosted pane.
  click('.dapps-library-button');
  await delay();
  detachFails = true;
  click('.dapps-directory-row button[aria-label="EchoBird · 从列表移除"]');
  await until(() => query('.confirm-modal-title'), 'remove confirmation opens');
  click('.confirm-modal .btn-danger');
  await until(() => text('.dapps-notices').includes('应用记录已保留'), 'failed remove reports preserved record');
  check(!!query(tab('bird')), 'failed detach preserves saved application');
  detachFails = false;
  click('.dapps-directory-row button[aria-label="EchoBird · 从列表移除"]');
  await until(() => query('.confirm-modal-title'), 'retry remove confirmation');
  click('.confirm-modal .btn-danger');
  await until(() => !query(tab('bird')), 'successful removal updates tab list');
  check(calls.some(c => c.op === 'detach' && c.name === 'EchoBird' && !c.reveal), 'list cleanup does not request foreground');
  check(!JSON.parse(localStorage.getItem('desktop-embed-apps')!).some((app: any) => app.id === 'bird'), 'removal is persisted');
  // Return to a useful split state for layout captures.
  key('.dapps-library-search input','Escape');
  await delay();
  // Browser runner performs width/theme/focus screenshots after these behavioral checks.
  document.title = `PASS ${assertions} Quick Apps assertions`;
}
run().catch(error => { console.error(error); document.title = `FAIL ${error.message}`; query('#fixture').setAttribute('data-failure',error.stack); });
