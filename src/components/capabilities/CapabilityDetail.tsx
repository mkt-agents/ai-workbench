import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { BookOpen, Cable, Check, CheckCircle2, Copy, Download, ExternalLink, Plug, RefreshCw, RotateCcw, Save, ShieldCheck, Trash2, Upload } from "lucide-react";
import { useGlobalStore } from "../../core/store";
import type { McpServer } from "../../core/types";
import type { CapabilityKind, CapabilityResourceSummary, CapabilitySnapshot } from "../../lib/capabilities/types";
import type { NewWorkflowConnectorKind } from "../../lib/capabilities/navigation";
import type { ImConnector, ImSkill } from "../../lib/im/types";
import { useConfirm } from "../ConfirmModal";
import Select from "../Select";
import CapabilityConnectorEditor from "./CapabilityConnectorEditor";
import CapabilityMcpEditor from "./CapabilityMcpEditor";
import CapabilityMcpTools from "./CapabilityMcpTools";
import CapabilitySkillEditor from "./CapabilitySkillEditor";
import { CapabilityFormatError, formatSkillMarkdown, parseMcpServersJson, parseSkillMarkdown, uniqueSkillName, type ImportedMcpServer } from "./editorFormats";

type ResourceEntity = ImSkill | ImConnector | McpServer;
export interface CapabilityDetailProps {
  resource: CapabilityResourceSummary | null;
  snapshot: CapabilitySnapshot;
  draftKind?: CapabilityKind | null;
  initialConnectorKind?: NewWorkflowConnectorKind;
  initialImport?: "skill" | "mcp" | null;
  busy?: boolean;
  onSave: (resource: ResourceEntity) => Promise<boolean>;
  onDelete: () => Promise<void>;
  onCheck: () => Promise<void>;
  onRefresh: () => Promise<void>;
  onNavigate: (route: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
}

const entityOf = (resource: CapabilityResourceSummary | null): ResourceEntity | undefined => resource?.skill || resource?.connector || resource?.mcp;
function parseB1Url(input: string | undefined, allowRemoteHttp = false) {
  try {
    const url = new URL(input?.trim() || "");
    const loopback = /^127(?:\.\d{1,3}){3}$|^\[::ffff:7f[\da-f]{2}:[\da-f]{1,4}\]$/i.test(url.hostname)
      || ["[::1]", "localhost", "localhost."].includes(url.hostname);
    if (!url.hostname || url.username || url.password || url.hash || url.search) return null;
    if (url.protocol !== "https:" && !(url.protocol === "http:" && (loopback || allowRemoteHttp))) return null;
    return { url, loopback };
  } catch { return null; }
}

function parseAssistantOrigin(input: string | undefined) {
  const raw = input?.trim() || "";
  const address = raw.includes("://") ? raw : `https://${raw}`;
  if (!/^https?:\/\/[^/?#@\\\s]+\/?$/i.test(address)) return null;
  const assistant = parseB1Url(address, true);
  return assistant?.url.pathname === "/" ? assistant : null;
}

function validateB1Upload(config: ImConnector["config"]) {
  const address = config.uploadAddr?.trim() || "";
  const credential = config.uploadHeader?.trim() || "";
  const tenant = config.uploadTenant?.trim() || "";
  if (!address) return credential || tenant ? "b1.upload.clearFields" : "";
  const endpoint = parseB1Url(address);
  if (!endpoint || !/^https?:\/\/[^/?#\\\s]+\/?$/i.test(address)) return "b1.upload.invalidAddress";
  if (!endpoint.loopback && !credential) return "b1.upload.requiredHeader";
  if (endpoint.url.protocol === "http:" && credential) return "b1.upload.insecureHeader";
  if (credential && !credential.startsWith("enc:v1:") && !/^(?:Bearer )?[\x21-\x7e]+$/.test(credential)) return "b1.upload.invalidHeader";
  if (tenant && !/^[A-Za-z0-9_-]{1,64}$/.test(tenant)) return "b1.upload.invalidTenant";
  return "";
}

function b1EvidenceUrls(config: ImConnector["config"], production: boolean) {
  const mode = config.evidenceMode || "auto";
  const shared = parseB1Url(config.evidenceUrl);
  if (mode === "external") return { primary: shared, secondary: shared, configured: Boolean(shared) };
  if (mode === "local") {
    const primary = parseB1Url(config[production ? "productionEvidenceUrl" : "preflightUrl"]);
    const secondary = parseB1Url(config[production ? "verificationUrl" : "taskUrl"]);
    return { primary, secondary, configured: Boolean(primary && secondary) };
  }
  // Automatic mode mirrors the host: a shared endpoint wins, otherwise both
  // environment-specific endpoints must be present.
  if (shared) return { primary: shared, secondary: shared, configured: true };
  const primary = parseB1Url(config[production ? "productionEvidenceUrl" : "preflightUrl"]);
  const secondary = parseB1Url(config[production ? "verificationUrl" : "taskUrl"]);
  return { primary, secondary, configured: Boolean(primary && secondary) };
}
function newEntity(kind: CapabilityKind, connectorKind: NewWorkflowConnectorKind = "skywalking"): ResourceEntity {
  if (kind === "skill") return { name: "", description: "", body: "", source: "custom", enabled: true } satisfies ImSkill;
  if (kind === "connector") return { id: crypto.randomUUID(), name: "", kind: connectorKind, config: connectorKind === "skywalking" ? { env: "test" } : {} } satisfies ImConnector;
  const now = new Date().toISOString();
  return { id: crypto.randomUUID(), name: "", command: "", args: "", enabled: false, createdAt: now, updatedAt: now } satisfies McpServer;
}

export default function CapabilityDetail(props: CapabilityDetailProps) {
  const { t } = useTranslation("capabilities");
  const kind = props.resource?.kind || props.draftKind;
  if (!kind) return <section className="cap-detail cap-detail-empty"><BookOpen size={30} /><h3>{t("detail.emptyTitle")}</h3><p>{t("detail.emptyHint")}</p></section>;
  // The shell guards changing this identity while a draft is dirty.
  return <DetailSession key={props.resource?.key || `new:${props.draftKind}:${props.initialImport || ""}`} {...props} kind={kind} />;
}

function DetailSession({ resource, snapshot, kind, initialConnectorKind, initialImport, busy = false, onSave, onDelete, onCheck, onRefresh, onNavigate, onDirtyChange }: CapabilityDetailProps & { kind: CapabilityKind }) {
  const { t, i18n } = useTranslation("capabilities");
  const confirm = useConfirm();
  const [draft, setDraft] = useState<ResourceEntity>(() => structuredClone(entityOf(resource) || newEntity(kind, initialConnectorKind)));
  const [baseline, setBaseline] = useState(() => JSON.stringify(draft));
  const [creating, setCreating] = useState(!resource);
  const [tab, setTab] = useState<"config" | "capabilities" | "usages">("config");
  const [localBusy, setLocalBusy] = useState(false);
  const [error, setError] = useState("");
  const [importedServers, setImportedServers] = useState<ImportedMcpServer[]>([]);
  const [importedName, setImportedName] = useState("");
  const [pendingSecret, setPendingSecret] = useState(false);
  const [pendingSecondarySecret, setPendingSecondarySecret] = useState(false);
  const [editorRevision, setEditorRevision] = useState(0);
  const serializedDraft = JSON.stringify(draft);
  const dirty = baseline !== serializedDraft || pendingSecret || pendingSecondarySecret;
  const disabled = busy || localBusy;
  const initialImportDone = useRef(false);
  const onDirtyRef = useRef(onDirtyChange);
  onDirtyRef.current = onDirtyChange;
  useEffect(() => { onDirtyRef.current?.(dirty); }, [dirty]);
  useEffect(() => () => { onDirtyRef.current?.(false); }, []);
  const savedEntity = entityOf(resource);
  const savedSerialized = JSON.stringify(savedEntity);
  useEffect(() => {
    if (!dirty && savedEntity && !creating) { setDraft(structuredClone(savedEntity)); setBaseline(savedSerialized); }
  }, [savedSerialized, dirty, creating]); // Preserve drafts when a check or another window refreshes the snapshot.

  const run = async (action: () => Promise<unknown>) => {
    setLocalBusy(true); setError("");
    try { await action(); }
    catch (cause) { setError(cause instanceof CapabilityFormatError ? t(`detail.importErrors.${cause.code}`) : String(cause)); }
    finally { setLocalBusy(false); }
  };
  const replaceDraft = async (replacement: () => Promise<void>) => {
    if (dirty && !await confirm({ title: t("detail.discardTitle"), message: t("detail.discardConfirm"), icon: "warning", confirmText: t("detail.discard") })) return;
    await replacement();
  };
  const importFile = (type: "skill" | "mcp", ask = true) => run(async () => {
    const perform = async () => {
      const store = useGlobalStore.getState();
      const path = await store.invokePickTextFile(t(type === "skill" ? "detail.skill.import" : "detail.mcp.import"));
      if (!path) return;
      const text = await store.invokeReadTextFile(path);
      if (type === "skill") { setDraft(parseSkillMarkdown(text)); setCreating(true); }
      else {
        const servers = parseMcpServersJson(text);
        setImportedServers(servers); setImportedName(servers[0].name);
        setDraft({ ...newEntity("mcp"), ...servers[0] } as McpServer); setCreating(true);
      }
      setTab("config");
    };
    if (ask) await replaceDraft(perform); else await perform();
  });
  useEffect(() => {
    if (initialImport && !initialImportDone.current) { initialImportDone.current = true; void importFile(initialImport, false); }
  }, [initialImport]);

  const skill = kind === "skill" ? draft as ImSkill : null;
  const connector = kind === "connector" ? draft as ImConnector : null;
  const mcp = kind === "mcp" ? draft as McpServer : null;
  let validation = "";
  if (pendingSecret || pendingSecondarySecret) validation = t("detail.secret.pending");
  else if (!draft.name.trim()) validation = t("detail.validation.name");
  else if (skill) {
    if (!/^[\w.-]{1,80}$/.test(skill.name.trim()) || [".", ".."].includes(skill.name.trim())) validation = t("detail.validation.skillName");
    else if (!skill.body.trim()) validation = t("detail.validation.body");
    else if (creating && [...snapshot.skills, ...snapshot.workspace.skills].some(item => item.name === skill.name.trim())) validation = t("detail.validation.duplicateSkill");
  } else if (connector) {
    const config = connector.config;
    if (connector.kind === "b1-production") {
      const report = parseB1Url(config.addr);
      const evidence = b1EvidenceUrls(config, true);
      const reportPaths = ["/nlp/B1/steel/callback", "/pmys.saas.report.service/nlp/B1/steel/callback"];
      if (!report || report.loopback || !reportPaths.includes(report.url.pathname)) validation = t("b1.invalidReport");
      else if ((config.evidenceUrl || config.productionEvidenceUrl || config.verificationUrl) && (!evidence.configured || evidence.primary?.loopback || evidence.secondary?.loopback)) validation = t("b1.invalidEvidence");
    } else if (connector.kind === "b1-test") {
      const assistant = parseAssistantOrigin(config.addr);
      const evidence = b1EvidenceUrls(config, false);
      const host = config.resourceHost?.trim() || "";
      if (!assistant) validation = t("b1.invalidTest");
      else if ((config.evidenceUrl || config.preflightUrl || config.taskUrl) && (!evidence.configured || (!assistant.loopback && (evidence.primary?.loopback || evidence.secondary?.loopback || evidence.primary?.url.protocol !== "https:" || evidence.secondary?.url.protocol !== "https:")))) validation = assistant.loopback ? t("b1.invalidEvidence") : t("b1.invalidRemoteEvidence");
      else if (host && (host.length > 253 || !/^[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$/i.test(host) || !/[a-z]/i.test(host) || /^localhost$/i.test(host))) validation = t("b1.invalidResourceHost");
      else {
        const uploadError = validateB1Upload(config);
        if (uploadError) validation = t(uploadError);
      }
    } else if (connector.kind === "skywalking" && !connector.config.addr?.trim()) validation = t("detail.validation.address");
    else if (connector.kind === "wecom-business" && !connector.config.corpId?.trim()) validation = t("detail.validation.corpId");
    // Explicitly clearing a credential is valid, leaving the resource incomplete until a replacement is saved.
    else if (connector.config.timezoneOffsetMinutes !== undefined && (!Number.isInteger(connector.config.timezoneOffsetMinutes) || connector.config.timezoneOffsetMinutes < -720 || connector.config.timezoneOffsetMinutes > 840)) validation = t("detail.validation.timezone");
  } else if (mcp) {
    if (!/^[A-Za-z0-9_]+$/.test(mcp.name.trim())) validation = t("detail.validation.mcpName");
    else if (!mcp.command.trim()) validation = t("detail.validation.command");
    else if ([mcp.name, mcp.command, mcp.args].some(value => value.length > 32_000 || /[\r\n\0]/.test(value))) validation = t("detail.validation.mcpFields");
    else {
      const toolPrefix = (name: string) => name.toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_+|_+$/g, "");
      if (!toolPrefix(mcp.name)) validation = t("detail.validation.mcpName");
      else if (snapshot.mcpServers.some(server => server.id !== mcp.id && toolPrefix(server.name) === toolPrefix(mcp.name))) validation = t("detail.validation.duplicateMcp");
    }
  }
  const submit = () => run(async () => {
    const next = { ...draft, name: draft.name.trim(), ...(mcp ? { command: mcp.command.trim() } : {}) };
    if (connector?.kind === "b1-test" || connector?.kind === "b1-production") {
      const config = connector.config;
      const trimOptional = (value: string | undefined) => value?.trim() || undefined;
      Object.assign(next, {
        config: {
          ...config,
          addr: trimOptional(config.addr),
          evidenceUrl: trimOptional(config.evidenceUrl),
          recognizePath: trimOptional(config.recognizePath),
          preflightUrl: trimOptional(config.preflightUrl),
          taskUrl: trimOptional(config.taskUrl),
          productionEvidenceUrl: trimOptional(config.productionEvidenceUrl),
          verificationUrl: trimOptional(config.verificationUrl),
          resourceHost: trimOptional(config.resourceHost),
          operators: [...new Set(config.operators?.map(value => value.trim()).filter(Boolean))],
          ...(connector.kind === "b1-test" ? { uploadAddr: trimOptional(config.uploadAddr), uploadTenant: trimOptional(config.uploadTenant) } : {}),
        },
      });
    }
    if (await onSave(next)) { setDraft(next); setBaseline(JSON.stringify(next)); setCreating(false); setImportedServers([]); }
  });
  const copySkill = () => void run(() => replaceDraft(async () => {
    if (!skill) return;
    setDraft({ ...skill, name: uniqueSkillName(skill.name, [...snapshot.skills, ...snapshot.workspace.skills].map(item => item.name)), source: "custom", path: undefined, enabled: true });
    setCreating(true); setTab("config");
  }));
  const exportSkill = () => { if (skill) void run(() => useGlobalStore.getState().invokeSaveTextFile(formatSkillMarkdown(skill), "SKILL.md", t("detail.skill.export"))); };
  const check = !creating ? resource?.check : undefined;
  const usages = !creating ? resource?.usage || [] : [];
  const tools = skill ? (skill.allowedTools || []).map(name => ({ name, description: "" })) : connector ? connector.kind === "skywalking"
    ? [{ name: "skywalking_query", description: t("detail.tools.skywalking") }]
    : connector.kind === "wecom-business" ? ["wecom_doc_list", "wecom_doc_read", "wecom_doc_create", "wecom_calendar_list", "wecom_calendar_create", "wecom_sheet_list", "wecom_sheet_create", "wecom_sheet_add_row"].map(name => ({ name, description: "" })) : []
    : [];
  const checkTime = check ? new Date(check.checkedAt).toLocaleString(i18n.language) : "";
  const checkConfiguration = async () => {
    await onCheck();
    if (mcp) setTab("capabilities");
  };
  const Icon = kind === "skill" ? BookOpen : kind === "connector" ? Cable : Plug;
  const status = resource?.status;
  const resetDraft = () => void run(() => replaceDraft(async () => {
    const next = structuredClone(creating ? newEntity(kind, initialConnectorKind) : savedEntity || newEntity(kind));
    setDraft(next); setBaseline(JSON.stringify(next)); setPendingSecret(false); setPendingSecondarySecret(false); setError("");
    setImportedServers([]); setEditorRevision(value => value + 1);
  }));
  return <section className="cap-detail" aria-label={t("detail.title")}>
    <header className="cap-detail-header"><div className={`cap-detail-icon is-${kind}`} aria-hidden="true"><Icon size={21} /></div><div className="cap-detail-heading"><div className="cap-detail-title-row"><h2>{creating ? t(`detail.new.${kind}`) : resource?.name}</h2>{!creating && status ? <span className={`cap-status is-${status}`}>{t(`status.${status}`)}</span> : null}</div><p>{t(`detail.type.${kind}`)}<span aria-hidden="true"> · </span>{skill ? t(`detail.skill.sources.${skill.source}`) : connector ? t(`detail.connector.kinds.${connector.kind}`) : "stdio"}{dirty ? <span className="cap-detail-dirty">{t("detail.unsaved")}</span> : null}</p></div>
      <div className="cap-detail-actions cap-detail-top-actions">
        {skill ? <><button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={exportSkill}><Download size={13} />{t("detail.skill.export")}</button><button type="button" className="btn btn-secondary btn-small" disabled={disabled} onClick={copySkill}><Copy size={13} />{t("detail.skill.copy")}</button></> : null}
        {!creating && (!skill || skill.source === "custom") ? <button type="button" className="btn btn-ghost btn-small cap-detail-danger" disabled={disabled} title={t("detail.delete")} aria-label={`${t("detail.delete")} ${resource?.name}`} onClick={() => void run(onDelete)}><Trash2 size={14} /><span>{t("detail.delete")}</span></button> : null}
      </div>
    </header>
    <div className="cap-detail-tabs" role="tablist" aria-label={t("detail.tabsLabel")} onKeyDown={event => {
      if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
      event.preventDefault();
      const tabs = ["config", "capabilities", "usages"] as const;
      const index = event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1 : (tabs.indexOf(tab) + (event.key === "ArrowLeft" ? -1 : 1) + tabs.length) % tabs.length;
      setTab(tabs[index]); event.currentTarget.querySelectorAll<HTMLButtonElement>("[role=tab]")[index]?.focus();
    }}>{(["config", "capabilities", "usages"] as const).map(item => <button key={item} type="button" id={`cap-tab-${item}`} role="tab" tabIndex={tab === item ? 0 : -1} aria-selected={tab === item} aria-controls={`cap-panel-${item}`} className={tab === item ? "is-active" : ""} onClick={() => setTab(item)}>{t(`detail.tabs.${item}`)}{item === "usages" ? <span>{usages.length}</span> : null}</button>)}</div>
    <div className="cap-detail-body">
      {error ? <div className="cap-detail-alert" role="alert">{error}</div> : null}
      <div id="cap-panel-config" role="tabpanel" aria-labelledby="cap-tab-config" hidden={tab !== "config"}>
        {creating && (skill || mcp) ? <div className="cap-detail-actions"><button type="button" className="btn btn-secondary btn-small" disabled={disabled} onClick={() => void importFile(skill ? "skill" : "mcp")}><Upload size={13} />{t(skill ? "detail.skill.import" : "detail.mcp.import")}</button></div> : null}
        {mcp && importedServers.length > 1 ? <div className="cap-detail-section"><label>{t("detail.mcp.chooseImport")}</label><Select aria-label={t("detail.mcp.chooseImport")} value={importedName} disabled={disabled} onValueChange={name => { void run(() => replaceDraft(async () => { const imported = importedServers.find(server => server.name === name); if (imported) { setImportedName(name); setDraft({ ...newEntity("mcp"), ...imported } as McpServer); } })); }}>{importedServers.map(server => <option value={server.name} key={server.name}>{server.name}</option>)}</Select><p className="cap-detail-hint">{t("detail.mcp.importOneHint")}</p></div> : null}
        {skill ? <CapabilitySkillEditor key={editorRevision} draft={skill} existing={!creating} disabled={disabled} onChange={setDraft} /> : connector ? <CapabilityConnectorEditor key={`${connector.kind}:${editorRevision}`} draft={connector} existing={!creating} disabled={disabled} onChange={setDraft} pendingSecret={pendingSecret} pendingSecondarySecret={pendingSecondarySecret} onPendingChange={setPendingSecret} onPendingSecondarySecretChange={setPendingSecondarySecret} /> : mcp ? <CapabilityMcpEditor key={editorRevision} draft={mcp} disabled={disabled} onChange={setDraft} /> : null}
      </div>
      <div id="cap-panel-capabilities" role="tabpanel" aria-labelledby="cap-tab-capabilities" hidden={tab !== "capabilities"}>
        {mcp ? <CapabilityMcpTools check={check} /> : connector?.kind === "b1-test" || connector?.kind === "b1-production" ?
          <p className="cap-detail-hint">{t(connector.kind === "b1-test" ? "b1.testCapabilities" : "b1.prodCapabilities")}</p>
          : <><p className="cap-detail-hint">{t(skill ? "detail.skill.capabilitiesHint" : connector?.kind === "notification" ? "detail.tools.notification" : "detail.tools.connectorHint")}</p>
        {tools.length ? <ul className="cap-detail-tools">{tools.map(tool => <li className="cap-detail-tool" key={tool.name}><code>{tool.name}</code>{tool.description ? <p>{tool.description}</p> : null}</li>)}</ul> : <p className="cap-detail-empty">{t("detail.noTools")}</p>}</>}
      </div>
      <div id="cap-panel-usages" role="tabpanel" aria-labelledby="cap-tab-usages" hidden={tab !== "usages"}>
        <p className="cap-detail-hint">{t("detail.usageHint")}</p>
        {usages.length ? <ul className="cap-detail-usages">{usages.map(usage => <li className="cap-detail-usage" key={`${usage.kind}:${usage.id}`}><div><strong>{usage.name}</strong><span>{t(`detail.usageKinds.${usage.kind}`)}</span>{usage.detail ? <p>{usage.detail}</p> : null}</div><button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => onNavigate(usage.route)}><ExternalLink size={13} />{t("detail.openUsage")}</button></li>)}</ul> : <p className="cap-detail-empty">{t("detail.noUsages")}</p>}
      </div>
      {!creating && tab === "config" ? <section className={`cap-detail-check${check && !check.ok ? " is-failed" : check?.ok ? " is-checked" : ""}`} aria-label={t("detail.check.title")}><div className="cap-check-heading"><span className="cap-check-icon">{check?.ok ? <CheckCircle2 size={18} /> : <ShieldCheck size={18} />}</span><div><strong>{t("detail.check.title")}</strong><p>{check ? check.message : t("detail.check.notChecked")}</p>{check ? <time dateTime={check.checkedAt}>{t("detail.check.checkedAt", { time: checkTime })}</time> : null}</div><button type="button" className="btn btn-secondary btn-small" disabled={disabled || dirty} onClick={() => void run(checkConfiguration)}><RefreshCw size={13} className={localBusy ? "spin" : ""} />{t(kind === "mcp" ? "detail.check.testMcp" : "detail.check.validate")}</button></div><p className="cap-detail-hint">{t(kind === "connector" ? "detail.connector.checkHint" : kind === "mcp" ? "detail.mcp.checkHint" : "detail.skill.checkHint")}</p>{dirty ? <p className="cap-detail-hint">{t("detail.check.saveFirst")}</p> : null}</section> : null}
    </div>
    <footer className={`cap-detail-footer${dirty ? " is-dirty" : ""}`}><div className="cap-detail-save-state" role="status">{dirty || creating ? <span className="cap-draft-dot" /> : <Check size={14} />}<span>{dirty ? validation || t("detail.saveHint") : t(creating ? "polish.newDraft" : "detail.saved")}</span></div><div className="cap-detail-actions">{dirty ? <button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={resetDraft}><RotateCcw size={13} />{t("polish.resetDraft")}</button> : !creating ? <button type="button" className="btn btn-ghost btn-small" disabled={disabled} onClick={() => void run(onRefresh)}><RefreshCw size={13} />{t("detail.refresh")}</button> : null}<button type="button" className="btn btn-primary" disabled={disabled || !dirty || !!validation} onClick={() => void submit()}><Save size={13} />{t(disabled ? "detail.saving" : "detail.save")}</button></div></footer>
  </section>;
}
