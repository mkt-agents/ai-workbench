import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { transformSync } from 'esbuild';

const require = createRequire(import.meta.url);
const cache = new Map();
function loadSource(relativePath) {
  const url = new URL(`../src/${relativePath}`, import.meta.url);
  if (cache.has(url.href)) return cache.get(url.href);
  const { code } = transformSync(readFileSync(url, 'utf8'), {
    loader: relativePath.endsWith('.tsx') ? 'tsx' : 'ts', format: 'cjs', target: 'es2020', jsx: 'automatic',
  });
  const module = { exports: {} };
  new Function('module', 'exports', 'require', code)(module, module.exports, name => {
    if (!name.startsWith('.')) return require(name);
    const resolved = new URL(name, url);
    const path = resolved.pathname.split('/src/')[1];
    return loadSource(path + (name.endsWith('navStructure') ? '.tsx' : '.ts'));
  });
  cache.set(url.href, module.exports);
  return module.exports;
}

const { NAV_NODES } = loadSource('lib/navStructure.tsx');
const { applyNavCustomization, normalizeNavCustomization } = loadSource('lib/navCustomize.ts');
const defaults = NAV_NODES.flatMap(node => node.children ?? [node]).map(leaf => leaf.id);
assert.ok(!defaults.includes('app-launcher'), 'Quick Apps must leave the default navigation');
const officeItems = ['desktop-apps', 'drafts'];
const aiItems = ['ai-chat', 'ai-models', 'snippets', 'capability-center'];
const defaultGroups = applyNavCustomization(NAV_NODES, normalizeNavCustomization({}));
assert.deepEqual(defaultGroups.find(group => group.id === 'ai').children.map(leaf => leaf.id), aiItems);
assert.deepEqual(defaultGroups.find(group => group.id === 'collaboration').children.map(leaf => leaf.id), officeItems);
const savedGroups = applyNavCustomization(NAV_NODES, normalizeNavCustomization({
  groupOrder: ['ai', 'account', 'version', 'smart', 'network', 'system'],
  itemOrder: ['ai-chat', ...officeItems, 'account-quota'],
}));
assert.deepEqual(savedGroups.slice(0, 3).map(group => group.id), ['ai', 'collaboration', 'account']);
assert.deepEqual(savedGroups[0].children.map(leaf => leaf.id), aiItems);
assert.deepEqual(savedGroups[1].children.map(leaf => leaf.id), officeItems);
const customGroups = applyNavCustomization(NAV_NODES, normalizeNavCustomization({
  groupOrder: ['network', 'ai', 'personal', 'account', 'version', 'smart', 'system'],
  customGroups: ['personal'],
  itemGroups: { drafts: 'personal' },
}));
assert.deepEqual(customGroups.slice(0, 5).map(group => group.id), ['network', 'ai', 'collaboration', 'personal', 'account']);
assert.deepEqual(customGroups.find(group => group.id === 'personal').children.map(leaf => leaf.id), ['drafts']);
const legacyMenu = normalizeNavCustomization({
  itemOrder: ['ai-chat', 'ai-models', 'capability-center', 'desktop-apps', 'drafts', 'snippets'],
  itemGroups: { snippets: 'collaboration' },
});
assert.deepEqual(applyNavCustomization(NAV_NODES, legacyMenu).find(group => group.id === 'ai').children.map(leaf => leaf.id), aiItems);
assert.deepEqual(normalizeNavCustomization(legacyMenu), legacyMenu, 'layout migration is idempotent');
const explicitSnippetGroup = normalizeNavCustomization({customGroups:['personal'],itemGroups:{snippets:'personal'}});
assert.equal(explicitSnippetGroup.itemGroups.snippets, 'personal');
const laterCustomOrder = normalizeNavCustomization({...legacyMenu,itemOrder:['snippets','ai-models','ai-chat','capability-center']});
assert.equal(laterCustomOrder.itemOrder[0], 'snippets', 'user changes after migration remain intact');
for (const [locale, groupName, pageName] of [['zh-CN', '协同办公', '快捷应用'], ['en-US', 'Collaboration', 'Quick Apps']]) {
  const nav = JSON.parse(readFileSync(new URL(`../src/locales/${locale}/navigation.json`, import.meta.url), 'utf8'));
  const desktop = JSON.parse(readFileSync(new URL(`../src/locales/${locale}/desktopApps.json`, import.meta.url), 'utf8'));
  assert.equal(nav.collaboration, groupName);
  assert.equal(nav.desktopApps, pageName);
  assert.equal(desktop.title, pageName);
}
const groups = applyNavCustomization(NAV_NODES, normalizeNavCustomization({
  itemOrder: ['app-launcher', 'hosts', 'desktop-apps'],
  itemGroups: { 'app-launcher': 'system' },
  renames: { 'app-launcher': 'My apps' },
}));
const restored = groups.flatMap(group => group.children).map(leaf => leaf.id);
assert.ok(!restored.includes('app-launcher'), 'Saved menus must not restore the removed page');
for (const id of ['desktop-apps', 'devtools', 'hosts', 'snippets']) assert.ok(restored.includes(id));

const { openSuggestions } = loadSource('components/aiHub/localActions.ts');
const installed = [{ name: 'Google Chrome', path: 'C:\\Apps\\Chrome.exe' }];
assert.deepEqual(openSuggestions('启动 Chrome', installed).map(row => row.action), [
  { kind: 'app', label: 'Google Chrome', path: 'C:\\Apps\\Chrome.exe', args: '' },
]);
assert.ok(!openSuggestions('打开').some(row => row.action.tab === 'app-launcher'));
assert.ok(openSuggestions('打开协同办公', installed).some(row => row.action.tab === 'desktop-apps'));
assert.ok(openSuggestions('打开快捷应用', installed).some(row => row.action.tab === 'desktop-apps' && row.label === '快捷应用'));
assert.ok(openSuggestions('打开端口查杀', installed).some(row => row.action.toolId === 'ports'));
assert.equal(openSuggestions('怎么打开这个文件？', installed), null);
console.log('Quick Apps removal: saved navigation, installed apps and toolbox checks passed');
