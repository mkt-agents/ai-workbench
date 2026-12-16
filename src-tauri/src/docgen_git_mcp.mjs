// 内置只读 git MCP server（stdio，换行分隔 JSON-RPC 2.0）。
//
// 由宿主（AI Workbench）随 DSH 文档引擎的 ACP `session/new|resume` 的 mcpServers 下发，
// 让「逆向文档」任务自己查完整 diff / 历史 / blame，而不是由宿主把 git 输出拼进提示词。
//
// 所有仓库限定到工作区内，文件相对仓库，逐段拒绝链接与越界。
// git 直接执行，按行流式读取，达到页上限即停止。
import { createInterface } from 'node:readline';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const WORKSPACE = process.argv[2];
if (!WORKSPACE || !path.isAbsolute(WORKSPACE)) {
  process.stderr.write('docgen-git-mcp: missing workspace argument\n');
  process.exit(2);
}

const PROTOCOL_VERSION = '2024-11-05';
const OUTPUT_CAP = 30_000;
const ROOT = fs.realpathSync(WORKSPACE);
const GIT_TIMEOUT_MS = 30_000;

const RANGE_RE = /^[A-Za-z0-9_.~^@/-]+$/;
const LINES_RE = /^\d+(,\d+)?$/;

function textResult(text, isError = false) {
  return { content: [{ type: 'text', text }], ...(isError ? { isError: true } : {}) };
}

function strArg(args, key) {
  const v = args?.[key];
  return typeof v === 'string' ? v.trim() : '';
}

function rangeArg(args, key = 'range') {
  const raw = strArg(args, key);
  if (!raw) return '';
  if (raw.startsWith('-') || !RANGE_RE.test(raw)) {
    throw new Error(`invalid ${key}: 只允许提交/区间字符（不含空格与引号）`);
  }
  return raw;
}

