import { Check, GitBranch, Loader2, User } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { GitAccount } from "../../core/types";
import DropdownMenu from "../DropdownMenu";

export default function CommitIdentityPicker({ name, email, branch, repoName, repoPath, accounts, disabled, busy, onSelect }: {
  name: string;
  email: string;
  branch?: string;
  repoName?: string;
  repoPath?: string;
  accounts: GitAccount[];
  disabled: boolean;
  busy: boolean;
  onSelect: (account: GitAccount) => void;
}) {
  const { t } = useTranslation("git");
  return <div className="git-commit-identity">
    {repoName && <span className="git-commit-current-repo" title={repoPath}>{repoName}</span>}
    {branch && <span className="git-commit-branch" title={branch}><GitBranch size={13} /><span>{branch}</span></span>}
    <DropdownMenu label={t("studio.identityPicker")} triggerClassName="btn btn-secondary btn-small git-identity-picker" disabled={disabled || busy || accounts.length === 0} portal
      items={accounts.map((a) => ({ label: `${a.name} <${a.email}>`, icon: a.name.toLowerCase() === name.toLowerCase() && a.email.toLowerCase() === email.toLowerCase() ? <Check size={13} /> : <User size={13} />, onClick: () => onSelect(a) }))}>
      {busy ? <Loader2 size={13} className="spin" /> : <User size={13} />}<span title={`${name} <${email}>`}>{name || t("repos.noIdentity")}</span>
    </DropdownMenu>
  </div>;
}
