import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { transformSync } from 'esbuild';
import { createRequire } from 'node:module';
const require = createRequire(import.meta.url);
const load = (file) => { const { code } = transformSync(readFileSync(new URL(file, import.meta.url), 'utf8'), { loader: 'ts', format: 'cjs' }); const module = {exports:{}}; new Function('module','exports','require',code)(module,module.exports,require); return module.exports; };

const { code } = transformSync(readFileSync(new URL('../src/components/aiHub/historyGrouping.ts', import.meta.url), 'utf8'), { loader: 'ts', format: 'cjs' });
const module = { exports: {} };
new Function('module', 'exports', 'require', code)(module, module.exports, name => name === '../../core/pathUtils' ? load('../src/core/pathUtils.ts') : require(name));
const make = (id, updatedAt) => ({ id, updatedAt, title: id, total: 2, createdAt: updatedAt, task: 'none' });
const at = (day, hour = 12) => new Date(2026, 11, day, hour).toISOString();
const {workspaceHistoryGroups} = module.exports;
const ws = (key,path) => ({key,path,name:key,token:null,repos:[]});
const scoped = (id,root) => ({...make(id,at(10)),scope:{root,focus:[root],track:'code'}});
const workspaceGroups = workspaceHistoryGroups([scoped('a','D:/apps/work/api'),scoped('b','d:\\apps\\work'),scoped('c','D:/apps/worker'),scoped('general',''),make('legacy',at(9))],[ws('parent','D:/apps'),ws('work','D:/apps/work'),ws('empty','D:/empty')]);
assert.deepEqual(workspaceGroups.find(g=>g.key==='work').sessions.map(s=>s.id),['a','b']);
assert.equal(workspaceGroups.find(g=>g.key==='parent').sessions[0].id,'c');
assert.equal(workspaceGroups.find(g=>g.key==='empty').sessions.length,0);
assert.equal(workspaceGroups.find(g=>g.kind==='general').sessions[0].id,'general');
assert.equal(workspaceGroups.find(g=>g.kind==='unassigned').sessions[0].id,'legacy');
const detached = workspaceHistoryGroups([scoped('lost','D:/missing/repo')],[]);
assert.equal(detached[0].path,'D:/missing/repo');
assert.equal(detached[0].sessions[0].id,'lost');
console.log('Workspace history: specific roots, Windows paths, old chats and missing workspaces passed.');

const chronological = [scoped('older','D:/app'), {...scoped('newer','D:/app'),updatedAt:at(11)}, {...scoped('invalid','D:/app'),updatedAt:'invalid'}];
const original = chronological.map(item=>item.id);
assert.deepEqual(workspaceHistoryGroups(chronological,[])[0].sessions.map(item=>item.id),['newer','older','invalid']);
assert.deepEqual(chronological.map(item=>item.id),original,'Grouping must not mutate the store');
assert.deepEqual(workspaceHistoryGroups([],[]),[]);

const pathUtils = load('../src/core/pathUtils.ts');
assert.equal(pathUtils.pathKey('\\\\?\\D:\\ai_project\\ai-workbench'), pathUtils.pathKey('D:/ai_project/ai-workbench'));
assert.equal(pathUtils.pathKey('\\\\?\\UNC\\server\\share\\repo'), pathUtils.pathKey('\\\\server\\share\\repo'));
const canonicalRoots = workspaceHistoryGroups([
  scoped('canonical', '\\\\?\\D:\\ai_project\\ai-workbench'),
  scoped('plain', 'D:/ai_project/ai-workbench/'),
], [ws('current', 'D:/ai_project/ai-workbench')]);
assert.equal(canonicalRoots.length, 1, 'Windows canonical task roots must join the visible workspace');
assert.equal(canonicalRoots[0].sessions.length, 2, 'Joining equivalent roots must preserve every conversation');
const repeatedSources = workspaceHistoryGroups([scoped('same', 'D:/ai_project/app')], [
  ws('a', 'D:/ai_project/app'), ws('b', '\\\\?\\D:\\ai_project\\app'),
]);
assert.equal(repeatedSources.length, 1, 'Equivalent workspace sources render once');
const sameName = workspaceHistoryGroups([scoped('first', 'D:/first/app'), scoped('second', 'D:/second/app')], []);
assert.equal(sameName.length, 2, 'Equal names with different absolute paths must remain separate');
console.log('Workspace identity: canonical drive/UNC paths merge; different directories remain separate.');

const { defaultVisibleSessions, historyGroupExpanded } = module.exports;
const historyRows = Array.from({ length: 8 }, (_, index) => make('chat-' + index, at(12)));
assert.equal(historyRows.length - defaultVisibleSessions(historyRows, 'chat-1').length, 3);
assert.equal(historyRows.length - defaultVisibleSessions(historyRows, 'chat-7').length, 2);
assert.equal(defaultVisibleSessions(historyRows.slice(0, 6), 'chat-5').length, 6);
const group = workspaceGroups.find(item => item.key === 'work');
assert.equal(historyGroupExpanded(group, undefined, {}, true), true);
assert.equal(historyGroupExpanded(group, 'work', { work: false }, true), false);
assert.equal(historyGroupExpanded(group, 'work', {}, false), true);
assert.equal(historyGroupExpanded(group, undefined, {}, false), false);
console.log('History paging: active chats do not count as hidden; search expansion can be overridden.');
