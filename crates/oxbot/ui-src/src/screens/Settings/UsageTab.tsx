// Settings → Usage: this month's AI use against the home's limit. A cloud
// home's limit comes with its plan; a Mac home's administrators set the
// limit for paid AI here. Administrators only (the server sends the rest
// nothing).
import { type FormEvent, useEffect, useRef } from "react";
import { useApp, useSel } from "../../app/context";
import { Button, Field, Hint, Input, pct, Section, vars } from "../../components/ui";
import { botShares, money } from "./format";

/** How often the numbers are read again while the tab is open, in ms. */
const EVERY_MS = 60_000;

export function UsageTab({ hidden }: { hidden: boolean }) {
  const { send, toast } = useApp();
  const settings = useSel((s) => s.connection.settings);
  const or = useSel((s) => s.home.engines?.openrouter ?? null);
  const capRef = useRef<HTMLInputElement>(null);
  const capFormRef = useRef<HTMLFormElement>(null);
  const admin = !!settings?.admin;

  // Fresh numbers when the tab opens, then now and then while it's open.
  useEffect(() => {
    if (hidden || !or?.signed_in) return;
    send({ type: "refresh_usage" });
    const timer = setInterval(() => {
      if (document.visibilityState === "visible") send({ type: "refresh_usage" });
    }, EVERY_MS);
    return () => clearInterval(timer);
  }, [hidden, or?.signed_in, send]);

  const managed = !!or?.managed;
  const key = or?.key ?? null;
  // A cloud home: the plan's limit and what the family used of it. A Mac
  // home: paid AI this month against the limit set here.
  const limit = managed ? (key?.limit_usd ?? null) : (or?.prefs.paid_monthly_cents ?? 0) / 100 || null;
  const used = managed
    ? (key?.usage_monthly_usd ?? (key?.limit_usd != null && key.remaining_usd != null ? key.limit_usd - key.remaining_usd : 0))
    : (or?.spent_this_month_usd ?? 0);
  const share = limit ? Math.min(100, (used / limit) * 100) : 0;
  // A cloud home's AI comes with its plan (Premium's monthly AI and any
  // extra packs): shown as a share used, never in dollars. The Family
  // Planner has none (a limit of 0).
  const planner = managed && limit === 0 && key?.limit_usd === 0;
  const parts = managed
    ? [planner ? "AI comes with Premium" : limit ? `${Math.round(share)}% of this month's AI used` : "No monthly limit"]
    : [key?.is_free_tier ? "No credit bought: free models only" : limit ? `${money(used)} of ${money(limit)} limit this month` : `${money(used)} this month · no limit`];
  if (!managed && key?.free_limit) parts.push(`${key.free_used ?? 0} of ${key.free_limit} free questions today`);
  const byBot = botShares(or?.bots_this_month ?? []);
  const capShown = !managed && !!or?.signed_in && admin && !key?.is_free_tier;

  // The limit field follows the server, except while it's being typed in.
  useEffect(() => {
    const input = capRef.current;
    if (input && capShown && !capFormRef.current?.contains(document.activeElement)) input.value = String(Math.round(limit ?? 0));
  }, [capShown, limit]);

  const saveCap = (ev: FormEvent) => {
    ev.preventDefault();
    if (!or) return;
    const dollars = Math.max(0, Math.min(500, Math.round(Number(capRef.current?.value || 0))));
    send({ type: "set_engine_prefs", prefs: { ...or.prefs, paid_fallback: true, paid_monthly_cents: dollars * 100 } });
    capRef.current?.blur();
    toast("Saved.");
  };

  return (
    <div id="setUsage" className="settings-pane" role="tabpanel" hidden={hidden}>
      <Section id="usageSection" title="This month">
        {!or ? (
          <Hint id="usageNone">The home's administrators see its AI use and limit.</Hint>
        ) : !or.signed_in ? (
          <Hint id="usageNone">No AI use yet: the home's AI isn't set up.</Hint>
        ) : (
          <>
            <div className="ai-month" id="orMonth">
              <div className="meter-bar">
                <i id="orMonthBar" className={share >= 80 ? "high" : undefined} style={vars({ fill: pct(share, 100) })} />
              </div>
              <small id="orMonthText">{parts.join(" · ")}</small>
            </div>
            {managed && (
              <Hint id="usageLimitHint">
                {planner
                  ? "Your family is on the Family Planner: plans, lists and pages, synced, without AI. Premium adds AI for everyone."
                  : limit
                    ? "Premium's AI for this month, and any extra you added. It starts again on the 1st."
                    : "Your plan has no monthly limit."}
              </Hint>
            )}
            <form className="cap-form" id="orCapForm" hidden={!capShown} ref={capFormRef} onSubmit={saveCap}>
              <Field label="Monthly limit for paid AI ($)">
                <Input type="number" id="orPaidCap" min="0" max="500" step="1" inputMode="decimal" ref={capRef} />
              </Field>
              <Button type="submit">Save</Button>
            </form>
          </>
        )}
      </Section>
      {!!or?.signed_in && (
        <Section id="usageBots" title="By bot">
          {!byBot.rows.length ? (
            <Hint id="usageBotsNone">No bot has used the AI this month yet.</Hint>
          ) : (
            <>
              <ul className="bot-use" id="usageBotList">
                {byBot.rows.map((r) => (
                  <li key={r.bot}>
                    <span className="bot-use-name">{r.name}</span>
                    <small className="bot-use-num">{byBot.byCost && !managed ? money(r.cost_usd) : `${r.requests} ${r.requests === 1 ? "question" : "questions"}`}</small>
                    <div className="meter-bar">
                      <i style={vars({ fill: pct(r.share, 100) })} />
                    </div>
                  </li>
                ))}
              </ul>
              <Hint id="usageBotsHint">This month, compared with the bot that used the most.</Hint>
            </>
          )}
        </Section>
      )}
    </div>
  );
}
