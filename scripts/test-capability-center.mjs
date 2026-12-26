import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { transformSync } from 'esbuild';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { createInstance } from 'i18next';
const require = createRequire(import.meta.url);
const { I18nextProvider } = require('react-i18next');
function loadModule(path, loader, dependencies = {}) {
  const source = readFileSync(new URL(path, import.meta.url), 'utf8');
  const { code } = transformSync(source, { loader, jsx: 'automatic', format: 'cjs' });
  const module = { exports: {} };
  new Function('module', 'exports', 'require', code)(module, module.exports, name => dependencies[name] ?? require(name));
  return module.exports;
}
const load = path => loadModule(`../src/lib/capabilities/${path}.ts`, 'ts');
let catalog;
try{catalog=load('catalog');}catch(error){assert.fail(`Unified catalog unavailable: ${error.message}`);}
const skill={name:'docs',description:'文档研究',source:'project',path:'D:/repo/.ai-workbench/skills/docs/SKILL.md',body:'read docs',enabled:true};
const mcp={id:'m1',name:'git_tools',command:'node',args:'git.js',enabled:true,updatedAt:'v1'};
const snapshot={workspace:{schemaVersion:1,revision:4,accounts:[],profiles:[],connectors:[{id:'c1',name:'生产日志',kind:'skywalking',config:{addr:'https://oap',env:'prod'}}],skills:[skill,{...skill,name:'old',path:'D:/old/skills/old.md'}]},skills:[skill],mcpServers:[mcp],usages:{'mcp:m1':[{kind:'tianji',id:'t',name:'天玑',route:'settings/tianji'}]},checks:[],missingSkillPaths:['D:/old/skills/old.md']};
const resources=catalog.buildCapabilityCatalog(snapshot);
assert.deepEqual(resources.map(r=>r.kind).sort(),['connector','mcp','skill','skill']);
assert.equal(resources.find(r=>r.id==='old').status,'missing');
assert.equal(catalog.buildCapabilityCatalog({...snapshot,skills:[],missingSkillPaths:[]}).find(r=>r.id==='docs').status,'available','out-of-scope discovery is not evidence of missing files');
assert.equal(resources.find(r=>r.id==='m1').status,'unverified');
assert.equal(resources.find(r=>r.id==='m1').usage[0].name,'天玑');
assert.equal(catalog.filterCapabilityResources(resources,{query:'生产',kind:'all'}).length,1);
const check={kind:'mcp',id:'m1',fingerprint:catalog.resourceFingerprint(mcp),checkedAt:'2026-12-11',ok:true,message:'',tools:[{name:'git_status',description:'Repository state'}]};
const verified=catalog.buildCapabilityCatalog({...snapshot,checks:[check]});
assert.equal(verified.find(r=>r.id==='m1').status,'verified');
assert.equal(catalog.filterCapabilityResources(verified,{query:'git_status',kind:'all'}).length,1);
assert.equal(catalog.buildCapabilityCatalog({...snapshot,mcpServers:[{...mcp,args:'other.js'}],checks:[check]}).find(r=>r.id==='m1').status,'unverified');
assert.equal(catalog.buildCapabilityCatalog({...snapshot,mcpServers:[{...mcp,enabled:false}],checks:[check]}).find(r=>r.id==='m1').status,'disabled');
assert.equal(catalog.filterCapabilityResources(resources,{workspacePath:'D:/other',kind:'skill'}).length,0);
console.log('Capability catalog: typed statuses, true usages, source scope, tool search and stale check invalidation passed');

const reverseDocBuiltinTools = [
  { name: 'fixture_write', group: 'documents', roles: ['writer'], condition: 'tracked', description: 'Purpose supplied by the host' },
  { name: 'fixture_read', group: 'evidence', roles: ['writer', 'reader'], condition: 'always', description: 'Read evidence' },
  { name: 'fixture_delegate', group: 'research', roles: ['writer'], condition: 'parallel', description: 'Delegate research' },
  { name: 'fixture_review', group: 'quality', roles: ['reviewer'], condition: 'always', description: 'Review' },
];
const withBuiltin = catalog.buildCapabilityCatalog({ ...snapshot, reverseDocBuiltinTools });
assert.deepEqual(withBuiltin, resources, 'runtime tools cannot change resource counts, filters or selections');
assert.deepEqual(catalog.filterCapabilityResources(withBuiltin, { query: 'fixture_review' }), []);
assert.deepEqual(catalog.filterCapabilityResources(withBuiltin, { kind: 'mcp' }), resources.filter(row => row.kind === 'mcp'));

