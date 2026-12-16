// DSH 文档任务的宿主工具闸门；不加载项目脚本，不允许命令或权限提升。
import fs from 'node:fs';
import path from 'node:path';

export const name = 'ai-workbench-docgen-guard';
export const inject = ['tools'];

function realTarget(target) {
  let current = path.resolve(target);
  const rest = [];
  while (!fs.existsSync(current)) {
    const parent = path.dirname(current);
    if (parent === current) throw new Error('Unresolvable target');
    rest.unshift(path.basename(current));
    current = parent;
  }
  return path.join(fs.realpathSync(current), ...rest);
}

function within(root, target) {
  const rel = path.relative(root, target);
  return rel !== '' && rel !== '..' && !rel.startsWith(`..${path.sep}`) && !path.isAbsolute(rel);
}

function strictTarget(root, requested) {
  const parts = requested.replaceAll('\\', '/').split('/');
  let target = root;
  for (const part of parts) {
    const basename = part.split('.')[0].trimEnd();
    if (!part || part === '.' || part === '..' || part.toLowerCase() === '.git'
        || /[\x00-\x1f:\x7f<>"|?*]|[ .]$/.test(part)
        || /^(con|nul|prn|aux|conin\$|conout\$|(?:com|lpt)[1-9¹²³])$/i.test(basename)) {
      throw new Error('Invalid relative path');
    }
    target = path.join(target, part);
    const metadata = fs.lstatSync(target, { throwIfNoEntry: false });
    if (metadata?.isSymbolicLink() || (metadata && fs.realpathSync(target) !== target)) {
      throw new Error('Links are not document or evidence files');
    }
  }
  return target;
}

export function apply(ctx, config) {
  // Host-authorized fully qualified ACP names. Bare names and suffixes never identify a server.
  const mcpTools = new Set(config.mcpTools ?? []);
  const root = fs.realpathSync(config.workspace);
  const doc = config.evidenceDir === undefined ? realTarget(path.join(root, config.docDir)) : strictTarget(root, config.docDir);
  if (!within(root, doc)) throw new Error('Document directory must be inside isolated workspace');
  const evidence = config.evidenceDir === undefined ? undefined : strictTarget(root, config.evidenceDir);
  if (evidence && (!within(root, evidence) || evidence === doc || within(doc, evidence) || within(evidence, doc))) {
    throw new Error('Document and evidence directories must be disjoint, non-linked workspace paths');
  }
  ctx.tools.guard((execution) => {
    const args = execution.arguments ?? {};
    if (args.sandbox_permissions || args.sandbox_mode || args.sandboxMode) return 'Sandbox escalation is forbidden';
    if (!evidence && execution.name.startsWith('mcp__') && mcpTools.has(execution.name)) return;
    if (['read', 'glob', 'grep'].includes(execution.name)) {
      const requested = execution.name === 'read' ? args.file_path : (args.path ?? (evidence ? undefined : '.'));
      if (typeof requested !== 'string' || (evidence && !requested.trim())) return 'Missing read path';
      if (evidence && [execution.name === 'glob' ? args.pattern : undefined, args.include, args.glob].some(
        (pattern) => typeof pattern === 'string' && (path.isAbsolute(pattern) || /(^|[/\\])\.\.([/\\]|$)/.test(pattern)))) {
        return 'Search pattern must stay inside the specified directory';
      }
      try {
        const target = evidence ? strictTarget(root, requested) : realTarget(path.resolve(root, requested));
        if (target !== root && !within(root, target)) return 'Read must stay inside isolated workspace';
        const parts = path.relative(root, target).split(path.sep);
        if (parts.some((part) => part.toLowerCase() === '.git')) return 'Git metadata is not part of the document source';
        if (evidence && target !== doc && target !== evidence && !within(doc, target) && !within(evidence, target)) {
          return 'Read must stay inside the document or evidence directory';
        }
      } catch {
        return 'Cannot safely resolve read path';
      }
      return;
    }
    if (config.readonly || !['write', 'edit'].includes(execution.name)) {
      return 'Document task denies commands, deletion, delegation and all other side effects';
    }
    if (typeof args.file_path !== 'string' || !args.file_path.trim()) return 'Missing document file path';
    try {
      const target = evidence ? strictTarget(root, args.file_path) : realTarget(path.resolve(root, args.file_path));
      if (path.relative(root, target).split(path.sep).some((part) => part.toLowerCase() === '.git')) return 'Git metadata cannot be written';
      if (!within(doc, target)) return 'Write must stay inside the document directory';
      if (evidence && path.extname(target).toLowerCase() !== '.md') return 'Document updates must be Markdown files';
    } catch {
      return 'Cannot safely resolve document path';
    }
  });
  // 宿主在发送模型任务前核对这份回执；插件未加载时 fail-closed。
  if (config.readyFile) {
    fs.writeFileSync(config.readyFile, JSON.stringify({ workspace: config.workspace, docDir: config.docDir,
      readonly: config.readonly, mcpTools: config.mcpTools, evidenceDir: config.evidenceDir }));
  }
}
