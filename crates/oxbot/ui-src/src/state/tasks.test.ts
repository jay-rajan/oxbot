import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { createElement } from "react";
import type { ServerMsg, TaskView } from "../net/protocol";
import { KEEP_ENDED_MS, initialTasks, progressText, shownTask, tasksReducer, type TasksState } from "./tasks";
import type { Action } from "./store";
import { TaskPlan } from "../screens/Chat/TaskCard";

const srv = (msg: unknown): Action => ({ kind: "server", msg: msg as ServerMsg });
const run = (state: TasksState, ...actions: Action[]) => actions.reduce(tasksReducer, state);

const task = (extra: Partial<TaskView> = {}): TaskView => ({
  id: "task_1",
  bot: "claims",
  title: "Dental claim",
  status: "running",
  steps: [
    { n: 1, kind: "do", text: "Read the receipt", state: "done", evidence: { note: "Total $185.40", url: "https://insurer.example.com/r/1", page: null }, why: null, attempted_ms: null },
    { n: 2, kind: "act", text: "Submit the claim", state: "doing", evidence: null, why: null, attempted_ms: null },
    { n: 3, kind: "check", text: "See the claim listed", state: "todo", evidence: null, why: null, attempted_ms: null },
  ],
  current: 2,
  revised: null,
  revision: 0,
  resume_at_ms: null,
  created_ms: 1_000,
  updated_ms: 2_000,
  ...extra,
});
const changed = (t: TaskView) => srv({ type: "task_changed", bot: t.bot, task: t });

describe("task plans", () => {
  it("keeps each bot's latest task, never an older one's late news", () => {
    let s = run(initialTasks, changed(task()));
    expect(s.byBot.claims?.current).toBe(2);
    s = run(s, changed(task({ updated_ms: 1_500, current: 1 })));
    expect(s.byBot.claims?.current).toBe(2);
    const newer = task({ id: "task_2", created_ms: 5_000, updated_ms: 5_000, title: "Second" });
    s = run(s, changed(newer), changed(task({ updated_ms: 9_000 })));
    expect(s.byBot.claims?.title).toBe("Second");
    expect(run(s, srv({ type: "bots", bots: [] }))).toBe(s);
  });

  it("says where the task is", () => {
    const when = () => "Tue, Dec 20, 9:00 AM";
    expect(progressText(task(), when)).toBe("Step 2 of 3");
    expect(progressText(task({ status: "waiting_person" }), when)).toBe("Waiting for you");
    expect(progressText(task({ status: "waiting_time", resume_at_ms: 1 }), when)).toBe("Waits until Tue, Dec 20, 9:00 AM");
    expect(progressText(task({ status: "done", current: null }), when)).toBe("Done · 3 of 3");
  });

  it("shows an open task, and an ended one for half an hour", () => {
    expect(shownTask(task(), 10 ** 12)).not.toBeNull();
    const done = task({ status: "done", updated_ms: 100_000 });
    expect(shownTask(done, 100_000 + KEEP_ENDED_MS - 1)).not.toBeNull();
    expect(shownTask(done, 100_000 + KEEP_ENDED_MS + 1)).toBeNull();
    expect(shownTask(undefined, 0)).toBeNull();
  });

  it("draws each step, what shows a done one, and why the plan changed", () => {
    const html = renderToStaticMarkup(
      createElement(TaskPlan, { task: task({ revised: "The portal needs the receipt first" }), open: true, onToggle: () => {} }),
    );
    expect(html).toContain("Dental claim");
    expect(html).toContain("Step 2 of 3");
    expect(html).toContain("Total $185.40");
    expect(html).toContain('href="https://insurer.example.com/r/1"');
    expect(html).toContain("asks your OK");
    expect(html).toContain("task-step-current");
    expect(html).toContain("Plan changed: The portal needs the receipt first");
    const folded = renderToStaticMarkup(createElement(TaskPlan, { task: task(), open: false, onToggle: () => {} }));
    expect(folded).not.toContain("Submit the claim");
  });
});
