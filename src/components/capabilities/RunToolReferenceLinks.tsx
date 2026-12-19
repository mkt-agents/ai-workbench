import { BookOpenText, ChevronRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { ReverseDocBuiltinTool } from "../../lib/capabilities/types";

interface Props {
  tools: ReverseDocBuiltinTool[];
  query: string;
  onOpen: (toolName?: string) => void;
  disabled?: boolean;
  selected?: boolean;
  selectedTool?: string;
}

export default function RunToolReferenceLinks({ tools, query, onOpen, disabled, selected, selectedTool }: Props) {
  const { t } = useTranslation("capabilities");
  const search = query.trim().toLowerCase();
  const matches = search ? tools.filter(tool =>
    tool.name.toLowerCase().includes(search) || tool.description.toLowerCase().includes(search)
  ) : [];

  return <nav className="cap-tool-reference" aria-label={t("reverseDocBuiltin.referenceTitle")}>
    {matches.length > 0 && <><h2>{t("reverseDocBuiltin.matchLabel")}</h2><ul className="cap-reference-matches" aria-label={t("reverseDocBuiltin.matchLabel")}>
      {matches.map(tool => <li key={tool.name}>
        <button type="button" className="cap-reference-link" disabled={disabled} aria-current={selectedTool === tool.name ? "location" : undefined} aria-label={tool.name} onClick={() => onOpen(tool.name)}>
          <span><code>{tool.name}</code><small>{tool.description}</small></span><ChevronRight size={13} aria-hidden="true" />
        </button>
      </li>)}
    </ul></>}
    <button type="button" className="cap-reference-link cap-reference-overview" aria-current={selected ? "page" : undefined} disabled={disabled} onClick={() => onOpen()}>
      <BookOpenText size={18} aria-hidden="true" /><span><strong>{t("reverseDocBuiltin.referenceTitle")}</strong><small>{t("reverseDocBuiltin.overview", { count: tools.length })}</small></span><ChevronRight size={14} aria-hidden="true" />
    </button>
  </nav>;
}
