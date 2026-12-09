import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { CalendarDays, ChevronDown, Target } from "lucide-react";
import type { WorkTask } from "../../core/types";
import WorkTodoCalMonthHead from "./WorkTodoCalMonthHead";
import WorkTodoTrend from "./WorkTodoTrend";
import { completedInRange, countsForDashboard, openCountByDate, sumCompletedInRange } from "./selectors";
import { monthGrid, weekdayShortLabels } from "./utils";

export default function WorkTodoSummary({ todayKey, locale, workTasks, onDate, onCompletedDate, selectedDate }: {
  todayKey: string; locale: string; workTasks: WorkTask[]; onDate: (date: string) => void;
  selectedDate: string; onCompletedDate: (date: string) => void;
}) {
  const { t } = useTranslation("workTodo");
  const [year, month] = todayKey.split("-").map(Number);
  const [calMonth, setCalMonth] = useState({ y: year, m: month - 1 });
  useEffect(() => {
    const [y, m] = (selectedDate || todayKey).split("-").map(Number);
    setCalMonth({ y, m: m - 1 });
  }, [selectedDate, todayKey]);
  const counts = useMemo(() => countsForDashboard(workTasks, todayKey), [workTasks, todayKey]);
  const marks = useMemo(() => openCountByDate(workTasks), [workTasks]);
  const trend = useMemo(() => completedInRange(workTasks, todayKey, 14), [workTasks, todayKey]);
  const weekDone = useMemo(() => sumCompletedInRange(workTasks, todayKey, 7), [workTasks, todayKey]);
  const total = counts.todayTotal;
  return <aside className="wt-summary work-todo-scroll" aria-label={t("scheduleSummary")}>
    <section className="card wt-calendar">
      <div className="wt-side-heading"><CalendarDays size={14} /><h2>{t("scheduleCalendar")}</h2></div>
      <WorkTodoCalMonthHead calMonth={calMonth} setCalMonth={setCalMonth} locale={locale} anchorYear={year} />
      <div className="work-todo-cal-weekdays">{weekdayShortLabels(locale).map((label, i) => <span key={i}>{label}</span>)}</div>
      <div className="work-todo-cal-grid">{monthGrid(calMonth.y, calMonth.m).map((date, i) => date ?
        <button key={date} type="button" aria-label={date} title={t("dashCalOpen", { count: marks.get(date) || 0 })}
          aria-current={date === todayKey ? "date" : undefined}
          aria-pressed={date === selectedDate}
          className={`work-todo-cal-day${date === todayKey ? " is-today" : ""}${date === selectedDate ? " is-selected" : ""}`} onClick={() => onDate(date)}>
          {Number(date.slice(8))}{!!marks.get(date) && <i className="wt-calendar-dot" />}</button>
        : <span key={`pad-${i}`} className="work-todo-cal-pad" />)}</div>
      <button type="button" className="wt-text-button wt-calendar-today" onClick={() => {
        setCalMonth({ y: year, m: month - 1 }); onDate(todayKey);
      }}>{t("backToday")}</button>
      <p className="wt-side-hint">{t("calendarHint")}</p>
    </section>
    <section className="card wt-summary-progress">
      <div className="wt-side-heading"><Target size={14} /><h2>{t("dashOverview")}</h2></div>
      <div className="wt-progress-value">{total ? <><strong>{counts.todayDone}</strong><span>/ {total}</span></> : <span>{t("todayUnplanned")}</span>}</div>
      {total > 0 && <progress max={total} value={counts.todayDone} aria-label={t("dayProgress")} />}
      <p className="wt-side-hint">{t("dashHeroWeek", { count: weekDone })}</p>
    </section>
    <details className="card wt-trend-details"><summary><span>{t("dashTrendTitle")}</span><ChevronDown size={13} /></summary>
      <WorkTodoTrend days={trend} todayKey={todayKey} onDayClick={onCompletedDate} /></details>
  </aside>;
}
