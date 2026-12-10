import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  ArrowUpRight,
  Check,
  CheckCircle2,
  Copy,
  History,
  LoaderCircle,
  Pencil,
  RotateCw,
  Save,
  ShieldCheck,
  ShieldAlert,
  Trash2,
  Undo2,
  Upload,
  X,
  XCircle,
} from "lucide-react";
import { useGlobalStore } from "../core/store";
import { useConfirm } from "./ConfirmModal";
import HostsProfileLibrary from "./hosts/HostsProfileLibrary";
import HostsNameModal, { type HostNameDialog } from "./hosts/HostsNameModal";
import HostsEditor from "./hosts/HostsEditor";
import HostsBackupsModal, { type HostBackup } from "./hosts/HostsBackupsModal";
import { formatHostBackup, hostsStats, normalizeHosts } from "../lib/hosts";
import type { HostProfile } from "../core/types";

export default function HostsManager() {
  const { t } = useTranslation("hosts");
  const { t: tc } = useTranslation("common");
  const confirm = useConfirm();
  const profiles = useGlobalStore((state) => state.hostProfiles);
  const loadProfiles = useGlobalStore((state) => state.loadHostProfiles);
  const addProfile = useGlobalStore((state) => state.addHostProfile);
  const updateProfile = useGlobalStore((state) => state.updateHostProfile);
  const deleteProfile = useGlobalStore((state) => state.deleteHostProfile);
  const readHosts = useGlobalStore((state) => state.invokeReadSystemHosts);
  const isAdmin = useGlobalStore((state) => state.invokeIsAdmin);
  const relaunchAdmin = useGlobalStore((state) => state.invokeRelaunchAsAdmin);
  const writeHosts = useGlobalStore((state) => state.invokeWriteSystemHosts);
  const listBackups = useGlobalStore((state) => state.invokeListHostBackups);
  const backupHosts = useGlobalStore((state) => state.invokeBackupHostsNow);
  const restoreHosts = useGlobalStore((state) => state.invokeRestoreHostBackup);
  const removeBackup = useGlobalStore((state) => state.invokeDeleteHostBackup);

  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [content, setContent] = useState("");
  const [sourceContent, setSourceContent] = useState("");
  const [systemContent, setSystemContent] = useState("");
  const [systemLoaded, setSystemLoaded] = useState(false);
  const [loading, setLoading] = useState(true);
  const [canWrite, setCanWrite] = useState<boolean | null>(null);
  const [readError, setReadError] = useState("");
  const [profilesError, setProfilesError] = useState("");
  const [backups, setBackups] = useState<HostBackup[]>([]);
  const [backupsError, setBackupsError] = useState("");
  const [search, setSearch] = useState("");
  const [showBackups, setShowBackups] = useState(false);
  const [nameDialog, setNameDialog] = useState<HostNameDialog | null>(null);
  const [nameError, setNameError] = useState("");
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [message, setMessage] = useState<{
    type: "success" | "error";
    text: string;
  } | null>(null);

  const selected = profiles.find((profile) => profile.id === selectedId);
  const dirty = content !== sourceContent;
  const stats = useMemo(() => hostsStats(content), [content]);
  const systemNorm = useMemo(
    () => normalizeHosts(systemContent),
    [systemContent],
  );
  const isApplied = systemLoaded && normalizeHosts(content) === systemNorm;
  const currentProfile = profiles.find(
    (profile) => systemLoaded && normalizeHosts(profile.content) === systemNorm,
  );
  const visibleProfiles = useMemo(() => {
    const query = search.trim().toLowerCase();
    return profiles.filter(
      (profile) =>
        !query ||
        `${profile.name}\n${profile.content}`.toLowerCase().includes(query),
    );
  }, [profiles, search]);

  const notify = useCallback(
    (type: "success" | "error", text: string) => setMessage({ type, text }),
    [],
  );
  useEffect(() => {
    if (!message || message.type === "error") return;
    const timer = window.setTimeout(() => setMessage(null), 4500);
    return () => window.clearTimeout(timer);
  }, [message]);

  const refreshBackups = useCallback(async () => {
    try {
      setBackups(await listBackups());
      setBackupsError("");
    } catch (error) {
      setBackupsError(t("backupListFailed", { error: String(error) }));
    }
  }, [listBackups, t]);

  useEffect(() => {
    let cancelled = false;
    const load = async () => {
      const results = await Promise.allSettled([
        readHosts(),
        isAdmin(),
        loadProfiles(),
        listBackups(),
      ]);
      if (cancelled) return;
      const [system, admin, profileResult, backupResult] = results;
      if (system.status === "fulfilled") {
        setSystemContent(system.value);
        setContent(system.value);
        setSourceContent(system.value);
        setSystemLoaded(true);
      } else setReadError(t("readFailed", { error: String(system.reason) }));
      setCanWrite(admin.status === "fulfilled" ? admin.value : false);
      if (profileResult.status === "rejected")
        setProfilesError(
          t("profilesLoadFailed", { error: String(profileResult.reason) }),
        );
      if (backupResult.status === "fulfilled") setBackups(backupResult.value);
      else
        setBackupsError(
          t("backupListFailed", { error: String(backupResult.reason) }),
        );
      setLoading(false);
    };
    void load();
    return () => {
      cancelled = true;
    };
    // Language changes must not reload the system file over the selected profile's draft.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [readHosts, isAdmin, loadProfiles, listBackups]);

  /** Serialize both confirmation and the action, including the frame before React re-renders. */
  const perform = async (action: () => Promise<void>) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    try {
      await action();
    } catch (error) {
      notify("error", String(error));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const canDiscard = async () =>
    !dirty ||
    (await confirm({
      title: t("discardTitle"),
      message: selected
        ? t("discardProfileMessage", { name: selected.name })
        : t("discardMessage"),
      confirmText: t("discardAndContinue"),
      icon: "warning",
    }));

  const selectSource = (profile: HostProfile | null) => {
    if ((profile?.id ?? null) === selectedId) return;
    void perform(async () => {
      if (!(await canDiscard())) return;
      const next = profile?.content ?? systemContent;
      setSelectedId(profile?.id ?? null);
      setContent(next);
      setSourceContent(next);
    });
  };

  const refreshSystem = () =>
    void perform(async () => {
      if (!selected && !(await canDiscard())) return;
      try {
        const next = await readHosts();
        setSystemContent(next);
        setSystemLoaded(true);
        setReadError("");
        if (!selected) {
          setContent(next);
          setSourceContent(next);
        }
        setCanWrite(await isAdmin());
        notify("success", t("readOk"));
      } catch (error) {
        setSystemLoaded(false);
        setReadError(t("readFailed", { error: String(error) }));
      }
    });

  const saveProfile = async () => {
    if (!selected || !dirty) return;
    await updateProfile(selected.id, { content });
    setSourceContent(content);
    notify("success", t("profileSaved", { name: selected.name }));
  };

  const applyToSystem = () =>
    void perform(async () => {
      if (!canWrite || !systemLoaded || isApplied) return;
      const ok = await confirm({
        title: selected ? t("applyTitle") : t("writeTitle"),
        message: selected
          ? t("applyMessage", { name: selected.name })
          : t("writeMessage"),
        warning: dirty && selected ? t("saveApplyWarning") : t("writeWarning"),
        confirmText: selected
          ? dirty
            ? t("saveAndApply")
            : t("applyToSystem")
          : t("write"),
        icon: "warning",
      });
      if (!ok) return;
      if (selected && dirty) await saveProfile();
      await writeHosts(content);
      setSystemContent(content);
      if (!selected) setSourceContent(content);
      setReadError("");
      notify(
        "success",
        selected ? t("applyOk", { name: selected.name }) : t("writeOk"),
      );
      await refreshBackups();
    });

  const saveCurrent = () => {
    if (selected) void perform(saveProfile);
    else applyToSystem();
  };

  const openNameDialog = (kind: HostNameDialog["kind"]) => {
    setNameError("");
    setNameDialog({
      kind,
      name: kind === "rename" ? (selected?.name ?? "") : "",
      content: kind === "new" ? "# hosts\n127.0.0.1 localhost\n" : content,
    });
  };

  const submitName = () =>
    void perform(async () => {
      if (!nameDialog) return;
      const name = nameDialog.name.trim();
      if (!name) {
        setNameError(t("nameRequired"));
        return;
      }
      if (
        profiles.some(
          (profile) =>
            (nameDialog.kind !== "rename" || profile.id !== selectedId) &&
            profile.name.trim().toLowerCase() === name.toLowerCase(),
        )
      ) {
        setNameError(t("nameDuplicate"));
        return;
      }
      try {
        if (nameDialog.kind === "rename" && selected) {
          await updateProfile(selected.id, { name });
        } else {
          if (nameDialog.kind === "new" && !(await canDiscard())) return;
          const id = crypto.randomUUID();
          await addProfile({ id, name, content: nameDialog.content });
          setSelectedId(id);
          setContent(nameDialog.content);
          setSourceContent(nameDialog.content);
          setSearch("");
        }
        setNameDialog(null);
        notify("success", t("saved"));
      } catch (error) {
        setNameError(String(error));
      }
    });

  const deleteSelected = () =>
    void perform(async () => {
      if (!selected) return;
      if (
        !(await confirm({
          title: t("deleteTitle"),
          message: t("deleteMessage", { name: selected.name }),
          warning: dirty ? t("deleteDirtyWarning") : undefined,
          confirmText: tc("actions.delete"),
          icon: "danger",
        }))
      )
        return;
      await deleteProfile(selected.id);
      setSelectedId(null);
      setContent(systemContent);
      setSourceContent(systemContent);
      notify("success", t("deleted"));
    });

  const backupNow = () =>
    void perform(async () => {
      await backupHosts();
      await refreshBackups();
      notify("success", t("backupCreated"));
    });

  const restoreBackup = (backup: HostBackup) =>
    void perform(async () => {
      if (!canWrite) return;
      if (
        !(await confirm({
          title: t("restoreTitle"),
          message: t("restoreMessage", { name: formatHostBackup(backup.name) }),
          warning: dirty ? t("restoreDirtyWarning") : t("writeWarning"),
          confirmText: t("restore"),
          icon: "warning",
        }))
      )
        return;
      await restoreHosts(backup.path);
      // A successful restore is distinct from a subsequent read failure; never leave a stale, writable editor.
      setSelectedId(null);
      setSystemLoaded(false);
      setContent("");
      setSourceContent("");
      try {
        const next = await readHosts();
        setSystemContent(next);
        setContent(next);
        setSourceContent(next);
        setSystemLoaded(true);
        setReadError("");
        setShowBackups(false);
        notify("success", t("restoreOk"));
      } catch (error) {
        setReadError(t("restoreReadFailed", { error: String(error) }));
      }
      await refreshBackups();
    });

  const deleteBackup = (backup: HostBackup) =>
    void perform(async () => {
      if (
        !(await confirm({
          title: t("deleteBackupTitle"),
          message: t("deleteBackupMessage", {
            name: formatHostBackup(backup.name),
          }),
          confirmText: tc("actions.delete"),
          icon: "danger",
        }))
      )
        return;
      await removeBackup(backup.path);
      setBackups((previous) =>
        previous.filter((item) => item.path !== backup.path),
      );
      notify("success", t("deleted"));
    });

  const relaunch = () =>
    void perform(async () => {
      if (
        dirty &&
        !(await confirm({
          title: t("relaunchAdmin"),
          message: t("relaunchDirty"),
          confirmText: t("relaunchAdmin"),
          icon: "warning",
        }))
      )
        return;
      await relaunchAdmin();
    });

  const disabled = busy || loading;
  const writeDisabled = disabled || !canWrite || !systemLoaded || isApplied;
  const writeHint = !canWrite
    ? t("cannotWrite")
    : !systemLoaded
      ? t("readBeforeWrite")
      : isApplied
        ? t("alreadyApplied")
        : undefined;

  return (
    <div className="page-scrollable hosts-page">
      <div className="hosts-overview">
        <div className="hosts-live-summary">
          <span
            className={`hosts-live-dot${systemLoaded ? " is-ready" : ""}`}
          />
          <span>{t("systemStatus")}</span>
          <strong>
            {loading
              ? t("loading")
              : !systemLoaded
                ? t("notLoaded")
                : (currentProfile?.name ?? t("customSystem"))}
          </strong>
        </div>
        <div className="hosts-overview-actions">
          <button
            className="btn btn-secondary btn-small"
            onClick={refreshSystem}
            disabled={disabled}
          >
            <RotateCw size={13} />
            {t("refreshSystem")}
          </button>
          <button
            className="btn btn-secondary btn-small"
            onClick={() => setShowBackups(true)}
            disabled={loading}
          >
            <History size={13} />
            {t("backups")}
            <span className="hosts-count">{backups.length}</span>
          </button>
        </div>
      </div>
      {canWrite === false && (
        <div className="hosts-admin-banner">
          <ShieldAlert size={16} />
          <div className="hosts-admin-text">
            <strong>{t("adminTitle")}</strong>
            <span>{t("adminWarning")}</span>
          </div>
          <button
            className="btn btn-secondary btn-small"
            onClick={relaunch}
            disabled={disabled}
          >
            <ShieldCheck size={13} />
            {t("relaunchAdmin")}
          </button>
        </div>
      )}
      <div className="hosts-workspace" aria-busy={disabled}>
        <HostsProfileLibrary
          totalCount={profiles.length}
          visibleProfiles={visibleProfiles}
          selectedId={selectedId}
          systemLoaded={systemLoaded}
          systemNorm={systemNorm}
          loading={loading}
          disabled={disabled}
          error={profilesError}
          search={search}
          onSearch={setSearch}
          onSelect={selectSource}
          onAdd={() => openNameDialog("new")}
          onRetry={() =>
            void perform(async () => {
              await loadProfiles();
              setProfilesError("");
            })
          }
        />

        <section className="card hosts-editor-card">
          <header className="hosts-editor-head">
            <div className="hosts-editor-heading">
              <span className="hosts-editor-eyebrow">
                {selected ? t("profileFile") : t("systemFile")}
              </span>
              <div className="hosts-editor-title-row">
                <h2 title={selected?.name}>{selected?.name ?? "hosts"}</h2>
                {dirty ? (
                  <span className="hosts-unsaved">{t("unsaved")}</span>
                ) : isApplied ? (
                  <span className="hosts-current-tag">
                    <CheckCircle2 size={11} />
                    {t("systemUsing")}
                  </span>
                ) : (
                  <span className="hosts-saved-tag">
                    <Check size={11} />
                    {t(selected ? "savedStatus" : "notLoaded")}
                  </span>
                )}
              </div>
              <p>
                {selected
                  ? t("profileEditorHint")
                  : "%WINDIR%\\System32\\drivers\\etc\\hosts"}
              </p>
            </div>
            <div className="hosts-editor-head-actions">
              {selected && (
                <>
                  <button
                    className="hosts-icon-btn"
                    onClick={() => openNameDialog("rename")}
                    disabled={disabled}
                    aria-label={t("renameProfile")}
                    title={t("renameProfile")}
                  >
                    <Pencil size={14} />
                  </button>
                  <button
                    className="hosts-icon-btn is-danger"
                    onClick={deleteSelected}
                    disabled={disabled}
                    aria-label={t("deleteProfile")}
                    title={t("deleteProfile")}
                  >
                    <Trash2 size={14} />
                  </button>
                </>
              )}
              <button
                className="btn btn-secondary btn-small"
                onClick={() => openNameDialog("copy")}
                disabled={disabled || (!selected && !systemLoaded)}
              >
                <Copy size={13} />
                {t("saveAsProfile")}
              </button>
            </div>
          </header>
          <div className="hosts-editor-meta">
            <span>
              <span className="hosts-entry-dot" />
              {t("activeEntries", { count: stats.active })}
            </span>
            <span>{t("commentLines", { count: stats.comments })}</span>
            <span className="hosts-editor-context">
              {selected ? t("profileScope") : t("systemScope")}
            </span>
          </div>
          {!selected && readError ? (
            <div className="hosts-read-error" role="alert">
              <XCircle size={26} />
              <h3>{t("readErrorTitle")}</h3>
              <p>{readError}</p>
              <button
                className="btn btn-secondary"
                onClick={refreshSystem}
                disabled={disabled}
              >
                <RotateCw size={13} />
                {t("retry")}
              </button>
            </div>
          ) : (
            <HostsEditor
              value={content}
              disabled={disabled || (!selected && !systemLoaded)}
              onChange={setContent}
              onSave={saveCurrent}
            />
          )}
          <footer className="hosts-editor-actions">
            <div className="hosts-save-status">
              {busy ? (
                <LoaderCircle size={14} className="spin" />
              ) : dirty ? (
                <span className="hosts-dirty-dot" />
              ) : (
                <Check size={14} />
              )}
              <span>
                {busy
                  ? t("processing")
                  : dirty
                    ? t("pendingChanges")
                    : selected
                      ? t("profileSavedStatus")
                      : t(systemLoaded ? "systemSynced" : "notLoaded")}
              </span>
            </div>
            <div className="hosts-actions-group">
              {dirty && (
                <button
                  className="hosts-text-btn"
                  onClick={() => setContent(sourceContent)}
                  disabled={disabled}
                >
                  <Undo2 size={13} />
                  {t("revert")}
                </button>
              )}
              {selected && (
                <button
                  className="btn btn-secondary btn-small"
                  onClick={() => void perform(saveProfile)}
                  disabled={disabled || !dirty}
                >
                  <Save size={13} />
                  {t("saveProfile")}
                </button>
              )}
              <button
                className="btn btn-primary btn-small"
                onClick={applyToSystem}
                disabled={writeDisabled}
                title={writeHint}
              >
                {selected ? <ArrowUpRight size={14} /> : <Upload size={14} />}
                {selected
                  ? dirty
                    ? t("saveAndApply")
                    : t("applyToSystem")
                  : t("write")}
              </button>
            </div>
          </footer>
        </section>
      </div>
      {showBackups && (
        <HostsBackupsModal
          backups={backups}
          error={backupsError}
          busy={busy}
          canRestore={canWrite === true}
          onClose={() => setShowBackups(false)}
          onRetry={() => void perform(refreshBackups)}
          onBackup={backupNow}
          onRestore={restoreBackup}
          onDelete={deleteBackup}
        />
      )}
      {nameDialog && (
        <HostsNameModal
          dialog={nameDialog}
          error={nameError}
          busy={busy}
          onClose={() => setNameDialog(null)}
          onNameChange={(name) => {
            setNameDialog({ ...nameDialog, name });
            setNameError("");
          }}
          onSubmit={submitName}
        />
      )}
      {message && (
        <div
          className={`toast toast-${message.type} hosts-toast`}
          role={message.type === "error" ? "alert" : "status"}
        >
          <span className="toast-icon">
            {message.type === "success" ? (
              <Check size={16} />
            ) : (
              <XCircle size={16} />
            )}
          </span>
          <span>{message.text}</span>
          <button
            className="hosts-icon-btn"
            onClick={() => setMessage(null)}
            aria-label={tc("actions.close")}
          >
            <X size={14} />
          </button>
        </div>
      )}
    </div>
  );
}
