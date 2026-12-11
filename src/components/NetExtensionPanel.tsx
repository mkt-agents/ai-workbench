import Select from "./Select";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Blocks } from "lucide-react";
import { useGlobalStore } from "../core/store";
import TianjiApiSettingsCard from "./TianjiApiSettingsCard";
import { openCapabilityCenter } from "../lib/capabilities/navigation";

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
export default function NetExtensionPanel({ active }: { active: boolean }) {
  const { t } = useTranslation("settings");
  const settings = useGlobalStore((s) => s.settings);
  const setSettings = useGlobalStore((s) => s.setSettings);
  const mcpServers = useGlobalStore((s) => s.mcpServers);

  const [netGroup, setNetGroup] = useState<"web" | "mcp" | "tianjiApi">("web");

  // 抓取白名单：输入期间不被外部改动覆盖
  const [webAllowDraft, setWebAllowDraft] = useState((settings.agentWebAllow ?? []).join(", "));
  const webAllowFocused = useRef(false);
  const savedWebAllow = (settings.agentWebAllow ?? []).join(", ");
  useEffect(() => {
    if (!webAllowFocused.current) setWebAllowDraft(savedWebAllow);
  }, [savedWebAllow]);


  return (
    <>
          <div className="hub-tabs" role="tablist" aria-label={t("net.title")}>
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
                className={`hub-tab${netGroup === id ? " is-active" : ""}`}
                onClick={() => setNetGroup(id)}
              >
                {t(labelKey)}
              </button>
            ))}
          </div>

          <section className="hub-group" hidden={netGroup !== "web"}>
            <div className="net-panel">
              <div className="hub-group-title">{t("net.groupFetch")}</div>
              <div className="net-grid is-single">
                <div className="net-field is-compact">
                  <span className="setting-label">{t("aiHub.webTier")}</span>
                  <Select
                    className="input-field"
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

          <section className="hub-group" hidden={netGroup !== "mcp"}>
            <div className="net-panel">
              <div className="hub-group-title">{t("net.groupMcpSwitch")}</div>
              <div className="setting-item">
                <div className="setting-row">
                  <span className="setting-label">{t("aiHub.mcpEnabled")}</span>
                  <label className="toggle">
                    <input
                      type="checkbox"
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

          <section className="hub-group" hidden={netGroup !== "tianjiApi"}>
            <TianjiApiSettingsCard active={active && netGroup === "tianjiApi"} />
          </section>

    </>
  );
}
