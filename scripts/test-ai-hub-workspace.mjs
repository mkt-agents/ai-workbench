import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { transformSync } from 'esbuild';

const require = createRequire(import.meta.url);
const root = new URL('../src/components/aiHub/', import.meta.url);
const mockStore = {};
const refs = [];
let refIndex = 0;
const hooks = {
  useCallback: (callback) => callback,
  useMemo: (callback) => callback(),
  useRef: (value) => refs[refIndex++] ??= { current: value },
  useState: (value) => [value, () => {}],
};

function load(url) {
  const module = { exports: {} };
  const { code } = transformSync(readFileSync(url, 'utf8'), { loader: 'ts', format: 'cjs' });
  new Function('module', 'exports', 'require', code)(module, module.exports, (name) => {
    if (name === 'react') return hooks;
    if (name === '../../core/store') return { useGlobalStore: (selector) => selector(mockStore) };
    if (name.startsWith('.')) return load(new URL(name + '.ts', url));
    return require(name);
  });
  return module.exports;
}

const { starterCards } = load(new URL('starterCards.ts', root));
assert.deepEqual(starterCards('git', 'code'), ['uncommitted', 'impact', 'commitMsg', 'error']);
assert.deepEqual(starterCards('git', 'work'), ['polish', 'summarize', 'tableAsk', 'translate']);
assert.deepEqual(starterCards('folder', 'code').slice(0, 2), ['projectOverview', 'organizeDocs']);
assert.deepEqual(starterCards('folder', 'work').slice(0, 2), ['organizeDocs', 'projectOverview']);
assert.deepEqual(starterCards('none', 'code'), ['summarize', 'polish', 'translate', 'error']);
assert.deepEqual(starterCards('git', 'work', 'doc'), ['polish', 'summarize', 'translate', 'organizeDocs']);
assert.deepEqual(starterCards('git', 'work', 'research'), starterCards('git', 'code', 'research'));
assert.ok(starterCards('git', 'work', 'research').includes('researchBrief'));
assert.deepEqual(starterCards('git', 'code', 'chat'), starterCards('none', 'code'));
assert.deepEqual(starterCards('none', 'work', 'data'), ['analyzeData']);
assert.deepEqual(starterCards('folder', 'code', 'ops'), ['opsCheck', 'error']);

const { agentTarget } = load(new URL('repoSelection.ts', root));
assert.equal(agentTarget(['ws:deleted'], [], 'D:/previous').root, '');
assert.equal(agentTarget([], [], 'D:/previous').root, 'D:/previous');

const { useAskContext } = load(new URL('useAskContext.ts', root));
const workspace = 'D:/workspace';
const repoA = workspace + '/a';
const repoB = workspace + '/b';
const unrelated = 'D:/unrelated';
const folder = repoA + '/docs';
const fingerprint = new Map([[repoA, 'a1'], [repoB, 'b1'], [folder, 'folder1']]);
const calls = [];
Object.assign(mockStore, {
  settings: { currentGitRepo: unrelated },
  recentProjects: [{ path: unrelated }],
  invokeGitIsRepo: async (path, rootOnly) => {
    assert.equal(rootOnly, true);
    calls.push(['git root', path]);
    return path === repoA || path === repoB;
  },
  invokeGitRepoSummary: async (path) => {
    calls.push(['summary', path]);
    return { isGit: true, name: path.split('/').at(-1), branch: 'main', dirtyCount: 1 };
  },
  invokeWorkspaceFingerprint: async (path) => {
    calls.push(['fingerprint', path]);
    if (fingerprint.get(path) === 'unreadable') throw new Error('Fingerprint failed');
    return { fingerprint: fingerprint.get(path) };
  },
  invokeGitLog: async (path) => {
    calls.push(['log', path]);
    return [['1234567', 'A local commit', 'today']];
  },
  invokeGitStatus: async (path) => {
    calls.push(['status', path]);
    return [{ group: 'unstaged', path: 'code.ts', workTreeStatus: 'M' }];
  },
  invokeGitDiff: async (path) => {
    calls.push(['diff', path]);
    return fingerprint.get(path);
  },
});

const chips = { workspace: true, git: true, dirty: true };
const render = (paths, activeRoot) => {
  refIndex = 0;
  return useAskContext(chips, paths, activeRoot);
};

const general = render([], '');
assert.equal((await general.getContext()).text, '');
assert.deepEqual((await general.collectDailyBrief()).repos, []);
assert.deepEqual(calls, []);

const one = render([repoA], repoA);
assert.deepEqual((await one.getContext()).summary.repos, ['a']);
assert.ok(calls.every(([, path]) => path === repoA));

calls.length = 0;
const plain = render([folder], folder);
assert.match((await plain.getContext()).text, /\/a\/docs/);
assert.ok(calls.every(([key, path]) => path === folder && ['fingerprint', 'git root'].includes(key)));

calls.length = 0;
const multi = render([repoA, repoB], workspace);
const initial = await multi.getContext();
assert.deepEqual(initial.summary.repos, ['a', 'b']);
assert.ok(calls.every(([, path]) => path === repoA || path === repoB));
calls.length = 0;
assert.deepEqual(await multi.getContext(), initial);
assert.deepEqual(calls, [['fingerprint', repoA], ['fingerprint', repoB]]);

fingerprint.set(repoB, 'b2');
const edited = await multi.getContext();
assert.match(edited.text, /b2/);
assert.notEqual(edited.text, initial.text);

fingerprint.set(repoB, 'unreadable');
calls.length = 0;
assert.match((await multi.getContext()).text, /unreadable/);
assert.ok(calls.some(([key, path]) => key === 'summary' && path === repoB));
calls.length = 0;
await multi.getContext();
assert.ok(calls.some(([key, path]) => key === 'summary' && path === repoB));

calls.length = 0;
assert.equal((await multi.getContext('chat')).text, '');
assert.deepEqual(calls, []);

for (const [method, missing, path] of [
  ['invokeGitLog', /Recent commits \(b\)/, repoB],
  ['invokeGitStatus', /\n +M code\.ts/, repoA],
  ['invokeGitDiff', /recovered-diff/, repoB],
]) {
  fingerprint.set(path, method === 'invokeGitDiff' ? 'recovered-diff' : method);
  const original = mockStore[method];
  let failed = false;
  mockStore[method] = async (repo, ...args) => {
    if (!failed && repo === path) {
      failed = true;
      throw new Error('Temporary Git failure');
    }
    return original(repo, ...args);
  };
  const context = render(path === repoA ? [repoA] : [repoB], path);
  assert.doesNotMatch((await context.getContext()).text, missing);
  const recovered = await context.getContext();
  assert.match(recovered.text, missing);
  calls.length = 0;
  assert.deepEqual(await context.getContext(), recovered);
  assert.deepEqual(calls, [['fingerprint', path]]);
  mockStore[method] = original;
}

console.log('AI Hub workspace: Git scope, fingerprint checks, recovery from failed status/diff/log, and starter cards passed.');
