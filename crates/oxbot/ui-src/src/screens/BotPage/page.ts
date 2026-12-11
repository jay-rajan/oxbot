// A bot's page as data (its view.json): the shape the bot writes, read
// leniently. The app draws it with one of its layouts (layouts.tsx); the
// bot only fills it in. FORMAT.md in the jay-rajan/oxbot-bots repo describes it for bot authors.

import { weekFirstDay } from "../../state/calendar";

export type Tone = "ok" | "warn" | "bad" | "info" | "plain";

/** A button: tapping it says `say` to the bot, in its chat, as the person. */
export interface Act {
  label: string;
  say: string;
  primary?: boolean;
}

export interface Item {
  id?: string;
  title: string;
  sub?: string;
  time?: string;
  value?: string | number;
  tag?: string;
  tone?: Tone;
  /** It has a tick box; `done` is whether it's ticked. */
  check?: boolean;
  done?: boolean;
  link?: string;
  /** Trail: how to get to the next stop ("8 min walk"). */
  travel?: string;
  /** Trail: a meal stop (drawn in the meals color). */
  meal?: boolean;
  /** As kept (`2026-12-17` or `2026-12-17T09:00`), beside `time` as people read it: the List page groups by it. */
  due?: string;
  /** A picture of it (a film's poster, https): the List page shows big cards. */
  image?: string;
  /** Reader: an earlier story's pages; tapping the item opens it to read. */
  pages?: string[];
  actions?: Act[];
}

export interface Section {
  title?: string;
  note?: string;
  text?: string;
  items?: Item[];
  actions?: Act[];
}

export interface Tab {
  label: string;
  sections: Section[];
}

export interface Day {
  total?: number;
  /** That day's named numbers (a tracker's macros), as the page's `bars`. */
  bars?: { label: string; value: number; max: number; unit?: string }[];
  note?: string;
  items?: Item[];
}

export const LAYOUTS = ["calendar", "plan", "trail", "checklist", "cards", "list", "reader"] as const;
export type Layout = (typeof LAYOUTS)[number];

