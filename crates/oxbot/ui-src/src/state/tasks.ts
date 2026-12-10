// Task plans: each bot's latest task as the home last sent it
// (`task_changed`), for the planner card. Only a home with task plans on
// sends them.
import type { TaskView } from "../net/protocol";
import type { Action } from "./store";

export interface TasksState {
  /** By bot id: its latest task. */
  byBot: Record<string, TaskView>;
}

export const initialTasks: TasksState = { byBot: {} };

export function tasksReducer(state: TasksState, action: Action): TasksState {
  if (action.kind !== "server" || action.msg.type !== "task_changed") return state;
  const { bot, task } = action.msg;
  const old = state.byBot[bot];
  // An older task's late news doesn't replace the newer one.
  if (old && old.id !== task.id && old.created_ms > task.created_ms) return state;
  if (old && old.id === task.id && old.updated_ms > task.updated_ms) return state;
  return { byBot: { ...state.byBot, [bot]: task } };
}

/** Whether `task` is over. */
export function ended(task: TaskView): boolean {
  return task.status === "done" || task.status === "failed" || task.status === "stopped";
}

/** How long a finished task's card stays up. */
export const KEEP_ENDED_MS = 30 * 60_000;

/** The task the planner card shows for a bot: an open one, or one that
 *  ended in the last half hour. */
export function shownTask(task: TaskView | undefined, now: number): TaskView | null {
  if (!task) return null;
  if (!ended(task)) return task;
  return now - task.updated_ms < KEEP_ENDED_MS ? task : null;
}

/** The card's one-line state: "Step 2 of 4", "Waiting for you"… */
export function progressText(task: TaskView, when: (ms: number) => string): string {
  const total = task.steps.length;
  switch (task.status) {
    case "done": return `Done · ${total} of ${total}`;
    case "failed": return "Stopped: a step couldn't be done";
    case "stopped": return "Stopped";
    case "waiting_person": return "Waiting for you";
    case "waiting_time": return task.resume_at_ms ? `Waits until ${when(task.resume_at_ms)}` : "Waiting";
    default: {
      const i = task.steps.findIndex((s) => s.n === task.current);
      return i >= 0 ? `Step ${i + 1} of ${total}` : `${total} steps`;
    }
  }
}
