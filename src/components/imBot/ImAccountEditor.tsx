import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Bot, Check, KeyRound, QrCode, ShieldCheck, UserCheck, X } from "lucide-react";
import type { ImAccount, ImWorkspace } from "../../lib/im/types";
import { imApi } from "../../lib/im/api";
import { accessAfterWeixinBinding } from "../../lib/im/migration";
import { pollWecomQr, protectSecret, startWecomQr, type WecomPairing } from "../../lib/wecomChannel";
import { pollWeixinQr, protectWeixinSecret, startWeixinQr } from "../../lib/weixinChannel";
import Select from "../Select";
import ImField from "./ImField";
import ImModal from "./ImModal";

const parseList = (value: string) => [...new Set(value.split(/[,，\n]/).map(item => item.trim()).filter(Boolean))];
export default function ImAccountEditor({ account, workspace, onClose, save }: { account?: ImAccount; workspace: ImWorkspace; onClose: () => void; save: (workspace: ImWorkspace) => Promise<void> }) {
  const { t } = useTranslation("imBot");
  const [draft, setDraft] = useState<ImAccount>(() => account ? structuredClone(account) : { id: crypto.randomUUID(), channel: "wecom", name: "", enabled: false, profileId: "", credentials: { botId: "" }, access: { dmPolicy: "pairing", groupPolicy: "allowlist", requireMention: true, allowUsers: [], allowGroups: [], pairedUsers: [] }, createdAt: Date.now() });
  const [method, setMethod] = useState<"qr" | "manual">(account ? "manual" : "qr");
  const [plainSecret, setPlainSecret] = useState("");
  const [allowUsers, setAllowUsers] = useState(account?.access.allowUsers.join(", ") || "");
  const [allowGroups, setAllowGroups] = useState(account?.access.allowGroups.join(", ") || "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [qrSvg, setQrSvg] = useState("");
  const [qrBusy, setQrBusy] = useState(false);
  const [qrDetail, setQrDetail] = useState("");
  const [needVerify, setNeedVerify] = useState(false);
  const [verifyCode, setVerifyCode] = useState("");
  const [pairings, setPairings] = useState<WecomPairing[]>([]);
  const [pairBusy, setPairBusy] = useState(false);
  const [activeSection, setActiveSection] = useState("basic");
  const formRef = useRef<HTMLElement>(null);
  const scrollLock = useRef<string | null>(null);
  const scrollSettle = useRef<number>();
  const generation = useRef(0);
  const timer = useRef<number>();
  const verify = useRef("");
  const pairedRef = useRef(account?.access.pairedUsers ?? []);
  verify.current = verifyCode;
  const stopQr = () => { generation.current += 1; window.clearTimeout(timer.current); setQrBusy(false); setQrSvg(""); setNeedVerify(false); };
  useEffect(() => () => { generation.current += 1; window.clearTimeout(timer.current); }, []);
  useEffect(() => {
    if (!account?.enabled) return;
    let alive = true;
    const load = () => void imApi.pairings(account.id).then(rows => { if (alive) setPairings(rows); }).catch(cause => { if (alive) setError(String(cause)); });
    load();
    const interval = window.setInterval(load, 5000);
    return () => { alive = false; window.clearInterval(interval); };
  }, [account]);
  useEffect(() => {
    const root = formRef.current;
    if (!root) return;
    let frame = 0;
    const sync = () => {
      const sections = Array.from(root.querySelectorAll<HTMLElement>("section[id]"));
      if (!sections.length) return;
      const rootTop = root.getBoundingClientRect().top;
      const atBottom = root.scrollTop + root.clientHeight >= root.scrollHeight - 2;
      const line = rootTop + Math.min(96, root.clientHeight * 0.25);
      let current = sections[0];
      if (atBottom) current = sections[sections.length - 1];
      else for (const section of sections) if (section.getBoundingClientRect().top - rootTop <= line) current = section;
      setActiveSection(current.id.replace("im-account-section-", ""));
    };
    const onScroll = () => {
      if (scrollLock.current) {
        window.clearTimeout(scrollSettle.current);
        scrollSettle.current = window.setTimeout(() => { scrollLock.current = null; sync(); }, 140);
        return;
      }
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(sync);
    };
    root.addEventListener("scroll", onScroll, { passive: true });
    sync();
    return () => {
      root.removeEventListener("scroll", onScroll);
      cancelAnimationFrame(frame);
      window.clearTimeout(scrollSettle.current);
    };
  }, []);
  const patchAccess = (patch: Partial<ImAccount["access"]>) => setDraft(current => ({ ...current, access: { ...current.access, ...patch } }));
  const patchCredentials = (patch: Partial<ImAccount["credentials"]>) => setDraft(current => ({ ...current, credentials: { ...current.credentials, ...patch } }));
  const beginQr = async () => {
    stopQr(); const version = generation.current;
    setQrBusy(true); setError(""); setQrDetail(t("accounts.qrWaiting")); setVerifyCode("");
    try {
      const isWecom = draft.channel === "wecom";
      const started = isWecom ? await startWecomQr() : await startWeixinQr(draft.credentials.baseUrl);
      if (version !== generation.current) return;
      setQrSvg(started.qrSvg);
      let baseUrl = draft.credentials.baseUrl;
      const poll = async () => {
        try {
          if (isWecom && "scode" in started) {
            const result = await pollWecomQr(started.scode);
            if (version !== generation.current) return;
            setQrDetail(result.detail);
            if (result.status === "success" && result.botId && result.secret) {
              const protectedSecret = await protectSecret(result.secret);
              if (version !== generation.current) return;
              patchCredentials({ botId: result.botId, botSecret: protectedSecret }); setPlainSecret(""); stopQr(); setQrDetail(t("accounts.qrSuccess")); return;
            }
            if (result.status === "expired") { stopQr(); setError(t("accounts.qrExpired")); return; }
          } else if ("qrcode" in started) {
            const result = await pollWeixinQr({ qrcode: started.qrcode, verifyCode: verify.current || undefined, baseUrl });
            if (version !== generation.current) return;
            setQrDetail(result.detail); setNeedVerify(result.needVerify);
            if (result.baseUrl) baseUrl = result.baseUrl;
            if (result.status === "confirmed" && result.botToken) {
              const token = await protectWeixinSecret(result.botToken);
              if (version !== generation.current) return;
              const access = accessAfterWeixinBinding(draft, result.userId || "");
              patchAccess(access); setAllowUsers(access.allowUsers.join(", "));
              patchCredentials({ botId: result.botId || "", botToken: token, userId: result.userId || "", baseUrl: baseUrl || "" }); stopQr(); setQrDetail(t("accounts.qrSuccess")); return;
            }
            if (result.status === "expired") { stopQr(); setError(t("accounts.qrExpired")); return; }
          }
        } catch (cause) { if (version !== generation.current) return; setQrDetail(String(cause)); }
        if (version === generation.current) timer.current = window.setTimeout(() => void poll(), 2500);
      };
      timer.current = window.setTimeout(() => void poll(), 1500);
    } catch (cause) { if (version === generation.current) { stopQr(); setError(String(cause)); } }
  };
  const submit = async () => {
    setBusy(true); setError("");
    try {
      let credentials = draft.credentials;
      if (plainSecret.trim()) credentials = { ...credentials, botSecret: await protectSecret(plainSecret.trim()) };
      if (credentials.botId.trim() && workspace.accounts.some(item => item.id !== draft.id && item.channel === draft.channel && item.credentials.botId === credentials.botId.trim())) throw new Error(t("accounts.duplicate"));
      const next = { ...draft, name: draft.name.trim(), credentials: { ...credentials, botId: credentials.botId.trim() }, access: { ...draft.access, pairedUsers: pairedRef.current, allowUsers: parseList(allowUsers), allowGroups: parseList(allowGroups) } };
      await save({ ...workspace, accounts: account ? workspace.accounts.map(item => item.id === next.id ? next : item) : [...workspace.accounts, next] });
      stopQr(); onClose();
    } catch (cause) { setError(String(cause)); } finally { setBusy(false); }
  };
  const approve = async (code: string) => {
    setPairBusy(true); setError("");
    try {
      const userid = await imApi.approvePairing(draft.id, code);
      setPairings(current => current.filter(item => item.code !== code));
      pairedRef.current = [...new Set([...pairedRef.current, userid])];
      patchAccess({ pairedUsers: pairedRef.current });
      await save({ ...workspace, accounts: workspace.accounts.map(item => item.id === draft.id ? { ...item, access: { ...item.access, pairedUsers: pairedRef.current } } : item) });
    } catch (cause) { setError(String(cause)); } finally { setPairBusy(false); }
  };
  const revoke = async (userid: string) => {
    setPairBusy(true); setError("");
    try {
      await imApi.revokeUser(draft.id, userid);
      pairedRef.current = pairedRef.current.filter(item => item !== userid);
      patchAccess({ pairedUsers: pairedRef.current });
      await save({ ...workspace, accounts: workspace.accounts.map(item => item.id === draft.id ? { ...item, access: { ...item.access, pairedUsers: pairedRef.current } } : item) });
    } catch (cause) { setError(String(cause)); } finally { setPairBusy(false); }
  };
  const goToSection = (section: string) => {
    const root = formRef.current;
    const target = document.getElementById(`im-account-section-${section}`);
    setActiveSection(section);
    if (!root || !target) return;
    const margin = Number.parseFloat(window.getComputedStyle(target).scrollMarginTop) || 0;
    const top = Math.max(0, target.getBoundingClientRect().top - root.getBoundingClientRect().top + root.scrollTop - margin);
    if (Math.abs(root.scrollTop - top) < 2) return;
    scrollLock.current = section;
    window.clearTimeout(scrollSettle.current);
    scrollSettle.current = window.setTimeout(() => { scrollLock.current = null; }, 1000);
    root.scrollTo({ top, behavior: "smooth" });
  };
  const bound = Boolean(draft.credentials.botId && (draft.channel === "wecom" ? draft.credentials.botSecret || plainSecret.trim() : draft.credentials.botToken));
  const sectionItems = [
    { id: "basic", icon: Bot, label: t("accounts.basicInfo") },
    { id: "connection", icon: KeyRound, label: t("accounts.connection") },
    { id: "capability", icon: ShieldCheck, label: t("accounts.capability") },
    { id: "access", icon: UserCheck, label: t("accounts.access") },
  ];
  return <ImModal className="im-account-editor" title={t(account ? "accounts.manageTitle" : "accounts.add")} onClose={onClose} busy={busy || pairBusy} onSave={() => void submit()} canSave={Boolean(draft.name.trim() && draft.profileId && (!draft.enabled || bound))}>
    <div className="im-account-editor-layout">
      <aside className="im-account-editor-sidebar">
        <div className="im-account-summary">
          <div className={`im-account-summary-mark ${draft.channel === "weixin" ? "is-weixin" : ""}`}><span>{draft.channel === "weixin" ? "微" : "企"}</span></div>
          <div className="im-account-summary-copy"><strong>{draft.name.trim() || t("accounts.unnamed")}</strong><span>{t(`channels.${draft.channel}`)}</span></div>
        </div>
        <div className={`im-account-summary-status ${qrBusy ? "is-pending" : bound ? "is-ready" : ""}`}><i />{qrBusy ? t("accounts.statusConnecting") : bound ? t("accounts.statusBound") : t("accounts.statusUnbound")}</div>
        <nav className="im-account-editor-nav" aria-label={t("accounts.editorNavigation")}>
          {sectionItems.map(item => { const Icon = item.icon; return <button key={item.id} type="button" aria-current={activeSection === item.id ? "step" : undefined} onClick={() => goToSection(item.id)}><Icon size={15} /><span>{item.label}</span></button>; })}
        </nav>
        <p className="im-account-editor-side-hint">{t("accounts.editorHint")}</p>
      </aside>
      <main className="im-account-editor-form" ref={formRef}>
        <section id="im-account-section-basic" className="im-form-section im-account-form-section im-account-basics-section"><h3><ShieldCheck size={14} />{t("accounts.basicInfo")}</h3>
          <div className="im-form-grid im-account-basics">
            <ImField label={t("accounts.name")}><input className="input-field" value={draft.name} placeholder={t("accounts.namePlaceholder")} onChange={event => setDraft(current => ({ ...current, name: event.target.value }))} /></ImField>
            <ImField label={t("accounts.channel")}><Select value={draft.channel} disabled={Boolean(account) || qrBusy} onValueChange={value => { stopQr(); setPlainSecret(""); setQrDetail(""); setDraft(current => ({ ...current, channel: value as ImAccount["channel"], credentials: { botId: "" }, access: { ...current.access, dmPolicy: value === "weixin" ? "allowlist" : "pairing", groupPolicy: "disabled" } })); }}><option value="wecom">{t("channels.wecom")}</option><option value="weixin">{t("channels.weixin")}</option></Select></ImField>
          </div>
        </section>
        <section id="im-account-section-connection" className="im-form-section im-account-form-section"><h3><KeyRound size={14} />{t("accounts.connection")}</h3>
      {draft.channel === "wecom" ? <div className="im-segmented"><button type="button" aria-pressed={method === "qr"} className={method === "qr" ? "is-active" : ""} onClick={() => setMethod("qr")}><QrCode size={13} />{t("accounts.scan")}</button><button type="button" aria-pressed={method === "manual"} className={method === "manual" ? "is-active" : ""} onClick={() => { stopQr(); setMethod("manual"); }}><KeyRound size={13} />{t("accounts.manual")}</button></div> : <p className="im-hint">{t("accounts.weixinSupport")}</p>}
      {method === "qr" || draft.channel === "weixin" ? <div className="im-qr-panel">
        <div className="im-qr-visual">
          {qrSvg ? <img className="im-qr" src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(qrSvg)}`} alt={t("accounts.qrAlt")} /> : bound ? <div className="im-bound"><ShieldCheck size={23} /><span>{t("accounts.bound")}</span><code>{draft.credentials.botId}</code></div> : <QrCode size={42} className="im-muted" />}
        </div>
        <div className="im-qr-content">
          <p role="status">{qrDetail || t("accounts.scanHint", { channel: t(`channels.${draft.channel}`) })}</p>
          {needVerify ? <ImField label={t("accounts.verification")} hint={t("accounts.verificationHint")}><input className="input-field im-mono" autoComplete="one-time-code" inputMode="numeric" value={verifyCode} onChange={event => setVerifyCode(event.target.value)} /></ImField> : null}
          <button type="button" className="btn btn-secondary btn-small" disabled={busy} onClick={() => qrBusy ? stopQr() : void beginQr()}>{qrBusy ? t("accounts.cancelScan") : t(bound ? "accounts.rebind" : "accounts.startScan")}</button>
        </div>
      </div> : <div className="im-form-grid">
        <ImField label="Bot ID" wide><input className="input-field im-mono" value={draft.credentials.botId} autoComplete="off" onChange={event => patchCredentials({ botId: event.target.value })} /></ImField>
        <ImField label="Bot Secret" wide hint={t(draft.credentials.botSecret ? "accounts.keepSecret" : "accounts.secretHint")}><input className="input-field im-mono" type="password" value={plainSecret} placeholder={draft.credentials.botSecret ? "••••••••" : ""} autoComplete="new-password" onChange={event => setPlainSecret(event.target.value)} /></ImField>
      </div>}
        </section>
        <section id="im-account-section-capability" className="im-form-section im-account-form-section im-capability-section"><h3><ShieldCheck size={14} />{t("accounts.capability")}</h3>
      <div className="im-capability-layout"><ImField label={t("accounts.profile")} hint={t("accounts.profileHint")}><Select value={draft.profileId} onValueChange={value => setDraft(current => ({ ...current, profileId: value }))}><option value="">{t("accounts.chooseProfile")}</option>{workspace.profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.name}</option>)}</Select></ImField>
      <label className="im-check im-enable-check"><input type="checkbox" checked={draft.enabled} onChange={event => setDraft(current => ({ ...current, enabled: event.target.checked }))} /><span>{t("accounts.enableOnSave")}</span></label></div>
        </section>
        <section id="im-account-section-access" className="im-form-section im-account-form-section"><h3><UserCheck size={14} />{t("accounts.access")}</h3><p className="im-hint">{t("accounts.accessHint")}</p>
      <div className="im-form-grid im-access-grid"><ImField label={t("accounts.dmPolicy")}><Select value={draft.access.dmPolicy} onValueChange={value => patchAccess({ dmPolicy: value })}><option value="pairing">{t("policies.pairing")}</option><option value="allowlist">{t("policies.allowlist")}</option><option value="open">{t("policies.open")}</option><option value="disabled">{t("policies.disabled")}</option></Select></ImField>
      <ImField label={t("accounts.allowUsers")} hint={t("accounts.listHint")}><input className="input-field" value={allowUsers} onChange={event => setAllowUsers(event.target.value)} /></ImField>
      {draft.channel === "wecom" ? <><ImField label={t("accounts.groupPolicy")}><Select value={draft.access.groupPolicy} onValueChange={value => patchAccess({ groupPolicy: value })}><option value="allowlist">{t("policies.allowlist")}</option><option value="open">{t("policies.open")}</option><option value="disabled">{t("policies.disabled")}</option></Select></ImField><ImField label={t("accounts.allowGroups")}><input className="input-field" value={allowGroups} onChange={event => setAllowGroups(event.target.value)} /></ImField></> : null}</div>
      {draft.channel === "wecom" ? <label className="im-check"><input type="checkbox" checked={draft.access.requireMention} onChange={event => patchAccess({ requireMention: event.target.checked })} /><span>{t("accounts.requireMention")}</span></label> : null}
      {account ? <div className="im-pairings"><h4>{t("accounts.pendingPairings")}</h4>{!pairings.length ? <p className="im-hint">{t("accounts.noPairings")}</p> : pairings.map(item => <div className="im-pairing-row" key={`${item.userid}-${item.code}`}><span><strong>{item.userid}</strong><code>{item.code}</code></span><button className="btn btn-secondary btn-small" disabled={pairBusy} onClick={() => void approve(item.code)}><Check size={12} />{t("approve")}</button></div>)}<h4>{t("accounts.pairedUsers")}</h4>{draft.access.pairedUsers.length ? <div className="im-chips">{draft.access.pairedUsers.map(userid => <span className="im-chip" key={userid}>{userid}<button aria-label={`${t("revoke")} ${userid}`} disabled={pairBusy} onClick={() => void revoke(userid)}><X size={11} /></button></span>)}</div> : <p className="im-hint">{t("accounts.noPairedUsers")}</p>}</div> : null}
        </section>
        {error ? <div className="im-alert" role="alert">{error}</div> : null}
      </main>
    </div>
  </ImModal>;
}
