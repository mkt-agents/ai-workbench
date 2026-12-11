import Select from "./Select";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Blocks } from "lucide-react";
import { useGlobalStore } from "../core/store";
import TianjiApiSettingsCard from "./TianjiApiSettingsCard";
import { openCapabilityCenter } from "../lib/capabilities/navigation";

type NetGroup = "web" | "mcp" | "tianjiApi";
const NET_SEARCH_KEYS: Record<NetGroup, string[]> = {
  web: ["net.groupFetch", "net.groupSearch", "aiHub.webTier", "aiHub.webTierHint", "aiHub.webAllow", "aiHub.webAllowHint", "aiHub.webSearchProvider", "aiHub.webSearchKey", "aiHub.webSearchHint"],
  mcp: ["tabs.groupMcp", "aiHub.mcpEnabled", "aiHub.mcpEnabledHint", "aiHub.manageMcp", "aiHub.mcpCentralHint"],
  tianjiApi: ["tabs.groupTianjiApi", "tianjiApi.hint", "tianjiApi.port", "tianjiApi.apiKey"],
};
export function matchingNetGroups(query: string, translate: (key: string) => string): NetGroup[] {
  const terms = query.toLocaleLowerCase().trim().split(/\s+/).filter(Boolean);
  return (Object.keys(NET_SEARCH_KEYS) as NetGroup[]).filter((id) => {
    const text = [id, ...NET_SEARCH_KEYS[id].map(translate), id === "web" ? "Brave Tavily" : ""].join(" ").toLocaleLowerCase();
    return terms.every((term) => text.includes(term));
  });
}

/** "docs.rs, *.anthropic.com\nhttps://x.dev/a" → 去重、去协议、只留主机名。 */
function parseDomainList(raw: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of raw.split(/[\s,;]+/)) {
    const host = part.trim().toLowerCase().replace(/^https?:\/\//, "").split("/")[0];
    if (!host || seen.has(host)) continue;
    seen.add(host);
    out.push(host);
  }
  return out;
}