const builtinDetail = loadModule('../src/components/capabilities/ReverseDocBuiltinDetail.tsx', 'tsx').default;
const referenceLinks = loadModule('../src/components/capabilities/RunToolReferenceLinks.tsx', 'tsx').default;
const mcpTools = loadModule('../src/components/capabilities/CapabilityMcpTools.tsx', 'tsx').default;
const packageImport = loadModule('../src/components/capabilities/CapabilitySkillPackageImport.tsx', 'tsx', {
  '../../core/store': { useGlobalStore: () => () => Promise.resolve(null) },
  '../../lib/capabilities/api': { capabilityApi: {} },
}).default;
const capabilityField = loadModule('../src/components/capabilities/CapabilityField.tsx', 'tsx').default;
const confirmModal = { useConfirm: () => () => Promise.resolve(true) };
const secretField = loadModule('../src/components/capabilities/CapabilitySecretField.tsx', 'tsx', {
  '../ConfirmModal': confirmModal,
  './CapabilityField': capabilityField,
}).default;
const { default: connectorEditor, setConnectorEnabled } = loadModule('../src/components/capabilities/CapabilityConnectorEditor.tsx', 'tsx', {
  '../ConfirmModal': confirmModal,
  '../Select': () => null,
  './CapabilityField': capabilityField,
  './CapabilitySecretField': secretField,
});
const packageDetail = loadModule('../src/components/capabilities/CapabilityPackageDetail.tsx', 'tsx', {
  '../../lib/capabilities/api': { capabilityApi: {} },
  '../../lib/capabilities/packageConnectors': load('packageConnectors'),
  '../ConfirmModal': confirmModal,
  './CapabilityPackageEntries': () => null,
}).default;
const productionEnabled = { id: 'prod', kind: 'b1-production', config: { sendEnabled: true } };
const productionDisabled = setConnectorEnabled(productionEnabled, false);
assert.equal(productionDisabled.config.sendEnabled, false);
assert.equal(productionDisabled.enabled, false);
assert.equal(setConnectorEnabled(productionDisabled, true).config.sendEnabled, false);
const legacyDisabled = setConnectorEnabled({ ...productionEnabled, config: { enabled: false, sendEnabled: true } }, true);
assert.deepEqual(legacyDisabled.config, { sendEnabled: false });
const disabledSnapshot = { ...snapshot, workspace: { ...snapshot.workspace, connectors: [{ ...snapshot.workspace.connectors[0], enabled: false }] } };
assert.equal(catalog.buildCapabilityCatalog(disabledSnapshot).find(r => r.id === 'c1').status, 'disabled');
for (const language of ['en-US', 'zh-CN']) {
  const labels = JSON.parse(readFileSync(new URL(`../src/locales/${language}/capabilities.json`, import.meta.url), 'utf8'));
  const i18n = createInstance();
  await i18n.init({ lng: language, resources: { [language]: { capabilities: labels } } });
  const render = (component, props) => renderToStaticMarkup(createElement(I18nextProvider, { i18n }, createElement(component, props)));
  const importPage = render(packageImport, { revision: 4, disabled: false });
  assert.ok(importPage.includes(labels.package.importTitle) && importPage.includes(labels.package.importFooter));
  assert.match(importPage, /<button[^>]*disabled=""[^>]*>/, 'installation requires a preview');
  const connectorProps = {
    existing: true, disabled: false, onPendingChange() {}, onPendingSecondarySecretChange() {}, onChange() {},
    draft: { id: 'b1', name: 'B1 fixture', kind: 'b1-test', config: {
      uploadAddr: 'https://isolated.example.test', uploadTenant: 'tenant-a', uploadHeader: 'enc:v1:fixture-secret',
    } },
  };
  const testConnector = render(connectorEditor, connectorProps);
  assert.ok(testConnector.includes(labels.detail.connector.enabled));
  assert.ok(testConnector.includes(labels.b1.quickTest));
  assert.equal((testConnector.match(/ required=""/g) || []).length, 4);
  assert.equal((testConnector.match(/<details[ >]/g) || []).length, 2);
  assert.doesNotMatch(testConnector, /<details[^>]* open/);
  assert.ok(testConnector.includes(labels.b1.upload.title) && testConnector.includes(labels.b1.upload.header));
  assert.ok(testConnector.includes('https://isolated.example.test') && testConnector.includes('tenant-a'));
  assert.ok(!testConnector.includes(labels.b1.reportHeader));
  assert.doesNotMatch(testConnector, /fixture-secret/, 'stored credentials are masked');
  const productionConnector = render(connectorEditor, { ...connectorProps, draft: {
    ...connectorProps.draft, kind: 'b1-production', config: {
      ...connectorProps.draft.config, reportHeader: 'enc:v1:report-fixture-secret', header: 'enc:v1:evidence-fixture-secret',
    },
  } });
  assert.ok(!productionConnector.includes(labels.b1.upload.title) && !productionConnector.includes('https://isolated.example.test'));
  assert.ok(productionConnector.includes(labels.b1.quickPreview) && productionConnector.includes(labels.b1.sendingOff));
  assert.equal((productionConnector.match(/ required=""/g) || []).length, 3);
  assert.equal((productionConnector.match(/<details[ >]/g) || []).length, 2);
  assert.doesNotMatch(productionConnector, /<details[^>]* open/);
  assert.ok(productionConnector.includes(labels.b1.reportHeader) && productionConnector.includes(labels.b1.reportHeaderHint));
  assert.ok(productionConnector.includes(labels.b1.evidenceHeader));
  assert.doesNotMatch(productionConnector, /fixture-secret/, 'stored Report and evidence credentials are masked');
  const pendingCredential = render(connectorEditor, { ...connectorProps, pendingSecondarySecret: true });
  assert.ok(pendingCredential.includes(labels.b1.credentialPending));
  const enabledProductionMarkup = render(connectorEditor, { ...connectorProps, draft: productionEnabled });
  assert.ok(enabledProductionMarkup.includes(labels.b1.sendingEnabled));
  const disabledProductionMarkup = render(connectorEditor, { ...connectorProps, draft: productionDisabled });
  assert.match(disabledProductionMarkup, /<input type="checkbox" disabled=""\/>/);
  assert.ok(disabledProductionMarkup.includes(labels.b1.disableConnectorHint));
  const logSkill = { id: 'logs-fixture', name: 'pmys-skywalking-logs', version: 'fixture', enabled: true, dependencies: [], files: ['agents/openai.yaml', 'agents/runtime.exe'], entries: [] };
  const logPackage = render(packageDetail, { resource: { status: 'available', usage: [] }, skill: logSkill,
    snapshot: { ...snapshot, workspace: { ...snapshot.workspace, connectors: [...snapshot.workspace.connectors, { id: 'legacy', name: 'legacy-fixture', kind: 'skywalking', config: {} }] } } });
  assert.ok(logPackage.includes(labels.package.workflowConnectorTypes) && logPackage.includes(labels.package.skywalkingEnvironmentRequired));
  assert.ok(logPackage.includes('生产日志') && !logPackage.includes('legacy-fixture'));
  assert.match(logPackage, /<button[^>]*><code>agents\/openai\.yaml<\/code><\/button>/);
  assert.match(logPackage, /<li><code>agents\/runtime\.exe<\/code><\/li>/);
  const builtin = render(builtinDetail, { tools: reverseDocBuiltinTools });
  assert.doesNotMatch(builtin, /<button|<input|<form/);
  assert.equal((builtin.match(/<summary>/g) || []).length, 4);
  assert.ok(builtin.includes(labels.reverseDocBuiltin.writeScope) && builtin.includes(labels.reverseDocBuiltin.readScope));
  assert.match(builtin, /class="cap-guide-preview"[^>]*><code>fixture_write<\/code>/);
  assert.doesNotMatch(builtin, /<details[^>]* open/);
  const hit = render(builtinDetail, { tools: reverseDocBuiltinTools, toolName: 'fixture_write' });
  assert.equal((hit.match(/<details[^>]* open/g) || []).length, 1);
  assert.ok(hit.split('<details').find(section => section.startsWith(' ') && section.includes(' open=')).includes('fixture_write'));
  const links = render(referenceLinks, { tools: reverseDocBuiltinTools, query: 'fixture_write', onOpen() {} });
  assert.ok(links.includes(labels.reverseDocBuiltin.matchLabel) && links.includes('aria-label="fixture_write"'));
  assert.ok(!links.includes('fixture_review'));
  const activeLinks = render(referenceLinks, { tools: reverseDocBuiltinTools, query: 'fixture_write', selected: true, selectedTool: 'fixture_write', onOpen() {} });
  assert.ok(activeLinks.includes('aria-current="page"') && activeLinks.includes('aria-current="location"'));
  for (const tool of reverseDocBuiltinTools) {
    assert.ok(builtin.includes(tool.name) && builtin.includes(tool.description));
    assert.ok(builtin.includes(labels.reverseDocBuiltin.groups[tool.group]));
    assert.ok(builtin.includes(labels.reverseDocBuiltin.conditions[tool.condition]));
    for (const role of tool.roles) assert.ok(builtin.includes(labels.reverseDocBuiltin.roles[role]));
  }
  const report = render(mcpTools, { check: { ...check, tools: [...check.tools, { name: 'write_only', description: '' }], reverseDocTools: ['git_status'] } });
  assert.equal(report.split('<code>git_status</code>').length - 1, 2);
  assert.equal(report.split('<code>write_only</code>').length - 1, 1);
  assert.ok(report.includes(check.checkedAt) && report.includes(labels.detail.mcp.permissionHint));
  assert.ok(render(mcpTools, { check }).includes(labels.detail.mcp.legacyCheck));
  assert.ok(render(mcpTools, { check: { ...check, reverseDocTools: [] } }).includes(labels.detail.mcp.noReadonlyTools));
  assert.ok(render(mcpTools, {}).includes(labels.detail.mcp.unchecked));
  const failed = render(mcpTools, { check: { ...check, ok: false, message: 'probe failed' } });
  assert.ok(failed.includes(labels.detail.mcp.failed) && failed.includes(check.checkedAt));
  assert.ok(!failed.includes('git_status'));
}
console.log('Read-only built-in catalog and timestamped MCP tool reports: bilingual render checks passed');

