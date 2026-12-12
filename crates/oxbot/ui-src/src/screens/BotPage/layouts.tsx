// The pages a bot's data page (page.ts) is drawn as: List (the layouts
// checklist, cards and plan, as one page that adapts to what's on it:
// list.ts), Trail (a trip), Calendar (a tracker) and Reader. They share
// the pieces below (a header, stats, items, buttons). Ticks and clearing change
// the page on the home computer at once; a button says its words to the
// bot in its chat, as the person, so anything that sends, submits or
// spends still goes through oxbot's confirm card.
import { type ReactNode, useEffect, useMemo, useState } from "react";
import { useApp } from "../../app/context";
import { openChatAt } from "../Chat/actions";
import { PHONE } from "../Calendar/HomeMode";
import { weekLetters } from "../../state/calendar";
import { Button } from "../../components/ui";
import { cx } from "../../components/ui/cx";
import { pct, vars } from "../../components/ui/vars";
import { type Group, isListLayout, listModel, type Row, shortWhen } from "./list";
import {
  type Act,
  against,
  type Day,
  dayName,
  dayNum,
  fmt,
  type Item,
  monthName,
  monthOf,
  type Page,
  type Section,
  shiftMonth,
  startDay,
  type Tone,
  words,
  ymd,
} from "./page";

export interface Ctx {
  /** Say `text` to the bot, in its chat. */
  say: (text: string) => void;
  /** Tick or untick an item (by its id). */
  tick: (item: Item) => void;
  /** Clear ticked items, or every item with a tick box. */
  clear: (all: boolean) => void;
  /** Add by hand (no AI) where the page has open: a day ("YYYY-MM-DD"),
   *  an itinerary's step, a tab; else the first list (a story: a page). */
  add: (title: string, where?: Where) => void;
  /** Add a step at the end of an itinerary (its next day). */
  addStep: (label: string) => void;
  /** Remove an item by hand. */
  remove: (item: Item) => void;
  /** Remove page `index` of a story. */
  removePage: (index: number) => void;
  /** Where the page is open, as it changes (where the page's bar adds). */
  pickWhere?: (where: Where) => void;
  /** Reader: opens an earlier story to read (every item here is one). */
  openStory?: ((item: Item) => void) | undefined;
  /** Reader: opens an item that keeps a story's text, wherever it is. */
  openWithPages?: ((item: Item) => void) | undefined;
}

/** Where on a page something added by hand goes, and what to call it. */
export interface Where {
  day?: string;
  step?: number;
  tab?: number;
  /** The open place, in words ("Day 2 · Kyoto"), for the bar. */
  label?: string;
}

export function PageView({ page, ctx }: { page: Page; ctx: Ctx }) {
  const body = (() => {
    switch (page.layout) {
      case "calendar":
        return <CalendarLayout page={page} ctx={ctx} />;
      case "trail":
        return <TrailLayout page={page} ctx={ctx} />;
      case "reader":
        return <ReaderLayout page={page} ctx={ctx} />;
      default:
        // Checklist, cards, plan (and "list"): one List page.
        return <ListLayout page={page} ctx={ctx} />;
    }
  })();
  return (
    <div className={cx("vw", `vw-${page.layout}`, isListLayout(page.layout) && "vw-list")}>
      {body}
      {page.actions?.length ? <Acts acts={page.actions} ctx={ctx} /> : null}
    </div>
  );
}

// ---------- shared pieces

const toneClass = (t?: Tone) => (t && t !== "plain" ? `vw-tone-${t}` : "vw-tone-plain");

function Pill({ text, tone }: { text: string; tone?: Tone | undefined }) {
  return <span className={cx("vw-pill", toneClass(tone))}>{text}</span>;
}

function Head({ page }: { page: Page }) {
  if (!page.title && !page.subtitle) return null;
  return (
    <div className="vw-card vw-head">
      <div className="vw-row">
        {page.title ? <b className="vw-grow">{page.title}</b> : <span className="vw-grow" />}
        {page.badge ? <Pill text={page.badge.text} tone={page.badge.tone} /> : null}
      </div>
      {page.subtitle ? <div className="vw-sub">{page.subtitle}</div> : null}
    </div>
  );
}

