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
  {display_name:'Notepad — International Workspace Editor Preview',exe_path:'C:\\Apps\\Notepad.exe',publisher:'Microsoft'},
];
const info = (processName: string, attached = true) => ({processName,pid:42,title:`${processName} workspace`,class:'Chrome_WidgetWin_1',attached,warning:''});
const hosted = new Set<string>();
const minimizedDesktop = new Set<string>();
const visibleFrames = new Set<string>();
const running = new Set(['EchoBird', 'Magpie']);
const calls: Array<{op: string; name: string; visible?: boolean; reveal?: boolean}> = [];
const waits: Array<{requestId:string; name:string; finish:()=>void}> = [];
const cancelled: string[] = [];
let detachFails = false;
let trayOnly = '';
let lostFrame = '';
let pickHandle = '';
let detachGate: Promise<void> | undefined;
let resumeGate: Promise<void> | undefined;
const resumeRects: Array<{processName:string; width:number}> = [];
localStorage.clear();
localStorage.setItem('desktop-embed-apps', JSON.stringify(saved));
useGlobalStore.setState({
  invokeScanDesktopApps:async () => installed,
  invokeScanInstalledApps:async () => [...installed, installed[1]],
  invokeExtractAppIcon:async () => '',
  invokeDesktopEmbedList:async () => [...hosted].map(name => info(name)),
  invokeDesktopEmbedPark:async name => { const actual = [...hosted].find(n => n.toLowerCase() === name.toLowerCase()); if (actual) { hosted.delete(actual); visibleFrames.delete(actual); minimizedDesktop.add(actual); } },
  invokeDesktopEmbedResume:async ({processName,width}) => { resumeRects.push({processName,width}); if (resumeGate) await resumeGate; if (!minimizedDesktop.delete(processName)) return null; hosted.add(processName); return info(processName); },
  invokeDesktopEmbedRunningApps:async () => [...running].map(processName => ({processName,pid:42,title:processName,visible:true,exePath:`C:\\Apps\\${processName}.exe`})),
  invokeDesktopEmbedFind:async name => hosted.has(name) ? info(name) : running.has(name) && name !== trayOnly ? info(name,false) : null,
  invokeIsAppRunning:async name => running.has(name),
  invokeDesktopEmbedProcessForExe:async () => null,
  invokeDesktopEmbedSetVeilBgr:async () => {},
  invokeDesktopEmbedRelayout:async args => { calls.push({op:'layout',name:args.processName}); if (args.processName === lostFrame) { hosted.delete(lostFrame); visibleFrames.delete(lostFrame); return {state:'lost',warning:''}; } return {state:'ok',warning:''}; },
  invokeKillApp:async name => { calls.push({op:'kill',name}); }, // A surviving process, not a real termination.
  invokeDesktopEmbedShow:async (name,visible) => { calls.push({op:'show',name,visible}); if (hosted.has(name)) { if (visible) visibleFrames.add(name); else visibleFrames.delete(name); } },
  invokeDesktopEmbedFocus:async name => { calls.push({op:'focus',name}); },
  invokeDesktopEmbedCandidates:async name => pickHandle ? [{...info(name,false),hwnd:pickHandle,current:false,recommended:true,visible:true,width:640,height:480,area:307200}] : [],
  invokeDesktopEmbedAttachWindow:async args => { calls.push({op:'pick',name:args.hwnd}); if (args.hwnd === '0x123') { pickHandle = '0x456'; throw Error('所选窗口已关闭'); } return info(args.processName); },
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
  <div className="right-area"><div className="titlebar" aria-hidden="true" /><main style={{display:'flex',flex:1,minWidth:0,minHeight:0,padding:12}}><DesktopAppsPage focused={focused} onFocusChange={setFocused} /></main></div>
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
  click('.dapps-hint-actions .btn-secondary');
  await until(() => !!query('.dapps-picker') && document.activeElement === query('.dapps-picker'), 'empty picker receives keyboard focus');
  query('.dapps-picker-foot button').focus(); key('.dapps-picker-foot button','Tab');
  check(document.activeElement === query('.dapps-picker .modal-close'), 'Tab stays inside the empty window picker');
  key('.dapps-picker .modal-close','Escape');
  await until(() => !query('.dapps-picker'), 'Escape dismisses the picker');
  click('.dapps-hint-primary');
  await until(() => waits.length === 1 && text('.orbital-loading-text').includes('托盘'), 'tray recovery explains how to open the window');
  trayOnly = '';
  waits.shift()!.finish();
  await until(() => hosted.has('EchoBird') && query('.dapps-detach'), 'connect automatically once the user opens the main window');
  check(!calls.some(c => c.op === 'launch'), 'waiting for an existing main window never spawns a duplicate');
  lostFrame = 'EchoBird'; trayOnly = lostFrame;
  window.dispatchEvent(new Event('resize'));
  await until(() => text('.dapps-hint-primary').trim() === '接入工作台', 'losing the frame to the tray must not offer to launch another copy');
  lostFrame = ''; trayOnly = '';
  click('.dapps-hint-primary');
  await until(() => query('.dapps-detach:not(:disabled)'), 'same running process can attach after restoring its frame');
  pickHandle = '0x123';
  click('.dapps-app-actions button[aria-haspopup="menu"]');
  click('[role="menuitem"]:nth-of-type(2)');
  await until(() => !!query('.dapps-picker-row button'), 'multiple window picker opens');
  click('.dapps-picker-row button');
  await until(() => text('.dapps-picker [role="alert"]').includes('所选窗口已关闭') && !!query('.dapps-picker-row [title="0x456"]'), 'a stale pick shows its reason and refreshed candidates inside the dialog');
  check(!!query('.dapps-detach'), 'failed replacement preserves the existing hosted pane');
  click('.dapps-picker-row button');
  await until(() => !query('.dapps-picker') && calls.some(c => c.op === 'pick' && c.name === '0x456'), 'retry adopts the exact replacement window');
  pickHandle = '';
  // A previously hosted tab can still have a visible HWND independent of the DOM.
  hosted.add('Magpie'); visibleFrames.add('Magpie');
  flushSync(() => root.render(<main>工作待办</main>));
  await until(() => visibleFrames.size === 0, 'leaving Quick Apps hides every registered window, even a non-current tab');
  check(minimizedDesktop.has('EchoBird') && minimizedDesktop.has('Magpie') && hosted.size === 0, 'route exit returns both living windows to the desktop minimized');
  minimizedDesktop.delete('Magpie'); // User restores Magpie via its desktop shortcut.
  let finishResume!: () => void;
  resumeGate = new Promise(resolve => { finishResume = resolve; });
  const beforeResume = calls.length;
  mount();
  await new Promise<void>(done => requestAnimationFrame(() => requestAnimationFrame(() => done())));
  check(!query('.dapps-hint.is-idle') && !query('.orbital-loading-text'), 'return does not paint a launch prompt or animation while the previous window is being recovered');
  finishResume(); resumeGate = undefined;
  await until(() => selectedId() === 'bird' && visibleFrames.has('EchoBird'), 'return reveals the current pane again');
  await delay(100);
  check(calls.slice(beforeResume).filter(c => c.name === 'EchoBird' && c.op === 'show' && c.visible).length === 1, 'return reveals a parked window only once');
  click(tab('magpie'));
  await until(() => text('.dapps-hint-primary').trim() === '接入工作台', 'externally restored app offers manual attach');
  check(!hosted.has('Magpie'), 'return to the pane does not steal an independently opened window');
  click('.dapps-app-actions button[aria-haspopup="menu"]');
  await until(() => query('[role="menuitem"].is-danger'), 'external app actions open');
  click('[role="menuitem"].is-danger');
  await until(() => query('.confirm-modal .btn-danger'), 'external app kill confirmation');
  click('.confirm-modal .btn-danger');
  await until(() => text('.dapps-notices').includes('Magpie') && text('.dapps-hint-primary').trim() === '接入工作台', 'surviving external app leaves closing state with feedback');
  check(!hosted.has('Magpie') && running.has('Magpie'), 'failed termination does not take over the desktop window');
  click(tab('bird'));
  await until(() => selectedId() === 'bird' && query('.dapps-detach'), 'previously minimized pane remains usable');
  const beforeLibrary = calls.length;
  click('.dapps-library-button');
  await until(() => query('.dapps-library-panel.is-docked'), 'wide library docks');
  await delay(100);
  check(!calls.slice(beforeLibrary).some(call => call.op === 'show' && call.visible === false), 'docked library keeps window visible');
  check(document.activeElement === query('.dapps-library-search input'), 'search keeps focus while docked');
  click('.dapps-library-views button:last-child');
  await search('notepad');
  check(document.querySelectorAll('.dapps-directory-row').length === 1, 'search renders one shared result');
  await search(''); key('.dapps-library-search input','ArrowDown');
  check(query('.dapps-directory-row.is-selected') === query('.dapps-directory-row'), 'arrow keys highlight the next result');
  await search('notepad');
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
  check(query<HTMLButtonElement>('.dapps-directory-main[aria-label^="Magpie"]').disabled && text('.dapps-library-list').includes('已在另一侧显示'), 'the current pane cannot be offered to the second pane');
  key('.dapps-library-search input','Escape');
  await until(() => document.activeElement === query('.dapps-slot-wrap:not(.is-active-pane) .dapps-pane-actions button'), 'Escape returns to the pane chooser that opened the library');
  click('.dapps-slot-wrap:not(.is-active-pane) .dapps-pane-actions button');
  click('.dapps-directory-main[aria-label^="EchoBird"]');
  await until(() => document.querySelectorAll('.dapps-pane-name').length === 2 && selectedId() === 'bird', 'assign other pane');
  await emit('desktop-embed-focused',{processName:'Magpie'});
  await until(() => selectedId() === 'magpie', 'native pane focus updates active app');
  check(query('.dapps-slot-area')?.classList.contains('active-left'), 'native focus preserves physical side');
  for(let i=0;i<20;i++) key('.dapps-divider','ArrowRight');
  check(query('.dapps-divider').getAttribute('aria-valuenow') === '70', 'split width clamps at 70 percent');
  key('.dapps-divider','Home');
  check(query('.dapps-divider').getAttribute('aria-valuenow') === '50', 'split reset');
  flushSync(() => root.render(<main>工作待办</main>));
  await until(() => minimizedDesktop.has('Magpie') && minimizedDesktop.has('EchoBird'), 'both split panes park on exit');
  const splitEntry = resumeRects.length;
  resumeGate = new Promise(resolve => { finishResume = resolve; });
  mount();
  await until(() => resumeRects.length >= splitEntry + 2, 'both split panes requested resume');
  const paneWidth = query('.is-active-pane .dapps-slot').getBoundingClientRect().width;
  check(!!query('.dapps-divider') && !query('.dapps-compact-note') && !query('.dapps-hint.is-idle'), 'saved split is ready without painting launch or narrow-window hints');
  check(resumeRects.slice(splitEntry).every(r => Math.abs(r.width - paneWidth) <= 1), 'both windows resume at their final half widths on the first request');
  finishResume(); resumeGate = undefined;
  await until(() => visibleFrames.has('Magpie') && visibleFrames.has('EchoBird'), 'both panes return in their saved slots');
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
