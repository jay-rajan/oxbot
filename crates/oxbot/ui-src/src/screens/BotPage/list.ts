// The List page: one way to draw every list-like page, whatever layout the
// home names it (checklist, cards or plan, from a home old or new). It
// adapts to what's on it, so nobody picks a style: a progress line when
// things can be ticked, to-dos grouped under their dates (Today, Mon,
// Dec 14, Next week, Undated last) with what's done folded away at the
// foot of each group, big cards when items have pictures, and tabs only
// when the home gives several lists. A trip (trail), a tracker
// (calendar) and a reader keep their own pages.

import { type Act, checkItems, fromYmd, type Item, type Page, type Section } from "./page";

/** The layouts the List page draws ("list": a home that names it so). */
export const LIST_LAYOUTS: readonly string[] = ["checklist", "cards", "plan", "list"];
export const isListLayout = (layout: string | null | undefined) => !!layout && LIST_LAYOUTS.includes(layout);

/** One item where it's shown: its date (`YYYY-MM-DD`) and time of day, if any. */
export interface Row {
  item: Item;
  day?: string;
  clock?: string;
}

/** A date heading ("Today", "Mon, Dec 14", "Next week", "Undated") and its rows. */
export interface Bucket {
  title?: string;
  /** Open to-dos whose day has passed. */
  late?: boolean;
  /** Whether each row says its own date (a heading for several days). */
  dated: boolean;
  rows: Row[];
}

/** A list (or a section the home made): its open rows by date, then what's done. */
export interface Group {
  title?: string;
  text?: string;
  note?: string;
  actions?: Act[];
  buckets: Bucket[];
  done: Row[];
  /** Its items have pictures: shown as big cards. */
  cards: boolean;
}

export interface ListTab {
  label: string;
  groups: Group[];
  /** Where something added by hand on this tab goes (see `Where`). */
  where: { tab?: number; day?: string; label?: string };
}

export interface ListModel {
  tabs: ListTab[];
  /** Ticked of tickable, when there are any. */
  progress?: { done: number; total: number };
  tickable: boolean;
}

const DAY = /^\d{4}-\d{2}-\d{2}$/;
export const isDay = (s: string | undefined): s is string => !!s && DAY.test(s);

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/** Whole days from `a` to `b`. */
function daysBetween(a: string, b: string): number {
  return Math.round((fromYmd(b).getTime() - fromYmd(a).getTime()) / 86_400_000);
}

/** "Mon, Dec 14" (with the year when it isn't this one). */
export function dayLabel(day: string, today: string): string {
  const d = fromYmd(day);
  const base = `${WEEKDAYS[d.getDay()] ?? ""}, ${(MONTHS[d.getMonth()] ?? "").slice(0, 3)} ${d.getDate()}`;
  return day.slice(0, 4) === today.slice(0, 4) ? base : `${base}, ${d.getFullYear()}`;
}

/** "Today", "Tomorrow", "Mon, Dec 14", or "Overdue" before today. */
export function shortWhen(day: string, today: string): string {
  const n = daysBetween(today, day);
  if (n === 0) return "Today";
  if (n === 1) return "Tomorrow";
  return dayLabel(day, today);
}

/** `09:30` as people read it: "9:30 AM". */
function clock(hhmm: string): string {
  const [h = 0, m = 0] = hhmm.split(":").map(Number);
  return `${h % 12 || 12}:${String(m).padStart(2, "0")} ${h < 12 ? "AM" : "PM"}`;
}

/** An item as a row: its date from the plan's day or the item's `due`. */
function rowOf(item: Item, day?: string): Row {
  if (isDay(day)) {
    // A plan step: its day is the key it's under; its time as the bot gave it.
    return { item, day, ...(item.time ? { clock: /^\d\d:\d\d$/.test(item.time) ? clock(item.time) : item.time } : {}) };
  }
  const due = item.due?.trim();
  const d = due?.slice(0, 10);
  if (isDay(d)) {
    const t = due?.slice(11, 16) ?? "";
    return { item, day: d, ...(/^\d\d:\d\d$/.test(t) ? { clock: clock(t) } : {}) };
  }
  return { item };
}

/** The heading a dated open row goes under, and whether it's late. */
function headingOf(day: string, today: string, late: boolean): { key: string; title: string; dated: boolean; late?: boolean } {
  const n = daysBetween(today, day);
  if (n < 0) return late ? { key: "0late", title: "Overdue", dated: true, late: true } : { key: "0earlier", title: "Earlier", dated: true };
  if (n <= 6) return { key: `1${day}`, title: shortWhen(day, today), dated: false };
  if (n <= 13) return { key: "2next", title: "Next week", dated: true };
  const d = fromYmd(day);
  const month = MONTHS[d.getMonth()] ?? "";
  return { key: `3${day.slice(0, 7)}`, title: day.slice(0, 4) === today.slice(0, 4) ? month : `${month} ${d.getFullYear()}`, dated: true };
}

