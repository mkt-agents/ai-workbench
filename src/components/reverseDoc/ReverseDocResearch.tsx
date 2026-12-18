import { useTranslation } from "react-i18next";
import { Bot, Check, ChevronRight, CircleAlert, Clock3, FileDiff, GitFork, History, ListChecks, Loader2, Pause } from "lucide-react";
import type { ReverseDocDetails, ReverseDocResearchTask, ReverseDocRun, ReverseDocSessionTurn } from "../../lib/reverseDoc";

const taskIcons = { queued: Clock3, running: Loader2, completed: Check, failed: CircleAlert, interrupted: Pause };

export function SessionStatus({ run, onOpen }: { run: ReverseDocRun; onOpen?: (trigger: HTMLButtonElement) => void }) {
  const { t } = useTranslation("reverseDoc");
  const writer = run.sessionTurns?.filter(turn => turn.phase !== "quality");
  if (!writer?.length) return null;
  const reused = writer.filter(turn => turn.action === "reuse" || turn.action === "resume").length;
  return (
    <div className="rd-research-heading rd-session-status">
      <div role="status">
        <b><Bot size={15} aria-hidden="true" />{t("session.writer", { count: writer.length })}</b>
        <span>{t("session.reused", { count: reused })}</span>
        {run.knowledgeHits != null && <span>{t("session.hits", { count: run.knowledgeHits })}</span>}
        {run.pendingCount != null && <span data-pending={run.pendingCount > 0}>{t("session.pending", { count: run.pendingCount })}</span>}
      </div>
      {onOpen && <button type="button" aria-haspopup="dialog" onClick={event => onOpen(event.currentTarget)}>
        {t("research.view")}<ChevronRight size={13} />
      </button>}
    </div>
  );
}

function delta(total: number, previous?: number) {
  if (previous == null || previous === total) return "";
  return ` (${total > previous ? "+" : ""}${total - previous})`;
}

function SessionTimeline({ turns, running }: { turns: ReverseDocSessionTurn[]; running: boolean }) {
  const { t } = useTranslation("reverseDoc");
  let lastFinished: ReverseDocSessionTurn | undefined;
  return (
    <section>
      <h4><History size={15} />{t("session.timeline")}</h4>
      <ol className="rd-session-timeline">
        {turns.map((turn, index) => {
          const previous = lastFinished;
          if (turn.finished) lastFinished = turn;
          const active = running && !turn.finished && index === turns.length - 1;
          return <li key={index} data-active={active}>
            <div className="rd-research-heading">
              <time>{turn.at}</time>
              <b>{t(`session.phase.${turn.phase}`, { defaultValue: turn.phase })}</b>
              <span>{t(`session.action.${turn.action}`, { defaultValue: turn.action })}</span>
              {turn.finished ? <small>
                {t("session.sources", { count: turn.evidenceCount })}{delta(turn.evidenceCount, previous?.evidenceCount)}
                {" · "}{t("review.fileCount", { count: turn.files })}{delta(turn.files, previous?.files)}
              </small> : <small>{t(active ? "session.running" : "session.incomplete")}</small>}
            </div>
            {turn.reason && <p className="rd-run-detail">{turn.reason}</p>}
          </li>;
        })}
      </ol>
    </section>
  );
}

function TaskLabel({ task }: { task: ReverseDocResearchTask }) {
  const { t } = useTranslation("reverseDoc");
  const Icon = taskIcons[task.status] ?? Clock3;
  return (
    <span className="rd-research-task" data-state={task.status}>
      <Icon size={13} className={task.status === "running" ? "spin" : undefined} aria-hidden="true" />
      <span title={task.goal}>{task.goal}</span>
      <small>{t(`research.status.${task.status}`, { defaultValue: task.status })}</small>
    </span>
  );
}

