// The open bot's chat: header, setup checks, the offline bar, the usage
// alert banner, the log, the note about the AI account, the cards, and the
// message box. Same ids, classes and words as the hand-written page.
import { pickUsageToast } from "../../state/usage";
import { type DragEvent, useEffect, useRef, useState } from "react";
import { type App, useApp, useSel } from "../../app/context";
import { SideButton } from "../Sidebar/SideButton";
import { avatarSvg } from "../../components/brand";
import { Banner, Button } from "../../components/ui";
import type { BotInfo } from "../../net/protocol";
import { local } from "../../state/store";
import { BOT_GONE } from "../../state/ui";
import { expose, exposeFn } from "../../web/testBridge";
import { Cards, Waiting } from "../Cards/Cards";
import { addFiles, follow, isLocked, openEngines, openReport, stopDictation } from "./actions";
import { Composer } from "./Composer";
import { Log } from "./Log";
import { TaskCard } from "./TaskCard";
import { HomeMode, pageOf } from "../Calendar/HomeMode";
import { HOME_ICONS, HomeIcon } from "../Sidebar/HomeIcon";
import "./chat.css";

const KEYCHAIN_WAITING = "Waiting for the Mac's Keychain: allow oxbot in the dialog.";

// ---------- usage alert banner
const OR_ALERT_NAMES: Record<string, string> = {
  openrouter_free_daily: "Free AI questions today",
  openrouter_spend_monthly: "Paid AI spending this month",
  openrouter_credits: "AI account credit",
};
const DISMISSED = "oxbotAlertsDismissed";
function readDismissed(): string[] {
  try { return JSON.parse(localStorage.getItem(DISMISSED) || "[]") || []; } catch { return []; }
}
function resetsIn(ms: number): string {
  if (!ms) return "";
  const mins = Math.round((ms - Date.now()) / 60000);
  if (mins <= 0) return "resets now";
  const when = new Date(ms).toLocaleString([], { weekday: mins > 24 * 60 ? "short" : undefined, hour: "numeric", minute: "2-digit" });
  return mins < 60 ? `resets in ${mins} min` : mins < 24 * 60 ? `resets in ${Math.floor(mins / 60)} h ${mins % 60} min (${when})` : `resets ${when}`;
}

/** Usage alerts (a limit at 90% or 100%): a toast at the bottom, once
 *  each, whether it came live or was waiting when the app opened. Each is
 *  kept as shown on this device, so it never repeats; a higher level, or a
 *  new window, is a new alert and shows. No banner. */
export function UsageToasts() {
  const app = useApp();
  const alerts = useSel((s) => s.home.usageAlerts);
  const on = useSel((s) => s.connection.settings?.usage_alerts !== false);
  const byId = useSel((s) => s.bots.byId);
  useEffect(() => {
    if (!on) return;
    const { say: a, shown: next } = pickUsageToast(Object.values(alerts), readDismissed(), Date.now());
    if (!a) return;
    const label = (limit: string) => {
      const bot = limit.startsWith("openrouter_bot_daily:") ? limit.slice("openrouter_bot_daily:".length) : null;
      if (bot !== null) return `${byId[bot]?.name ?? bot}'s questions today`;
      return OR_ALERT_NAMES[limit] || limit.replace(/_/g, " ");
    };
    // The highest one says it; the rest count as shown with it.
    const when = resetsIn(a.resets_at_ms);
    app.toast(`${label(a.limit)} at ${Math.round(a.used * 100)}%${when ? ` · ${when}` : ""}. Details in Settings → Plan & usage.`);
    try { localStorage.setItem(DISMISSED, JSON.stringify(next)); } catch { /* blocked */ }
  }, [alerts, on, byId, app]);
  return null;
}

function SetupBox() {
  const { send } = useApp();
  const setup = useSel((s) => s.home.setup);
  const ready = !setup || setup.checks.every((c) => c.ok || c.optional);
  return (
    <Banner
      tone="warn"
      className="chat-banner setup"
      id="setupBox"
      hidden={ready}
      actions={<Button kind="secondary" size="sm" id="setupAgain" onClick={() => send({ type: "check_setup" })}>Check again</Button>}
    >
      <h3>oxbot needs a few things first</h3>
      <ul className="checks" id="setupChecks">
        {(setup?.checks ?? []).filter((c) => !c.ok && !c.optional).map((c) => (
          <li key={c.id} className="bad">
            <span>✕</span>
            <span>
              <b>{c.name}</b>{` · ${c.detail}`}
              {c.fix ? (
                // Commands sit between two spaces; show them as copyable code.
                <div className="fix">{c.fix.split(/ {2}/).map((part, i) => (i % 2 === 1 ? <code key={i}>{part}</code> : part))}</div>
              ) : null}
            </span>
          </li>
        ))}
      </ul>
    </Banner>
  );
}