export interface Page {
  layout: Layout;
  title?: string;
  subtitle?: string;
  badge?: { text: string; tone?: Tone };
  note?: string;
  stats?: { label: string; value: string | number; tone?: Tone }[];
  ring?: { value: number; max: number; label?: string };
  bars?: { label: string; value: number; max: number; unit?: string }[];
  progress?: { label: string; done: number; total: number };
  /** Calendar and Plan: by date, "YYYY-MM-DD". */
  days?: Record<string, Day>;
  /** Calendar: a day's target, and the unit of its totals. */
  target?: number;
  unit?: string;
  /** Trail: the breadcrumb, a step each (a trip's days). */
  steps?: { label: string; items: Item[] }[];
  tabs?: Tab[];
  sections?: Section[];
  story?: { title: string; series?: string; note?: string; pages: string[] };
  actions?: Act[];
  /** A camera button with this label: its photo goes to the bot's chat. */
  camera?: string;
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/** The page in `text` if it's one of the layouts; null for Markdown or anything else. */
export function readPage(text: string | null | undefined): Page | null {
  if (!text) return null;
  const t = text.trim();
  if (!t.startsWith("{")) return null;
  try {
    const v: unknown = JSON.parse(t);
    if (!isObj(v) || !LAYOUTS.includes(v.layout as Layout)) return null;
    return v as unknown as Page;
  } catch {
    return null;
  }
}

/** Whether `text` looks like a data page that didn't read (half written). */
export function brokenPage(text: string | null | undefined): boolean {
  return !!text && text.trim().startsWith("{") && readPage(text) === null;
}

const pad = (n: number) => String(n).padStart(2, "0");
export const ymd = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
export const fromYmd = (s: string) => {
  const [y = 1970, m = 1, d = 1] = s.split("-").map(Number);
  return new Date(y, (m || 1) - 1, d || 1);
};

/** The day to show first: today if the page has it, else the latest day before today, else its first. */
export function startDay(days: Record<string, Day> | undefined, today: string): string {
  const keys = Object.keys(days ?? {}).sort();
  if (!keys.length || keys.includes(today)) return today;
  const before = keys.filter((k) => k <= today);
  return before[before.length - 1] ?? keys[0] ?? today;
}

/** The week holding `day`, from the home's first day (Sunday unless set). */
export function weekOf(day: string): string[] {
  const d = fromYmd(day);
  const back = (d.getDay() + 7 - weekFirstDay()) % 7;
  d.setDate(d.getDate() - back);
  return Array.from({ length: 7 }, (_, i) => {
    const x = new Date(d);
    x.setDate(d.getDate() + i);
    return ymd(x);
  });
}

/** The month holding `day` as weeks from the home's first day, with null before the 1st and after the end. */
export function monthOf(day: string): (string | null)[][] {
  const d = fromYmd(day);
  const first = new Date(d.getFullYear(), d.getMonth(), 1);
  const lead = (first.getDay() + 7 - weekFirstDay()) % 7;
  const count = new Date(d.getFullYear(), d.getMonth() + 1, 0).getDate();
  const cells: (string | null)[] = Array.from({ length: lead }, () => null);
  for (let i = 1; i <= count; i++) cells.push(ymd(new Date(d.getFullYear(), d.getMonth(), i)));
  while (cells.length % 7) cells.push(null);
  const weeks: (string | null)[][] = [];
  for (let i = 0; i < cells.length; i += 7) weeks.push(cells.slice(i, i + 7));
  return weeks;
}

/** `day` moved by `n` days. */
export function shift(day: string, n: number): string {
  const d = fromYmd(day);
  d.setDate(d.getDate() + n);
  return ymd(d);
}

/** `day` moved by `n` months (to the 1st). */
export function shiftMonth(day: string, n: number): string {
  const d = fromYmd(day);
  return ymd(new Date(d.getFullYear(), d.getMonth() + n, 1));
}

/** How a day's total compares with the target: under, over, or none. */
export function against(total: number | undefined, target: number | undefined): "under" | "over" | "none" {
  if (total === undefined || !target) return "none";
  return total > target * 1.05 ? "over" : "under";
}

/** Every tick-box item on the page, wherever it is. */
export function checkItems(page: Page): Item[] {
  const out: Item[] = [];
  const walk = (items?: Item[]) => items?.forEach((i) => i.check && out.push(i));
  page.sections?.forEach((s) => walk(s.items));
  page.tabs?.forEach((t) => t.sections.forEach((s) => walk(s.items)));
  Object.values(page.days ?? {}).forEach((d) => walk(d.items));
  page.steps?.forEach((s) => walk(s.items));
  return out;
}

/** Story text split into plain text, **words** to sound out, and
 *  *slanted* words (a recap, a thought). */
export function words(text: string): { text: string; word: boolean; em?: boolean }[] {
  return text
    .split(/(\*\*[^*]+\*\*|\*[^*\s][^*]*\*)/)
    .filter(Boolean)
    .map((p) =>
      p.startsWith("**") && p.endsWith("**") && p.length > 4
        ? { text: p.slice(2, -2), word: true }
        : p.startsWith("*") && p.endsWith("*") && p.length > 2
          ? { text: p.slice(1, -1), word: false, em: true }
          : { text: p, word: false },
    );
}

const month = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const wd = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
export const monthName = (day: string) => `${month[fromYmd(day).getMonth()] ?? ""} ${fromYmd(day).getFullYear()}`;
export const dayName = (day: string) => wd[fromYmd(day).getDay()] ?? "";
export const dayShort = (day: string) => dayName(day).slice(0, 3);
export const dayNum = (day: string) => fromYmd(day).getDate();
export const weekLabel = (week: string[]) => {
  const a = fromYmd(week[0] ?? "");
  const b = fromYmd(week[6] ?? "");
  const m = (d: Date) => (month[d.getMonth()] ?? "").slice(0, 3);
  return a.getMonth() === b.getMonth() ? `${m(a)} ${a.getDate()} – ${b.getDate()}` : `${m(a)} ${a.getDate()} – ${m(b)} ${b.getDate()}`;
};
export const fmt = (n: number | string) => (typeof n === "number" ? n.toLocaleString() : n);
