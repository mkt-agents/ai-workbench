import Select from "../Select";
import { useEffect, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, Plus } from "lucide-react";
import { isEnterSubmit, shiftDateKey } from "./utils";

export default function WorkTodoComposer({ todayKey, defaultDate, inputRef, onAdd, onError }: {
  todayKey: string;
  defaultDate: string;
  inputRef: RefObject<HTMLInputElement>;
  onAdd: (title: string, date: string | null, extras: { tags: string; notes: string }) => Promise<void>;
  onError: (error: string) => void;
}) {
  const { t } = useTranslation("workTodo");
  const [title, setTitle] = useState("");
  const [date, setDate] = useState(defaultDate);
  const [customDate, setCustomDate] = useState(false);
  const [tags, setTags] = useState("");
  const [notes, setNotes] = useState("");
  const [details, setDetails] = useState(false);
  const [busy, setBusy] = useState(false);
  useEffect(() => { setDate(defaultDate); setCustomDate(false); }, [defaultDate]);
  const presets = [todayKey, shiftDateKey(todayKey, 1), ""];
  const dateChoice = customDate || !presets.includes(date) ? "custom" : date;
  const submit = async () => {
    if (!title.trim() || busy || dateChoice === "custom" && !date) return;
    setBusy(true);
    try {
      await onAdd(title.trim(), date || null, { tags: tags.trim(), notes: notes.trim() });
      setTitle(""); setTags(""); setNotes("");
    } catch (error) { onError(String(error)); }
    finally {
      setBusy(false);
      inputRef.current?.focus();
    }
  };
  return <section className="wt-composer" aria-label={t("composeHeading")}>
    <div className="wt-compose-line">
      <Plus size={17} aria-hidden />
      <input ref={inputRef} className="wt-compose-input" value={title} readOnly={busy}
        aria-label={t("quickTitle")} placeholder={t("quickPlaceholder")}
        onChange={e => setTitle(e.target.value)} onKeyDown={e => {
          if (isEnterSubmit(e)) { e.preventDefault(); void submit(); }
        }} />
      <Select className="input-field wt-date-select" aria-label={t("workDate")} value={dateChoice}
        disabled={busy} onValueChange={value => {
          setCustomDate(value === "custom");
          setDate(value === "custom" ? shiftDateKey(todayKey, 2) : value);
        }}>
        <option value={todayKey}>{t("goToday")}</option>
        <option value={shiftDateKey(todayKey, 1)}>{t("tomorrow")}</option>
        <option value="">{t("colBacklog")}</option>
        <option value="custom">{t("customDate")}</option>
      </Select>
      {dateChoice === "custom" && <input className="input-field wt-date-input" type="date"
        aria-label={t("customDate")} value={date} required disabled={busy} onChange={e => setDate(e.target.value)} />}
      <button className="wt-details-toggle" type="button" aria-expanded={details} disabled={busy}
        onClick={() => setDetails(v => !v)} title={t("addDetails")}>
        <ChevronDown size={14} /><span>{t("addDetails")}</span>
      </button>
      <button type="button" className="btn btn-primary btn-small" disabled={!title.trim() || busy || dateChoice === "custom" && !date}
        onClick={() => void submit()}><Plus size={13} />{t("add")}</button>
    </div>
    {details && <div className="wt-compose-details">
      <input className="input-field" value={tags} disabled={busy} aria-label={t("tags")}
        placeholder={t("tagsPlaceholder")} onChange={e => setTags(e.target.value)} />
      <textarea className="input-field" value={notes} disabled={busy} aria-label={t("notes")}
        placeholder={t("notesPlaceholder")} rows={2} onChange={e => setNotes(e.target.value)} />
    </div>}
  </section>;
}
