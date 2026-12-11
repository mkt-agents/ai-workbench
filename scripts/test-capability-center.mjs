import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { transformSync } from 'esbuild';
const require = createRequire(import.meta.url);
function load(path) {
  const { code }=transformSync(readFileSync(new URL(`../src/lib/capabilities/${path}.ts`,import.meta.url),'utf8'),{loader:'ts',format:'cjs'});
  const module={exports:{}};new Function('module','exports','require',code)(module,module.exports,require);return module.exports;
}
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

const nav=load('navigation');
assert.match(nav.canonicalCapabilityRoute('im-bots?tab=skills'),/^capability-center\?kind=skill/);
assert.match(nav.canonicalCapabilityRoute('/im-bots?view=mcp'),/^capability-center\?view=grants/);
assert.equal(nav.canonicalCapabilityRoute('reverse-docs?project=x&settings=engine'),'reverse-docs?project=x&settings=engine');
console.log('Capability navigation: legacy type aliases and consumer return query preserved');
