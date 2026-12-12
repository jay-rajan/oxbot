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
import { deviceBridge } from "../../web/address";
import { useBackCloses } from "../../web/back";
import { isListLayout, listGlance } from "../BotPage/list";
import { type Page, readPage, ymd } from "../BotPage/page";
import { PREMIUM_BOTS, premiumNote } from "../Chat/actions";
import { BrandMark } from "./BrandMark";
import type { MenuFor } from "./BotMenu";
import { HomeIcon } from "./HomeIcon";
import { GearIcon, initial } from "./SideButton";
import { chosenGroups, groupBots, kindClass, kindOfReady, templateKinds, withTemplateKinds } from "../../state/groups";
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

/** A bot page's glance: its ring (a tracker's day against its target); a
 *  list's progress, next dated item or count (`listGlance`); its first
 *  number; or its next step. */
export function pageGlance(page: Page, now: Date): Glance {
  const today = ymd(now);
  const unit = page.unit ? ` ${page.unit}` : "";
  if (page.ring && page.ring.max > 0) return { ring: page.ring, big: `${Math.round(page.ring.value).toLocaleString()} of ${page.ring.max.toLocaleString()}`, line: page.ring.label };
  if (page.layout === "calendar" && page.target) {
    const total = page.days?.[today]?.total ?? 0;
    return { ring: { value: total, max: page.target }, big: `${Math.round(total).toLocaleString()} of ${page.target.toLocaleString()}${unit}`, line: "today" };
  }
  // A list (checklist, cards, plan): one way, as its page: progress when
  // things tick (and the next one), else the next dated item, else a count.
  if (isListLayout(page.layout)) {
    const g = listGlance(page, today);
    if (g) return g;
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
  if (page.layout === "calendar") {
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
  // A newer version in the phone's store: said once each time the app
  // opens, until Later (for this opening) or Update.
  const [update, setUpdate] = useState<string | null>(null);
  useEffect(() => {
    const store = deviceBridge(window)?.appUpdate;
    if (!store) return;
    store.check().then(
      (u) => {
        if (u.available && sessionStorage.getItem("oxbot.updateLater") !== (u.version ?? "")) setUpdate(u.version ?? "");
      },
      () => {},
    );
  }, []);
  const later = () => {
    sessionStorage.setItem("oxbot.updateLater", update ?? "");
    setUpdate(null);
  };
  const updateNow = () => deviceBridge(window)?.appUpdate?.start().catch((e) => app.toast(String(e), true));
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
    // The templates, for which bots came from which (they group alike).
    if (st.home.readyBots === null) send({ type: "list_ready_bots" });
    for (const b of Object.values(st.bots.byId)) if (b.view) send({ type: "get_bot_view", bot: b.id });
  }, [open, status, send, store, today]);

  const byId = s.bots.byId;
  const homes = HOME_LEADS.filter((h) => h.page === "calendar" || byId[h.id]);
  const isHome = (id: string) => HOME_LEADS.some((h) => h.id === id);
  // On the free plan (no AI) only bots with a page work: the family fills it
  // in itself. Those still show; the others wait for a plan with AI.
  const usable = (id: string) => !!byId[id] && !byId[id].central && !isHome(id) && (!aiOff || !!byId[id].view);
  const pinned = s.sidebar.pinned.filter(usable);
  // The Assistant (it leads the bots from the home computer) has no tile.
  // Pinned bots join the Home tiles in Favourites; the rest are grouped by
  // kind below.
  const newBot = () => (aiOff ? premiumNote(app, PREMIUM_BOTS) : dispatch(local("ui/open", { dialog: "newBot" })));
  // Templates open on every plan: on the free one they say which work
  // without AI.
  // From a section's +: the templates open at that section (Fun's + at Fun's).
  const templates = (kind?: string) => dispatch(local("ui/open", { dialog: "explore", ...(kind ? { arg: `kind:${kind}` } : {}) }));
  // Every + offers the two ways to a new bot: a template, or your own.
  const [addAt, setAddAt] = useState<{ x: number; y: number; kind?: string } | null>(null);
  useBackCloses(!!addAt, () => setAddAt(null), "add");
  const openAdd = (ev: { currentTarget: HTMLElement }, kind?: string) => {
    const r = ev.currentTarget.getBoundingClientRect();
    const w = 240;
    const h = 108;
    const x = Math.max(8, Math.min(r.right - w, innerWidth - w - 8));
    const below = r.bottom + 6;
    setAddAt({ x, y: below + h > innerHeight - 8 ? Math.max(8, r.top - h - 6) : below, ...(kind ? { kind } : {}) });
  };
  // A family with few bots of its own sees every section the templates
  // have, each with its +, until they have three (not a few picked bots).
  const own = botList(s.bots).filter((b) => !b.central && !isHome(b.id)).length;
  const made = groupBots(botList(s.bots).filter((b) => usable(b.id) && !pinned.includes(b.id)), templateKinds(s.home.readyBots), chosenGroups(s.home.sections, s.home.placed));
  const fresh = own < 3;
  const groups = fresh ? withTemplateKinds(made, s.home.readyBots) : made;
  // Under each section, a few templates to start from (not ones added; on
  // the free plan only those that work without AI); tapping one opens it.
  const ideasFor = (kind: string) =>
    fresh ? (s.home.readyBots ?? []).filter((t) => kindOfReady(t.kind) === kind && !t.added?.length && (!aiOff || t.manual)).slice(0, 3) : [];
  const openTemplate = (key: string) => dispatch(local("ui/open", { dialog: "explore", arg: key }));

  // A long press opens the bot's menu (a phone's right click).
  const press = useRef<{ t: ReturnType<typeof setTimeout>; fired: boolean } | null>(null);
  const startPress = (id: string, ev: PointerEvent<HTMLButtonElement>) => {
    const { clientX: x, clientY: y } = ev;
    const p = { fired: false, t: setTimeout(() => { p.fired = true; openMenu({ bot: id }, x, y); }, 500) };
    press.current = p;
  };
  const endPress = () => { if (press.current) clearTimeout(press.current.t); };
  const tapped = () => { const fired = press.current?.fired; press.current = null; return !fired; };

  // A tile opens the bot on its own page (the plan, the tracker's day),
  // with its message bar; but on its chat when there's something there to
  // read (a new reply after it worked) or a card waiting for you. Opened
  // again after that, it's the page again.
  const onPage = (page: string) => dispatch(local("ui/homeMode", { page, mode: "split" }));
  const openBot = (id: string) => {
    // A new reply or a card waiting: its chat. Else its page. (Said with
    // the select: opening another bot resets the mode.)
    const look = isUnread(s.sidebar, id) || waiting.has(id);
    dispatch(local("ui/select", { bot: id, mode: look ? "chat" : "split" }));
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
    const working = !!(s.sidebar.busy[id] ?? b.busy);
    return (
      <button
        key={id}
        type="button"
        className={`tile${page ? " has-page" : ""}${waiting.has(id) ? " needs" : ""}${working ? " working" : ""}`}
        title={working ? "Working…" : undefined}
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
          aria-haspopup="menu"
          onClick={openAdd}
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
        {update !== null ? (
          <div className="dash-update" role="status">
            <span>A new version of Oxbot is ready.</span>
            <button type="button" className="dash-update-go" id="appUpdate" onClick={updateNow}>
              Update
            </button>
            <button type="button" className="dash-update-later" onClick={later}>
              Later
            </button>
          </div>
        ) : null}
      </div>
      <section className="dash-group dash-favourites" aria-label="Favourites">
      <h2 className="dash-group-title">Favourites</h2>
      <div className={`tiles across-${across} tiles-home`}>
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
      </div>
      </section>
      {groups.map((g) => (
        <section key={g.title} className={`dash-group dash-kind ${kindClass(g.title)}`} aria-label={g.title}>
          <h2 className="dash-group-title">{g.title}</h2>
          <div className={`tiles across-${across}`}>
            {g.ids.map((id) => botTile(id, false))}
            {ideasFor(g.title).map((t) => (
              <button key={t.key} type="button" className="tile tile-template" data-template={t.key} onClick={() => openTemplate(t.key)}>
                <b className="tile-template-name">{t.name}</b>
                <span className="tile-template-blurb">{t.blurb}</span>
              </button>
            ))}
            {/* The end of each kind: make another bot, where the last row has
                room (never a row of its own; the header's + is always there). */}
            {/* A new family always sees each section's + after its ideas. */}
            {!fresh && g.ids.length % across === 0 ? null : (
            <button type="button" className="tile tile-add" aria-label={`New bot (${g.title})`} aria-haspopup="menu" onClick={(ev) => openAdd(ev, g.title)}>
              <span className="tile-add-plus" aria-hidden="true">
                <PlusIcon />
              </span>
            </button>
            )}
          </div>
        </section>
      ))}
      </div>
      {addAt ? (
        <>
          <button type="button" className="add-scrim" aria-label="Close" onClick={() => setAddAt(null)} />
          <div className="menu-pop add-menu" id="addMenu" role="menu" aria-label="New bot" style={{ left: addAt.x, top: addAt.y }}>
            <button type="button" className="menu-item" role="menuitem" id="addTemplates" onClick={() => { setAddAt(null); templates(addAt.kind); }}>
              Bot templates
            </button>
            <button type="button" className="menu-item" role="menuitem" id="addOwn" onClick={() => { setAddAt(null); newBot(); }}>
              Create your own
            </button>
          </div>
        </>
      ) : null}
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
