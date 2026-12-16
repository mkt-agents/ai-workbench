import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { transformSync } from 'esbuild';
const require = createRequire(import.meta.url);
const cache = new Map();
function load(file) {
  if (cache.has(file)) return cache.get(file);
  const module = {exports:{}};
  const {code}=transformSync(readFileSync(new URL(`../src/lib/${file}.ts`,import.meta.url),'utf8'),{loader:'ts',format:'cjs'});
  new Function('module','exports','require',code)(module,module.exports,name=>name.startsWith('.')?load(`im/${name.replace(/^\.\//,'')}`):require(name));
  cache.set(file,module.exports);return module.exports;
}
let models;
try { models=load('im/engineModels'); } catch(error) { assert.fail(`Engine model helpers missing: ${error.message}`); }
const model='["sub2","gpt-6.1-sol"]';
assert.equal(models.friendlyDshModel(model),'gpt-6.1-sol · sub2');
assert.equal(models.friendlyDshModel('opaque/model'),'opaque/model');
const catalog={current:model,groups:[{group:'sub2',name:'Provider',options:[{value:model,name:'GPT-6.1 Sol',description:null}]}],effort:{current:'high',options:[{value:'high',name:'High'}]}};
assert.equal(models.dshModelName(model,catalog),'GPT-6.1 Sol');
assert.equal(models.dshModelName(model,null),'gpt-6.1-sol · sub2');
assert.equal(models.selectedDshModel(catalog,''),model);
assert.equal(models.selectedDshModel({...catalog,current:'removed'},''),model,'automatic routing agrees with runtime available-model fallback');
assert.equal(models.selectedDshModel(catalog,'missing'),'missing');
assert.equal(models.dshModelAvailable(catalog,'missing'),false);
assert.equal(models.dshModelAvailable(catalog,''),true);
assert.equal(models.resolveCatalogModel(catalog,'["sub2api","gpt-6.1-sol"]'),model,'unique provider alias remaps like runtime');
assert.equal(models.dshModelAvailable(catalog,'["sub2api","gpt-6.1-sol"]'),true);
const ambiguous={current:model,groups:[
  {group:'sub2',name:'sub2api-上海',options:[{value:model,name:'GPT-6.1 Sol',description:null}]},
  {group:'openrouter',name:'OpenRouter',options:[{value:'["openrouter","gpt-6.1-sol"]',name:'openrouter',description:null}]},
]};
assert.equal(models.resolveCatalogModel(ambiguous,'["unknown-route","gpt-6.1-sol"]'),null,'ambiguous model id stays unavailable');
assert.equal(models.dshModelAvailable(ambiguous,'["unknown-route","gpt-6.1-sol"]'),false);
assert.equal(models.resolveCatalogModel(ambiguous,'["sub2api","gpt-6.1-sol"]'),model,'provider affinity still unique');
const capabilities={model,status:'supported',effort:{current:'high',options:[{value:'high',name:'High'},{value:'low',name:'Low'}]},checkedAt:'2026-12-11T10:00:00Z'};
assert.deepEqual(models.dshEffortOptions(model,capabilities).map(x=>x.value),['high','low']);
assert.deepEqual(models.dshEffortOptions('different',capabilities),[],'cannot reuse one model capability for another');
assert.deepEqual(models.dshEffortOptions(model,null),[],'unknown capability never manufactures max/high options');
assert.equal(models.dshEffortValid(model,'max',capabilities),false);
assert.equal(models.dshEffortValid(model,'',capabilities),true);
assert.equal(models.dshEffortValid(model,'high',{...capabilities,effort:null}),false);
assert.equal(models.dshEffortValid(model,'high',null),true,'unverified saved value is retained, with an explicit UI warning');
console.log('IM engines: friendly model names, explicit missing routes, model-scoped effort capabilities and no invented options passed');
