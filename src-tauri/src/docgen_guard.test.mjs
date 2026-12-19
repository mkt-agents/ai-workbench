import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { apply } from './docgen_guard.mjs';

test('document guard allows only scoped writes and readonly review', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'docgen-guard-test-'));
  try {
    fs.mkdirSync(path.join(root, 'doc'));
    let guard;
    const ctx = { tools: { guard(fn) { guard = fn; } } };
    const readyFile = path.join(root, 'guard-ready.json');
    apply(ctx, { workspace: root, docDir: 'doc', readonly: false, readyFile });
    assert.deepEqual(JSON.parse(fs.readFileSync(readyFile, 'utf8')), { workspace: root, docDir: 'doc', readonly: false });
    const check = (name, args = {}) => guard({ name, arguments: args });
    assert.equal(check('write', { file_path: 'doc/new.md' }), undefined);
    assert.equal(check('edit', { file_path: path.join(root, 'doc', 'a.md') }), undefined);
    assert.ok(check('write', { file_path: 'src/code.rs' }));
    assert.ok(check('write', { file_path: 'doc/../../user.txt' }));
    assert.ok(check('write', { file_path: 'doc' }));
    assert.ok(check('write', { file_path: 'docs/a.md' }));
    assert.ok(check('write', { file_path: 'doc/.git/config' }));
    for (const name of ['bash', 'pwsh', 'apply_patch', 'subagent', 'unknown']) assert.ok(check(name));
    const git = ['git_log', 'git_diff', 'git_show', 'git_file', 'git_blame', 'git_status', 'git_names'];
    for (const name of git) assert.ok(check(`mcp__docgen-git__${name}`));
    const mcpTools = [...git.map((name) => `mcp__docgen-git__${name}`), 'mcp__docs__search', 'mcp__docgen_research__service_file'];
    apply(ctx, { workspace: root, docDir: 'doc', readonly: true, mcpTools });
    for (const name of git) {
      assert.ok(check(name));
      assert.ok(check(`mcp__other__${name}`));
      assert.equal(check(`mcp__docgen-git__${name}`), undefined);
    }
    assert.equal(check('mcp__docs__search'), undefined);
    assert.ok(check('mcp__docs__save'));
    assert.equal(check('mcp__docgen_research__service_file'), undefined);
    assert.ok(check('mcp__docgen_research__research_delegate'));
    assert.ok(check('mcp__docgen_research__research_findings'));
    assert.ok(check('mcp__docgen_research__document_write'));
    assert.ok(check('mcp__docgen_research__document_sync_portal'));
    assert.ok(check('git_push'));
    assert.ok(check('mcp__docgen-git__git_commit'));
    assert.ok(check('write', { file_path: 'doc/a.md', sandbox_permissions: 'require_escalated' }));
    apply(ctx, {
      workspace: root, docDir: 'doc', readonly: true,
      mcpTools: ['mcp__docgen_research__document_read', 'mcp__docgen_research__document_write', 'mcp__docgen_research__document_sync_portal'],
    });
    assert.equal(check('mcp__docgen_research__document_write', { path: 'doc/a.md' }), undefined);
    assert.equal(check('mcp__docgen_research__document_sync_portal', { path: 'doc/releases.md' }), undefined);
    assert.ok(check('mcp__docgen_research__document_write', { path: 'doc/a.md', sandbox_permissions: 'require_escalated' }));
    assert.ok(check('write', { file_path: 'doc/a.md' }));
    assert.ok(check('edit', { file_path: 'doc/a.md' }));
    assert.ok(check('bash'));
    assert.ok(check('git_push'));
    apply(ctx, { workspace: root, docDir: 'doc', readonly: true });
    assert.ok(check('write', { file_path: 'doc/a.md' }));
    assert.ok(check('edit', { file_path: 'doc/a.md' }));
    for (const name of ['read', 'grep', 'glob']) assert.equal(check(name, { file_path: 'doc/a.md' }), undefined);
    assert.ok(check('read', { file_path: '../outside.txt' }));
    assert.ok(check('grep', { path: '../' }));
    assert.ok(check('read', { file_path: '.git' }));
    assert.throws(() => apply(ctx, { workspace: root, docDir: '../escape', readonly: false }));
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('document guard rejects symlink or junction escape', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'docgen-link-test-'));
  const outside = fs.mkdtempSync(path.join(os.tmpdir(), 'docgen-outside-test-'));
  try {
    fs.mkdirSync(path.join(root, 'doc'));
    fs.symlinkSync(outside, path.join(root, 'doc', 'link'), process.platform === 'win32' ? 'junction' : 'dir');
    let guard;
    apply({ tools: { guard(fn) { guard = fn; } } }, { workspace: root, docDir: 'doc', readonly: false });
    assert.ok(guard({ name: 'write', arguments: { file_path: 'doc/link/user.txt' } }));
    assert.equal(fs.existsSync(path.join(outside, 'user.txt')), false);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
    fs.rmSync(outside, { recursive: true, force: true });
  }
});

test('fixed evidence guard restricts tools to documents and the assigned evidence', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'docgen-evidence-test-'));
  try {
    fs.mkdirSync(path.join(root, 'doc'));
    fs.mkdirSync(path.join(root, 'evidence'));
    fs.mkdirSync(path.join(root, 'source'));
    fs.symlinkSync(path.join(root, 'source'), path.join(root, 'doc', 'alias'), process.platform === 'win32' ? 'junction' : 'dir');
    let guard;
    const ctx = { tools: { guard(fn) { guard = fn; } } };
    const check = (name, args = {}) => guard({ name, arguments: args });
    apply(ctx, { workspace: root, docDir: 'doc', evidenceDir: 'evidence', readonly: false });
    assert.equal(check('read', { file_path: 'evidence/01.txt' }), undefined);
    assert.equal(check('read', { file_path: 'doc' }), undefined);
    assert.equal(check('glob', { path: 'doc', pattern: '**/*.md' }), undefined);
    assert.equal(check('write', { file_path: 'doc/new.md' }), undefined);
    assert.ok(check('glob', { pattern: '**/*.md' }));
    assert.ok(check('glob', { path: 'doc', pattern: '../source/*' }));
    assert.ok(check('grep', { path: 'doc', glob: '../source/*' }));
    assert.ok(check('read', { file_path: 'doc/alias/hidden.txt' }));
    assert.ok(check('read', { file_path: 'source/code.rs' }));
    assert.ok(check('read', { file_path: 'evidence/01.txt', sandbox_permissions: 'require_escalated' }));
    assert.ok(check('write', { file_path: 'evidence/01.txt' }));
    assert.ok(check('write', { file_path: 'doc/a.txt' }));
    assert.ok(check('write', { file_path: 'doc/NUL.md' }));
    assert.ok(check('mcp__docgen-git__git_show', { revision: 'HEAD' }));
    apply(ctx, { workspace: root, docDir: 'doc', evidenceDir: 'evidence', readonly: true });
    assert.ok(check('write', { file_path: 'doc/new.md' }));
    assert.throws(() => apply(ctx, { workspace: root, docDir: 'doc', evidenceDir: 'doc/alias', readonly: false }));
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});
