import { Children, Fragment, isValidElement, type ReactNode } from "react";
import type { GroupedSelectGroup, GroupedSelectOption } from "../components/GroupedSelect";

type ChoiceProps = { children?: ReactNode; value?: string | number; label?: string; disabled?: boolean; hidden?: boolean; title?: string };

function textContent(children: ReactNode): string {
  let text = "";
  Children.forEach(children, (child) => {
    if (typeof child === "string" || typeof child === "number") text += child;
    else if (isValidElement<ChoiceProps>(child)) text += textContent(child.props.children);
  });
  return text;
}

/** Preserve native option order and value semantics while rendering the shared themed picker. */
export function readSelectOptions(children: ReactNode): GroupedSelectGroup[] {
  const groups: GroupedSelectGroup[] = [];
  let loose: GroupedSelectGroup | undefined;
  const visit = (nodes: ReactNode, group?: GroupedSelectGroup, disabled = false) => {
    Children.forEach(nodes, (node) => {
      if (!isValidElement<ChoiceProps>(node)) return;
      if (node.type === Fragment) { visit(node.props.children, group, disabled); return; }
      if (node.type === "optgroup") {
        const next = { key: `group-${groups.length}`, label: node.props.label ?? "", options: [] as GroupedSelectOption[] };
        groups.push(next);
        loose = undefined;
        visit(node.props.children, next, disabled || !!node.props.disabled);
      } else if (node.type === "option") {
        if (node.props.hidden) return;
        const label = node.props.label ?? textContent(node.props.children);
        const option: GroupedSelectOption = { value: String(node.props.value ?? textContent(node.props.children)), label, disabled: disabled || !!node.props.disabled };
        if (!group && !loose) { loose = { key: `group-${groups.length}`, label: "", options: [] }; groups.push(loose); }
        (group ?? loose)?.options.push(option);
      }
    });
  };
  visit(children);
  return groups;
}
