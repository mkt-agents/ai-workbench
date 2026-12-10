import { useTranslation } from "react-i18next";
import {
  CheckCircle2,
  ChevronRight,
  FileCode2,
  LoaderCircle,
  Network,
  Plus,
  Search,
  ShieldCheck,
  X,
} from "lucide-react";
import type { HostProfile } from "../../core/types";
import { hostsStats, normalizeHosts } from "../../lib/hosts";

type Props = {
  totalCount: number;
  visibleProfiles: HostProfile[];
  selectedId: string | null;
  systemLoaded: boolean;
  systemNorm: string;
  loading: boolean;
  disabled: boolean;
  error: string;
  search: string;
  onSearch: (value: string) => void;
  onSelect: (profile: HostProfile | null) => void;
  onAdd: () => void;
  onRetry: () => void;
};

export default function HostsProfileLibrary({
  totalCount,
  visibleProfiles,
  selectedId,
  systemLoaded,
  systemNorm,
  loading,
  disabled,
  error,
  search,
  onSearch,
  onSelect,
  onAdd,
  onRetry,
}: Props) {
  const { t } = useTranslation("hosts");
  return (
    <aside className="card hosts-library" aria-label={t("profiles")}>
      <header className="hosts-library-head">
        <h2>{t("profiles")}</h2>
        <span className="hosts-count">{totalCount}</span>
        <button
          className="hosts-icon-btn hosts-add-btn"
          onClick={() => onAdd()}
          disabled={disabled}
          aria-label={t("addProfile")}
          title={t("addProfile")}
        >
          <Plus size={17} />
        </button>
      </header>
      <button
        className={`hosts-source-button hosts-system-source${selectedId === null ? " is-selected" : ""}`}
        onClick={() => onSelect(null)}
        disabled={disabled}
        aria-pressed={selectedId === null}
        aria-label={t("systemFile")}
      >
        <span className="hosts-row-icon">
          <FileCode2 size={17} />
        </span>
        <span className="hosts-source-info">
          <strong>{t("systemFile")}</strong>
          <small>{t("systemFileHint")}</small>
        </span>
        {selectedId === null && <ChevronRight size={14} />}
      </button>
      <div className="hosts-library-divider">
        <span>{t("savedProfiles")}</span>
      </div>
      <div className="hosts-search">
        <Search size={14} />
        <input
          aria-label={t("searchProfiles")}
          placeholder={t("searchPlaceholder")}
          value={search}
          onChange={(event) => onSearch(event.target.value)}
        />
        {search && (
          <button
            className="hosts-icon-btn"
            onClick={() => onSearch("")}
            aria-label={t("clearSearch")}
          >
            <X size={12} />
          </button>
        )}
      </div>
      <div className="hosts-profile-scroll">
        {loading ? (
          <div className="hosts-empty">
            <LoaderCircle className="spin" size={20} />
            <p>{t("loading")}</p>
          </div>
        ) : error ? (
          <div className="hosts-empty" role="alert">
            <p>{error}</p>
            <button
              className="btn btn-secondary btn-small"
              onClick={onRetry}
              disabled={disabled}
            >
              {t("retry")}
            </button>
          </div>
        ) : visibleProfiles.length === 0 ? (
          <div className="hosts-empty">
            <Network size={26} strokeWidth={1.4} />
            <strong>{search ? t("noMatches") : t("noProfiles")}</strong>
            <p>{search ? t("searchHint") : t("noProfilesHint")}</p>
            <button
              className="hosts-text-btn"
              onClick={() => (search ? onSearch("") : onAdd())}
              disabled={disabled}
            >
              {search ? t("clearSearch") : t("addProfile")}
            </button>
          </div>
        ) : (
          <ul className="hosts-profile-list">
            {visibleProfiles.map((profile) => {
              const current =
                systemLoaded && normalizeHosts(profile.content) === systemNorm;
              return (
                <li key={profile.id}>
                  <button
                    className={`hosts-source-button${selectedId === profile.id ? " is-selected" : ""}`}
                    onClick={() => onSelect(profile)}
                    disabled={disabled}
                    aria-pressed={selectedId === profile.id}
                    aria-label={profile.name}
                  >
                    <span
                      className={`hosts-row-icon${current ? " is-current" : ""}`}
                    >
                      {current ? (
                        <CheckCircle2 size={16} />
                      ) : (
                        <Network size={16} />
                      )}
                    </span>
                    <span className="hosts-source-info">
                      <strong title={profile.name}>{profile.name}</strong>
                      <small>
                        {t("entriesCount", {
                          count: hostsStats(profile.content).active,
                        })}
                        {current && (
                          <span className="hosts-current-label">
                            {t("systemUsing")}
                          </span>
                        )}
                      </small>
                    </span>
                    {selectedId === profile.id && <ChevronRight size={14} />}
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </div>
      <footer className="hosts-library-footer">
        <ShieldCheck size={14} />
        <span>{t("localProfilesHint")}</span>
      </footer>
    </aside>
  );
}
