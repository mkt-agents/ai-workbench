import { useMemo, type ButtonHTMLAttributes, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { readSelectOptions } from "../lib/selectOptions";
import GroupedSelect from "./GroupedSelect";

type Props = Omit<ButtonHTMLAttributes<HTMLButtonElement>, "value" | "onChange" | "children" | "defaultValue"> & {
  value: string | number | undefined;
  children: ReactNode;
  onValueChange: (value: string) => void;
};

/** Native option markup with one shared popup, without imitating a DOM change event. */
export default function Select({ value, children, onValueChange, disabled, hidden, ...triggerProps }: Props) {
  const { t } = useTranslation("common");
  const groups = useMemo(() => readSelectOptions(children), [children]);
  const options = groups.flatMap((group) => group.options);
  const rawValue = String(value ?? "");
  const current = options.find((option) => option.value === rawValue) ?? options.find((option) => !option.disabled);
  if (hidden) return null;
  return <GroupedSelect unwrapped value={rawValue} displayValue={current?.value} groups={groups} onChange={onValueChange}
    disabled={disabled || options.length === 0} triggerProps={{ ...triggerProps, className: `${triggerProps.className ?? "input-field"} unified-select` }}
    ariaLabel={triggerProps["aria-label"]} searchable={options.length > 7 || groups.some((group) => !!group.label)}
    searchPlaceholder={t("select.search")} emptyLabel={t("select.empty")} />;
}