function Offline() {
  const { phone, hasKey } = useApp();
  const status = useSel((s) => s.connection.status);
  const ever = useSel((s) => s.connection.everConnected);
  const failed = useSel((s) => s.chat.failedOnce);
  const message = useSel((s) => s.connection.sendWhenOpen);
  const changes = useSel((s) => s.connection.heldChanges > 0);
  const sending = message || changes;
  const name = phone?.homeComputer || "the home computer";
  // On a phone the page shows its own copy of everything while the home
  // computer starts, so nothing is said about it: only a change or message
  // waiting for it, or a home computer that can't be reached.
  const quiet = !!phone && !sending && (status === "waking" || status === "asleep" || status === "connecting");
  // Elsewhere: shown once a connection was lost (or never came), not while
  // first connecting.
  const hidden = status === "open" || quiet || (!ever && !failed && !sending);
  const text = message
    ? `Starting ${name}… This takes a few seconds; your message goes as soon as it's up.`
    : sending
    ? `Starting ${name}… This takes a few seconds; your change is saved as soon as it's up.`
    : phone
    ? `Can't reach ${name} right now. Trying again…`
    : !hasKey
      ? "This window isn't oxbot's own. Open oxbot from its app, or with the link `oxbot serve` printed."
      : "Lost the connection to oxbot. Reconnecting…";
  return (
    <Banner className="chat-banner offline" id="offline" role="status" hidden={hidden} lead={<span className="offline-dot" aria-hidden="true" />}>
      <span id="offlineText">{text}</span>
    </Banner>
  );
}

function EngineNote({ info }: { info: BotInfo | undefined }) {
  const app = useApp();
  const settings = useSel((s) => s.connection.settings);
  const enginesOwner = useSel((s) => s.home.engines?.owner);
  const owner = settings?.owner_name || enginesOwner || "the owner";
  let text = "";
  let action: string | null = null;
  // Every bot needs the home's AI account first.
  if (info && !isLocked(info) && settings && !settings.openrouter_ready) {
    if (settings.keychain_waiting) text = KEYCHAIN_WAITING;
    else if (settings.home_computer) { text = "The home's AI account isn't connected yet."; action = "Connect it"; }
    else text = `The home's AI account isn't connected yet; ask ${owner}.`;
  } else if (info && !isLocked(info) && settings && !settings.codex_ready) {
    if (settings.home_computer) { text = "The AI helper isn't ready on the home computer."; action = "Set up"; }
    else text = `The AI helper isn't ready on the home computer; ask ${owner}.`;
  }
  return (
    <Banner
      className="chat-banner engine-note"
      id="engineNote"
      role="status"
      hidden={!text}
      actions={<Button kind="secondary" size="sm" id="engineNoteBtn" hidden={!action} onClick={() => openEngines(app)}>{action ?? ""}</Button>}
    >
      <span id="engineNoteText">{text}</span>
    </Banner>
  );
}

/** The bot this chat was on is gone: said once, in place of a red pop-up. */
function Gone() {
  const app = useApp();
  const gone = useSel((s) => s.ui.gone);
  return (
    <Banner
      className="chat-banner gone"
      id="botGone"
      role="status"
      hidden={!gone}
      actions={<Button kind="secondary" size="sm" onClick={() => app.dispatch(local("ui/goneSeen"))}>OK</Button>}
    >
      <span>{BOT_GONE} Pick another bot from the list.</span>
    </Banner>
  );
}

/** The status line under the bot's name. */
function statusText(info: BotInfo, busy: boolean, activity: string | null, dictating: boolean): string {
  if (isLocked(info)) return `private to ${info.created_by || "someone"}`;
  if (dictating) return "Listening… (on the home computer)";
  if (busy) return activity || "Working…";
  if (info.central) return "leads your bots";
  // At rest the header is just the name: what a bot does and who shares it
  // are in its settings (tap the name).
  return "";
}

/** Follows the open bot and catches up after a reconnect, like the old page. */
function useFollow(app: App) {
  const current = useSel((s) => s.ui.current);
  const status = useSel((s) => s.connection.status);
  const locked = useSel((s) => (s.ui.current ? isLocked(s.bots.byId[s.ui.current]) : false));
  const known = useSel((s) => (s.ui.current ? s.ui.current in s.bots.byId : false));
  const settings = useSel((s) => s.connection.settings);
  const owner = !!(settings?.owner && settings.dev_tools);

  // The socket (re)opened: every followed chat catches up.
  useEffect(() => {
    if (status !== "open") return;
    const s = app.store.getState();
    for (const [id, b] of Object.entries(s.chat.bots)) if (b.subscribed) follow(app, id, b);
  }, [status, app]);

  // A bot opened: follow it (once), stop dictating, and ask for its thumbs.
  useEffect(() => {
    if (!current) return;
    stopDictation(app);
    const s = app.store.getState();
    const b = s.chat.bots[current];
    if (known && !b?.subscribed && !locked) {
      app.dispatch(local("chat/subscribed", { bot: current }));
      follow(app, current, b);
    }
  }, [current, known, locked, app]);

  useEffect(() => {
    if (!current || !owner) return;
    const info = app.store.getState().bots.byId[current];
    if (info && !info.central && !info.locked) app.send({ type: "list_ratings", bot: current });
  }, [current, owner, app]);
}