/** 天玑设置的联网扩展面板，包含网页、MCP 和 API 配置。 */
export default function NetExtensionPanel({ active, searchQuery = "" }: { active: boolean; searchQuery?: string }) {
  const { t } = useTranslation("settings");
  const settings = useGlobalStore((s) => s.settings);
  const setSettings = useGlobalStore((s) => s.setSettings);
  const mcpServers = useGlobalStore((s) => s.mcpServers);

  const [netGroup, setNetGroup] = useState<"web" | "mcp" | "tianjiApi">("web");
  const searching = !!searchQuery.trim();
  const matching = matchingNetGroups(searchQuery, t);
  const visible = (id: NetGroup) => searching ? matching.includes(id) : netGroup === id;

  // 抓取白名单：输入期间不被外部改动覆盖
  const [webAllowDraft, setWebAllowDraft] = useState((settings.agentWebAllow ?? []).join(", "));
  const webAllowFocused = useRef(false);
  const savedWebAllow = (settings.agentWebAllow ?? []).join(", ");
  useEffect(() => {
    if (!webAllowFocused.current) setWebAllowDraft(savedWebAllow);
  }, [savedWebAllow]);


  return (
    <>
          <div className="tianji-settings-tabs tianji-net-tabs" role="tablist" aria-label={t("net.title")} hidden={searching}>
            {(
              [
                ["web", "tabs.groupWeb"],
                ["mcp", "tabs.groupMcp"],
                ["tianjiApi", "tabs.groupTianjiApi"],
              ] as const
            ).map(([id, labelKey]) => (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={netGroup === id}
                id={`tianji-net-tab-${id}`}
                aria-controls={`tianji-net-panel-${id}`}
                tabIndex={netGroup === id ? 0 : -1}
                className={netGroup === id ? "is-active" : ""}
                onClick={() => setNetGroup(id)}
                onKeyDown={(event) => {
                  const groups = ["web", "mcp", "tianjiApi"] as const;
                  const index = groups.indexOf(id);
                  const next = event.key === "ArrowRight" ? (index + 1) % groups.length : event.key === "ArrowLeft" ? (index + groups.length - 1) % groups.length : event.key === "Home" ? 0 : event.key === "End" ? groups.length - 1 : -1;
                  if (next < 0) return;
                  event.preventDefault();
                  setNetGroup(groups[next]);
                  document.getElementById(`tianji-net-tab-${groups[next]}`)?.focus();
                }}
              >
                {t(labelKey)}
              </button>
            ))}
          </div>

          <section className="hub-group" role={searching ? "region" : "tabpanel"} id="tianji-net-panel-web" aria-label={t("tabs.groupWeb")} hidden={!visible("web")}>
            <div className="net-panel">
              <div className="hub-group-title">{t("net.groupFetch")}</div>
              <div className="net-grid is-single">
                <div className="net-field is-compact">
                  <span className="setting-label">{t("aiHub.webTier")}</span>
                  <Select
                    className="input-field"
                    aria-label={t("aiHub.webTier")}
                    value={settings.agentWebTier || "allowlist"}
                    onValueChange={value => setSettings({ agentWebTier: value })}
                  >
                    <option value="off">{t("aiHub.webTierOff")}</option>
                    <option value="allowlist">{t("aiHub.webTierAllowlist")}</option>
                    <option value="open">{t("aiHub.webTierOpen")}</option>
                  </Select>
                  <p className="setting-hint">{t("aiHub.webTierHint")}</p>
                </div>
                <div className="net-field">
                  <span className="setting-label">{t("aiHub.webAllow")}</span>
                  <textarea
                    className="input-field net-textarea"
                    aria-label={t("aiHub.webAllow")}
                    rows={2}
                    spellCheck={false}
                    value={webAllowDraft}
                    placeholder={t("aiHub.webAllowPlaceholder")}
                    onFocus={() => {
                      webAllowFocused.current = true;
                    }}
                    onChange={(e) => setWebAllowDraft(e.target.value)}
                    onBlur={() => {
                      webAllowFocused.current = false;
                      const next = parseDomainList(webAllowDraft);
                      if (next.join(",") !== (settings.agentWebAllow ?? []).join(",")) {
                        setSettings({ agentWebAllow: next });
                      }
                    }}
                  />
                  <p className="setting-hint">{t("aiHub.webAllowHint")}</p>
                </div>
              </div>
            </div>
            <div className="net-panel">
              <div className="hub-group-title">{t("net.groupSearch")}</div>
              <div className="net-grid is-single">
                <div className="net-field is-compact">
                  <span className="setting-label">{t("aiHub.webSearchProvider")}</span>
                  <Select
                    className="input-field"
                    aria-label={t("aiHub.webSearchProvider")}
                    value={settings.agentWebSearchProvider || ""}
                    onValueChange={value => setSettings({ agentWebSearchProvider: value })}
                  >
                    <option value="">{t("aiHub.webSearchNone")}</option>
                    <option value="brave">{t("aiHub.webSearchBrave")}</option>
                    <option value="tavily">{t("aiHub.webSearchTavily")}</option>
                  </Select>
                </div>
                <div className="net-field">
                  <span className="setting-label">{t("aiHub.webSearchKey")}</span>
                  <input
                    className="input-field"
                    aria-label={t("aiHub.webSearchKey")}
                    type="password"
                    autoComplete="off"
                    disabled={!settings.agentWebSearchProvider}
                    value={settings.agentWebSearchKey || ""}
                    placeholder={t("aiHub.webSearchKeyPlaceholder")}
                    onChange={(e) => setSettings({ agentWebSearchKey: e.target.value })}
                  />
                  <p className="setting-hint">{t("aiHub.webSearchHint")}</p>
                </div>
              </div>
            </div>
          </section>

          <section className="hub-group" role={searching ? "region" : "tabpanel"} id="tianji-net-panel-mcp" aria-label={t("tabs.groupMcp")} hidden={!visible("mcp")}>
            <div className="net-panel">
              <div className="hub-group-title">{t("net.groupMcpSwitch")}</div>
              <div className="setting-item">
                <div className="setting-row">
                  <span className="setting-label">{t("aiHub.mcpEnabled")}</span>
                  <label className="toggle">
                    <input
                      type="checkbox"
                      aria-label={t("aiHub.mcpEnabled")}
                      checked={settings.agentMcpEnabled !== false}
                      onChange={(e) => setSettings({ agentMcpEnabled: e.target.checked })}
                    />
                    <span className="toggle-slider" />
                  </label>
                </div>
                <p className="setting-hint">{t("aiHub.mcpEnabledHint")}</p>
              </div>
              <div className="hub-group-title">{t("net.groupMcpServers")}</div>
              <div className="setting-item">
                <p className="setting-hint">{t("aiHub.mcpSummary", { count: mcpServers.filter(server => server.enabled).length, total: mcpServers.length })}</p>
                <p className="setting-hint">{t("aiHub.mcpCentralHint")}</p>
                <button type="button" className="btn btn-secondary btn-small" onClick={() => openCapabilityCenter({ kind: "mcp", returnTo: "settings/tianji" })}><Blocks size={13} />{t("aiHub.manageMcp")}</button>
              </div>
            </div>
          </section>

          <section className="hub-group" role={searching ? "region" : "tabpanel"} id="tianji-net-panel-tianjiApi" aria-label={t("tabs.groupTianjiApi")} hidden={!visible("tianjiApi")}>
            <TianjiApiSettingsCard active={active && visible("tianjiApi")} />
          </section>

    </>
  );
}