function safePath(root, value) {
  if (typeof value !== 'string') throw new Error('Expected a relative path');
  if (!value || value === '.') return root;
  let current = root;
  for (const part of value.replaceAll('\\', '/').split('/')) {
    if (!part || /[\x00-\x1f:<>"|*?]|[ .]$/.test(part) || part.toLowerCase() === '.git') {
      throw new Error('Invalid relative path');
    }
    current = path.join(current, part);
    const meta = fs.lstatSync(current, { throwIfNoEntry: false });
    if (meta && (meta.isSymbolicLink() || path.relative(current, fs.realpathSync(current)))) {
      throw new Error('Links are not allowed');
    }
  }
  return current;
}

function repository(value) {
  const repo = safePath(ROOT, value);
  const metadata = path.join(repo, '.git');
  const stat = fs.lstatSync(metadata, { throwIfNoEntry: false });
  if (!stat || stat.isSymbolicLink()) throw new Error('Specify a workspace-relative repository root with repo');
  if (stat.isFile()) {
    const gitdir = fs.readFileSync(metadata, 'utf8').trim().match(/^gitdir: (.+)$/)?.[1];
    if (!gitdir) throw new Error('Invalid Git metadata');
    const rel = path.relative(ROOT, fs.realpathSync(path.resolve(repo, gitdir)));
    if (rel === '..' || rel.startsWith('..' + path.sep) || path.isAbsolute(rel)) throw new Error('Outside workspace');
  }
  return repo;
}

function intArg(args, key, fallback, min, max) {
  const v = args?.[key];
  let n = fallback;
  if (typeof v === 'number' && Number.isInteger(v)) n = v;
  else if (typeof v === 'string' && /^\d+$/.test(v.trim())) n = Number(v.trim());
  return Math.min(max, Math.max(min, n));
}

function runGit(cwd, argv, args, numbered) {
  const start = intArg(args, 'start', 1, 1, Number.MAX_SAFE_INTEGER);
  const limit = intArg(args, 'limit', 200, 1, 500);
  const env = { ...process.env, GIT_TERMINAL_PROMPT: '0', GIT_OPTIONAL_LOCKS: '0', GIT_NO_REPLACE_OBJECTS: '1' };
  for (const key of ['GIT_DIR', 'GIT_WORK_TREE', 'GIT_COMMON_DIR', 'GIT_INDEX_FILE', 'GIT_OBJECT_DIRECTORY']) delete env[key];
  return new Promise((resolve, reject) => {
    const child = spawn('git', ['--no-pager', '--literal-pathspecs', '-c', 'core.fsmonitor=false', ...argv],
      { cwd, env, windowsHide: true, timeout: GIT_TIMEOUT_MS, stdio: ['ignore', 'pipe', 'pipe'] });
    const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
    let text = '', err = '', line = 0, more = false;
    child.on('error', reject);
    child.stderr.on('data', (chunk) => { err = (err + chunk).slice(-1500); });
    lines.on('line', (value) => {
      if (more || ++line < start) return;
      const row = (numbered ? line + ': ' : '') + value + '\n';
      if (line - start >= limit || (text && text.length + row.length > OUTPUT_CAP)) {
        more = true;
        text += '… next start=' + line;
        child.kill();
      } else {
        text += row.length > OUTPUT_CAP ? row.slice(0, OUTPUT_CAP) + '…（超长行截断）\n' : row;
      }
    });
    child.on('close', (code) => {
      if (!more && code !== 0) reject(new Error('git_error: ' + (err.trim() || 'Git timed out')));
      else resolve(text);
    });
  });
}

const TOOLS = [
  {
    name: 'git_file',
    description: 'Read numbered source lines at an exact commit. Use next start for subsequent pages.',
    inputSchema: {
      type: 'object', properties: {
        rev: { type: 'string', description: 'Full commit SHA' },
        path: { type: 'string', description: 'Repository-relative file' },
      }, required: ['rev', 'path'],
    },
  },
  {
    name: 'git_log',
    description:
      'Read recent commit history: `git log --format="%h %ad %s" --date=short`. Optional range (e.g. "abc123..HEAD"), path filter and max count (default 20, up to 50).',
    inputSchema: {
      type: 'object',
      properties: {
        range: { type: 'string', description: 'Commit range, e.g. abc123..HEAD (optional)' },
        path: { type: 'string', description: 'Limit to this file or folder (optional, repo-relative)' },
        max: { type: 'number', description: 'Max commits (default 20, up to 50)' },
      },
    },
  },
  {
    name: 'git_diff',
    description:
      'Read the real diff (not a truncated excerpt): `git diff [-p|--stat] [range] -- path`. No range = working tree vs index. Use stat=true for per-file line counts.',
    inputSchema: {
      type: 'object',
      properties: {
        range: { type: 'string', description: 'Commit range, e.g. abc123..HEAD (optional)' },
        path: { type: 'string', description: 'Limit to this file or folder (optional)' },
        stat: { type: 'boolean', description: 'Return --stat summary instead of the full patch' },
      },
    },
  },
  {
    name: 'git_show',
    description: 'Show one commit with its patch: `git show --stat -p <rev>`.',
    inputSchema: {
      type: 'object',
      properties: { rev: { type: 'string', description: 'Commit hash or ref (must not start with -)' } },
      required: ['rev'],
    },
  },
  {
    name: 'git_blame',
    description: 'Blame one file, optionally a line range like "10,40".',
    inputSchema: {
      type: 'object',
      properties: {
        path: { type: 'string', description: 'File path (repo-relative)' },
        lines: { type: 'string', description: 'Line range "start,end" (optional)' },
      },
      required: ['path'],
    },
  },
  {
    name: 'git_status',
    description: 'Working tree status: `git status --porcelain=v1 -b`.',
    inputSchema: { type: 'object', properties: {} },
  },
  {
    name: 'git_names',
    description: 'Changed file names with status: `git diff --name-status [range]`.',
    inputSchema: {
      type: 'object',
      properties: { range: { type: 'string', description: 'Commit range, e.g. abc123..HEAD (optional)' } },
    },
  },
];

for (const tool of TOOLS) {
  tool.annotations = { readOnlyHint: true };
  Object.assign(tool.inputSchema.properties, {
    repo: { type: 'string', description: 'Workspace-relative repository root (default .)' },
    start: { type: 'integer', description: 'First output line, 1-based' },
    limit: { type: 'integer', description: 'Maximum lines, default 200, up to 500' },
  });
}

async function callTool(name, args) {
  const cwd = repository(args.repo ?? '.');
  const file = path.relative(cwd, safePath(cwd, args.path ?? '')).split(path.sep).join('/');
  const range = rangeArg(args);
  const suffix = [...(range ? [range] : []), '--', ...(file ? [file] : [])];
  const git = (...argv) => runGit(cwd, argv, args, name === 'git_file');
  const diff = ['--no-ext-diff', '--no-textconv'];
  switch (name) {
    case 'git_file': {
      const rev = rangeArg(args, 'rev');
      if (!file || !/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(rev)) throw new Error('Expected full SHA and file path');
      return git('cat-file', 'blob', rev + '^{commit}:' + file);
    }
    case 'git_log':
      return git('log', ...diff, '--format=%H %ad %s', '--date=short', '-n', String(intArg(args, 'max', 20, 1, 50)), ...suffix);
    case 'git_diff':
      return git('diff', ...diff, args.stat === true ? '--stat' : '-p', ...suffix);
    case 'git_show': {
      const rev = rangeArg(args, 'rev');
      if (!rev) throw new Error('缺少 rev');
      return git('show', ...diff, '--stat', '-p', rev, '--');
    }
    case 'git_blame': {
      if (!file) throw new Error('缺少 path');
      const lines = strArg(args, 'lines');
      if (lines && !LINES_RE.test(lines)) throw new Error('lines 必须是 "start,end" 形式');
      return git('blame', '--no-textconv', ...(lines ? ['-L', lines] : []), '--', file);
    }
    case 'git_status':
      return git('status', '--porcelain=v1', '-b');
    case 'git_names':
      return git('diff', ...diff, '--name-status', ...suffix);
    default:
      throw new Error('unknown tool: ' + name);
  }
}

function rpcResult(id, result) {
  return { jsonrpc: '2.0', id, result };
}

function rpcError(id, code, message) {
  return { jsonrpc: '2.0', id, error: { code, message } };
}

async function handleMessage(msg, write) {
  const { id, method, params } = msg || {};
  const isNotification = id === undefined || id === null;
  switch (method) {
    case 'initialize':
      write(rpcResult(id, {
        protocolVersion: PROTOCOL_VERSION,
        capabilities: { tools: {} },
        serverInfo: { name: 'docgen-git', version: '1.0.0' },
      }));
      return;
    case 'notifications/initialized':
    case 'notifications/cancelled':
      return;
    case 'ping':
      if (!isNotification) write(rpcResult(id, {}));
      return;
    case 'tools/list':
      write(rpcResult(id, { tools: TOOLS }));
      return;
    case 'tools/call': {
      const name = params?.name;
      if (!TOOLS.some((t) => t.name === name)) {
        write(rpcError(id, -32602, `unknown tool: ${name}`));
        return;
      }
      try {
        const text = await callTool(name, params.arguments || {});
        write(rpcResult(id, textResult(text || '（无输出）')));
      } catch (e) {
        const message = e instanceof Error ? e.message : String(e);
        write(rpcResult(id, textResult(message, true)));
      }
      return;
    }
    default:
      if (!isNotification) write(rpcError(id, -32601, `method not found: ${method}`));
  }
}

function main() {
  const rl = createInterface({ input: process.stdin });
  rl.on('line', (line) => {
    let msg;
    try {
      msg = JSON.parse(line);
    } catch {
      return; // 非 JSON 行直接丢（与宿主侧 mcp.rs 行为一致）
    }
    handleMessage(msg, (out) => {
      process.stdout.write(`${JSON.stringify(out)}\n`);
    }).catch((e) => {
      process.stderr.write(`docgen-git-mcp: ${e?.message || e}\n`);
    });
  });
  rl.on('close', () => {
    // 不用 process.exit：等 stdout 写完自然退出。
  });
}

main();