const nav=load('navigation');
const legacy = new URLSearchParams(nav.canonicalCapabilityRoute('capability-center?kind=builtin&id=reverse-doc&returnTo=reverse-docs%3Fproject%3Dx%26settings%3Dagent').split('?')[1]);
assert.deepEqual(Object.fromEntries(legacy), { returnTo: 'reverse-docs?project=x&settings=agent', guide: 'reverse-doc' });
assert.match(nav.canonicalCapabilityRoute('im-bots?tab=skills'),/^capability-center\?kind=skill/);
assert.match(nav.canonicalCapabilityRoute('/im-bots?view=mcp'),/^capability-center\?view=grants/);
assert.equal(nav.canonicalCapabilityRoute('reverse-docs?project=x&settings=engine'),'reverse-docs?project=x&settings=engine');
console.log('Capability navigation: legacy type aliases and consumer return query preserved');

const labels = require('../src/locales/en-US/capabilities.json');
const i18n = createInstance();
await i18n.init({ lng: 'en-US', resources: { 'en-US': { capabilities: labels } } });
const state = { snapshot, snapshotWorkspacePath: 'D:/repo', resources, busy: false, loading: false };
const storedUi = { workspacePath: 'D:/old', selectedKey: 'skill:docs', query: 'stale filter', source: 'builtin', status: 'disabled' };
globalThis.localStorage = { getItem: () => JSON.stringify(storedUi) };
globalThis.window = { location: { hash: '' } };
window.location.hash = '#capability-center?kind=connector&action=connector&connectorKind=b1-test&returnTo=im-bots%3Fview%3Dprofiles%26profile%3Dp%26pane%3Dresources%26kind%3Dskill';
assert.deepEqual(nav.readCapabilityLocation(), { kind:'connector', action:'connector', connectorKind:'b1-test', returnTo:'im-bots?view=profiles&profile=p&pane=resources&kind=skill' });
window.location.hash = '#capability-center?kind=skill&connectorKind=b1-test';
assert.equal(nav.readCapabilityLocation().connectorKind, undefined);
const Center = loadModule('../src/components/CapabilityCenter.tsx', 'tsx', {
  '../lib/capabilities/catalog': catalog, '../lib/capabilities/navigation': nav,
  '../lib/capabilities/store': { useCapabilityStore: () => state },
  './ConfirmModal': { useConfirm: () => () => true }, './Select': () => null, './imBot/ImMcpAccess': () => null,
  './capabilities/CapabilityList': props => createElement('output', {}, props.resources.map(row => row.key).join(',')),
  './capabilities/CapabilityDetail': props => createElement('article', {}, props.resource?.name || props.initialConnectorKind),
  './capabilities/CapabilityPackageDetail': props => createElement('article', {}, props.skill.version),
  './capabilities/CapabilitySkillPackageImport': packageImport,
  './capabilities/ReverseDocBuiltinDetail': builtinDetail, './capabilities/RunToolReferenceLinks': referenceLinks,
}).default;
const renderRoute = hash => {
  window.location.hash = hash;
  return renderToStaticMarkup(createElement(I18nextProvider, { i18n }, createElement(Center)));
};
assert.ok(renderRoute('#/capability-center?kind=mcp&workspacePath=D%3A%2Frepo').includes('<output>mcp:m1</output>'));
assert.doesNotMatch(renderRoute('#/capability-center?kind=mcp&workspacePath=D%3A%2Frepo'), /<article>/);
const target = '#/capability-center?kind=skill&id=docs&workspacePath=D%3A%2Fother';
assert.doesNotMatch(renderRoute(target), /<article>/, 'never render the same skill from the previous workspace');
state.snapshotWorkspacePath = 'D:/other';
assert.ok(renderRoute(target).includes('<article>docs</article>'));
console.log('Project management links reset stale filters, restore the requested scope, and wait for its matching snapshot');
state.snapshot = { ...snapshot, reverseDocBuiltinTools };
state.resources = [...resources, { ...resources[0], kind: 'skill', key: 'skill:reverse-doc', id: 'reverse-doc', name: 'reverse-doc' }];
const scoped = '&workspacePath=D%3A%2Fother';
assert.ok(renderRoute('#/capability-center?kind=builtin&id=reverse-doc' + scoped).includes('cap-guide-access'));
assert.ok(renderRoute('#/capability-center?guide=reverse-doc&tool=fixture_write' + scoped).includes('tabindex="-1"'));
const skillView = renderRoute('#/capability-center?kind=skill&id=reverse-doc' + scoped);
assert.ok(skillView.includes('<article>reverse-doc</article>') && !skillView.includes('cap-guide-access'));
console.log('Legacy guide, search deep links and the same-name skill resolve independently');

