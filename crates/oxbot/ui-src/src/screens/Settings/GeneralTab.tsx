// Settings → General: what's missing on the home computer, notifications,
// the home's AI account, startup, and about.
import { TOUR_EVENT } from "../../components/Tour";
import { type FormEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { Banner, Button, cx, Field, Hint, Input, Section, Segmented, Select, Switch, vars } from "../../components/ui";
import { countryOptions, deviceCountry } from "./countries";
import type { WeekStart } from "../../net/protocol";
import { local } from "../../state/store";
import { deviceBridge } from "../../web/address";
import { isOwner } from "../Compare/devTools";
import { fixParts, missingChecks, setupReady } from "./format";
import { getTheme, getTilesAcross, onThemeChange, onTilesChange, setTheme, setTilesAcross, type Theme, type TilesAcross } from "../../theme/theme";

export const KEYCHAIN_WAITING = "Waiting for the Mac's Keychain: allow oxbot in the dialog.";

export function GeneralTab({ hidden }: { hidden: boolean }) {
  return (
    <div className="settings-part" hidden={hidden}>
      <SetupSection />
      <HomeSection />
      <LookSection />
      <BotsSection />
      <AiSection />
      <LoginSection />
      <AboutSection />
      <details className="oxlog">
        <summary>oxbot's own log</summary>
        <LogList />
      </details>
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

const WEEK_STARTS = [
  ["sunday", "Sunday"],
  ["monday", "Monday"],
] as const;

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
      <CountryField />
      <Field label="Weeks start on" hint={settings.admin ? "For every calendar in the home, and the bots' plans." : "Set by the home's administrators."}>
        <Segmented<WeekStart>
          id="weekStart"
          name="weekStart"
          label="Weeks start on"
          options={WEEK_STARTS}
          value={settings.week_start ?? "sunday"}
          disabled={!settings.admin}
          onChange={(day) => send({ type: "set_week_start", day })}
        />
      </Field>
    </Section>
  );
}

const ACROSS: readonly (readonly ["2" | "3", string])[] = [
  ["2", "2"],
  ["3", "3"],
];

const THEMES: readonly (readonly [Theme, string])[] = [
  ["auto", "Automatic"],
  ["light", "Light"],
  ["dark", "Dark"],
];

// Light or dark on this device: as the device is set, or always one.
function LookSection() {
  const [theme, setChoice] = useState<Theme>(getTheme);
  useEffect(() => onThemeChange(() => setChoice(getTheme())), []);
  const [across, setAcross] = useState<TilesAcross>(getTilesAcross);
  useEffect(() => onTilesChange(() => setAcross(getTilesAcross())), []);
  return (
    <Section id="lookSection" title="Look">
      <Field label="Theme" hint="For this device only. Automatic follows the device's light or dark setting.">
        <Segmented<Theme> id="theme" name="theme" label="Theme" options={THEMES} value={theme} onChange={setTheme} />
      </Field>
      <Field label="Tiles across" hint="How many bots fit across the home screen on a phone.">
        <Segmented<"2" | "3"> id="tilesAcross" name="tilesAcross" label="Tiles across" options={ACROSS} value={String(across) as "2" | "3"} onChange={(v) => setTilesAcross(Number(v) as TilesAcross)} />
      </Field>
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
          value={String(settings.fresh_after_hours ?? 0)}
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

// The home's country: bots use its money, units, holidays and shops. Not
// chosen yet, the device's own country is offered with a Save button.
function CountryField() {
  const { send } = useApp();
  const settings = useSel((s) => s.connection.settings);
  const saved = settings?.home_country ?? "";
  const [draft, setDraft] = useState(saved || deviceCountry());
  useEffect(() => setDraft(saved || deviceCountry()), [saved]);
  const [options] = useState(countryOptions);
  if (!settings) return null;
  const name = options.find(([c]) => c === saved)?.[1];
  if (!settings.admin)
    return <Hint id="homeCountryView">{name ? `Country: ${name}. Set by the home's administrators.` : "No country yet. The home's administrators set it."}</Hint>;
  return (
    <form className="home-area" onSubmit={(e) => (e.preventDefault(), send({ type: "set_home_country", country: draft }))}>
      <Field label="Country" hint="Bots use it for money, units, holidays, school terms and shops.">
        <Select id="homeCountry" value={draft} onChange={(e) => setDraft(e.target.value)}>
          <option value="">Not set</option>
          {options.map(([code, label]) => (
            <option key={code} value={code}>
              {label}
            </option>
          ))}
        </Select>
      </Field>
      <Button size="sm" type="submit" id="homeCountrySave" hidden={draft === saved}>
        Save
      </Button>
    </form>
  );
}

// AI-use alerts (on Plan & usage): everyone sees them; only the home's
// administrators change them.
export function UsageAlerts() {
  const { send } = useApp();
  const settings = useSel((s) => s.connection.settings);
  return (
    <Section id="notifySection" title="Alerts">
      <Switch
        id="usageAlerts"
        checked={!!settings && settings.usage_alerts !== false}
        disabled={!!settings && !settings.admin}
        onChange={(e) => send({ type: "set_usage_alerts", on: e.target.checked })}
      >
        Tell me when AI use passes 90% of a limit
      </Switch>
      {/* A bot waiting for an OK or a sign-in while oxbot is hidden always notifies. */}
      <Hint id="notifyHint">
        {!settings ? "" : settings.home_computer ? "Mac notifications need permission in System Settings → Notifications." : settings.admin ? "Shown on the home computer." : "Set by the home's administrators."}
      </Hint>
    </Section>
  );
}

// The home's AI: connected or not (this month's use and the limit are in
// Settings → Usage). A cloud home's AI comes with its plan: nothing to
// connect or sign out of. Models are picked automatically.
function AiSection() {
  const { send } = useApp();
  const settings = useSel((s) => s.connection.settings);
  const engines = useSel((s) => s.home.engines);
  const orAuthUrl = useSel((s) => s.home.orAuthUrl);

  const homeComputer = !!settings?.home_computer;
  // An administrator manages the account from any device; connecting it
  // happens in the home computer's browser.
  const admin = !!settings?.admin;
  const or = engines?.openrouter ?? null;
  // A cloud home's AI is the service's (its plan), known from the profile
  // even before the engines come: never "OpenRouter" there.
  const profile = useSel((s) => s.home.profile);
  const managed = !!or?.managed || !!profile?.ai_from_service;
  const aiOff = !!profile?.ai_off;
  const waiting = !!settings?.keychain_waiting;
  const signed = !!or?.signed_in;
  const ready = !!settings?.openrouter_ready;
  const owner = settings?.owner_name || engines?.owner || "the owner";
  const status = managed
    ? aiOff
      ? "AI comes with Premium."
      : "AI comes with your plan."
    : waiting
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

  // The AI helper on the home computer: only when something's wrong.
  const helper = engines?.codex ?? null;
  const cxBad = !!(helper && settings && !settings.codex_ready && signed);

  return (
    <Section id="aiSection" title="AI">
      <div className="ai-line">
        <i className={cx("dot", ((managed && !aiOff) || (signed && ready)) && "on")} id="orDot" aria-hidden="true" />
        <span id="orStatus">{status}</span>
        <span className="spacer" />
        <Button kind="primary" id="orSignIn" hidden={managed || !homeComputer || signed || waiting || !or} onClick={() => send({ type: "open_router_sign_in" })}>
          Connect OpenRouter
        </Button>
        <Button size="sm" id="orSignOut" hidden={managed || !admin || !signed} onClick={() => send({ type: "open_router_sign_out" })}>
          Sign out
        </Button>
      </div>
      <Hint id="orLink" hidden={managed || signed || !orAuthUrl}>
        If no window opened,{" "}
        <a id="orLinkA" href={orAuthUrl ?? "#"} target="_blank" rel="noopener noreferrer">
          open this link
        </a>
        .
      </Hint>
      <Hint id="orUsageHint" hidden={!signed}>
        This month's use and the limit are in Usage.
      </Hint>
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

/** On a phone: the phone app's own version (the one the store shows, e.g.
 *  "1.0.2"), shown before the home computer's; null elsewhere. */
export function useAppVersion(): string | null {
  const [appVersion, setAppVersion] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    deviceBridge(window)
      ?.appVersion?.()
      .then((v) => live && setAppVersion(v))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);
  return appVersion;
}

function AboutSection() {
  const { dispatch } = useApp();
  const mac = useSel((s) => s.connection.serverName);
  const settings = useSel((s) => s.connection.settings);
  const people = useSel((s) => s.home.people);
  const you = settings?.you;
  const color = people.find((p) => p.name === you)?.color;
  const appVersion = useAppVersion();
  return (
    <Section title="About">
      <p className="about-line">
        {appVersion ? (
          <>
            Oxbot Family <span id="aboutApp">{appVersion}</span> · home <span id="aboutVersion">{settings ? settings.version : "…"}</span> ·{" "}
          </>
        ) : (
          <>
            <span id="aboutMac">{mac || "…"}</span> · version <span id="aboutVersion">{settings ? settings.version : "…"}</span> ·{" "}
          </>
        )}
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
      <div className="btn-row">
        <Button
          size="sm"
          kind="quiet"
          id="showTour"
          onClick={() => {
            dispatch(local("ui/close", { dialog: "settings" }));
            globalThis.dispatchEvent(new Event(TOUR_EVENT));
          }}
        >
          Show the tour
        </Button>
      </div>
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

/** oxbot's own log lines (the home computer's), newest at the bottom. */
function LogList() {
  const logs = useSel((s) => s.home.logs);
  const ref = useRef<HTMLOListElement>(null);
  useEffect(() => {
    const list = ref.current;
    if (list) list.scrollTop = list.scrollHeight;
  }, [logs]);
  return (
    <ol className="loglist" id="logList" ref={ref}>
      {logs.map((l, i) => (
        <li key={`${l.ts_ms}-${i}`} className={l.level} title={l.target}>
          <span>{new Date(l.ts_ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" })}</span>
          <span>{l.level}</span>
          <span>{l.message}</span>
        </li>
      ))}
    </ol>
  );
}
