import { BookOpenText, ChevronRight, FilePenLine, GitBranch, ListChecks, Network, ShieldCheck } from "lucide-react";
import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import type { ReverseDocBuiltinTool } from "../../lib/capabilities/types";

const groups: ReverseDocBuiltinTool["group"][] = ["evidence", "research", "documents", "quality"];
const groupIcons = { evidence: GitBranch, research: Network, documents: FilePenLine, quality: ListChecks };

export default function ReverseDocBuiltinDetail({ tools, toolName }: { tools: ReverseDocBuiltinTool[]; toolName?: string }) {
  const { t } = useTranslation("capabilities");
  const target = useRef<HTMLLIElement>(null);
  const targetGroup = tools.find(tool => tool.name === toolName)?.group;
  useEffect(() => {
    if (!target.current) return;
    target.current.focus({ preventScroll: true });
    target.current.scrollIntoView({ block: "nearest" });
  }, [toolName, targetGroup]);

  return <section className="cap-detail cap-guide" aria-labelledby="cap-builtin-title">
    <div className="cap-guide-scroll">
      <header className="cap-guide-head">
        <p className="cap-guide-eyebrow"><BookOpenText size={14} aria-hidden="true" />{t("reverseDocBuiltin.referenceTitle")}</p>
        <h2 id="cap-builtin-title">{t("reverseDocBuiltin.title")}</h2>
        <p>{t("reverseDocBuiltin.provision")}</p>
      </header>
      <section className="cap-guide-access">
        <h3><ShieldCheck size={15} aria-hidden="true" />{t("reverseDocBuiltin.accessTitle")}</h3>
        <dl><div><dt>{t("reverseDocBuiltin.lead")}</dt><dd>{t("reverseDocBuiltin.writeScope")}</dd></div>
          <div><dt>{t("reverseDocBuiltin.observers")}</dt><dd>{t("reverseDocBuiltin.readScope")}</dd></div></dl>
      </section>
      <div className="cap-guide-index"><h3>{t("reverseDocBuiltin.index")}</h3><span>{t("reverseDocBuiltin.toolCount", { count: tools.length })}</span></div>
      <div className="cap-guide-grid">{groups.map(group => {
        const items = tools.filter(tool => tool.group === group);
        const Icon = groupIcons[group];
        return <details key={group} className="cap-guide-group" open={group === targetGroup}>
          <summary><span className="cap-guide-group-title"><Icon size={17} aria-hidden="true" /><strong>{t(`reverseDocBuiltin.groups.${group}`)}</strong><span className="cap-guide-count" aria-label={t("reverseDocBuiltin.toolCount", { count: items.length })}>{items.length}</span><ChevronRight className="cap-guide-chevron" size={15} aria-hidden="true" /></span>
            <small>{t(`reverseDocBuiltin.purposes.${group}`)}</small>
            {items.length > 0 && <span className="cap-guide-preview" aria-hidden="true">{items.slice(0, 2).map(tool => <code key={tool.name}>{tool.name}</code>)}</span>}
          </summary>
          {items.length ? <ul className="cap-detail-tools">{items.map(tool => <li className="cap-detail-tool" key={tool.name} ref={tool.name === toolName ? target : undefined} tabIndex={tool.name === toolName ? -1 : undefined}>
            <code>{tool.name}</code>
            <p>{tool.description}</p>
            <p>{t("reverseDocBuiltin.roleLabel", { roles: tool.roles.map(role => t(`reverseDocBuiltin.roles.${role}`)).join(t("reverseDocBuiltin.separator")) })}</p>
            <p>{t("reverseDocBuiltin.conditionLabel", { condition: t(`reverseDocBuiltin.conditions.${tool.condition}`, { defaultValue: tool.condition }) })}</p>
          </li>)}</ul> : <p className="cap-detail-hint">{t("detail.noTools")}</p>}
        </details>;
      })}</div>
    </div>
  </section>;
}