const pkg = { id: 'package-fixture', name: 'docs', description: 'Managed skill', enabled: true, version: 'version1', files: ['SKILL.md', 'references/example.md'], dependencies: [], entries: [] };
const pkgCheck = { ...check, kind: 'skill', id: pkg.id, fingerprint: pkg.version, ok: false };
state.snapshot = { ...snapshot, skillPackages: [pkg], checks: [pkgCheck] };
state.resources = catalog.buildCapabilityCatalog(state.snapshot);
assert.equal(state.resources.find(item => item.id === pkg.id).status, 'failed');
assert.equal(catalog.buildCapabilityCatalog({ ...state.snapshot, skillPackages: [{ ...pkg, version: 'version2' }] }).find(item => item.id === pkg.id).status, 'available');
assert.ok(renderRoute('#/capability-center?action=import-package' + scoped).includes(labels.package.importTitle));
assert.ok(renderRoute('#/capability-center?action=connector&connectorKind=b1-production' + scoped).includes('<article>b1-production</article>'));
assert.ok(renderRoute('#/capability-center?kind=skill&id=' + pkg.id + scoped).includes('<article>version1</article>'));
assert.ok(renderRoute('#/capability-center?kind=skill&id=docs' + scoped).includes('<article>docs</article>'));
console.log('Directory skill import, legacy skill routing and package check versioning passed');
