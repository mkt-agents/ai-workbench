import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { transformSync } from 'esbuild';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { createInstance } from 'i18next';
const require = createRequire(import.meta.url);
const { I18nextProvider } = require('react-i18next');
function load(source, loader = 'ts', dependencies = {}) {
  const { code } = transformSync(readFileSync(new URL('../src/' + source, import.meta.url), 'utf8'), { loader, jsx: 'automatic', format: 'cjs' });
  const module = { exports: {} };
  new Function('module', 'exports', 'require', code)(module, module.exports, name => dependencies[name] ?? require(name));
  return module.exports;
}
const helpers = load('lib/im/profileEditor.ts');
const { profileContent, runtimeChanged, validJobs, selectConnector, filterProfiles, editorMemory, requiresFullConfirmation, retainApplication, registerProfileLeaveGuard, allowProfileNavigation, allowProfileManage, preserveProfileNavigation, connectorSelector, profileRoute, readProfileLocation } = helpers;
const profile = { id:'p', name:'old', revision:1, config:{engine:'dsh', maxJobs:2, future:true},skillNames:[],connectorIds:['sky1','wx'],mcpServerIds:[] };
assert.equal(runtimeChanged(profile,{...profile,name:'renamed',revision:2}),false);
assert.equal(runtimeChanged(profile,{...profile,config:{...profile.config,maxJobs:12}}),true);
const bound = {...profile, skillPackageBindings: [{ skillId: 'package-test', version: 'v1', entryIds: ['entry-a'] }]};
assert.equal(runtimeChanged(profile, bound), true, 'binding a directory package changes runtime configuration');
assert.equal(runtimeChanged(bound, {...bound, skillPackageBindings: [{...bound.skillPackageBindings[0], version: 'v2', entryIds: []}]}), true, 'authorizing a new package version changes runtime configuration');
const fullCopy={...profile,revision:0,config:{...profile.config,permission:'full'}};
assert.equal(requiresFullConfirmation(fullCopy,fullCopy),true,'copied full profiles require first-save confirmation');
assert.equal(requiresFullConfirmation({...fullCopy,revision:1},fullCopy),false);
const codex = {...fullCopy, revision: 2, config: {...fullCopy.config, engine: 'codex', codexModel: 'cli-model', dshModel: 'dsh-only'}};
assert.equal(helpers.engineLabel('codex','Tianji'), 'Codex CLI');
assert.equal(helpers.effectivePermission(codex.config), 'full');
assert.equal(requiresFullConfirmation(fullCopy,codex),true,'new full-access Codex profiles require confirmation');
assert.equal(requiresFullConfirmation({...codex, config:{...codex.config,permission:'read'}},codex),true,'raising Codex permissions requires confirmation');
assert.deepEqual(filterProfiles([codex],[],{search:'cli-model',engine:'codex',usage:''}),[codex]);
assert.deepEqual(filterProfiles([codex],[],{search:'dsh-only',engine:'codex',usage:''}),[],'search uses the active engine model');
const failed={applied:[],failed:[{id:'a',message:'failed'}],notRunning:[]};
const empty={applied:[],failed:[],notRunning:[]};
assert.deepEqual(retainApplication(failed,empty,false),failed,'renaming cannot clear an unresolved apply failure');
assert.deepEqual(retainApplication(failed,empty,true),empty,'a completed apply replaces previous results');
assert.equal(profileContent(profile),profileContent({...profile,revision:3}));
for(const input of ['', '0', '33', '2.5', 'abc']) assert.equal(validJobs(input),false,input);
for(const input of ['1','12','32']) assert.equal(validJobs(input),true,input);
const connectors = [{id:'sky1',kind:'skywalking',config:{}},{id:'sky2',kind:'skywalking',config:{}},{id:'wx',kind:'notification',config:{service:'wecom'}},{id:'fs',kind:'notification',config:{service:'feishu'}}];
assert.deepEqual(selectConnector(profile.connectorIds,'sky2',connectors),['wx','sky2']);
assert.deepEqual(selectConnector(profile.connectorIds,'fs',connectors),['sky1','wx','fs']);
assert.deepEqual(selectConnector(['missing','sky1'],'sky2',connectors),['missing','sky2']);
const envConnectors = [...connectors,
  {id:'test1',kind:'skywalking',config:{env:'test',addr:'https://mock-one.example'}},
  {id:'测试 + /',kind:'skywalking',config:{env:'test',addr:'https://mock-two.example'}},
  {id:'production',kind:'skywalking',config:{env:'prod',addr:'https://mock-prod.example'}},
  {id:'production2',kind:'skywalking',config:{env:'prod',addr:'https://mock-two-prod.example'}},
  {id:'b1t',kind:'b1-test',config:{}},{id:'b1t2',kind:'b1-test',config:{}},
  {id:'b1p',kind:'b1-production',config:{}},{id:'b1p2',kind:'b1-production',config:{}},
  {id:'wx2',kind:'notification',config:{service:'wecom'}},
];
assert.deepEqual(selectConnector(['sky1','test1','production'],'测试 + /',envConnectors),['sky1','test1','production','测试 + /']);
assert.deepEqual(selectConnector(['production'],'production2',envConnectors),['production','production2']);
assert.deepEqual(selectConnector(['b1t', 'b1p'],'b1t2',envConnectors),['b1t','b1p','b1t2']);
assert.deepEqual(selectConnector(['b1p', 'wx'],'b1p2',envConnectors),['wx','b1p2']);
assert.deepEqual(selectConnector(['fs','wx'],'wx2',envConnectors),['fs','wx2']);
assert.deepEqual(selectConnector(['fs','wx'],'wx2',envConnectors,new Set(['wx'])),['fs','wx'],'remove an unavailable binding explicitly');
assert.deepEqual(selectConnector(['test1'],'测试 + /',envConnectors,new Set(['测试 + /'])),['test1']);
assert.deepEqual(selectConnector(['missing'],'outside-catalog',envConnectors),['missing']);
assert.equal(connectorSelector('测试 + /'), '--connector c_' + Buffer.from('测试 + /', 'utf8').toString('base64url'));
const accounts=[{profileId:'p',name:'Support bot'}];
assert.equal(filterProfiles([profile],accounts,{search:'support',engine:'',usage:''}).length,1);
assert.equal(filterProfiles([profile],accounts,{search:'',engine:'tianji',usage:''}).length,0);
assert.equal(filterProfiles([profile],accounts,{search:'',engine:'dsh',usage:'unused'}).length,0);
editorMemory.put({draft:profile,baseline:profile,pane:'resources',resourceKind:'mcp',jobs:'12',scroll:{resources:140}});
const restored=editorMemory.get('p');
assert.equal(restored.pane,'resources');
assert.equal(restored.resourceKind,'mcp');
assert.deepEqual(readProfileLocation('#' + profileRoute('p & 中文', 'resources', 'mcp')), { id: 'p & 中文', pane: 'resources', kind: 'mcp' });
assert.equal(readProfileLocation('#im-bots?view=profiles&profile=p&pane=other&kind=x').pane, undefined);
restored.draft.name='external mutation';
assert.equal(editorMemory.get('p').draft.name,'old','memory snapshots are isolated');
editorMemory.clear('p');
assert.equal(editorMemory.get('p'),undefined);
let guardCalls=0, release;
const cleanup=registerProfileLeaveGuard(()=>{guardCalls++;return new Promise(resolve=>{release=resolve;});}, async () => {
  preserveProfileNavigation();
  return { workspacePath: 'D:/fixture' };
});
assert.deepEqual(await allowProfileManage(), { workspacePath: 'D:/fixture' });
assert.equal(await allowProfileNavigation(), true, 'explicitly preserving the draft passes the capability navigation guard');
assert.equal(guardCalls, 0);
const first=allowProfileNavigation(), second=allowProfileNavigation();
assert.equal(guardCalls,1,'concurrent navigation shares one confirmation');
release(false);
assert.deepEqual(await Promise.all([first,second]),[false,false]);cleanup();
console.log('IM profile editor: semantic changes, concurrency input, connector slots, selectors, filters and isolated draft restoration passed');