function Stats({ page }: { page: Page }) {
  if (!page.stats?.length) return null;
  return (
    <div className="vw-stats">
      {page.stats.map((s) => (
        <div key={s.label} className={cx("vw-stat", toneClass(s.tone))}>
          <b>{fmt(s.value)}</b>
          <span>{s.label}</span>
        </div>
      ))}
    </div>
  );
}

function Note({ text }: { text?: string | undefined }) {
  return text ? <p className="vw-note"><Marked text={text} /></p> : null;
}

/** Text with its **words to sound out** marked and *slanted* words. */
function Marked({ text }: { text: string }) {
  return (
    <>
      {words(text).map((w, j) =>
        w.word ? (
          // biome-ignore lint/suspicious/noArrayIndexKey: parts in order
          <mark key={j} className="vw-word">
            {w.text}
          </mark>
        ) : w.em ? (
          // biome-ignore lint/suspicious/noArrayIndexKey: parts in order
          <em key={j}>{w.text}</em>
        ) : (
          w.text
        ),
      )}
    </>
  );
}

function Acts({ acts, ctx }: { acts: Act[]; ctx: Ctx }) {
  return (
    <div className="vw-acts">
      {acts.map((a) => (
        <Button key={a.label} kind={a.primary ? "primary" : "secondary"} size="sm" onClick={() => ctx.say(a.say)}>
          {a.label}
        </Button>
      ))}
    </div>
  );
}

