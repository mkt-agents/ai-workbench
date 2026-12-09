import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { transformSync } from 'esbuild';

const require = createRequire(import.meta.url);
function loadSource(file) {
  const source = readFileSync(new URL(`../src/lib/${file}`, import.meta.url), 'utf8');
  const { code } = transformSync(source, { loader: 'ts', format: 'cjs', target: 'es2020' });
  const module = { exports: {} };
  new Function('module', 'exports', 'require', code)(module, module.exports, name => name.startsWith('./') ? loadSource(`${name.slice(2)}.ts`) : require(name));
  return module.exports;
}

const params = loadSource('snippets.ts');
assert.deepEqual(params.parseParamNames('', '项目 {{项目}} / {{ error }} / {{项目}} / {{source-path}}'), ['项目', 'error', 'source-path']);
assert.equal(params.fillParams('项目 {{项目}}：{{error}}', { 项目: '工作台', error: '  ' }), '项目 工作台：{{error}}');
assert.deepEqual(params.parseParamNames('["old"]', '现在 {{新参数}}'), ['新参数']);
assert.deepEqual(params.parseParamNames('error, project', '无占位符旧模板'), ['error', 'project']);
assert.deepEqual(params.missingParamNames(['项目', 'error'], { 项目: '工作台', error: '\n ' }), ['error']);
assert.equal(params.fillParams('{{toString}}', {}), '{{toString}}');
assert.deepEqual(params.missingParamNames(['toString'], {}), ['toString']);

const library = loadSource('promptLibrary.ts');
assert.equal(library.mergePromptTags('git, CODE, git', 'code'), 'git, CODE');
assert.equal(library.mergePromptTags('debug,prompt', 'code'), 'debug, prompt, code');
assert.equal(library.mergePromptTags('', 'general'), '');
assert.equal(library.mergePromptTags('功能重构', 'code'), '功能重构, code');
assert.equal(library.mergePromptTags('代码/开发', 'code'), '代码/开发');
assert.equal(library.mergePromptTags('agent系统提示', 'agent'), 'agent系统提示');
assert.equal(library.mergePromptTags('', 'toString'), 'toString');
assert.equal(library.mergePromptTags(library.mergePromptTags('debug', 'agent'), 'general'), 'debug, agent');
const make = (id, name, content, extra = {}) => ({ id, name, content, tags: '', params: '', scenario: 'general', useCount: 0, createdAt: '2026-01-01', updatedAt: '2026-01-01', ...extra });
const prompts = [make('body', '说明', 'git debug'), make('name', 'Git debug', '别的内容'), make('tag', '查询', '说明', { tags: 'git,debug', favorite: true })];
assert.deepEqual(library.filterPrompts(prompts, { query: 'git debug', tag: '', scope: 'all' }).map(p => p.id), ['name', 'tag', 'body']);
assert.deepEqual(library.filterPrompts(prompts, { query: '', tag: '', scope: 'favorites' }).map(p => p.id), ['tag']);
assert.deepEqual(library.filterPrompts(prompts, { query: '', tag: 'debug', scope: 'all' }).map(p => p.id), ['tag']);
const used = library.recordPromptUse(make('x', 'x', 'x'), '2026-12-09');
assert.equal(used.updatedAt, '2026-01-01');
assert.equal(used.lastUsedAt, '2026-12-09');
assert.equal(used.useCount, 1);
const plan = library.preparePromptImport(JSON.stringify({ kind: 'snippets', snippets: [
  { name: 'Git debug', content: '别的内容' },
  { name: 'Git debug', content: '改进后的内容' },
  { name: '新提示词', content: '正文 {{项目}}', favorite: true },
  { name: '新提示词', content: '正文 {{项目}}' },
  { name: '', content: '无标题' },
] }), prompts);
assert.equal(plan.duplicates, 2);
assert.equal(plan.conflicts.length, 1);
assert.equal(plan.invalid, 1);
assert.equal(plan.additions.length, 1);
assert.equal(plan.additions[0].params, '项目');
assert.equal(plan.additions[0].favorite, true);
assert.equal(library.resolvePromptImport(plan, 'rename', prompts).map(p => p.name).join('|'), '新提示词|Git debug (2)');
assert.equal(library.resolvePromptImport(plan, 'skip', prompts).length, 1);
assert.throws(() => library.preparePromptImport('null', []));
const legacyImport = library.preparePromptImport(JSON.stringify([{name:'旧代码模板',content:'代码正文',scenario:'code',tags:'git'}]), []);
assert.equal(legacyImport.additions[0].tags, 'git, code');
assert.equal(legacyImport.additions[0].scenario, 'general');
const normalizedExport = JSON.parse(library.exportPrompts([make('legacy','旧模板','正文',{tags:'debug',scenario:'agent'})], '0.2.52'));
assert.equal(normalizedExport.snippets[0].tags, 'debug, agent');
assert.equal(normalizedExport.snippets[0].scenario, 'general');
console.log('Prompt library: parameter, search, usage and import regression checks passed');