export function ChatMain() {
  const app = useApp();
  const { dispatch } = app;
  const current = useSel((s) => s.ui.current);
  const homeView = useSel((s) => {
    const page = pageOf(s);
    if (page === "view") return (s.ui.current && s.bots.byId[s.ui.current]?.view) || null;
    return page === "calendar" ? "Calendar" : page === "notes" ? "Records" : page === "meals" ? "Plan" : page === "groceries" ? "List" : null;
  });
  const info = useSel((s) => (s.ui.current ? s.bots.byId[s.ui.current] : undefined));
  const chat = useSel((s) => (s.ui.current ? s.chat.bots[s.ui.current] : undefined));
  const dictating = useSel((s) => !!s.chat.dictating);
  const notice = useSel((s) => s.chat.notice);
  const [drag, setDrag] = useState(false);
  const dragDepth = useRef(0);
  useFollow(app);

  // Messages from the chat's own state (e.g. dictation failed) toast.
  useEffect(() => { if (notice) app.toast(notice.text, notice.error); }, [notice, app]);

  // The names the tests use: bots.get(id).info and .events, openReport().
  useEffect(() => {
    exposeFn("openReport", ((bot: string, id: string) => openReport(app, bot, id)) as never);
    expose("bots", () => {
      const s = app.store.getState();
      return new Map(Object.entries(s.bots.byId).map(([id, i]) => [id, { info: i, events: s.chat.bots[id]?.events ?? [] }]));
    });
  }, [app]);

  const locked = isLocked(info);
  const busy = chat ? chat.busy : !!info?.busy;
  const manage = !!info?.can_manage;
  const moreLabel = manage ? "Bot settings" : "Reports";
  const openSettings = () => { if (info && !locked) dispatch(local("ui/open", { dialog: "botSettings" })); };

  // Drop anywhere on the chat (not the sidebar's own bot dragging).
  const hasFiles = (ev: DragEvent) => !!ev.dataTransfer && [...ev.dataTransfer.types].includes("Files");

  return (
    <main
      className="chat"
      id="chatMain"
      onDragEnter={(ev) => { if (!hasFiles(ev)) return; ev.preventDefault(); dragDepth.current++; setDrag(true); }}
      onDragOver={(ev) => { if (!hasFiles(ev)) return; ev.preventDefault(); ev.dataTransfer.dropEffect = "copy"; }}
      onDragLeave={(ev) => { if (!hasFiles(ev)) return; if (--dragDepth.current <= 0) { dragDepth.current = 0; setDrag(false); } }}
      onDrop={(ev) => { if (!hasFiles(ev)) return; ev.preventDefault(); dragDepth.current = 0; setDrag(false); addFiles(app, ev.dataTransfer.files); }}
    >
      <header className="chat-head">
        <SideButton className="menu" id="menu" />
        {/* The bot's icon and name open its settings (or its reports). */}
        <div
          className="head-who"
          id="botMore"
          role="button"
          tabIndex={info && !locked ? 0 : -1}
          aria-label={info ? moreLabel : "Bot settings"}
          aria-disabled={!info || locked ? "true" : "false"}
          title={info && !locked ? moreLabel : undefined}
          onClick={openSettings}
          onKeyDown={(ev) => {
            if (ev.key === "Enter" || ev.key === " ") {
              ev.preventDefault();
              openSettings();
            }
          }}
        >
          <span
            className={`avatar head-avatar${busy && !locked && info ? " working" : ""}`}
            id="botAvatar"
            hidden={!current || !!HOME_ICONS[current]}
            // biome-ignore lint: a fixed SVG made from the bot id, no user text
            dangerouslySetInnerHTML={{ __html: current ? avatarSvg(current, !!info?.central) : "" }}
          />
          {current ? <HomeIcon id={current} /> : null}
          <div className="head-text">
            <div className="head-title">
              <h1 id="botName">{current ? info?.name || current : "oxbot"}</h1>
            </div>
            <div className="status" id="botStatus" data-bot={current ?? undefined}>{info ? statusText(info, busy, chat?.activity ?? null, dictating) : ""}</div>
          </div>
        </div>
        {homeView ? <HomeMode where="chat" view={homeView} /> : null}
      </header>
      <SetupBox />
      <Offline />
      <Gone />
      <TaskCard />
      <Log />
      <EngineNote info={info} />
      <Waiting />
      <Cards />
      <Composer info={info} busy={busy} />
      <div className="drop-zone" id="dropZone" hidden={!drag || !current}>Drop files to attach</div>
    </main>
  );
}