function Link({ href, children }: { href?: string | undefined; children: ReactNode }) {
  const app = useApp();
  // A reply in a bot's chat (oxbot://chat/<bot>/<seq>): opens the chat there.
  const chat = /^oxbot:\/\/chat\/([a-z0-9_-]+)\/(\d+)$/i.exec(href ?? "");
  if (chat?.[1] && chat[2]) {
    const [, bot, seq] = chat;
    return (
      <button type="button" className="vw-chatlink" title="Open in the chat" onClick={() => openChatAt(app, bot, Number(seq), !!globalThis.matchMedia?.(PHONE).matches)}>
        {children}
      </button>
    );
  }
  if (!href || !/^https?:\/\//.test(href)) return <>{children}</>;
  return (
    <a href={href} target="_blank" rel="noreferrer">
      {children}
    </a>
  );
}

export function ItemRow({ item, ctx }: { item: Item; ctx: Ctx }) {
  return (
    <div className={cx("vw-card", "vw-item", item.done && "vw-done")}>
      <div className="vw-row">
        {item.check ? (
          <button
            type="button"
            role="checkbox"
            aria-checked={!!item.done}
            aria-label={item.title}
            className="vw-box"
            disabled={!item.id}
            onClick={() => ctx.tick(item)}
          >
            {item.done ? "✓" : ""}
          </button>
        ) : null}
        {item.time ? <span className="vw-time">{item.time}</span> : null}
        {ctx.openStory || (item.pages?.length && ctx.openWithPages) ? (
          <button type="button" className="vw-grow vw-main vw-open" onClick={() => (ctx.openStory ?? ctx.openWithPages)?.(item)}>
            <div className="vw-title">{item.title}</div>
            {item.sub ? <div className="vw-sub">{item.sub}</div> : null}
          </button>
        ) : (
          <div className="vw-grow vw-main">
            <div className="vw-title">
              <Link href={item.link}>{item.title}</Link>
            </div>
            {item.sub ? <div className="vw-sub">{item.sub}</div> : null}
          </div>
        )}
        {item.value !== undefined ? <b className="vw-value">{fmt(item.value)}</b> : null}
        {item.tag ? <Pill text={item.tag} tone={item.tone} /> : null}
        {item.id ? (
          <button type="button" className="vw-remove" aria-label={`Remove ${item.title}`} title="Remove" onClick={() => ctx.remove(item)}>
            ✕
          </button>
        ) : null}
      </div>
      {item.actions?.length ? <Acts acts={item.actions} ctx={ctx} /> : null}
    </div>
  );
}

function Sections({ sections, ctx }: { sections?: Section[] | undefined; ctx: Ctx }) {
  if (!sections?.length) return null;
  return (
    <>
      {sections.map((s, i) => (
        <section key={`${s.title ?? ""}${i}`} className="vw-section">
          {s.title ? <h3 className="vw-h">{s.title}</h3> : null}
          {s.text ? <p className="vw-text">{s.text}</p> : null}
          {s.items?.map((it, j) => (
            <ItemRow key={it.id ?? `${it.title}${j}`} item={it} ctx={ctx} />
          ))}
          <Note text={s.note} />
          {s.actions?.length ? <Acts acts={s.actions} ctx={ctx} /> : null}
        </section>
      ))}
    </>
  );
}

function Chips<T extends string>({ options, value, onChange, label }: { options: { id: T; label: string }[]; value: T; onChange: (v: T) => void; label: string }) {
  return (
    <div className="vw-chips" role="tablist" aria-label={label}>
      {options.map((o) => (
        <button key={o.id} type="button" role="tab" aria-selected={o.id === value} className={cx("vw-chip", o.id === value && "on")} onClick={() => onChange(o.id)}>
          {o.label}
        </button>
      ))}
    </div>
  );
}

function DayItems({ day, data, ctx, unit }: { day: string; data?: Day | undefined; ctx: Ctx; unit?: string | undefined }) {
  return (
    <section className="vw-section">
      <h3 className="vw-h">
        {dayName(day)}
        {data?.total !== undefined ? (
          <span className="vw-h-end">
            {fmt(data.total)}
            {unit ? ` ${unit}` : ""}
          </span>
        ) : null}
      </h3>
      {data?.items?.length ? data.items.map((it, j) => <ItemRow key={it.id ?? `${it.title}${j}`} item={it} ctx={ctx} />) : <p className="vw-empty">Nothing on this day.</p>}
      <Note text={data?.note} />
    </section>
  );
}

const today = () => ymd(new Date());

// ---------- Calendar: days with totals against a target

function CalendarLayout({ page, ctx }: { page: Page; ctx: Ctx }) {
  const [day, setDay] = useState(() => startDay(page.days, today()));
  // biome-ignore lint/correctness/useExhaustiveDependencies: tell the page each time the day changes
  useEffect(() => ctx.pickWhere?.({ day, label: `${dayName(day)} ${dayNum(day)}` }), [day]);
  const weeks = monthOf(day);
  const now = today();
  // The top follows the day picked: its total against the target, and its
  // own macros (the home sends each day's). Today falls back to the page's;
  // another day without its own shows no bars rather than today's.
  const picked = page.days?.[day];
  const ring =
    day === now && page.ring
      ? page.ring
      : page.target
        ? { value: picked?.total ?? 0, max: page.target }
        : day === now
          ? page.ring
          : undefined;
  const bars = picked?.bars ?? (day === now ? page.bars : undefined);
  return (
    <>
      <Head page={page} />
      {ring || bars?.length ? (
        <div className="vw-card vw-row vw-gauges">
          {ring ? (
            <div className="vw-ring" style={vars({ fill: pct(ring.value, ring.max) })}>
              <div>
                <b>{fmt(ring.value)}</b>
                <span>of {fmt(ring.max)}</span>
              </div>
            </div>
          ) : null}
          <div className="vw-grow vw-bars">
            {bars?.map((b, i) => (
              <div key={b.label}>
                <div className="vw-row vw-sub">
                  <span className="vw-grow">{b.label}</span>
                  <span>
                    {fmt(b.value)} / {fmt(b.max)}
                    {b.unit ? ` ${b.unit}` : ""}
                  </span>
                </div>
                <div className="vw-track">
                  <div className={cx("vw-fill", `vw-bar-${i % 3}`)} style={vars({ fill: pct(b.value, b.max) })} />
                </div>
              </div>
            ))}
          </div>
        </div>
      ) : null}
      <Stats page={page} />
      <div className="vw-row vw-nav">
        <b className="vw-grow">{monthName(day)}</b>
        <button type="button" className="vw-navbtn" aria-label="Last month" onClick={() => setDay(shiftMonth(day, -1))}>
          ‹
        </button>
        <button type="button" className="vw-navbtn" aria-label="Next month" onClick={() => setDay(shiftMonth(day, 1))}>
          ›
        </button>
      </div>
      <div className="vw-month" role="grid" aria-label={monthName(day)}>
        {weekLetters().map((d, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: the weekday letters repeat
          <span key={i} className="vw-mh">
            {d}
          </span>
        ))}
        {weeks.flat().map((d, i) => {
          if (!d) {
            // biome-ignore lint/suspicious/noArrayIndexKey: blank cells
            return <span key={`b${i}`} className="vw-md blank" />;
          }
          const data = page.days?.[d];
          const cmp = against(data?.total, page.target);
          return (
            <button
              key={d}
              type="button"
              className={cx("vw-md", cmp, d === day && "sel", d === now && "today", !data && "empty")}
              aria-label={`${dayName(d)} ${dayNum(d)}${data?.total !== undefined ? `: ${data.total}` : ""}`}
              onClick={() => setDay(d)}
            >
              <span className="vw-md-n">{dayNum(d)}</span>
              {data?.total !== undefined ? <span className="vw-md-k">{fmt(data.total)}</span> : null}
            </button>
          );
        })}
      </div>
      <DayItems day={day} data={page.days?.[day]} ctx={ctx} unit={page.unit} />
      <Note text={page.note} />
      <Sections sections={page.sections} ctx={ctx} />
    </>
  );
}

// ---------- Trail: a breadcrumb of steps, a timeline of stops

function TrailLayout({ page, ctx }: { page: Page; ctx: Ctx }) {
  const steps = page.steps ?? [];
  const [step, setStep] = useState(0);
  const tabs = page.tabs ?? [];
  const [tab, setTab] = useState("plan");
  const at = Math.min(step, Math.max(0, steps.length - 1));
  // biome-ignore lint/correctness/useExhaustiveDependencies: tell the page each time the step changes
  useEffect(() => ctx.pickWhere?.({ step: at, label: steps[at]?.label ?? "Day 1" }), [at, steps[at]?.label]);
  const [naming, setNaming] = useState(false);
  const [newDay, setNewDay] = useState("");
  const opts = [{ id: "plan", label: "Day plan" }, ...tabs.map((t, i) => ({ id: `t${i}`, label: t.label }))];
  return (
    <>
      <Head page={page} />
      <Stats page={page} />
      {tabs.length ? <Chips label="Show" options={opts} value={tab} onChange={setTab} /> : null}
      {tab === "plan" ? (
        steps.length ? (
          // Every day, top to bottom: its name, then its stops in order.
          // Tapping a day's name makes it the one added to by hand.
          <div className="vw-days">
            {steps.map((st, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: days in order; two may share a name
              <section key={`${st.label}${i}`} className={cx("vw-day", i === at && "on")} aria-label={st.label}>
                <h3 className="vw-h">
                  <button type="button" className="vw-day-name" aria-current={i === at ? "step" : undefined} onClick={() => setStep(i)}>
                    {st.label}
                  </button>
                </h3>
                {st.items.length ? (
                  <div className="vw-tl">
                    {st.items.map((it, j) => (
                      <div key={it.id ?? `${it.title}${j}`}>
                        <div className={cx("vw-stop", it.meal && "meal")}>
                          <ItemRow item={it} ctx={ctx} />
                        </div>
                        {it.travel ? <div className="vw-go">{it.travel}</div> : null}
                      </div>
                    ))}
                  </div>
                ) : (
                  <p className="vw-empty">Nothing planned yet.</p>
                )}
              </section>
            ))}
          </div>
        ) : (
          <p className="vw-empty">No days planned yet.</p>
        )
      ) : (
        <Sections sections={tabs[Number(tab.slice(1))]?.sections} ctx={ctx} />
      )}
      {tab === "plan" ? (
        <>
          {naming ? (
            <form
              className="vw-add"
              onSubmit={(e) => {
                e.preventDefault();
                const t = newDay.trim();
                if (!t) return;
                ctx.addStep(t);
                setNewDay("");
                setNaming(false);
                setStep(steps.length);
              }}
            >
              <input autoFocus value={newDay} onChange={(e) => setNewDay(e.target.value)} placeholder={`e.g. Day ${steps.length + 1} · Kyoto`} aria-label="The new day" />
            </form>
          ) : (
            <Button kind="quiet" size="sm" id="vwAddDay" onClick={() => { setNewDay(""); setNaming(true); }}>
              ＋ Add a day
            </Button>
          )}
        </>
      ) : null}
      <Note text={page.note} />
      {tab === "plan" ? <Sections sections={page.sections} ctx={ctx} /> : null}
    </>
  );
}

// ---------- List: checklists, cards and plans as one page (list.ts)

function ListLayout({ page, ctx }: { page: Page; ctx: Ctx }) {
  const now = today();
  const model = useMemo(() => listModel(page, now), [page, now]);
  const [tab, setTab] = useState(0);
  const at = Math.min(tab, Math.max(0, model.tabs.length - 1));
  const open = model.tabs[at];
  const where = open?.where ?? {};
  // biome-ignore lint/correctness/useExhaustiveDependencies: tell the page each time the open tab changes
  useEffect(() => ctx.pickWhere?.(where), [at, where.tab, where.day, where.label]);
  const [asking, setAsking] = useState(false);
  const [adding, setAdding] = useState("");
  const p = model.progress;
  const empty = !open?.groups.some((g) => g.buckets.length || g.done.length || g.text);
  return (
    <>
      <Head page={page} />
      {model.tabs.length > 1 ? (
        <Chips label="Show" options={model.tabs.map((t, i) => ({ id: String(i), label: t.label }))} value={String(at)} onChange={(v) => setTab(Number(v))} />
      ) : null}
      {p ? (
        <div className="vw-card vw-progress">
          <div className="vw-row">
            <b className="vw-grow">
              {p.done} of {p.total} done
            </b>
            <Button kind="quiet" size="sm" disabled={!p.done} onClick={() => ctx.clear(false)}>
              Clear done
            </Button>
            <Button kind="quiet" size="sm" disabled={!p.total} onClick={() => setAsking(true)}>
              Clear all
            </Button>
          </div>
          <div className="vw-track">
            <div className="vw-fill vw-tone-ok" style={vars({ fill: pct(p.done, p.total) })} />
          </div>
        </div>
      ) : null}
      {asking && p ? (
        <div className="vw-card vw-row vw-confirm" role="alert">
          <span className="vw-grow">Clear all {p.total} to-dos?</span>
          <Button size="sm" onClick={() => setAsking(false)}>
            Keep
          </Button>
          <Button kind="danger" size="sm" onClick={() => { setAsking(false); ctx.clear(true); }}>
            Clear all
          </Button>
        </div>
      ) : null}
      <Stats page={page} />
      <Note text={page.note} />
      {model.tickable ? (
        <form
          className="vw-add"
          onSubmit={(e) => {
            e.preventDefault();
            const t = adding.trim();
            if (!t) return;
            ctx.add(t, where);
            setAdding("");
          }}
        >
          <input value={adding} onChange={(e) => setAdding(e.target.value)} placeholder="＋ Add a to-do" aria-label="Add a to-do" />
        </form>
      ) : null}
      {open?.groups.map((g, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: groups in order; two may share a title
        <ListGroup key={`${g.title ?? ""}${i}`} group={g} ctx={ctx} now={now} />
      ))}
      {empty ? <p className="vw-empty">Nothing here yet.</p> : null}
    </>
  );
}

function ListGroup({ group, ctx, now }: { group: Group; ctx: Ctx; now: string }) {
  const [showDone, setShowDone] = useState(false);
  const rows = (list: Row[], dated: boolean) =>
    group.cards ? (
      <div className="vw-tiles">
        {list.map((r, j) => (
          <ListCard key={r.item.id ?? `${r.item.title}${j}`} row={r} dated={dated} ctx={ctx} now={now} />
        ))}
      </div>
    ) : (
      list.map((r, j) => <ListRow key={r.item.id ?? `${r.item.title}${j}`} row={r} dated={dated} ctx={ctx} now={now} />)
    );
  return (
    <section className="vw-section vw-group">
      {group.title ? <h3 className="vw-h">{group.title}</h3> : null}
      {group.text ? <p className="vw-text">{group.text}</p> : null}
      {group.buckets.map((b, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: headings in order
        <div key={`${b.title ?? ""}${i}`} className="vw-bucket">
          {b.title ? <h4 className={cx("vw-when-h", b.late && "late")}>{b.title}</h4> : null}
          {rows(b.rows, b.dated)}
        </div>
      ))}
      {group.done.length ? (
        <div className="vw-bucket vw-donelist">
          <button type="button" className="vw-showdone" aria-expanded={showDone} onClick={() => setShowDone(!showDone)}>
            {showDone ? "▾" : "▸"} {group.done.length} done
          </button>
          {showDone ? rows(group.done, true) : null}
        </div>
      ) : null}
      <Note text={group.note} />
      {group.actions?.length ? <Acts acts={group.actions} ctx={ctx} /> : null}
    </section>
  );
}

/** When a row is, in words: its time of day under a day's heading; its
 *  date too under a heading for several days; a home's own words else. */
function rowWhen(row: Row, dated: boolean, now: string): string | undefined {
  if (!row.day) return row.item.time;
  return [dated ? shortWhen(row.day, now) : null, row.clock].filter(Boolean).join(" · ") || undefined;
}

function TickBox({ item, ctx }: { item: Item; ctx: Ctx }) {
  return (
    <button type="button" role="checkbox" aria-checked={!!item.done} aria-label={item.title} className="vw-box" disabled={!item.id} onClick={() => ctx.tick(item)}>
      {item.done ? "✓" : ""}
    </button>
  );
}

function RemoveButton({ item, ctx }: { item: Item; ctx: Ctx }) {
  return item.id ? (
    <button type="button" className="vw-remove" aria-label={`Remove ${item.title}`} title="Remove" onClick={() => ctx.remove(item)}>
      ✕
    </button>
  ) : null;
}

function ListRow({ row, dated, ctx, now }: { row: Row; dated: boolean; ctx: Ctx; now: string }) {
  const { item } = row;
  const when = rowWhen(row, dated, now);
  const late = !!row.day && row.day < now && item.check && !item.done;
  return (
    <div className={cx("vw-card", "vw-item", item.done && "vw-done")}>
      <div className="vw-row">
        {item.check ? <TickBox item={item} ctx={ctx} /> : null}
        {item.pages?.length && ctx.openWithPages ? (
          <button type="button" className="vw-grow vw-main vw-open" onClick={() => ctx.openWithPages?.(item)}>
            <div className="vw-title">{item.title}</div>
            {item.sub ? <div className="vw-sub">{item.sub}</div> : null}
          </button>
        ) : (
          <div className="vw-grow vw-main">
            <div className="vw-title">
              <Link href={item.link}>{item.title}</Link>
            </div>
            {when ? <div className={cx("vw-when", late && "late")}>{when}</div> : null}
            {item.sub ? <div className="vw-sub">{item.sub}</div> : null}
          </div>
        )}
        {item.value !== undefined ? <b className="vw-value">{fmt(item.value)}</b> : null}
        {item.tag ? <Pill text={item.tag} tone={item.tone} /> : null}
        <RemoveButton item={item} ctx={ctx} />
      </div>
      {item.actions?.length ? <Acts acts={item.actions} ctx={ctx} /> : null}
    </div>
  );
}

/** An item with a picture (a film's poster), big. */
function ListCard({ row, dated, ctx, now }: { row: Row; dated: boolean; ctx: Ctx; now: string }) {
  const { item } = row;
  const [broken, setBroken] = useState(false);
  const when = rowWhen(row, dated, now);
  const pic = item.image && /^(https:\/\/|data:image\/)/.test(item.image) && !broken;
  return (
    <div className={cx("vw-card", "vw-item", "vw-tile", item.done && "vw-done")}>
      {pic ? <img className="vw-pic" src={item.image} alt="" loading="lazy" referrerPolicy="no-referrer" onError={() => setBroken(true)} /> : <div className="vw-pic vw-nopic" aria-hidden="true">{item.title.trim().charAt(0)}</div>}
      <div className="vw-row vw-tile-top">
        {item.check ? <TickBox item={item} ctx={ctx} /> : null}
        <div className="vw-grow vw-title">
          <Link href={item.link}>{item.title}</Link>
        </div>
        <RemoveButton item={item} ctx={ctx} />
      </div>
      {when ? <div className="vw-when">{when}</div> : null}
      {item.sub ? <div className="vw-sub">{item.sub}</div> : null}
      {item.tag || item.value !== undefined ? (
        <div className="vw-row">
          {item.value !== undefined ? <b className="vw-value">{fmt(item.value)}</b> : null}
          {item.tag ? <Pill text={item.tag} tone={item.tone} /> : null}
        </div>
      ) : null}
      {item.actions?.length ? <Acts acts={item.actions} ctx={ctx} /> : null}
    </div>
  );
}

// ---------- Reader: a story to read, in pages

function ReaderLayout({ page, ctx }: { page: Page; ctx: Ctx }) {
  const tabs = page.tabs ?? [];
  const [tab, setTab] = useState("story");
  // An earlier story opened from a list (Series), and the tab it came from.
  const [open, setOpen] = useState<{ item: Item; from: string } | null>(null);
  const story = page.story;
  const opts = [{ id: "story", label: "Tonight" }, ...tabs.map((t, i) => ({ id: `t${i}`, label: t.label }))];
  // In a list of stories (Series, episodes) every item opens; elsewhere
  // (Ideas) only one that keeps a story's text.
  const opens = (item: Item) => setOpen({ item, from: tab });
  const storyList = /series|stor|episode|earlier|past|read/i.test(opts.find((o) => o.id === tab)?.label ?? "");
  const readCtx: Ctx = { ...ctx, openStory: opens };
  const tabCtx: Ctx = storyList ? readCtx : { ...ctx, openStory: undefined, openWithPages: opens };
  const pick = (t: string) => {
    setOpen(null);
    setTab(t);
  };
  return (
    <>
      {tabs.length ? <Chips label="Show" options={opts} value={open ? "" : tab} onChange={pick} /> : null}
      {open ? (
        <StoryView
          key={open.item.id ?? open.item.title}
          title={open.item.title}
          series={open.item.sub}
          pages={open.item.pages ?? []}
          onBack={() => pick(open.from)}
          backLabel={`Back to ${opts.find((o) => o.id === open.from)?.label ?? "the list"}`}
          onAsk={() => ctx.say(`Please add the full text of "${open.item.title}" to its place on the Stories page, from your stories folder, so we can read it again.`)}
        />
      ) : tab === "story" ? (
        story ? (
          <StoryView title={story.title} series={story.series} note={story.note} pages={story.pages ?? []} onRemovePage={ctx.removePage} />
        ) : (
          <p className="vw-empty">No story yet tonight. Write one below, a page at a time.</p>
        )
      ) : (
        <Sections sections={tabs[Number(tab.slice(1))]?.sections} ctx={tabCtx} />
      )}
      {open ? null : <Sections sections={page.sections} ctx={{ ...ctx, openStory: undefined, openWithPages: opens }} />}
    </>
  );
}

/** A story to read, a page at a time: tonight's (its pages can be
 *  removed) or an earlier one (with the way back to its list). */
function StoryView({
  title,
  series,
  note,
  pages,
  onRemovePage,
  onBack,
  backLabel,
  onAsk,
}: {
  title: string;
  series?: string | undefined;
  note?: string | undefined;
  pages: string[];
  onRemovePage?: (index: number) => void;
  onBack?: () => void;
  backLabel?: string;
  /** An earlier story kept without its text: ask the bot for it. */
  onAsk?: () => void;
}) {
  const [at, setAt] = useState(0);
  const [asked, setAsked] = useState(false);
  const n = Math.min(at, Math.max(0, pages.length - 1));
  return (
    <article className="vw-story">
      {onBack ? (
        <Button kind="quiet" size="sm" className="vw-back" onClick={onBack}>
          ‹ {backLabel}
        </Button>
      ) : null}
      {series ? <div className="vw-sub">{series}</div> : null}
      <h2>{title}</h2>
      <Note text={note} />
      {!pages.length && onAsk ? (
        <div className="vw-ask">
          <p className="vw-empty">{asked ? "Asked. It shows here once the bot has added it." : "This story's text isn't on the page yet."}</p>
          {asked ? null : (
            <Button size="sm" kind="primary" onClick={() => { onAsk(); setAsked(true); }}>
              Ask for it
            </Button>
          )}
        </div>
      ) : null}
      <div className="vw-read">
        {(pages[n] ?? "").split(/\n{2,}/).map((para, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: paragraphs in order
          <p key={i}>
            <Marked text={para} />
          </p>
        ))}
      </div>
      {pages.length > 1 ? (
        <div className="vw-row vw-pager">
          <span className="vw-grow vw-sub">
            Page {n + 1} of {pages.length}
          </span>
          <Button size="sm" disabled={n === 0} onClick={() => setAt(n - 1)} aria-label="Last page">
            ‹
          </Button>
          <Button size="sm" disabled={n >= pages.length - 1} onClick={() => setAt(n + 1)} aria-label="Next page">
            ›
          </Button>
        </div>
      ) : null}
      {pages.length && onRemovePage ? (
        <Button kind="quiet" size="sm" id="vwRemovePage" onClick={() => { onRemovePage(n); setAt(Math.max(0, n - 1)); }}>
          Remove this page
        </Button>
      ) : null}
    </article>
  );
}
