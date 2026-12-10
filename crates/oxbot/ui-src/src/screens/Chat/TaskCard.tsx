// The planner card: the task plan the bot is carrying out, pinned under the
// chat's header while it's open (and for half an hour after it ends). Each
// step with where it is, what shows a done step, and why the plan changed.
// Just for reading: the bot asks on its own cards when it needs the person.
import { useEffect, useState } from "react";
import { useSel } from "../../app/context";
import type { StepKind, StepState, TaskStep, TaskView } from "../../net/protocol";
import { ended, progressText, shownTask } from "../../state/tasks";

const MARK: Record<StepState, string> = {
  done: "✓",
  doing: "●",
  todo: "○",
  failed: "!",
  skipped: "–",
  waiting: "⏸",
  attempted: "?",
};

const STATE_WORD: Record<StepState, string> = {
  done: "Done",
  doing: "Now",
  todo: "To do",
  failed: "Couldn't be done",
  skipped: "Left out",
  waiting: "Waiting",
  attempted: "Checking it went through",
};

const KIND_CHIP: Partial<Record<StepKind, string>> = {
  act: "asks your OK",
  ask: "needs you",
  wait: "waits",
};

/** "Tue, Dec 20, 9:00 AM". */
function when(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: "short", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
}

/** A page address safe to link to. */
function safeUrl(url: string | undefined | null): string | null {
  return url && /^https?:\/\//i.test(url) ? url : null;
}

function Step({ step, current }: { step: TaskStep; current: boolean }) {
  const chip = KIND_CHIP[step.kind];
  const link = safeUrl(step.evidence?.url);
  return (
    <li className={`task-step task-step-${step.state}${current ? " task-step-current" : ""}`}>
      <span className="task-mark" role="img" aria-label={STATE_WORD[step.state]}>{MARK[step.state]}</span>
      <div className="task-step-body">
        <div className="task-step-text">
          {step.text}
          {chip ? <span className="task-chip">{chip}</span> : null}
        </div>
        {step.evidence?.note || link ? (
          <div className="task-evidence">
            {step.evidence?.note}
            {link ? (
              <>
                {step.evidence?.note ? " · " : null}
                <a href={link} target="_blank" rel="noopener noreferrer">{new URL(link).host}</a>
              </>
            ) : null}
          </div>
        ) : null}
        {step.why ? <div className="task-why">{step.why}</div> : null}
      </div>
    </li>
  );
}

/** The card itself, for `task` (also what the tests draw). */
export function TaskPlan({ task, open, onToggle }: { task: TaskView; open: boolean; onToggle: () => void }) {
  const done = ended(task);
  return (
    <section className={`task-card task-${task.status}`} id="taskCard" aria-label="Task plan" data-task={task.id}>
      <button type="button" className="task-head" onClick={onToggle} aria-expanded={open}>
        <span className="task-eyebrow">Plan</span>
        <span className="task-title">{task.title}</span>
        <span className="task-progress">{progressText(task, when)}</span>
        <span className="task-chevron" aria-hidden="true">{open ? "▾" : "▸"}</span>
      </button>
      {open ? (
        <div className="task-body">
          <ol className="task-steps">
            {task.steps.map((s) => <Step key={s.n} step={s} current={!done && s.n === task.current} />)}
          </ol>
          {task.revised ? <div className="task-revised">Plan changed: {task.revised}</div> : null}
        </div>
      ) : null}
    </section>
  );
}

/** The current bot's planner card, if it has a task to show. */
export function TaskCard() {
  const current = useSel((s) => s.ui.current);
  const latest = useSel((s) => (current ? s.tasks.byBot[current] : undefined));
  const [now, setNow] = useState(() => Date.now());
  const [closed, setClosed] = useState<Record<string, boolean>>({});
  // A finished card goes after a while: look again each minute.
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 60_000);
    return () => clearInterval(t);
  }, []);
  const task = shownTask(latest, now);
  if (!task) return null;
  // Open while it runs; folded once it's over, unless opened.
  const open = closed[task.id] === undefined ? !ended(task) : !closed[task.id];
  return <TaskPlan task={task} open={open} onToggle={() => setClosed((c) => ({ ...c, [task.id]: open }))} />;
}
