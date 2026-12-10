// A phone's (or tablet's) home screen: one page of tiles. At the top, you
// (Settings), the oxbot logo and New bot. Then the Home's four bots, always
// first and in the same order; the bots pinned to the top, in pin order;
// every other bot; and Explore bots last. Each tile shows a glance of what
// the bot keeps: today's events, the next meal, what to buy, a tracker's
// ring, a page's progress, or a chat bot's latest reply. A tap opens the
// bot; a long press its menu (Pin to top, Rename…). Wider screens keep the
// sidebar (Sidebar.tsx).
import { type PointerEvent, useEffect, useRef, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { avatarColor, avatarSvg } from "../../components/brand";
import { PlusIcon, vars } from "../../components/ui";
import type { BotInfo } from "../../net/protocol";
import { botList } from "../../state/bots";
import { waitingBots } from "../../state/cards";
import { HOME_LEADS, isUnread } from "../../state/sidebar";
import { local } from "../../state/store";
import { checkItems, type Page, readPage, ymd } from "../BotPage/page";
import { PREMIUM_BOTS, PREMIUM_BOTS_TAB, premiumNote } from "../Chat/actions";
import { BrandMark } from "./BrandMark";
import type { MenuFor } from "./BotMenu";
import { HomeIcon } from "./HomeIcon";
import { GearIcon, initial } from "./SideButton";
import { getTilesAcross, onTilesChange } from "../../theme/theme";
import "./dashboard.css";

/** The plan's short name beside the logo: the Family Planner is Free,
 *  Pro (a trial too, and Premium from before) is Pro, and Max, Ultra or
 *  any other plan shows as the home calls it. Only the label changes here; the plans themselves are
 *  set in Accounts. */
export function tierName(plan: string): string {
  const p = plan.trim();
  if (/^premium\b/i.test(p)) return "Pro";
  if (/^family planner\b/i.test(p)) return "Free";
  return p.split(" · ")[0] ?? p;
}

/** What a tile shows under its name: a ring, a bar, a number and a line. */
export interface Glance {
  ring?: { value: number; max: number } | undefined;
  bar?: { done: number; total: number } | undefined;
  big?: string | undefined;
  line?: string | undefined;
}

const SLOTS = ["breakfast", "lunch", "dinner"];
const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
const time = (iso: string) => {
  const m = /T(\d\d):(\d\d)/.exec(iso);
  if (!m) return "";
  const h = Number(m[1]);
  return `${h % 12 || 12}:${m[2]}${h < 12 ? "am" : "pm"}`;
};

/** A Home bot's glance, from what the phone has of the home. */
export function homeGlance(page: string, s: ReturnType<ReturnType<typeof useApp>["store"]["getState"]>, now: Date): Glance {
  const today = ymd(now);
  switch (page) {
    case "calendar": {
      const events = s.calendar.events
        .filter((e) => !e.deleted_ms && e.event.starts.slice(0, 10) === today)
        .sort((a, b) => a.event.starts.localeCompare(b.event.starts));
      if (!events.length) return { big: "Nothing today" };
      const hhmm = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
      const next = events.find((e) => e.all_day || e.event.starts.slice(11, 16) >= hhmm) ?? events[events.length - 1];
      const at = next && !next.all_day ? time(next.event.starts) : "";
      return { big: `${plural(events.length, "event")} today`, line: next ? [at, next.event.title].filter(Boolean).join(" · ") : undefined };
    }
    case "meals": {
      const meals = s.meals.meals.filter((m) => m.meal.day === today);
      if (!meals.length) return { big: "Nothing planned today" };
      const nowSlot = now.getHours() < 10 ? 0 : now.getHours() < 15 ? 1 : 2;
      const next = SLOTS.slice(nowSlot).map((slot) => meals.find((m) => m.meal.slot === slot)).find(Boolean) ?? meals[meals.length - 1];
      const slot = next ? next.meal.slot.charAt(0).toUpperCase() + next.meal.slot.slice(1) : "";
      return { big: `${plural(meals.length, "meal")} today`, line: next ? `${slot} · ${next.meal.title}` : undefined };
    }
    case "groceries": {
      const left = s.meals.groceries.filter((g) => !g.done);
      if (!left.length) return { big: "Nothing to buy" };
      return { big: `${left.length} to buy`, line: left.slice(0, 2).map((g) => g.item.name).join(", ") };
    }
    case "notes": {
      const notes = s.notes.notes;
      const added = notes.filter((n) => ymd(new Date(n.uploaded_ms)) === today);
      const latest = [...notes].sort((a, b) => b.uploaded_ms - a.uploaded_ms)[0];
      if (added.length) return { big: `${plural(added.length, "record")} today`, line: latest?.title };
      return { big: plural(notes.length, "record"), line: latest ? `Latest: ${latest.title}` : undefined };
    }
    default:
      return {};
  }
}

/** A bot page's glance: its ring (a tracker's day against its target), its
 *  progress, its first number, what's left to tick, or its next step. */
export function pageGlance(page: Page, now: Date): Glance {
  const today = ymd(now);
  const unit = page.unit ? ` ${page.unit}` : "";
  if (page.ring && page.ring.max > 0) return { ring: page.ring, big: `${Math.round(page.ring.value).toLocaleString()} of ${page.ring.max.toLocaleString()}`, line: page.ring.label };
  if (page.layout === "calendar" && page.target) {
    const total = page.days?.[today]?.total ?? 0;
    return { ring: { value: total, max: page.target }, big: `${Math.round(total).toLocaleString()} of ${page.target.toLocaleString()}${unit}`, line: "today" };
  }
  if (page.progress && page.progress.total > 0) {
    // A short label reads with the numbers ("5 of 20 done"); a long one under them.
    const label = page.progress.label?.trim() ?? "";
    const short = label.length > 0 && label.length <= 12;
    return {
      bar: { done: page.progress.done, total: page.progress.total },
      big: `${page.progress.done} of ${page.progress.total}${short ? ` ${label.toLowerCase()}` : ""}`,
      line: short ? undefined : label || undefined,
    };
  }
  const first = page.bars?.[0];
  if (first && first.max > 0) return { bar: { done: first.value, total: first.max }, big: `${first.value} of ${first.max}${first.unit ? ` ${first.unit}` : ""}`, line: first.label };
  const stat = page.stats?.[0];
  if (stat) return { big: `${stat.value}`, line: stat.label };
  if (page.layout === "checklist") {
    const items = checkItems(page);
    const left = items.filter((i) => !i.done);
    return { bar: items.length ? { done: items.length - left.length, total: items.length } : undefined, big: left.length ? `${left.length} to do` : "All done", line: left[0]?.title };
  }
  if (page.layout === "plan" || page.layout === "calendar") {
    const items = page.days?.[today]?.items ?? [];
    return items.length ? { big: `${plural(items.length, "thing")} today`, line: items[0]?.title } : { big: "Nothing today" };
  }
  if (page.layout === "trail" && page.steps?.length) return { big: plural(page.steps.length, "stop"), line: page.steps[0]?.label };
  if (page.layout === "reader" && page.story) return { line: page.story.title };
  const item = page.sections?.[0]?.items?.[0];
  return { line: page.subtitle || item?.title || page.title };
}

function Ring({ value, max }: { value: number; max: number }) {
  const r = 15;
  const c = 2 * Math.PI * r;
  const part = Math.max(0, Math.min(1, value / max));
  const over = value > max * 1.05;
  return (
    <svg className="tile-ring" viewBox="0 0 36 36" aria-hidden="true">
      <circle cx="18" cy="18" r={r} className="ring-track" />
      <circle cx="18" cy="18" r={r} className={over ? "ring-fill over" : "ring-fill"} strokeDasharray={`${c * part} ${c}`} transform="rotate(-90 18 18)" />
    </svg>
  );
}

export function Dashboard({ openMenu, openHome, toSettings }: {
  openMenu: (f: MenuFor, x: number, y: number) => void;
  openHome: (h: (typeof HOME_LEADS)[number]) => void;
  toSettings: () => void;
}) {
  const app = useApp();
  const { send, dispatch, store } = app;
  const s = useSel((x) => x);
  const status = s.connection.status;
  const open = s.ui.sideOpen;
  const you = s.connection.settings?.you ?? "";
  const aiOff = !!s.home.profile?.ai_off;
  const waiting = waitingBots(s.cards);
  const now = new Date();
  const today = ymd(now);
  const [across, setAcross] = useState(getTilesAcross);
  useEffect(() => onTilesChange(() => setAcross(getTilesAcross())), []);

  // Fresh glances each time the screen shows: today's events and meals
  // (unless the views have them already), the lists, and each page.
  useEffect(() => {
    if (!open || status !== "open") return;
    const st = store.getState();
    const has = (from: string, to: string) => !!from && from <= today && today <= to;
    if (!has(st.calendar.from, st.calendar.to)) send({ type: "home_events", from: today, to: today });
    if (!has(st.meals.from, st.meals.to)) send({ type: "home_meals", from: today, to: today });
    send({ type: "groceries" });
    send({ type: "home_notes" });
    for (const b of Object.values(st.bots.byId)) if (b.view) send({ type: "get_bot_view", bot: b.id });
  }, [open, status, send, store, today]);

  const byId = s.bots.byId;
  const homes = HOME_LEADS.filter((h) => h.page === "calendar" || byId[h.id]);
  const isHome = (id: string) => HOME_LEADS.some((h) => h.id === id);
  const pinned = aiOff ? [] : s.sidebar.pinned.filter((id) => byId[id] && !byId[id].central && !isHome(id));
  // The Assistant (it leads the bots from the home computer) has no tile.
  const rest = aiOff ? [] : botList(s.bots).filter((b) => !b.central).map((b) => b.id).filter((id) => !isHome(id) && !pinned.includes(id));

  // A long press opens the bot's menu (a phone's right click).
  const press = useRef<{ t: ReturnType<typeof setTimeout>; fired: boolean } | null>(null);
  const startPress = (id: string, ev: PointerEvent<HTMLButtonElement>) => {
    const { clientX: x, clientY: y } = ev;
    const p = { fired: false, t: setTimeout(() => { p.fired = true; openMenu({ bot: id }, x, y); }, 500) };
    press.current = p;
  };
  const endPress = () => { if (press.current) clearTimeout(press.current.t); };
  const tapped = () => { const fired = press.current?.fired; press.current = null; return !fired; };

  // A tile always opens the bot on its own page (the plan, the tracker's
  // day), with its message bar, never on the chat it was last left on.
  const onPage = (page: string) => dispatch(local("ui/homeMode", { page, mode: "split" }));
  const openBot = (id: string) => {
    onPage("view");
    dispatch(local("ui/select", { bot: id }));
  };

  const botTile = (id: string, pin: boolean) => {
    const b: BotInfo | undefined = byId[id];
    if (!b) return null;
    const page = b.view ? readPage(s.home.botViews[id]) : null;
    // A bot without a page shows its face, always: its last reply is known
    // only once its messages have loaded this session, so showing it made
    // the tile flip between the reply and the face (new replies get the dot).
    const glance: Glance = page ? pageGlance(page, now) : {};
    const unread = isUnread(s.sidebar, id);
    return (
      <button
        key={id}
        type="button"
        className={`tile${page ? " has-page" : ""}${waiting.has(id) ? " needs" : ""}`}
        data-bot={id}
        style={vars({ tint: avatarColor(id) })}
        onClick={() => tapped() && openBot(id)}
        onPointerDown={(ev) => startPress(id, ev)}
        onPointerUp={endPress}
        onPointerCancel={endPress}
        onPointerLeave={endPress}
        onContextMenu={(ev) => { ev.preventDefault(); }}
      >
        <span className="tile-bubble">
          <Marks needs={waiting.has(id)} unread={unread} pin={pin} />
          {glance.ring || glance.bar || glance.big || glance.line ? (
            <TileGlance g={glance} unread={unread} />
          ) : (
            // Nothing to glance at yet: the bot's face, big.
            // biome-ignore lint/security/noDangerouslySetInnerHtml: oxbot's own SVG
            <span className="tile-glance tile-big-face" style={vars({ tint: avatarColor(id) })} dangerouslySetInnerHTML={{ __html: avatarSvg(id, b.central) }} />
          )}
        </span>
        <span className="tile-foot">
          {/* biome-ignore lint/security/noDangerouslySetInnerHtml: oxbot's own SVG */}
          <span className="tile-face" style={vars({ tint: avatarColor(id) })} dangerouslySetInnerHTML={{ __html: avatarSvg(id, b.central) }} />
          <span className="tile-name">{b.name || id}</span>
        </span>
      </button>
    );
  };

  return (
    <div className="dash">
      <header className="dash-head">
        <button type="button" className="dash-me" aria-label={you ? `Settings (${you})` : "Settings"} onClick={toSettings}>
          {you ? <span aria-hidden="true">{initial(you)}</span> : <GearIcon />}
          {s.sidebar.warnings > 0 ? <i className="tile-dot" aria-label={`${s.sidebar.warnings} warnings`} /> : null}
        </button>
        {/* The logo, and the home's plan beside it (Pro, Max, Family Planner…). */}
        <span className="dash-brand">
          <span className="dash-logo">
            <BrandMark />
            {s.home.profile?.plan ? <span className="dash-plan">{tierName(s.home.profile.plan)}</span> : null}
          </span>
        </span>
        <button
          type="button"
          className="dash-new"
          id="newBot"
          aria-label="New bot"
          onClick={() => (aiOff ? premiumNote(app, PREMIUM_BOTS) : dispatch(local("ui/open", { dialog: "newBot" })))}
        >
          <PlusIcon />
        </button>
      </header>
      {/* Under the header: "Updating…" while the home catches the phone up. */}
      <div className="dash-scroll">
      <div className="dash-notes">
        {s.connection.updating ? (
          <div className="dash-updating" role="status" aria-live="polite">
            Updating…
          </div>
        ) : null}
      </div>
      <div className={`tiles across-${across}`}>
        {homes.map((h) => {
          const unread = byId[h.id] ? isUnread(s.sidebar, h.id) : false;
          return (
            <button key={h.id} type="button" className={`tile home tile-${h.page}`} id={`tile-${h.page}`} onClick={() => { onPage(h.page); openHome(h); }}>
              <span className="tile-bubble">
                <Marks needs={waiting.has(h.id)} unread={unread} pin={false} />
                <TileGlance g={homeGlance(h.page, s, now)} unread={false} />
              </span>
              <span className="tile-foot">
                <span className="tile-face home-face"><HomeIcon id={h.id} /></span>
                <span className="tile-name">{h.name}</span>
              </span>
            </button>
          );
        })}
        {pinned.map((id) => botTile(id, true))}
        {rest.map((id) => botTile(id, false))}
        <button
          type="button"
          className={`tile explore${aiOff ? " locked" : ""}`}
          id="exploreTile"
          onClick={() => (aiOff ? premiumNote(app, PREMIUM_BOTS_TAB) : dispatch(local("ui/open", { dialog: "explore" })))}
        >
          <span className="tile-bubble">
            <span className="tile-glance">
              <span className="explore-gift" aria-hidden="true">
                <GiftIcon />
              </span>
              <span className="tile-words">
                <span className="tile-line">{aiOff ? "Bots come with Pro" : "Trips, study plans, meals and more"}</span>
              </span>
            </span>
          </span>
          <span className="tile-foot">
            <span className="tile-face explore-face" aria-hidden="true">
              <GiftIcon />
            </span>
            <span className="tile-name">Explore bots</span>
          </span>
        </button>
      </div>
      </div>
    </div>
  );
}

/** A tile's corner: "needs you", a new-message dot, or the pin. */
function Marks({ needs, unread, pin }: { needs: boolean; unread: boolean; pin: boolean }) {
  if (!needs && !unread && !pin) return null;
  return (
    <span className="tile-marks">
      {pin ? (
        <span className="tile-pin" title="Pinned to top" role="img" aria-label="Pinned">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" strokeLinecap="round"><path d="M9 3.5h6l-1 5 3.5 3.5h-11L10 8.5zM12 12v8.5" /></svg>
        </span>
      ) : null}
      {needs ? <span className="tile-needs">needs you</span> : unread ? <i className="tile-dot" aria-label="New messages" /> : null}
    </span>
  );
}

function GiftIcon() {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" strokeLinecap="round">
      <rect x="3.5" y="8" width="17" height="4" rx="1" />
      <path d="M5 12v7.5a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V12" />
      <path d="M12 8v12.5" />
      <path d="M12 8C10.5 4.5 6.5 4.2 6.5 6.4 6.5 8 9.5 8 12 8zM12 8c1.5-3.5 5.5-3.8 5.5-1.6C17.5 8 14.5 8 12 8z" />
    </svg>
  );
}

function TileGlance({ g, unread }: { g: Glance; unread: boolean }) {
  return (
    <span className="tile-glance">
      {g.ring ? <Ring value={g.ring.value} max={g.ring.max} /> : null}
      <span className="tile-words">
        {g.big ? <span className="tile-big">{g.big}</span> : null}
        {g.bar ? (
          <span className="tile-bar" aria-hidden="true">
            <i style={{ width: `${Math.max(0, Math.min(100, (g.bar.done / Math.max(1, g.bar.total)) * 100))}%` }} />
          </span>
        ) : null}
        {g.line ? <span className={`tile-line${unread ? " unread" : ""}`}>{g.line}</span> : null}
      </span>
    </span>
  );
}
