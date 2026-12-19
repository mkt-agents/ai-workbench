import { useTranslation } from "react-i18next";
import type { CapabilityCheck } from "../../lib/capabilities/types";

export default function CapabilityMcpTools({ check }: { check?: CapabilityCheck }) {
  const { t, i18n } = useTranslation("capabilities");
  if (!check) return <p className="cap-detail-hint">{t("detail.mcp.unchecked")}</p>;

  const { checkedAt, reverseDocTools } = check;
  return <>
    <time dateTime={checkedAt}>{t("detail.check.checkedAt", { time: new Date(checkedAt).toLocaleString(i18n.language) })}</time>
    {!check.ok ? <p className="cap-detail-alert" role="status">{t("detail.mcp.failed")} {check.message}</p> : <>
      <section className="cap-detail-section">
        <h3>{t("detail.mcp.declaredTools", { count: check.tools.length })}</h3>
        {check.tools.length ? <ul className="cap-detail-tools">{check.tools.map((tool, index) => <li className="cap-detail-tool" key={index}>
          <code>{tool.name}</code>{tool.description && <p>{tool.description}</p>}
        </li>)}</ul> : <p className="cap-detail-hint">{t("detail.noTools")}</p>}
      </section>
      <section className="cap-detail-section">
        <h3>{reverseDocTools ? t("detail.mcp.readonlyToolsCount", { count: reverseDocTools.length }) : t("detail.mcp.readonlyTools")}</h3>
        <p className="cap-detail-hint">{t("detail.mcp.permissionHint")}</p>
        {reverseDocTools?.length ? <ul className="cap-detail-tools">{reverseDocTools.map(name => <li className="cap-detail-tool" key={name}><code>{name}</code></li>)}</ul>
          : <p className="cap-detail-hint">{t(reverseDocTools ? "detail.mcp.noReadonlyTools" : "detail.mcp.legacyCheck")}</p>}
      </section>
    </>}
  </>;
}
