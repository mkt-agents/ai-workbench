import { useState } from "react";
import { useTranslation } from "react-i18next";
import { BookOpen, Copy, Download, Pencil, Plus, RefreshCw, Search, Trash2, Upload } from "lucide-react";
import { useGlobalStore } from "../../core/store";
import { imApi } from "../../lib/im/api";
import { mergeSkillCatalog } from "../../lib/im/migration";
import type { ImSkill, ImWorkspace } from "../../lib/im/types";
import { useConfirm } from "../ConfirmModal";
import Select from "../Select";
import ImField from "./ImField";
import ImModal from "./ImModal";

export default function ImSkills({ workspace, save, disabled }: { workspace: ImWorkspace; save: (workspace: ImWorkspace) => Promise<void>; disabled: boolean }) {
  const { t } = useTranslation("imBot");
  const confirm = useConfirm();
  const pickFile = useGlobalStore(state => state.invokePickTextFile);
  const readFile = useGlobalStore(state => state.invokeReadTextFile);
  const saveFile = useGlobalStore(state => state.invokeSaveTextFile);
  const [editing, setEditing] = useState<ImSkill | null>(null);
  const [search, setSearch] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [workspacePath, setWorkspacePath] = useState("");
  const run = async (action: () => Promise<unknown>) => { setBusy(true); setError(""); try { await action(); } catch (cause) { setError(String(cause)); } finally { setBusy(false); } };
  const create = () => setEditing({ name: "", description: "", body: "", source: "custom", enabled: true });
  const copyAsCustom = (skill: ImSkill) => {
    const base = `${skill.name.slice(0, 65)}-custom`;
    let name = base;
    for (let suffix = 2; workspace.skills.some(item => item.name === name); suffix += 1) name = `${base}-${suffix}`;
    setEditing({ ...skill, name, source: "custom", path: undefined, enabled: true });
  };
  const importSkill = () => run(async () => {
    const path = await pickFile(t("skills.import")); if (!path) return;
    const content = await readFile(path);
    const frontmatter = /^---\r?\n([\s\S]*?)\r?\n---\r?\n/.exec(content);
    const field = (key: string) => {
      const raw = frontmatter?.[1].split(/\r?\n/).find(line => line.startsWith(`${key}:`))?.slice(key.length + 1).trim() || "";
      try { if (raw.startsWith('"')) return String(JSON.parse(raw)); } catch { /* Ordinary YAML scalars are retained below. */ }
      return raw.replace(/^['"]|['"]$/g, "");
    };
    const allowedTools = field("allowed-tools").replace(/^\[|\]$/g, "").split(/[,\s]+/).map(tool => tool.replace(/^['"]|['"]$/g, "")).filter(Boolean);
    setEditing({ name: field("name"), description: field("description"), body: frontmatter ? content.slice(frontmatter[0].length) : content, source: "custom", enabled: true, allowedTools });
  });
  const exportSkill = (skill: ImSkill) => run(() => saveFile(`---\nname: ${JSON.stringify(skill.name)}\ndescription: ${JSON.stringify(skill.description)}\n${skill.allowedTools?.length ? `allowed-tools: ${skill.allowedTools.join(", ")}\n` : ""}---\n\n${skill.body}`, "SKILL.md", t("skills.export")));
  const submit = (skill: ImSkill) => run(async () => {
    if (skill.source === "project" || skill.source === "global") {
      await imApi.saveSkill(skill);
      const latest = await imApi.load();
      if (!latest) throw new Error(t("loadFailed"));
      const normalize = (path: string) => path.replace(/\\/g, "/").replace(/\/$/, "").toLowerCase();
      const scope = skill.source === "project" ? latest.profiles.map(profile => profile.config.repoPath).find(path => path && skill.path && normalize(skill.path).startsWith(`${normalize(path)}/.ai-workbench/skills/`)) || workspacePath : undefined;
      const catalog = await imApi.skills(scope || undefined);
      await save({ ...latest, skills: mergeSkillCatalog(latest.skills, catalog) });
      setEditing(null); return;
    }
    if (workspace.skills.some(item => item.name === skill.name && item.source !== "custom")) throw new Error(t("skills.protectedName"));
    if (workspace.skills.some(item => item.name === skill.name) && !await confirm({ title: t("skills.replaceTitle"), message: t("skills.replaceConfirm", { name: skill.name }), icon: "warning" })) return;
    const next = workspace.skills.some(item => item.name === skill.name) ? workspace.skills.map(item => item.name === skill.name ? skill : item) : [...workspace.skills, skill];
    await save({ ...workspace, skills: next }); setEditing(null);
  });
  const remove = async (skill: ImSkill) => {
    if (!await confirm({ title: t("skills.removeTitle"), message: t("skills.removeConfirm", { name: skill.name }), icon: "danger" })) return;
    await run(() => save({ ...workspace, skills: workspace.skills.filter(item => item.name !== skill.name), profiles: workspace.profiles.map(profile => profile.skillNames.includes(skill.name) ? { ...profile, revision: profile.revision + 1, skillNames: profile.skillNames.filter(name => name !== skill.name) } : profile) }));
  };
  const filtered = workspace.skills.filter(skill => `${skill.name} ${skill.description}`.toLowerCase().includes(search.toLowerCase()));
  return <>
    <div className="im-section-head"><div><h2>{t("tabs.skills")}</h2><p>{t("skills.description")}</p></div><div className="im-actions"><button className="btn btn-secondary" disabled={disabled || busy} onClick={() => void importSkill()}><Upload size={13} />{t("skills.import")}</button><button className="btn btn-primary" disabled={disabled || busy} onClick={create}><Plus size={14} />{t("skills.add")}</button></div></div>
    <div className="im-toolbar"><label className="im-search"><Search size={14} /><input value={search} aria-label={t("skills.search")} placeholder={t("skills.search")} onChange={event => setSearch(event.target.value)} /></label><Select aria-label={t("skills.discoveryScope")} value={workspacePath} onValueChange={setWorkspacePath}><option value="">{t("skills.globalScope")}</option>{[...new Set(workspace.profiles.map(profile => profile.config.repoPath).filter((path): path is string => Boolean(path)))].map(path => <option value={path} key={path}>{path}</option>)}</Select><button className="btn btn-secondary btn-small" disabled={busy || disabled} onClick={() => void run(async () => { const skills = await imApi.skills(workspacePath || undefined); await save({ ...workspace, skills: mergeSkillCatalog(workspace.skills, skills) }); })}><RefreshCw size={13} />{t("skills.discover")}</button></div>
    {error && !editing ? <div className="im-alert" role="alert">{error}</div> : null}
    {!filtered.length ? <div className="im-empty"><BookOpen size={34} /><h3>{t(workspace.skills.length ? "noMatches" : "skills.empty")}</h3><p>{t("skills.emptyHint")}</p></div> : <div className="im-resource-list">{filtered.map(skill => <article className="im-resource-card" key={`${skill.source}-${skill.name}`}><div className="im-resource-icon"><BookOpen size={18} /></div><div className="im-resource-main"><h3>{skill.name}<span className="im-subtle-badge">{t(`skillSources.${skill.source}`)}</span></h3><p>{skill.description}</p>{skill.path ? <p className="im-path" title={skill.path}>{skill.path}</p> : null}</div><div className="im-actions"><label className="toggle" title={t("enabled")}><input type="checkbox" checked={skill.enabled} aria-label={`${t("enabled")} ${skill.name}`} disabled={busy || disabled} onChange={event => { const enabled = event.target.checked; void run(() => save({ ...workspace, skills: workspace.skills.map(item => item.name === skill.name ? { ...item, enabled } : item) })); }} /><span className="toggle-slider" /></label><button className="btn btn-ghost btn-small" title={t("edit")} aria-label={`${t("edit")} ${skill.name}`} disabled={busy || disabled} onClick={() => setEditing(skill)}><Pencil size={13} /></button>{skill.source === "builtin" ? <button className="btn btn-ghost btn-small" title={t("skills.copyAsCustom")} aria-label={`${t("skills.copyAsCustom")} ${skill.name}`} disabled={busy || disabled} onClick={() => copyAsCustom(skill)}><Copy size={13} /></button> : null}<button className="btn btn-ghost btn-small" title={t("skills.export")} aria-label={`${t("skills.export")} ${skill.name}`} disabled={busy} onClick={() => void exportSkill(skill)}><Download size={13} /></button><button className="btn btn-ghost btn-small im-danger" title={t("remove")} aria-label={`${t("remove")} ${skill.name}`} disabled={busy || disabled || skill.source !== "custom"} onClick={() => void remove(skill)}><Trash2 size={13} /></button></div></article>)}</div>}
    {editing ? <SkillEditor key={`${editing.source}-${editing.name}`} skill={editing} existing={workspace.skills.some(item => item.name === editing.name && item.source === editing.source && item.path === editing.path)} busy={busy} error={error} onClose={() => setEditing(null)} onSave={submit} /> : null}
  </>;
}

function SkillEditor({ skill, existing, onClose, onSave, busy, error }: { skill: ImSkill; existing: boolean; onClose: () => void; onSave: (skill: ImSkill) => Promise<void>; busy: boolean; error: string }) {
  const { t } = useTranslation("imBot");
  const [draft, setDraft] = useState(() => structuredClone(skill));
  const readonly = skill.source === "builtin";
  return <ImModal title={t(skill.name ? "skills.editTitle" : "skills.add")} onClose={onClose} onSave={readonly ? undefined : () => void onSave({ ...draft, name: draft.name.trim() })} busy={busy} canSave={/^[\w.-]{1,80}$/.test(draft.name.trim()) && ![".", ".."].includes(draft.name.trim()) && !!draft.body.trim()}>
    <div className="im-form-grid"><ImField label={t("skills.name")} hint={t("skills.nameHint")}><input className="input-field im-mono" value={draft.name} disabled={existing || readonly} onChange={event => setDraft(current => ({ ...current, name: event.target.value }))} /></ImField><ImField label={t("skills.summary")}><input className="input-field" readOnly={readonly} value={draft.description} onChange={event => setDraft(current => ({ ...current, description: event.target.value }))} /></ImField><ImField wide label={t("skills.body")} hint={readonly ? t("skills.readonlyHint") : skill.source === "project" || skill.source === "global" ? t("skills.fileEditHint") : t("skills.bodyHint")}><textarea className="input-field im-skill-body im-mono" readOnly={readonly} value={draft.body} onChange={event => setDraft(current => ({ ...current, body: event.target.value }))} rows={15} /></ImField></div>
    {error ? <div className="im-alert" role="alert">{error}</div> : null}
  </ImModal>;
}

