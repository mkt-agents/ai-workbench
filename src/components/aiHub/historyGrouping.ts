import type { AiHubSession } from "../../core/types";
import { isPathUnder, pathKey, projectNameFromPath } from "../../core/pathUtils";
import type { PickerGroup } from "./repoSelection";

export type WorkspaceSessionGroup = {
  key: string;
  name: string;
  path: string | null;
  workspace?: PickerGroup;
  kind: "workspace" | "general" | "unassigned";
  sessions: AiHubSession[];
};

export function defaultVisibleSessions(sessions: AiHubSession[], activeId: string | null) {
  return sessions.filter((session, index) => index < 5 || session.id === activeId);
}

export function historyGroupExpanded(
  group: WorkspaceSessionGroup,
  currentKey: string | undefined,
  overrides: Record<string, boolean>,
  searching: boolean,
): boolean {
  return overrides[group.key] ?? (searching || group.key === currentKey || (!currentKey && group.kind !== "workspace"));
}

/** Match the most specific known workspace; never classify legacy chats by their title. */
export function workspaceHistoryGroups(sessions: AiHubSession[], workspaces: PickerGroup[]): WorkspaceSessionGroup[] {
  const groups: WorkspaceSessionGroup[] = [];
  const seen = new Set<string>();
  for (const workspace of workspaces) {
    const identity = workspace.path ? pathKey(workspace.path) : workspace.key;
    if (seen.has(identity)) continue;
    seen.add(identity);
    groups.push({ key: workspace.key, name: workspace.name, path: workspace.path, workspace, kind: "workspace", sessions: [] });
  }
  for (const session of [...sessions].sort((a, b) => timestamp(b) - timestamp(a))) {
    const root = session.scope?.root;
    let group: WorkspaceSessionGroup | undefined;
    if (root) {
      group = groups.filter((item) => item.path && (pathKey(root) === pathKey(item.path) || isPathUnder(root, item.path)))
        .sort((a, b) => pathKey(b.path ?? "").length - pathKey(a.path ?? "").length)[0];
      if (!group) {
        group = { key: `saved:${pathKey(root)}`, name: projectNameFromPath(root), path: root, kind: "workspace", sessions: [] };
        groups.push(group);
      }
    } else {
      const kind = session.scope ? "general" : "unassigned";
      group = groups.find((item) => item.kind === kind);
      if (!group) { group = { key: kind, name: "", path: null, kind, sessions: [] }; groups.push(group); }
    }
    group.sessions.push(session);
  }
  return groups;
}

function timestamp(session: AiHubSession): number {
  const value = Date.parse(session.updatedAt);
  return Number.isFinite(value) ? value : 0;
}
