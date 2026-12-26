import { useTranslation } from "react-i18next";
import type { CapabilityResourceSummary } from "../../lib/capabilities/types";
import { profileBindingSummary, resourceUnavailable } from "../../lib/im/profileEditor";
import type { ImProfile } from "../../lib/im/types";

export default function ImAccountResourceSummary({ profile, resources, failed }: {
  profile: ImProfile;
  resources?: CapabilityResourceSummary[];
  failed: boolean;
}) {
  const { t } = useTranslation("imBot");
  const { t: tc } = useTranslation("capabilities");
  if (profile.skillNames.length + (profile.skillPackageBindings?.length || 0) + profile.connectorIds.length === 0) {
    return <p className="im-account-resource-message">{t("accounts.noBoundResources")}</p>;
  }
  if (!resources) return <p className="im-account-resource-message" role="status">{t(failed ? "accounts.bindingStatusUnavailable" : "loading")}</p>;
  const summary = profileBindingSummary(profile, resources);
  return <dl className="im-account-resource-summary">
    {(["skills", "connectors"] as const).map(kind => <div key={kind}>
      <dt>{t("tabs." + kind)}</dt>
      <dd>{summary[kind].length ? <ul>{summary[kind].map((item, index) => {
        const warning = item.outsideScope ? t("workbench.outsideWorkspace") : resourceUnavailable(item.status) ? tc("statuses." + item.status) : item.needsReview ? t("workbench.packages.stale") : "";
        return <li className={warning ? "is-warning" : undefined} key={item.id + ":" + index}>
          <span>{item.name}</span>{warning ? <small>{warning}</small> : null}
        </li>;
      })}</ul> : t("none")}</dd>
    </div>)}
  </dl>;
}
