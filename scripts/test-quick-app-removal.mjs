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
const officeItems = ['drafts', 'desktop-apps', 'plugins'];
const aiItems = ['ai-chat', 'ai-models', 'snippets', 'capability-center', 'im-bots'];
const defaultGroups = applyNavCustomization(NAV_NODES, normalizeNavCustomization({}));
assert.deepEqual(defaultGroups.find(group => group.id === 'ai').children.map(leaf => leaf.id), aiItems);
assert.deepEqual(defaultGroups.find(group => group.id === 'collaboration').children.map(leaf => leaf.id), officeItems);
assert.deepEqual(defaultGroups.find(group => group.id === 'version').children.map(leaf => leaf.id), ['git', 'reverse-docs']);
assert.deepEqual(defaultGroups.find(group => group.id === 'system').children.map(leaf => leaf.id), ['devtools', 'runtime', 'cloudflared', 'hosts']);
assert.deepEqual(defaultGroups.map(group => group.id), ['ai', 'collaboration', 'version', 'account', 'system']);
assert.ok(!defaultGroups.some(group => group.id === 'smart' || group.id === 'network'));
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
assert.deepEqual(customGroups.slice(0, 5).map(group => group.id), ['ai', 'collaboration', 'personal', 'account', 'version']);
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
for (const [locale, pageName] of [['zh-CN', '开发工具'], ['en-US', 'Dev Tools']]) {
  const nav = JSON.parse(readFileSync(new URL(`../src/locales/${locale}/navigation.json`, import.meta.url), 'utf8'));
  const devtools = JSON.parse(readFileSync(new URL(`../src/locales/${locale}/devtools.json`, import.meta.url), 'utf8'));
  assert.equal(nav.devtools, pageName);
  assert.equal(devtools.title, pageName);
}
for (const [locale, pageName] of [['zh-CN', '运行环境'], ['en-US', 'Runtime Environment']]) {
  const nav = JSON.parse(readFileSync(new URL(`../src/locales/${locale}/navigation.json`, import.meta.url), 'utf8'));
  assert.equal(nav.runtimeVersion, pageName);
}
for (const [locale, pageName] of [['zh-CN', 'Hosts 切换'], ['en-US', 'Hosts Switcher']]) {
  const nav = JSON.parse(readFileSync(new URL(`../src/locales/${locale}/navigation.json`, import.meta.url), 'utf8'));
  assert.equal(nav.hosts, pageName);
  assert.ok(!('smartConnect' in nav));
  assert.ok(!('networkManagement' in nav));
}
const v2WithDevtoolsInSystem = normalizeNavCustomization({
  layoutVersion: 2,
  itemOrder: ['git', 'reverse-docs', 'runtime', 'devtools', 'hosts'],
});
const migratedGroups = applyNavCustomization(NAV_NODES, v2WithDevtoolsInSystem);
assert.deepEqual(migratedGroups.find(group => group.id === 'version').children.map(leaf => leaf.id), ['git', 'reverse-docs']);
assert.deepEqual(migratedGroups.find(group => group.id === 'system').children.map(leaf => leaf.id), ['devtools', 'runtime', 'cloudflared', 'hosts']);
assert.ok(!('devtools' in v2WithDevtoolsInSystem.itemGroups));
const v3WithDevtoolsInVersion = normalizeNavCustomization({
  layoutVersion: 3,
  itemOrder: ['git', 'reverse-docs', 'devtools', 'runtime', 'hosts'],
});
const migratedV3Groups = applyNavCustomization(NAV_NODES, v3WithDevtoolsInVersion);
assert.deepEqual(migratedV3Groups.find(group => group.id === 'version').children.map(leaf => leaf.id), ['git', 'reverse-docs']);
assert.deepEqual(migratedV3Groups.find(group => group.id === 'system').children.map(leaf => leaf.id), ['devtools', 'runtime', 'cloudflared', 'hosts']);
const explicitDevtoolsGroup = normalizeNavCustomization({
  layoutVersion: 3,
  itemGroups: { devtools: 'collaboration' },
});
assert.equal(explicitDevtoolsGroup.itemGroups.devtools, 'collaboration');
const migratedV4Groups = applyNavCustomization(NAV_NODES, normalizeNavCustomization({
  layoutVersion: 4,
  groupOrder: ['ai', 'collaboration', 'account', 'version', 'smart', 'network', 'system'],
  itemOrder: ['ai-chat', 'ai-models', 'snippets', 'capability-center', 'desktop-apps', 'drafts', 'account-quota', 'cursor-accounts', 'git', 'reverse-docs', 'im-bots', 'plugins', 'cloudflared', 'devtools', 'runtime', 'hosts'],
  renames: { 'group:smart': '旧智能互联', 'group:network': '旧网络管理' },
}));
assert.deepEqual(migratedV4Groups.find(group => group.id === 'ai').children.map(leaf => leaf.id), aiItems);
assert.deepEqual(migratedV4Groups.find(group => group.id === 'collaboration').children.map(leaf => leaf.id), officeItems);
assert.deepEqual(migratedV4Groups.find(group => group.id === 'system').children.map(leaf => leaf.id), ['devtools', 'runtime', 'cloudflared', 'hosts']);
assert.ok(!migratedV4Groups.some(group => group.id === 'smart' || group.id === 'network'));
const migratedV4Custom = normalizeNavCustomization({
  layoutVersion: 4,
  customGroups: ['personal'],
  itemGroups: { 'im-bots': 'personal', drafts: 'smart' },
  renames: { 'group:smart': '旧智能互联', 'group:network': '旧网络管理' },
});
assert.equal(migratedV4Custom.itemGroups['im-bots'], 'personal');
assert.ok(!('drafts' in migratedV4Custom.itemGroups));
assert.ok(!('group:smart' in migratedV4Custom.renames));
assert.ok(!('group:network' in migratedV4Custom.renames));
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
assert.ok(openSuggestions('打开开发工具', installed).some(row => row.action.tab === 'devtools' && row.label === '开发工具'));
assert.ok(openSuggestions('打开工具箱', installed).some(row => row.action.tab === 'devtools'));
assert.ok(openSuggestions('打开运行环境', installed).some(row => row.action.tab === 'runtime' && row.label === '运行环境'));
assert.ok(openSuggestions('打开环境变量', installed).some(row => row.action.tab === 'runtime'));
assert.ok(openSuggestions('打开 Hosts 切换', installed).some(row => row.action.tab === 'hosts' && row.label === 'Hosts 切换'));
assert.ok(openSuggestions('打开 Hosts 管理', installed).some(row => row.action.tab === 'hosts'));
assert.ok(openSuggestions('打开端口查杀', installed).some(row => row.action.toolId === 'ports'));
assert.equal(openSuggestions('怎么打开这个文件？', installed), null);
console.log('Quick Apps removal: saved navigation, installed apps and toolbox checks passed');
