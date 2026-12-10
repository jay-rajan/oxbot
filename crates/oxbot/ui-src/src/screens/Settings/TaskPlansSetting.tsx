// Settings → Bots → Plans: task plans for the household, off by default.
// On, a bot plans a task with several steps, carries it out step by step and
// shows a plan card (no approval needed: the card is to follow along). Off,
// a bot says its plan in a line before it starts.
import { useApp, useSel } from "../../app/context";
import { Hint, Section, Switch } from "../../components/ui";

export function TaskPlansSetting() {
  const { send } = useApp();
  const settings = useSel((s) => s.connection.settings);
  const on = !!settings?.task_plans;
  return (
    <Section id="setTaskPlans">
      <Switch
        id="taskPlans"
        checked={on}
        disabled={!!settings && !settings.admin}
        onChange={(e) => send({ type: "set_task_plans", on: e.target.checked })}
      >
        Show a plan card for tasks with several steps
      </Switch>
      <Hint id="taskPlansHint">
        {!settings
          ? ""
          : !settings.admin
            ? "Set by the home's administrators."
            : on
              ? "Bots plan the steps first, then work through them one at a time; the card shows each step as it's done. If oxbot restarts, the task carries on by itself. Nothing on the card needs your OK."
              : "Bots say their plan in a line before they start."}
      </Hint>
    </Section>
  );
}
