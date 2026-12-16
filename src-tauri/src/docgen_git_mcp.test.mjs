import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { fileURLToPath } from 'node:url';

const server = fileURLToPath(new URL('./docgen_git_mcp.mjs', import.meta.url));
function rpc(root, calls) {
  const input = calls.map(([name, args], id) => JSON.stringify({
    id, jsonrpc: '2.0', method: name ? 'tools/call' : 'tools/list', params: { name, arguments: args },
  })).join('\n') + '\n';
  const output = execFileSync(process.execPath, [server, root], { input, encoding: 'utf8', windowsHide: true });
  return output.trim().split('\n').map(line => JSON.parse(line)).sort((a, b) => a.id - b.id).map(r => r.result);
}

test('28 nested repos in a non-repo workspace, fixed SHA, large paged diff and path boundaries', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'docgen git '));
  try {
    const workspace = path.join(root, 'workspace');
    const cwd = path.join(workspace, 'services', '0');
    fs.mkdirSync(cwd, { recursive: true });
    const git = (...args) => execFileSync('git', ['-c', 'user.name=fixture', '-c', 'user.email=fixture@example.org',
      '-c', 'commit.gpgSign=false', '-c', 'core.autocrlf=false', ...args], { cwd, encoding: 'utf8', windowsHide: true }).trim();
    git('init', '-q');
    const file = path.join(cwd, 'file.txt');
    fs.writeFileSync(file, 'first\nsecond\n第三行\n');
    git('add', 'file.txt');
    git('commit', '-qm', 'initial');
    const rev = git('rev-parse', 'HEAD');
    fs.writeFileSync(file, ('new' + 'x'.repeat(240) + '\n').repeat(20000) + 'last\n');
    git('commit', '-qam', 'large');
    const range = rev + '..' + git('rev-parse', 'HEAD');
    fs.writeFileSync(file, 'uncommitted');
    for (let i = 1; i < 28; i++) fs.cpSync(cwd, path.join(workspace, 'services', String(i)), { recursive: true });
    const params = { rev, path: 'file.txt', start: 2, limit: 1 };
    const results = rpc(workspace, Array.from({ length: 28 }, (_, i) => ['git_file', { ...params, repo: 'services/' + i }]));
    assert.equal(results.length, 28);
    for (const result of results) assert.equal(result.content[0].text, '2: second\n… next start=3');
    const repo = 'services/0';
    const link = process.platform === 'win32' ? 'junction' : 'dir';
    fs.symlinkSync(root, path.join(workspace, 'escape'), link);
    fs.symlinkSync(root, path.join(cwd, 'escape'), link);
    const [list, first, last, ...denied] = rpc(workspace, [
      [], ['git_diff', { repo, range, limit: 5 }], ['git_diff', { repo, range, start: 20000 }],
      ['git_status', {}], ['git_status', { repo: '../outside' }], ['git_status', { repo: cwd }],
      ['git_file', { ...params, repo, rev: 'HEAD' }], ['git_file', { ...params, repo, path: '../file' }],
      ['git_file', { ...params, repo, path: 'escape/outside' }], ['git_status', { repo: 'escape/workspace/services/0' }],
      ['git_diff', { repo, range: '--output=outside' }],
    ]);
    assert.ok(list.tools.every(t => t.annotations.readOnlyHint && t.inputSchema.properties.repo));
    assert.match(first.content[0].text, /next start=6/);
    assert.match(last.content[0].text, /\+last/);
    for (const result of denied) assert.equal(result.isError, true);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});
