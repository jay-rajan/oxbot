// The chat log: every stored event as the hand-written page drew it, the
// reply streaming in, the "Working…" line, meters, report cards, the owner's
// thumbs, and the blurred picture of someone else's private bot.
import { shortName } from "../../state/names";
import { Fragment, type ReactNode, memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import temml from "temml";
import { useApp, useSel } from "../../app/context";
import type { BotEvent, BotInfo } from "../../net/protocol";
import { type BotChat, type Meter, PAGE, type Ratings, newBotChat } from "../../state/chat";
import { local } from "../../state/store";
import { isLocked, maybeLoadOlder, openReport, sizeText } from "./actions";
import { type MdNode, md } from "./md";
import { Board } from "../../components/Board";
import { PictureViewer } from "./PictureViewer";
import { DownloadButton, FileChip, runDownload, useDownloads } from "./FileChip";
import { recordFileName } from "../../web/download";
import { deviceBridge } from "../../web/address";
import { doneLine, foldSteps, statusLine } from "./steps";
import { Button, vars } from "../../components/ui";

const LOCK = (
  <svg className="lock" viewBox="0 0 12 12" aria-label="Private" role="img">
    <rect x="2" y="5.2" width="8" height="5.8" rx="1.3" fill="currentColor" />
    <path d="M3.9 5.4V3.9a2.1 2.1 0 0 1 4.2 0v1.5" fill="none" stroke="currentColor" strokeWidth="1.4" />
  </svg>
);

export const money = (c: number) => (c > 0 && c < 0.01 ? "<$0.01" : `$${c.toFixed(2)}`);

function MdNodes({ nodes }: { nodes: MdNode[] }): ReactNode {
  return nodes.map((n, i) => {
    if (typeof n === "string") return <Fragment key={i}>{n}</Fragment>;
    // biome-ignore lint/correctness/useJsxKeyInIterable: the children of the keyed element below, not a list item
    const kids = <MdNodes nodes={n.children} />;
    switch (n.tag) {
      case "br": return <br key={i} />;
      case "p": return <p key={i}>{kids}</p>;
      case "pre": return <pre key={i}>{kids}</pre>;
      case "code": return <code key={i}>{kids}</code>;
      case "strong": return <strong key={i}>{kids}</strong>;
      case "em": return <em key={i}>{kids}</em>;
      case "a": return <a key={i} href={n.href} target="_blank" rel="noopener noreferrer">{kids}</a>;
      case "h3": return <h3 key={i}>{kids}</h3>;
      case "h4": return <h4 key={i}>{kids}</h4>;
      case "ul": return <ul key={i}>{kids}</ul>;
      case "ol": return <ol key={i}>{kids}</ol>;
      case "li": return <li key={i}>{kids}</li>;
      case "table": return <div key={i} className="md-table"><table>{kids}</table></div>;
      case "thead": return <thead key={i}>{kids}</thead>;
      case "tbody": return <tbody key={i}>{kids}</tbody>;
      case "tr": return <tr key={i}>{kids}</tr>;
      case "th": return <th key={i}>{kids}</th>;
      case "td": return <td key={i}>{kids}</td>;
      case "math": return <MathView key={i} tex={n.tex} block={n.block} />;
    }
  });
}

/** LaTeX as math (MathML, which the phone draws itself). What Temml can't
 *  read shows as the LaTeX it was given. */
function MathView({ tex, block }: { tex: string; block: boolean }) {
  const html = useMemo(() => {
    try {
      return temml.renderToString(tex, { displayMode: block, throwOnError: true, trust: false });
    } catch {
      return null;
    }
  }, [tex, block]);
  if (html === null) return <code className="math-raw">{tex}</code>;
  // biome-ignore lint/security/noDangerouslySetInnerHtml: Temml's own MathML, made from the LaTeX with trust off (no links, no HTML)
  return <span className={block ? "math math-block" : "math"} dangerouslySetInnerHTML={{ __html: html }} />;
}

export function MdView({ text }: { text: string }) {
  return <MdNodes nodes={md(text)} />;
}

/** What one event needs from around it. */
interface Ctx {
  people: Record<string, string>;
  homeComputer: boolean;
  /** The owner's thumbs (null: not shown). */
  rated: Ratings | null;
}

const OUTCOME: Record<string, string> = { allowed: "You allowed", allowed_always: "You always allowed", denied: "You said no to", timed_out: "No answer, so no to" };

function RateRow({ e, r }: { e: BotEvent; r: Ratings }) {
  const { send, dispatch } = useApp();
  const up = r.ratings[e.seq];
  const kept = r.cases.includes(e.seq);
  return (
    <span className="rate-row">
      {([["👍", true, "Good reply"], ["👎", false, "Bad reply"]] as const).map(([label, value, title]) => (
        <Button key={label} kind="quiet" size="sm" title={title} aria-pressed={up === value} onClick={() => send({ type: "rate_turn", bot: e.bot, seq: e.seq, up: up === value ? null : value })}>
          {label}
        </Button>
      ))}
      <Button
        kind="quiet"
        size="sm"
        title={kept ? "Kept as a test case: see Compare in the bot's menu" : "Keep this task to replay on other models"}
        onClick={() => {
          if (kept) dispatch(local("ui/open", { dialog: "compare", arg: `${e.bot}:cmpCases` }));
          else {
            // The draft comes back as case_draft; the case dialog shows it.
            send({ type: "draft_test_case", bot: e.bot, seq: e.seq });
            dispatch(local("ui/open", { dialog: "case", arg: `${e.bot}:${e.seq}` }));
          }
        }}
      >
        {kept ? "✓ test case" : "Test case…"}
      </Button>
    </span>
  );
}

function ReportCard({ e }: { e: Extract<BotEvent, { kind: "report" }> }) {
  const app = useApp();
  const open = () => openReport(app, e.bot, e.id);
  return (
    <div
      className="report-card"
      role="button"
      tabIndex={0}
      aria-label={`Open the report: ${e.title}`}
      title={new Date(e.ts_ms).toLocaleString()}
      onClick={open}
      onKeyDown={(ev) => { if (ev.key === "Enter" || ev.key === " ") { ev.preventDefault(); open(); } }}
    >
      <div className="kicker">Report</div>
      <div className="title">{e.title}</div>
      <div className="summary">{e.summary}</div>
      <div className="when">{`${new Date(e.ts_ms).toLocaleDateString([], { month: "short", day: "numeric", year: "numeric" })} · ${e.sources} source${e.sources === 1 ? "" : "s"}`}</div>
    </div>
  );
}

/** The page a bot is browsing right now, refreshed every few seconds while
 *  this chat is on screen: what it's doing, as it does it. Tap to see it
 *  full screen. Gone when the turn ends (the reply takes its place). */
function LivePeek({ peek }: { peek: { url: string; title: string; image: string } }) {
  const [big, setBig] = useState(false);
  let site = peek.url;
  try {
    site = new URL(peek.url).host.replace(/^www\./, "");
  } catch {}
  return (
    <figure className="page-shot live-peek" aria-live="off">
      <figcaption>
        <span className="kicker">
          <span className="live-dot" aria-hidden="true" /> Live
        </span>
        <span className="where">{peek.title || site}</span>
        <span className="site">{site}</span>
      </figcaption>
      <button type="button" className="shot" aria-label="See the page it's on full screen" onClick={() => setBig(true)}>
        <img src={peek.image} alt={`The page it's on now: ${peek.title || site}`} />
      </button>
      {big ? <PictureViewer src={peek.image} alt={`The page it's on now: ${peek.title || site}`} onClose={() => setBig(false)} /> : null}
    </figure>
  );
}

/** The signed-in page a bot ended a browsing turn on (a dashboard, a
 *  cart, a school report): what it read its answer from, which the person
 *  can't simply open from a link. Tap to see it full screen and zoom in. A device keeps only
 *  each chat's newest picture offline; older cards say so. */
function PageShotCard({ e }: { e: Extract<BotEvent, { kind: "page_shot" }> }) {
  const [big, setBig] = useState(false);
  let site = e.url;
  try {
    site = new URL(e.url).host.replace(/^www\./, "");
  } catch {}
  return (
    <figure className="page-shot" title={new Date(e.ts_ms).toLocaleString()}>
      <figcaption>
        <span className="kicker">Where it ended</span>
        <a href={e.url} target="_blank" rel="noreferrer noopener" className="where">{e.title || site}</a>
        <span className="site">{site}</span>
      </figcaption>
      {e.image ? (
        <button type="button" className="shot" aria-label="See the page full screen, to zoom in" onClick={() => setBig(true)}>
          <img src={e.image} alt={`The page it ended on: ${e.title || site}`} loading="lazy" />
        </button>
      ) : (
        <div className="shot-gone">An older picture isn't kept on this device; the newest one is.</div>
      )}
      {big && e.image ? <PictureViewer src={e.image} alt={`The page it ended on: ${e.title || site}`} onClose={() => setBig(false)} /> : null}
    </figure>
  );
}

/** A note in Records, as kept then: opens on the home computer, or
 *  shows in Records. */
function NoteCard({ e, homeComputer }: { e: Extract<BotEvent, { kind: "home_note" }>; homeComputer: boolean }) {
  const { send, dispatch, toast } = useApp();
  const record = useDownloads().record;
  const name = recordFileName(e.title, e.file.split("/").pop() || "");
  const day = new Date(`${e.day}T12:00`).toLocaleDateString([], { month: "short", day: "numeric", year: "numeric" });
  return (
    <div className="note-card">
      <span className="note-icon" aria-hidden="true">{e.private ? "🔒" : "📄"}</span>
      <span className="note-text">
        <span className="note-title">{e.title}</span>
        <span className="note-meta">{`${day} · Records/${e.file.split("/").slice(0, -1).join("/")}`}</span>
      </span>
      {homeComputer ? (
        <Button kind="quiet" size="sm" onClick={() => send({ type: "open_note", id: e.id, reveal: false })}>Open</Button>
      ) : null}
      {record ? <DownloadButton name={name} onClick={() => runDownload(record(e.id, name), toast)} /> : null}
      <Button kind="quiet" size="sm" onClick={() => dispatch(local("ui/page", { page: "notes" }))}>All records</Button>
    </div>
  );
}

/** A picture's media type from its name (the original's, for the viewer). */
function pictureType(name: string): string {
  const ext = name.split(".").pop()?.toLowerCase() ?? "";
  return { png: "image/png", gif: "image/gif", webp: "image/webp", heic: "image/heic", heif: "image/heif" }[ext] ?? "image/jpeg";
}

/** The files sent with a message. A click opens one (on the home computer,
 *  or in the phone's own viewer); the arrow beside it downloads a copy. */
function SentFiles({ e, homeComputer }: { e: Extract<BotEvent, { kind: "user_message" }>; homeComputer: boolean }) {
  const { send, toast } = useApp();
  const chatFile = useDownloads().chatFile;
  const download = chatFile ? (f: { id: string; name: string }) => () => runDownload(chatFile(e.bot, e.seq, f.id, f.name), toast) : undefined;
  const photos = e.files.filter((f) => f.thumb);
  // A phone shows a photo full screen: its small picture at once, then the
  // original from the home computer; Save or share hands it to the phone.
  const device = deviceBridge(window);
  const [big, setBig] = useState<{ id: string; name: string; thumb: string; full: string | null; failed: boolean } | null>(null);
  const showBig = (f: (typeof photos)[number]) => {
    if (!device?.chatFile || !f.thumb) return;
    setBig({ id: f.id, name: f.name, thumb: f.thumb, full: null, failed: false });
    device.chatFile(e.bot, e.seq, f.id, f.name).then(
      async (b64) => {
        // Decoded first, off screen, then swapped in at once: no flash
        // between the small picture and the original.
        const full = `data:${pictureType(f.name)};base64,${b64}`;
        const img = new Image();
        img.src = full;
        await img.decode().catch(() => {});
        setBig((b) => (b && b.id === f.id ? { ...b, full } : b));
      },
      () => setBig((b) => (b && b.id === f.id ? { ...b, failed: true } : b)),
    );
  };
  return (
    <div className="msg-files">
      {photos.map((f) => (
        <span key={f.id} className="msg-photo-wrap">
          <button
            type="button"
            className="msg-photo"
            title={homeComputer ? `Open ${f.name} on the home computer` : f.name}
            onClick={homeComputer ? () => send({ type: "open_file", bot: e.bot, seq: e.seq, id: f.id }) : device?.chatFile ? () => showBig(f) : undefined}
          >
            <img src={f.thumb} alt={f.name} loading="lazy" />
          </button>
          {download ? <DownloadButton name={f.name} className="file-dl on-photo" onClick={download(f)} /> : null}
        </span>
      ))}
      {big ? (
        <PictureViewer
          src={big.full ?? big.thumb}
          alt={big.name}
          onClose={() => setBig(null)}
          note={big.full ? undefined : big.failed ? "The full photo couldn't be fetched: this is its preview." : "Getting the full photo…"}
          action={
            big.full && device?.openChatFile
              ? { label: "Save or share", onClick: () => device.openChatFile?.(e.bot, e.seq, big.id, big.name).catch((err) => toast(String(err), true)) }
              : undefined
          }
        />
      ) : null}
      {e.files.filter((f) => !f.thumb).map((f) => {
        const kept = f.filed != null ? " · in Records" : "";
        const sub = f.private
          ? `Private · ${sizeText(f.size)}${kept}`
          : kept
            ? `${sizeText(f.size)}${kept}`
          : f.kind === "video"
            ? `Bots can't watch video: ${f.note || "still frames"} sent`
            : f.note || sizeText(f.size);
        // A tap opens it (on the home computer, or in the phone's own
        // viewer); Download beside it saves a copy.
        const open = homeComputer
          ? () => { send({ type: "open_file", bot: e.bot, seq: e.seq, id: f.id }); }
          : device?.openChatFile
            ? () => { device.openChatFile?.(e.bot, e.seq, f.id, f.name).catch((err) => toast(String(err), true)); }
            : undefined;
        const title = homeComputer ? "Open it on the home computer" : open ? `Open ${f.name}` : "Files open on the home computer";
        return <FileChip key={f.id} name={f.name} sub={sub} title={title} onOpen={open} onDownload={download?.(f)} />;
      })}
    </div>
  );
}

/** Files the bot handed over under its reply: a tap opens one in the
 *  phone's own viewer (to save or share), or on the home computer; the
 *  arrow beside it downloads a copy (see `useDownloads`). */
function BotFiles({ e, homeComputer }: { e: Extract<BotEvent, { kind: "bot_files" }>; homeComputer: boolean }) {
  const { send, toast } = useApp();
  const device = deviceBridge(window);
  const chatFile = useDownloads().chatFile;
  return (
    <div className="msg-files bot-files">
      {e.files.map((f) => {
        const openOnPhone = device?.openChatFile;
        const open: (() => void) | undefined = openOnPhone
          ? () => { openOnPhone(e.bot, e.seq, f.id, f.name).catch((err) => toast(String(err), true)); }
          : homeComputer
            ? () => { send({ type: "open_file", bot: e.bot, seq: e.seq, id: f.id }); }
            : undefined;
        const download = chatFile ? () => runDownload(chatFile(e.bot, e.seq, f.id, f.name), toast) : undefined;
        const sub = open || download ? sizeText(f.size) : `${sizeText(f.size)} · open it in the Oxbot app`;
        return <FileChip key={f.id} name={f.name} sub={sub} title={open ? `Open ${f.name}` : f.name} onOpen={open} onDownload={download} />;
      })}
    </div>
  );
}

/** When a message was sent, for its corner: "4:21 PM" today, "Nov 16,
 *  4:21 PM" this year, else with the year. */
export function stamp(ms: number, now = new Date()): string {
  const d = new Date(ms);
  const time = d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  if (d.toDateString() === now.toDateString()) return time;
  const day = d.toLocaleDateString([], d.getFullYear() === now.getFullYear() ? { month: "short", day: "numeric" } : { month: "short", day: "numeric", year: "numeric" });
  return `${day}, ${time}`;
}

function When({ ms }: { ms: number }) {
  return <time className="msg-time" dateTime={new Date(ms).toISOString()}>{stamp(ms)}</time>;
}

/** One stored event, or nothing for kinds the chat doesn't show. */
const EventView = memo(function EventView({ e, ctx }: { e: BotEvent; ctx: Ctx }) {
  const title = new Date(e.ts_ms).toLocaleString();
  switch (e.kind) {
    case "user_message": {
      const color = e.from ? ctx.people[e.from] || "var(--muted)" : undefined;
      return (
        <div className="mine" title={title} style={color ? vars({ person: color }) : undefined}>
          {e.from ? <div className="who" title={e.from}><i className="person-dot" />{shortName(e.from, Object.keys(ctx.people))}</div> : null}
          {e.text || !e.files?.length ? <div className="msg me">{e.text}<When ms={e.ts_ms} /></div> : null}
          {e.files?.length ? <SentFiles e={e} homeComputer={ctx.homeComputer} /> : null}
          {e.text || !e.files?.length ? null : <When ms={e.ts_ms} />}
        </div>
      );
    }
    case "assistant_message": return <div className="msg bot" data-seq={e.seq} title={title}><MdView text={e.text} /><When ms={e.ts_ms} /></div>;
    case "bot_files": return <BotFiles e={e} homeComputer={ctx.homeComputer} />;
    // Folded into one line per run of steps by the log itself.
    case "tool_use": return null;
    case "turn_done":
      return (
        <div className="done" title={title}>
          {e.ok ? `done in ${(e.duration_ms / 1000).toFixed(1)}s` : "stopped"}
          {e.seq && ctx.rated ? <RateRow e={e} r={ctx.rated} /> : null}
        </div>
      );
    // Only a practice run's own transcript has these.
    case "dry_run": return <div className="dryline" title={title}>{`would ${e.action} ${e.target} on ${e.site}`}</div>;
    case "net_blocked": return <div className="dryline" title={title}>{`blocked a ${e.method} to ${e.host}`}</div>;
    case "error": return <div className="err" title={title}>{e.message}</div>;
    case "approval": return <div className="redline" title={title}>{`⚠ ${OUTCOME[e.outcome] || e.outcome}: ${e.action} ${e.target} on ${e.site}`}</div>;
    case "report": return <ReportCard e={e} />;
    case "page_shot": return <PageShotCard e={e} />;
    case "home_note": return <NoteCard e={e} homeComputer={ctx.homeComputer} />;
    case "blocked": return <div className="redline" title={title}>{`⚠ ${e.message}`}</div>;
    case "allowed_by_rule": return <div className="tool" title={title}>{`always allowed: ${e.action} ${e.target} on ${e.site}`}</div>;
    case "note": return <div className="tool note-line" title={title}>{e.text}</div>;
    case "task": return <div className="tool note-line task-line" title={title}>{`Planned: ${e.title} (${e.steps} ${e.steps === 1 ? "step" : "steps"})`}</div>;
    case "sign_in": {
      const t = { done: `Signed in to ${e.site}. Remembered until you sign out in Settings → Bots → Websites.`, cancelled: `Didn't sign in to ${e.site}`, timed_out: `No answer; didn't sign in to ${e.site}` }[e.outcome] || e.site;
      return <div className="signline" title={title}>{t}</div>;
    }
    default: return null;
  }
});

function MeterView({ m }: { m: Meter }) {
  return <div className="meter">{`· ${m.model.replace(/^.*\//, "")} · ${m.requests} question${m.requests === 1 ? "" : "s"} · ${money(m.cost_usd || 0)}`}</div>;
}

function LockedView({ info }: { info: BotInfo }) {
  // Nothing of the chat is sent here: these blurred lines are only a picture.
  const maker = info.created_by || "its maker";
  return (
    <div className="locked-view">
      {([[70, false], [45, true], [85, false], [55, true], [65, false]] as const).map(([w, me], i) => (
        <div key={i} className={`ghostline${me ? " me" : ""}`} style={vars({ w: `${w}%` })} />
      ))}
      <div className="note">
        {LOCK}
        <div>{`${maker}'s private bot`}</div>
        <small>{info.sharing === "people" ? `Only ${maker} and the people they shared it with can open it.` : `Only ${maker} can open it.`}</small>
      </div>
    </div>
  );
}

const EMPTY_PEOPLE: Record<string, string> = {};

export function Log() {
  const app = useApp();
  const current = useSel((s) => s.ui.current);
  const info = useSel((s) => (s.ui.current ? s.bots.byId[s.ui.current] : undefined));
  const chat = useSel((s) => (s.ui.current ? s.chat.bots[s.ui.current] : undefined));
  const peopleList = useSel((s) => s.home.people);
  const settings = useSel((s) => s.connection.settings);
  const ratings = useSel((s) => (s.ui.current ? s.chat.ratings[s.ui.current] : undefined));
  const ref = useRef<HTMLDivElement>(null);
  // The chat follows new messages while the user is at the bottom; once
  // they scroll up to read, it stays where they are.
  const atBottom = useRef(true);
  const fromBottom = useRef(0);
  // Scrolled well up: a down arrow takes them back to the latest, with a
  // dot when something new came in meanwhile.
  const [away, setAway] = useState(false);
  const [unseen, setUnseen] = useState(false);
  const seenCount = useRef(0);
  const shown = useRef<{ bot: string | null; firstSeq: number }>({ bot: null, firstSeq: 0 });

  const people = peopleList.length ? Object.fromEntries(peopleList.map((p) => [p.name, p.color])) : EMPTY_PEOPLE;
  const locked = isLocked(info);
  const owner = !!(settings?.owner && settings.dev_tools);
  const comparable = !!info && !info.central && !locked;
  const ctxRated = owner && comparable ? (ratings ?? { ratings: {}, cases: [] }) : null;
  const homeComputer = !!settings?.home_computer;
  // Kept the same object while nothing in it changed, so events don't redraw.
  const ctxRef = useRef<Ctx | null>(null);
  const prev = ctxRef.current;
  const ctx: Ctx = prev && prev.people === people && prev.homeComputer === homeComputer && prev.rated === ctxRated ? prev : { people, homeComputer, rated: ctxRated };
  ctxRef.current = ctx;

  const scrollDown = useCallback((force = false) => {
    const log = ref.current;
    if (!log) return;
    if (force || atBottom.current) {
      log.scrollTop = log.scrollHeight;
      atBottom.current = true;
      setAway(false);
    }
    fromBottom.current = log.scrollHeight - log.scrollTop;
  }, []);

  const b: BotChat = chat ?? newBotChat();
  // After each change: an earlier page drawn above keeps what's on screen in
  // place; a new bot starts at the bottom; otherwise follow if at the bottom.
  useLayoutEffect(() => {
    const log = ref.current;
    if (!log) return;
    const was = shown.current;
    if (was.bot !== current) {
      atBottom.current = true;
      scrollDown(true);
      // Pictures and code blocks can grow the chat after it's drawn.
      requestAnimationFrame(() => scrollDown());
    } else if (b.firstSeq && was.firstSeq && b.firstSeq < was.firstSeq && b.events.length) {
      log.scrollTop = log.scrollHeight - fromBottom.current;
    } else scrollDown();
    shown.current = { bot: current, firstSeq: b.firstSeq };
    fromBottom.current = log.scrollHeight - log.scrollTop;
  });

  // A message to show (a Meal Plan recipe from this chat): older pages
  // load until it's there, then it's scrolled to the top and marked.
  const jump = useSel((s) => s.ui.jump);
  useEffect(() => {
    const log = ref.current;
    if (!log || !jump || jump.bot !== current || !b.events.length) return;
    const el = log.querySelector<HTMLElement>(`[data-seq="${jump.seq}"]`);
    if (el) {
      atBottom.current = false;
      el.scrollIntoView({ block: "start" });
      el.classList.add("jumped");
      app.dispatch(local("ui/jump", {}));
      setTimeout(() => el.classList.remove("jumped"), 2600);
      return;
    }
    if (b.firstSeq && jump.seq < b.firstSeq && b.hasOlder) {
      if (!b.loadingOlder && app.send({ type: "older", bot: jump.bot, before: b.firstSeq, limit: PAGE })) {
        app.dispatch(local("chat/olderAsked", { bot: jump.bot }));
      }
      return;
    }
    // Not in this chat (deleted, or tidied away): just the chat.
    if (!b.hasOlder || jump.seq >= b.firstSeq) app.dispatch(local("ui/jump", {}));
  }, [app, jump, current, b.events, b.firstSeq, b.hasOlder, b.loadingOlder]);

  // Something new while scrolled up: the arrow gets its dot.
  const count = b.events.length + (b.stream ? 1 : 0);
  useEffect(() => {
    if (!away) {
      seenCount.current = count;
      setUnseen(false);
    } else if (count > seenCount.current) setUnseen(true);
  }, [away, count]);
  useEffect(() => {
    if (current) setAway(false);
  }, [current]);

  // After a history page for the open chat: page back if near the top.
  useEffect(() => {
    if (!current || !b.histN) return;
    const raf = requestAnimationFrame(() => maybeLoadOlder(app, ref.current));
    return () => cancelAnimationFrame(raf);
  }, [app, current, b.histN]);

  // Cards opening below the log make it shorter: keep the latest message in view.
  useEffect(() => {
    const log = ref.current;
    if (!log || typeof ResizeObserver !== "function") return;
    const ro = new ResizeObserver(() => scrollDown());
    ro.observe(log);
    return () => ro.disconnect();
  }, [scrollDown]);

  const onScroll = () => {
    const log = ref.current;
    if (!log) return;
    const below = log.scrollHeight - log.scrollTop - log.clientHeight;
    atBottom.current = below < 160;
    setAway(below > 400);
    fromBottom.current = log.scrollHeight - log.scrollTop;
    maybeLoadOlder(app, log);
  };

  let body: ReactNode = null;
  if (current && info && locked) body = <LockedView info={info} />;
  else if (current) {
    const empty = b.events.length === 0 && !b.stream;
    const meters = new Map<number, Meter[]>();
    for (const m of b.meters) meters.set(m.after, [...(meters.get(m.after) ?? []), m.meter]);
    const steps = foldSteps(b.events);
    const where = info?.private ? `${info.created_by || "its maker"}'s own browser` : "the home browser";
    body = (
      <>
        {empty ? (
          <div className="empty">{`Send a message to start. The bot follows its instructions, browses the web in ${where}, and keeps files in its own folder.`}</div>
        ) : (
          b.events.map((e) => {
            // A run of steps is one line at its first step; the run still
            // going shows in the status line below instead.
            const run = e.kind === "tool_use" && !(b.busy && e.seq === steps.tailSeq) ? steps.runs.get(e.seq) : undefined;
            const line = run ? doneLine(run) : null;
            return (
              <Fragment key={e.seq}>
                {line ? <div className="tool" title={new Date(e.ts_ms).toLocaleString()}>{line}</div> : <EventView e={e} ctx={ctx} />}
                {meters.get(e.seq)?.map((m, i) => <MeterView key={i} m={m} />)}
              </Fragment>
            );
          })
        )}
        {b.stream ? <div className="msg bot streaming"><MdView text={b.stream} /></div> : null}
        {b.draft && !b.stream ? (
          <div className="msg bot draft" title="The bot is checking this answer; the checked one replaces it">
            <MdView text={b.draft} />
          </div>
        ) : null}
        {b.busy && b.peek ? <LivePeek peek={b.peek} /> : null}
        {b.busy && !b.stream ? (
          <div className="typing">
            <span className="ttt"><Board /></span>
            <span className="txt">{(b.draft ? "Checking its answer…" : statusLine(b.activity, steps.tail, steps.site)).replace(/…$/, "")}</span>
          </div>
        ) : null}
      </>
    );
  }

  const toLatest = () => {
    const log = ref.current;
    if (!log) return;
    atBottom.current = true;
    setAway(false);
    const smooth = !globalThis.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    log.scrollTo({ top: log.scrollHeight, behavior: smooth ? "smooth" : "auto" });
  };

  return (
    // biome-ignore lint: a picture finishing loading scrolls the chat (load doesn't bubble)
    <div className="log" id="log" aria-live="polite" ref={ref} onScroll={onScroll} onLoadCapture={() => scrollDown()}>
      {body}
      {away && current ? (
        <div className="to-latest">
          <button type="button" id="toLatest" className="to-latest-btn" aria-label={unseen ? "New messages: go to the latest" : "Go to the latest"} title="Go to the latest" onClick={toLatest}>
            <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <path d="M12 5v14M6 13l6 6 6-6" />
            </svg>
            {unseen ? <span className="to-latest-dot" /> : null}
          </button>
        </div>
      ) : null}
    </div>
  );
}

