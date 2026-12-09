import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { transformSync } from 'esbuild';

const require = createRequire(import.meta.url);
function loadSource(file) {
  const url = new URL(`../src/components/workTodo/${file}.ts`, import.meta.url);
  const { code } = transformSync(readFileSync(url, 'utf8'), { loader: 'ts', format: 'cjs' });
  const module = { exports: {} };
  new Function('module', 'exports', 'require', code)(module, module.exports,
    name => name.startsWith('./') ? loadSource(name.slice(2)) : require(name));
  return module.exports;
}
const selectors = loadSource('selectors');
const make = (id, date, extra = {}) => ({ id, title: id, notes: '', tags: '', workDate: date,
  status: 'open', pinned: false, createdAt: '2026-12-01', updatedAt: '2026-12-01', doneAt: null, ...extra });
const tasks = [make('future', '2026-12-12'), make('overdue', '2026-12-07'),
  make('today', '2026-12-09'), make('backlog', null), make('older', '2026-12-01'),
  make('done', null, { status: 'done', doneAt: '2026-12-09T01:00:00Z' }),
  make('tagged', '2026-12-09', { tags: '发布', notes: '部署检查', pinned: true })];

assert.equal(typeof selectors.taskListGroups, 'function', 'The list needs actionable date groups');
const groups = selectors.taskListGroups(tasks, '2026-12-09', 'open');
assert.deepEqual(groups.map(g => g.id), ['overdue', 'today', 'backlog', 'scheduled']);
assert.deepEqual(groups[0].tasks.map(t => t.id), ['older', 'overdue']);
assert.equal(groups[1].tasks[0].id, 'tagged', 'Pinned tasks stay first');
assert.equal(groups.flatMap(g => g.tasks).length, 6, 'Completed tasks must not enter the open list');
const dated = [...tasks, make('done-future', '2026-12-12', { status: 'done', doneAt: '2026-12-09T01:00:00Z' }),
  make('done-today', '2026-12-09', { status: 'done', doneAt: '2026-12-08T01:00:00Z' })];
assert.deepEqual(selectors.taskListGroups(dated, '2026-12-09', 'open', '', '2026-12-12').flatMap(g => g.tasks).map(t => t.id), ['future'], 'A selected date must show only open tasks scheduled for that date');
assert.deepEqual(selectors.taskListGroups(dated, '2026-12-09', 'done', '', '2026-12-12').flatMap(g => g.tasks).map(t => t.id), ['done-future'], 'Completed date filtering normally uses the scheduled date');
assert.deepEqual(selectors.taskListGroups(dated, '2026-12-09', 'done', '', '2026-12-08', 'completed').flatMap(g => g.tasks).map(t => t.id), ['done-today'], 'Trend clicks must use completion date rather than scheduled date');
assert.deepEqual(selectors.taskListGroups(dated, '2026-12-09', 'open', '部署', '2026-12-09').flatMap(g => g.tasks).map(t => t.id), ['tagged'], 'Search and date filters must compose');
assert.equal(selectors.taskListGroups(dated, '2026-12-09', 'open', '', '2027-01-01').flatMap(g => g.tasks).length, 0);
assert.deepEqual(selectors.taskListGroups(tasks, '2026-12-09', 'backlog')[0].tasks.map(t => t.id), ['backlog']);
assert.deepEqual(selectors.taskListGroups(tasks, '2026-12-09', 'open', '部署').flatMap(g => g.tasks).map(t => t.id), ['tagged']);
assert.deepEqual(selectors.taskListGroups(tasks, '2026-12-09', 'done')[0].tasks.map(t => t.id), ['done']);
assert.equal(selectors.taskListGroups(Array.from({ length: 50 }, (_, i) => make(`${i}`, null, { status: 'done' })), '2026-12-09', 'done')[0].tasks.length, 50, 'List search must not cap completed history');
const original = tasks.map(t => t.id);
selectors.taskListGroups(tasks, '2026-12-09', 'open');
assert.deepEqual(tasks.map(t => t.id), original, 'Grouping must not mutate store data');
const { isEnterSubmit } = loadSource('utils');
assert.equal(isEnterSubmit({ key: 'Enter', keyCode: 229, shiftKey: false, nativeEvent: { isComposing: false } }), false);
assert.equal(isEnterSubmit({ key: 'Enter', keyCode: 13, shiftKey: false, nativeEvent: { isComposing: true } }), false);
const changeUrl = new URL('../src/core/workTaskChanges.ts', import.meta.url);
let applyWorkTaskChanges;
try {
  const { code } = transformSync(readFileSync(changeUrl, 'utf8'), { loader: 'ts', format: 'cjs' });
  const module = { exports: {} };
  new Function('module', 'exports', code)(module, module.exports);
  applyWorkTaskChanges = module.exports.applyWorkTaskChanges;
} catch (error) { if (error.code !== 'ENOENT') throw error; }
assert.equal(typeof applyWorkTaskChanges, 'function', 'Batch changes must save the task table once');
const changed = applyWorkTaskChanges(tasks, [{ id: 'today', updates: { status: 'done' } },
  { id: 'overdue', updates: { workDate: '2026-12-10' } }], '2026-12-09T08:00:00Z');
assert.equal(changed.find(t => t.id === 'today').doneAt, '2026-12-09T08:00:00Z');
assert.equal(changed.find(t => t.id === 'overdue').workDate, '2026-12-10');
assert.equal(tasks.find(t => t.id === 'today').status, 'open');
const restored = applyWorkTaskChanges(changed, [{ id: 'today', updates: { status: 'open', doneAt: null } }], '2026-12-09T08:01:00Z');
assert.equal(restored.find(t => t.id === 'today').doneAt, null);
assert.equal(applyWorkTaskChanges(tasks, [{ id: 'done', updates: { workDate: '2026-12-10' } }], 'now').find(t => t.id === 'done').doneAt, '2026-12-09T01:00:00Z');
assert.equal(applyWorkTaskChanges(tasks, [{ id: 'today', updates: { status: 'done', doneAt: 'original' } }], 'now').find(t => t.id === 'today').doneAt, 'original');
assert.equal(applyWorkTaskChanges(tasks, [{ id: 'today', updates: { pinned: true } }], 'now').find(t => t.id === 'today').updatedAt, '2026-12-01', 'Pinning must not rewrite the task modification date');
console.log('Work todo: date groups, filtering, history, immutability and IME checks passed');