export function ResearchPreview({ run, onOpen }: { run: ReverseDocRun; onOpen: (trigger: HTMLButtonElement) => void }) {
  const { t } = useTranslation("reverseDoc");
  const tasks = run.researchTasks ?? [];
  const active = tasks.filter(task => task.status === "running");
  const recent = tasks.filter(task => task.status !== "running").reverse();
  const visible = [...active, ...recent].slice(0, 3);
  return (
    <section className="rd-research-preview">
      <div className="rd-research-heading">
        {!!tasks.length && <h4><GitFork size={14} />{t("research.parallel")}</h4>}
        {!!tasks.length && !!run.researchLimit && <span role="status">{t("research.active", { count: active.length, limit: run.researchLimit })}</span>}
        <button type="button" aria-haspopup="dialog" onClick={event => onOpen(event.currentTarget)}>
          {t("research.view")}<ChevronRight size={13} />
        </button>
      </div>
      {visible.map(task => <TaskLabel key={task.id} task={task} />)}
      {tasks.length > visible.length && <small>{t("research.more", { count: tasks.length - visible.length })}</small>}
    </section>
  );
}

export default function ReverseDocResearch({ run, details, onOpenDiff }: {
  run: ReverseDocRun;
  details: ReverseDocDetails;
  onOpenDiff: (path: string) => void;
}) {
  const { t } = useTranslation("reverseDoc");
  const legacy = Object.entries(details.legacyAnalysis ?? {});
  const tasks = run.researchTasks ?? [];
  const findings = details.findings ?? [];
  if (!run.sessionTurns?.length && !run.researchPlan && !tasks.length && !findings.length && !legacy.length) {
    return <p className="rd-muted">{t("research.empty")}</p>;
  }
  return (
    <div className="rd-research">
      {!!run.sessionTurns?.length && <SessionTimeline turns={run.sessionTurns} running={run.status === "running"} />}
      {run.researchPlan && <section>
        <h4><ListChecks size={15} />{t("research.plan")}</h4>
        <p className="rd-run-detail">{run.researchPlan}</p>
      </section>}
      {!!tasks.length && <section>
        <h4><GitFork size={15} />{t("research.tasks", { count: tasks.length })}</h4>
        {tasks.map(task => {
          const result = details.results?.[task.id];
          return <details key={task.id}>
            <summary><TaskLabel task={task} /></summary>
            {!!task.services.length && <p className="rd-muted">{t("research.services")} · {task.services.join(" · ")}</p>}
            <p className="rd-run-detail">{result || t("research.noResult")}</p>
          </details>;
        })}
      </section>}
      {!!findings.length && <section>
        <h4>{t("research.findings", { count: findings.length })}</h4>
        {findings.map(finding => {
          const verifiedFiles = finding.verifiedDocuments?.filter(path => run.files.includes(path)) ?? [];
          return <article key={finding.topic}>
            <div className="rd-research-heading">
              <b>{finding.topic}</b>
              {finding.disposition && <span>{t(`research.disposition.${finding.disposition}`)}</span>}
              <small data-impact={finding.impact}>{t(`research.impact.${finding.impact}`, { defaultValue: finding.impact })}</small>
            </div>
            <p className="rd-run-detail">{finding.conclusion}</p>
            {finding.section && <p className="rd-muted">{t("research.section", { section: finding.section })}</p>}
            {finding.reason && <p className="rd-run-detail">{finding.reason}</p>}
            {!!finding.services.length && <p className="rd-muted">{t("research.services")} · {finding.services.join(" · ")}</p>}
            {run.status !== "running" && !!verifiedFiles.length && <div className="rd-research-heading">
              <span>{t("research.verifiedDiffs")}</span>
              {verifiedFiles.map(path => <button key={path} type="button" onClick={() => onOpenDiff(path)}>
                <FileDiff size={13} /><span className="rd-code">{path}</span>
              </button>)}
            </div>}
            {!!(finding.evidence.length || finding.documents.length) && <details>
              <summary>{t("research.references")}</summary>
              {finding.evidence.map(item => <code key={item}>{item}</code>)}
              {finding.locations?.length
                ? finding.locations.map(({ path, startLine, endLine }) => {
                  const reference = `${path}:L${startLine}-L${endLine}`;
                  return <code key={reference}>{reference}</code>;
                })
                : finding.documents.map(path => <code key={path}>{path}</code>)}
            </details>}
          </article>;
        })}
      </section>}
      {!!legacy.length && <section>
        <h4>{t("research.legacy")}</h4>
        {legacy.map(([name, note]) => <details key={name}>
          <summary>{name}</summary><p className="rd-run-detail">{note}</p>
        </details>)}
      </section>}
    </div>
  );
}