const byDate = (a: Row, b: Row) => (a.day ?? "").localeCompare(b.day ?? "") || (a.clock ?? "").localeCompare(b.clock ?? "");

/** Rows as a group: open ones under their dates (soonest first, undated
 *  last, in the order given), ticked ones apart. */
export function groupOf(rows: Row[], today: string, head: Omit<Group, "buckets" | "done" | "cards"> = {}): Group {
  const done = rows.filter((r) => r.item.check && r.item.done);
  const open = rows.filter((r) => !(r.item.check && r.item.done));
  const dated = open.filter((r) => r.day).sort(byDate);
  const undated = open.filter((r) => !r.day);
  const buckets: (Bucket & { key: string })[] = [];
  for (const r of dated) {
    const h = headingOf(r.day as string, today, !!r.item.check);
    const b = buckets.find((x) => x.key === h.key);
    if (b) b.rows.push(r);
    else buckets.push({ key: h.key, title: h.title, dated: h.dated, ...(h.late ? { late: true } : {}), rows: [r] });
  }
  buckets.sort((a, b) => a.key.localeCompare(b.key));
  if (undated.length) buckets.push({ key: "9", ...(buckets.length ? { title: "Undated" } : {}), dated: false, rows: undated });
  return {
    ...head,
    buckets: buckets.map(({ key: _, ...b }) => b),
    done: [...done].sort(byDate),
    cards: rows.some((r) => !!r.item.image),
  };
}

function sectionGroup(s: Section, today: string): Group {
  return groupOf((s.items ?? []).map((i) => rowOf(i)), today, {
    ...(s.title ? { title: s.title } : {}),
    ...(s.text ? { text: s.text } : {}),
    ...(s.note ? { note: s.note } : {}),
    ...(s.actions?.length ? { actions: s.actions } : {}),
  });
}

/** The List page for `page`, on `today` (`YYYY-MM-DD`). */
export function listModel(page: Page, today: string): ListModel {
  // A plan's days: dated ones merge into one list under date headings;
  // named ones ("Week 1") are a list each.
  const days = Object.entries(page.days ?? {});
  const main: Group[] = [];
  const datedRows = days.filter(([k]) => isDay(k)).flatMap(([k, d]) => (d.items ?? []).map((i) => rowOf(i, k)));
  if (datedRows.length) main.push(groupOf(datedRows, today));
  for (const [k, d] of days) {
    if (isDay(k)) continue;
    main.push(groupOf((d.items ?? []).map((i) => rowOf(i)), today, { title: k, ...(d.note ? { note: d.note } : {}) }));
  }
  for (const s of page.sections ?? []) main.push(sectionGroup(s, today));

  const homeTabs = page.tabs ?? [];
  const tabs: ListTab[] = [];
  if (main.length || !homeTabs.length) {
    const datedPlan = page.layout === "plan" && (datedRows.length > 0 || !days.length);
    tabs.push({
      label: page.layout === "plan" ? "Plan" : "List",
      groups: main,
      where: datedPlan ? { day: today, label: "today" } : {},
    });
  }
  homeTabs.forEach((t, i) => {
    tabs.push({ label: t.label, groups: (t.sections ?? []).map((s) => sectionGroup(s, today)), where: { tab: i, label: t.label } });
  });

  const ticks = checkItems(page);
  const given = page.progress && page.progress.total > 0 ? page.progress : undefined;
  const progress = given ? { done: given.done, total: given.total } : ticks.length ? { done: ticks.filter((i) => i.done).length, total: ticks.length } : undefined;
  return { tabs, tickable: ticks.length > 0, ...(progress ? { progress } : {}) };
}

/** Every open row, soonest dated first (late ones first of all), then undated in order. */
export function openRows(model: ListModel): Row[] {
  const rows = model.tabs.flatMap((t) => t.groups.flatMap((g) => g.buckets.flatMap((b) => b.rows)));
  return [...rows.filter((r) => r.day).sort(byDate), ...rows.filter((r) => !r.day)];
}

/** A tile's glance at a list-like page: progress when things can be
 *  ticked (and the next one), else the next dated item, else a count. */
export function listGlance(page: Page, today: string): { bar?: { done: number; total: number }; big?: string; line?: string } | null {
  const model = listModel(page, today);
  const open = openRows(model);
  const next = open.find((r) => r.item.check) ?? open[0];
  const say = (r: Row) => (r.day ? `${shortWhen(r.day, today)} · ${r.item.title}` : r.item.title);
  if (model.progress) {
    const { done, total } = model.progress;
    return { bar: { done, total }, big: done >= total ? "All done" : `${done} of ${total} done`, ...(next ? { line: say(next) } : {}) };
  }
  const soon = open.find((r) => r.day && r.day >= today);
  if (soon?.day) return { big: shortWhen(soon.day, today), line: soon.item.title };
  if (!open.length) return null;
  return { big: `${open.length} ${open.length === 1 ? "item" : "items"}`, ...(open[0] ? { line: open[0].item.title } : {}) };
}
