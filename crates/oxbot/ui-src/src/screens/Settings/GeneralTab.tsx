// Settings → General: what's missing on the home computer, notifications,
// the home's AI account, startup, and about.
import { type FormEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { Banner, Button, cx, Field, Hint, Input, pct, Section, Select, Switch, vars } from "../../components/ui";
import { local } from "../../state/store";
import { isOwner } from "../Compare/devTools";
import { fixParts, missingChecks, money, setupReady } from "./format";

export const KEYCHAIN_WAITING = "Waiting for the Mac's Keychain: allow oxbot in the dialog.";

export function GeneralTab({ hidden }: { hidden: boolean }) {
  return (
    <div id="setGeneral" className="settings-pane" role="tabpanel" hidden={hidden}>
      <SetupSection />
      <HomeSection />
      <NotifySection />
      <BotsSection />
      <AiSection />
      <LoginSection />
      <AboutSection />
    </div>
  );
}

// What's missing, with what to do about it. On the home computer, optional
// parts that are off (the microphone) are listed too, so a missing button
// has a reason and a fix.
function SetupSection() {
  const { send } = useApp();
  const setup = useSel((s) => s.home.setup);
  const homeComputer = useSel((s) => !!s.connection.settings?.home_computer);
  const ready = setupReady(setup);
  const optionalOff = !!(setup && homeComputer && setup.checks.some((c) => !c.ok && c.optional));
  return (
    <Section id="setupSection" hidden={ready && !optionalOff}>
      <Banner
        tone={ready ? "info" : "warn"}
        actions={
          <Button size="sm" id="setupAgain2" onClick={() => send({ type: "check_setup" })}>
            Check again
          </Button>
        }
      >
        <p className={cx("setup-line", ready && "optional")} id="setupLine">
          {ready ? "Optional, not turned on:" : "The home computer needs a fix:"}
        </p>
        <ul className="checks" id="setupList">
          {missingChecks(setup, optionalOff).map((c) => (
            <li key={c.id} className={c.ok ? "ok" : c.optional ? "opt" : "bad"}>
              <span aria-hidden="true">{c.ok ? "✓" : c.optional ? "–" : "✕"}</span>
              <span>
                <b>{c.name}</b>
                {` · ${c.detail}`}
                {c.fix ? (
                  <span className="fix">
                    {fixParts(c.fix).map((p, i) => (p.code ? <code key={i}>{p.text}</code> : p.text))}
                  </span>
                ) : null}
              </span>
            </li>
          ))}
        </ul>
      </Banner>
    </Section>
  );
}

// The home's area: one for the whole home, which bots use for local results
// (weather, shops, events). Administrators change it; everyone sees it.
function HomeSection() {
  const { send } = useApp();
  const settings = useSel((s) => s.connection.settings);
  const area = settings?.home_area ?? "";
  const [draft, setDraft] = useState(area);
  useEffect(() => setDraft(area), [area]);
  if (!settings) return null;
  const save = (e: FormEvent) => {
    e.preventDefault();
    send({ type: "set_home_area", area: draft.trim() });
  };
  return (
    <Section id="homeSection" title="Home">
      {settings.admin ? (
        <form className="home-area" onSubmit={save}>
          <Field label="Home area" hint="Bots use it for local results, like weather and nearby shops.">
            <Input id="homeArea" maxLength={100} autoComplete="off" placeholder="City, region" value={draft} onChange={(e) => setDraft(e.target.value)} />
          </Field>
          <Button size="sm" type="submit" id="homeAreaSave" hidden={draft.trim() === area}>
            Save
          </Button>
        </form>
      ) : (
        <Hint id="homeAreaView">{area ? `Home area: ${area}. Set by the home's administrators.` : "No home area yet. The home's administrators set it."}</Hint>
      )}
    </Section>
  );
}

/** The quiet gaps offered, in hours (0: never), as the server takes them. */
export const FRESH_CHOICES: [number, string][] = [
  [1, "1 hour"],
  [3, "3 hours"],
  [6, "6 hours"],
  [12, "12 hours"],
  [24, "1 day"],
  [48, "2 days"],
  [0, "Never"],
];

// When a bot starts a new conversation: everyone sees it; administrators change it.
function BotsSection() {
  const { send } = useApp();
  const settings = useSel((s) => s.connection.settings);
  if (!settings) return null;
  return (
    <Section id="botsSection" title="Bots">
      <Field
        label="Start a new conversation after a bot is quiet for"
        hint="Faster and cheaper: the bot keeps its instructions and notes, and saves what it learned before it goes quiet."
      >
        <Select
          id="freshAfter"
          value={String(settings.fresh_after_hours ?? 6)}
          disabled={!settings.admin}
          onChange={(e) => send({ type: "set_fresh_after", hours: Number(e.target.value) })}
        >
          {FRESH_CHOICES.map(([h, label]) => (
            <option key={h} value={String(h)}>
              {label}
            </option>
          ))}
        </Select>
      </Field>
    </Section>
  );
}

// Notifications: everyone sees them; only the home computer changes them.
function NotifySection() {
  const { send } = useApp();
  const settings = useSel((s) => s.connection.settings);
  return (
    <Section id="notifySection" title="Notifications">
      <Switch
        id="usageAlerts"
        checked={!!settings && settings.usage_alerts !== false}
        disabled={!!settings && !settings.admin}
        onChange={(e) => send({ type: "set_usage_alerts", on: e.target.checked })}
      >
        Tell me when AI use passes 50% and 80% of a limit
      </Switch>
      {/* A bot waiting for an OK or a sign-in while oxbot is hidden always notifies. */}
      <Hint id="notifyHint">
        {!settings ? "" : settings.home_computer ? "Mac notifications need permission in System Settings → Notifications." : settings.admin ? "Shown on the home computer." : "Set by the home's administrators."}
      </Hint>
    </Section>
  );
}

// The home's AI account, this month's use, and (with credit bought) the
// monthly limit for paid AI. Models are picked automatically.
function AiSection() {
  const { send, toast } = useApp();
  const settings = useSel((s) => s.connection.settings);
  const engines = useSel((s) => s.home.engines);
  const orAuthUrl = useSel((s) => s.home.orAuthUrl);
  const capRef = useRef<HTMLInputElement>(null);
  const capFormRef = useRef<HTMLFormElement>(null);

  const homeComputer = !!settings?.home_computer;
  // An administrator manages the account from any device; connecting it
  // happens in the home computer's browser.
  const admin = !!settings?.admin;
  const or = engines?.openrouter ?? null;
  const waiting = !!settings?.keychain_waiting;
  const signed = !!or?.signed_in;
  const ready = !!settings?.openrouter_ready;
  const owner = settings?.owner_name || engines?.owner || "the owner";
  const status = waiting
    ? KEYCHAIN_WAITING
    : !or
      ? ready
        ? "Connected to OpenRouter."
        : "Checking…"
      : !signed
        ? homeComputer
          ? "Not connected. Bots need an AI account to think."
          : admin
            ? "Not connected. Connect it on the home computer."
            : `Not connected yet; ask ${owner}.`
        : "Connected to OpenRouter · free models first";

  // This month's paid AI against its limit, and today's free questions.
  const prefs = or?.prefs;
  const key = or?.key ?? null;
  const cap = (prefs?.paid_monthly_cents ?? 0) / 100;
  const spent = or?.spent_this_month_usd ?? 0;
  const used = cap > 0 ? Math.min(100, (spent / cap) * 100) : 0;
  const parts = [key?.is_free_tier ? "No credit bought: free models only" : `${money(spent)} of ${money(cap)} paid AI this month`];
  if (key?.free_limit) parts.push(`${key.free_used ?? 0} of ${key.free_limit} free questions today`);
  const capShown = signed && admin && !key?.is_free_tier;

  // The limit field follows the server, except while it's being typed in.
  useEffect(() => {
    const input = capRef.current;
    if (input && signed && !capFormRef.current?.contains(document.activeElement)) input.value = String(Math.round(cap));
  }, [signed, cap]);

  // The AI helper on the home computer: only when something's wrong.
  const helper = engines?.codex ?? null;
  const cxBad = !!(helper && settings && !settings.codex_ready && signed);

  const saveCap = (ev: FormEvent) => {
    ev.preventDefault();
    if (!or) return;
    const dollars = Math.max(0, Math.min(500, Math.round(Number(capRef.current?.value || 0))));
    send({ type: "set_engine_prefs", prefs: { ...or.prefs, paid_fallback: true, paid_monthly_cents: dollars * 100 } });
    capRef.current?.blur();
    toast("Saved.");
  };

  return (
    <Section id="aiSection" title="AI">
      <div className="ai-line">
        <i className={cx("dot", signed && ready && "on")} id="orDot" aria-hidden="true" />
        <span id="orStatus">{status}</span>
        <span className="spacer" />
        <Button kind="primary" id="orSignIn" hidden={!homeComputer || signed || waiting || !or} onClick={() => send({ type: "open_router_sign_in" })}>
          Connect OpenRouter
        </Button>
        <Button size="sm" id="orSignOut" hidden={!admin || !signed} onClick={() => send({ type: "open_router_sign_out" })}>
          Sign out
        </Button>
      </div>
      <Hint id="orLink" hidden={signed || !orAuthUrl}>
        If no window opened,{" "}
        <a id="orLinkA" href={orAuthUrl ?? "#"} target="_blank" rel="noopener noreferrer">
          open this link
        </a>
        .
      </Hint>
      <div className="ai-month" id="orMonth" hidden={!signed}>
        <div className="meter-bar">
          <i id="orMonthBar" className={used >= 80 ? "high" : undefined} style={vars({ fill: pct(used, 100) })} />
        </div>
        <small id="orMonthText">{signed ? parts.join(" · ") : ""}</small>
      </div>
      <form className="cap-form" id="orCapForm" hidden={!capShown} ref={capFormRef} onSubmit={saveCap}>
        <Field label="Monthly limit for paid AI ($)">
          <Input type="number" id="orPaidCap" min="0" max="500" step="1" inputMode="decimal" ref={capRef} />
        </Field>
        <Button type="submit">Save</Button>
      </form>
      <Banner tone="warn" id="cxStatus" hidden={!cxBad}>
        {cxBad ? helper?.problem || "The AI helper isn't ready on the home computer." : ""}
      </Banner>
    </Section>
  );
}

// Startup and sleep: the desktop app opens at login; the home computer
// stays awake on power so schedules run (each only where it applies).
function LoginSection() {
  const { send } = useApp();
  const at = useSel((s) => s.connection.settings?.launch_at_login);
  const awake = useSel((s) => s.connection.settings?.keep_awake);
  // Keeping awake is the administrators' (the server sends it only to them).
  const admin = useSel((s) => !!s.connection.settings?.admin);
  const noLogin = at === null || at === undefined;
  const noAwake = awake === null || awake === undefined || !admin;
  return (
    <Section id="loginSection" title="Startup and sleep" hidden={noLogin && noAwake}>
      <Switch id="launchAtLogin" rowHidden={noLogin} checked={!!at} onChange={(e) => send({ type: "set_launch_at_login", on: e.target.checked })}>
        Open oxbot when I log in to my Mac
      </Switch>
      <KeepAwakeSwitch />
      <Hint id="keepAwakeHint" hidden={noAwake}>
        {KEEP_AWAKE_HINT}
      </Hint>
    </Section>
  );
}

export const KEEP_AWAKE_HINT = "Bots can run schedules; the screen still sleeps.";

/** "Keep the Mac awake while plugged in": administrators only (else hidden). */
export function KeepAwakeSwitch({ id = "keepAwake", children }: { id?: string; children?: ReactNode }) {
  const { send } = useApp();
  const awake = useSel((s) => s.connection.settings?.keep_awake);
  const admin = useSel((s) => !!s.connection.settings?.admin);
  return (
    <Switch id={id} rowHidden={awake === null || awake === undefined || !admin} checked={!!awake} onChange={(e) => send({ type: "set_keep_awake", on: e.target.checked })}>
      {children ?? "Keep the Mac awake while plugged in"}
    </Switch>
  );
}

function AboutSection() {
  const { dispatch } = useApp();
  const mac = useSel((s) => s.connection.serverName);
  const settings = useSel((s) => s.connection.settings);
  const people = useSel((s) => s.home.people);
  const you = settings?.you;
  const color = people.find((p) => p.name === you)?.color;
  return (
    <Section title="About">
      <p className="about-line">
        <span id="aboutMac">{mac || "…"}</span> · version <span id="aboutVersion">{settings ? settings.version : "…"}</span> ·{" "}
        <span id="aboutYou">
          {you ? (
            <>
              <i className="person-dot" style={vars({ person: color })} />
              {you}
            </>
          ) : null}
        </span>
      </p>
      <UpdateRow />
      <p className="field-hint mono" id="aboutData" hidden={!settings?.home_computer}>
        {settings ? settings.data_dir : "…"}
      </p>
      {isOwner(settings) ? (
        <div className="btn-row">
          <Button size="sm" kind="quiet" id="openPieces" onClick={() => dispatch(local("ui/open", { dialog: "pieces" }))}>
            Design pieces
          </Button>
        </div>
      ) : null}
    </Section>
  );
}

/** The app's own update, at the home computer: where it stands, "Check for
 *  updates", and "Restart to update" once one is downloaded. */
function UpdateRow() {
  const { send } = useApp();
  const update = useSel((s) => s.connection.settings?.update);
  if (!update) return null;
  const busy = update.state === "checking" || update.state === "downloading" || update.state === "installing";
  const line =
    update.state === "checking"
      ? "Checking for updates…"
      : update.state === "downloading"
        ? `Downloading version ${update.version}…`
        : update.state === "ready"
          ? `Version ${update.version} is ready.`
          : update.state === "installing"
            ? `Installing version ${update.version}…`
            : update.state === "failed"
              ? "Couldn't update."
              : update.checked_ms
                ? "oxbot is up to date."
                : "oxbot checks for updates on its own.";
  return (
    <div className="update-row" id="updateRow" data-state={update.state}>
      <p className="about-line">
        {line}{" "}
        {update.notes_url && update.version ? (
          <a href={update.notes_url} target="_blank" rel="noreferrer">
            What's new
          </a>
        ) : null}
      </p>
      {update.message ? <p className="field-hint">{update.message}</p> : null}
      <div className="btn-row">
        {update.state === "ready" ? (
          <Button size="sm" kind="primary" id="installUpdate" onClick={() => send({ type: "install_update" })}>
            Restart to update
          </Button>
        ) : (
          <Button size="sm" kind="quiet" id="checkUpdate" disabled={busy} onClick={() => send({ type: "check_for_update" })}>
            Check for updates
          </Button>
        )}
      </div>
    </div>
  );
}