const catalog = load('lib/capabilities/catalog.ts');
const managed = { id:'package-1', name:'steel-b1-e2e-test', version:'new', enabled:true, files:[], dependencies:[], entries:[] };
const snapshot = {
  workspace: { connectors: envConnectors.map(item => ({ ...item, name: item.id })), skills:[{ name:'unbound-skill', enabled:true }] },
  skills:[], skillPackages:[managed], mcpServers:[], usages:{}, checks:[],
};
const failedConnector = snapshot.workspace.connectors.find(item => item.id === 'test1');
snapshot.checks.push({ kind:'connector', id:'test1', fingerprint:catalog.resourceFingerprint(failedConnector), ok:false, message:'Failed fixture check', tools:[] });
const resources = catalog.buildCapabilityCatalog(snapshot);
const useCapabilityStore = select => select({ resources, loading:false, load:async () => {}, snapshotWorkspacePath: undefined });
const ResourceEditor = load('components/imBot/ImProfileResources.tsx', 'tsx', {
  '../../lib/capabilities/store': { useCapabilityStore },
  '../../lib/capabilities/navigation': load('lib/capabilities/navigation.ts'),
  '../../lib/capabilities/packageConnectors': load('lib/capabilities/packageConnectors.ts'),
  '../../core/store': { useGlobalStore: () => () => Promise.resolve() },
  '../../lib/im/profileEditor': helpers,
}).default;
const Summary = load('components/imBot/ImAccountResourceSummary.tsx', 'tsx', { '../../lib/im/profileEditor': helpers }).default;
const saved = { ...bound, skillNames:['missing-skill'], skillPackageBindings:[{ skillId:managed.id, version:'old', entryIds:[] }], connectorIds:['test1','测试 + /','sky1','b1p','missing-connector'] };
for (const lng of ['en-US', 'zh-CN']) {
  const imBot = require('../src/locales/' + lng + '/imBot.json');
  const capabilities = require('../src/locales/' + lng + '/capabilities.json');
  const i18n = createInstance();
  await i18n.init({ lng, resources: { [lng]:{ imBot, capabilities } } });
  const render = (Component, props) => renderToStaticMarkup(createElement(I18nextProvider, { i18n }, createElement(Component, props)));
  const editor = render(ResourceEditor, { draft:saved, active:true, kind:'connector' });
  assert.ok(editor.includes('type="checkbox" checked=""/><span><strong>测试 + /'));
  assert.match(editor, /type="radio"[^>]*checked=""\/><span><strong>sky1/);
  assert.ok(editor.includes(connectorSelector('测试 + /')) && !editor.includes(connectorSelector('sky1')));
  assert.ok(editor.includes('Failed fixture check') && editor.includes(capabilities.statuses.failed));
  assert.ok(editor.includes('missing-connector') && editor.includes(capabilities.picker.unbind));
  const skillEditor = render(ResourceEditor, { draft:{ ...saved, skillPackageBindings:[{ ...saved.skillPackageBindings[0], version:managed.version }] }, active:true, kind:'skill' });
  assert.ok(skillEditor.includes(imBot.workbench.packages.workflows.test.missing) && skillEditor.includes('b1t'));
  const summary = render(Summary, { profile:saved, resources });
  for (const name of ['missing-skill','steel-b1-e2e-test','测试 + /','missing-connector',imBot.workbench.packages.stale,capabilities.statuses.failed]) assert.ok(summary.includes(name), name);
  assert.ok(!summary.includes('unbound-skill') && !summary.includes('production2'));
}
console.log('Bilingual rendered profile resources and account summaries show selected, failed, missing, and review-required bindings');
