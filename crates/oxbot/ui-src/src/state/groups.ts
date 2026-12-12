// How the home screen groups the bots that aren't pinned: by kind
// ("School", "Health"…, the templates' own kinds), worked out from what oxbot already knows
// (each bot's name and instructions), never from activity, so a bot stays
// where it is.
import type { BotInfo } from "../net/protocol/BotInfo";

/** Kinds, in the order they show; the last is for the rest. */
export const KINDS = ["School", "Home", "Health", "Fun", "Work", "Other"] as const;
export type Kind = (typeof KINDS)[number];

// As the templates file them: meals and lunches are Home, trackers and
// appointments Health, trips, films and stories Fun.
const WORDS: [Exclude<Kind, "Other">, RegExp][] = [
  ["School", /\b(school|homework|study|studies|ixl|learning|learn|class|classroom|tutor|math|reading|exam|teacher|grade)\b/i],
  ["Health", /\b(calorie|calories|nutrition|diet|fitness|health|medicine|medicines|workout|doctor|dentist|appointment|appointments|insurance|claims|physio|massage)\b/i],
  ["Home", /\b(home|house|organizer|organiser|todo|to-do|chores|cleaning|receipt|receipts|bills|repair|garden|meal|meals|recipe|recipes|lunch|lunchbox|dinner|food|fridge|groceries)\b/i],
  ["Fun", /\b(trip|trips|travel|vacation|holiday|movie|movies|film|films|story|stories|bedtime|day-out|outing|weekend|game|games|fun)\b/i],
  ["Work", /\b(news|work|career|job|jobs|roadmap|road map|post|posts|linkedin|market|stocks|research|ai)\b/i],
];

/** A bot's kind: from its name, else from its instructions (the most hits). */
export function kindOf(bot: Pick<BotInfo, "name" | "instructions">): Kind {
  for (const [kind, re] of WORDS) if (re.test(bot.name)) return kind;
  const text = bot.instructions.slice(0, 1500);
  let best: Kind = "Other";
  let most = 0;
  for (const [kind, re] of WORDS) {
    const hits = text.match(new RegExp(re.source, "gi"))?.length ?? 0;
    if (hits > most) {
      most = hits;
      best = kind;
    }
  }
  return best;
}

export interface Group {
  /** Its heading. */
  title: string;
  ids: string[];
}

/** `bots` by kind, in KINDS' order, each keeping the order given; empty
 *  kinds don't show. Where a bot goes, first to last: where the person moved
 *  it (`chosen`, by bot id: their own section's name, a kind or any other,
 *  which then shows after the kinds); its template's kind (`fromTemplate`),
 *  as Bot templates shows it; else worked out from its name and
 *  instructions. */
export function groupBots(
  bots: readonly BotInfo[],
  fromTemplate: Readonly<Record<string, Kind>> = {},
  chosen: Readonly<Record<string, string>> = {},
): Group[] {
  const groups = new Map<string, string[]>(KINDS.map((k) => [k, []]));
  for (const b of bots) {
    const where = chosen[b.id] ?? fromTemplate[b.id] ?? kindOf(b);
    if (!groups.has(where)) groups.set(where, []);
    groups.get(where)?.push(b.id);
  }
  // "Other" stays last, after any section of the person's own.
  const other = groups.get("Other") ?? [];
  groups.delete("Other");
  groups.set("Other", other);
  return [...groups].filter(([, ids]) => ids.length > 0).map(([title, ids]) => ({ title, ids }));
}

/** Explore's kinds (the catalog's) as the home screen's, so both group the
 *  same way. */
export function kindOfReady(kind: string): Kind {
  const k = kind.toLowerCase();
  if (k === "school" || k === "learning") return "School";
  if (k === "health") return "Health";
  if (k === "home" || k === "food") return "Home";
  if (k === "fun" || k === "trips" || k === "travel") return "Fun";
  if (k === "work" || k === "news") return "Work";
  return "Other";
}

/** Each bot added from a template, by bot id, with the template's kind. */
export function templateKinds(ready: readonly { kind: string; added?: readonly { bot: string }[] }[] | null | undefined): Record<string, Kind> {
  const out: Record<string, Kind> = {};
  for (const t of ready ?? []) for (const a of t.added ?? []) out[a.bot] = kindOfReady(t.kind);
  return out;
}

/** Where each bot was moved, by bot id: the name of the person's section
 *  it's in (Move to → Health files it in their section called Health). */
export function chosenGroups(sections: readonly { id: string; name: string }[], placed: Readonly<Record<string, string>>): Record<string, string> {
  const names = new Map(sections.map((x) => [x.id, x.name]));
  const out: Record<string, string> = {};
  for (const [bot, sec] of Object.entries(placed)) {
    const name = names.get(sec);
    if (name) out[bot] = name;
  }
  return out;
}

/** The sections with bots, plus an empty one for each kind the templates
 *  have (in the usual order), so a new family sees where bots go, each
 *  with its +. Before the templates arrive: every kind but Other. */
export function withTemplateKinds(groups: readonly Group[], ready: readonly { kind: string }[] | null | undefined): Group[] {
  const kinds = new Set<string>(ready ? ready.map((t) => kindOfReady(t.kind)) : KINDS.filter((k) => k !== "Other"));
  const have = new Map(groups.map((g) => [g.title, g]));
  const out: Group[] = [];
  for (const k of KINDS) {
    if (k === "Other") continue;
    const g = have.get(k);
    if (g) out.push(g);
    else if (kinds.has(k)) out.push({ title: k, ids: [] });
  }
  // The person's own sections, then Other, as before.
  for (const g of groups) if (!(KINDS as readonly string[]).includes(g.title)) out.push(g);
  const other = have.get("Other");
  if (other) out.push(other);
  return out;
}

/** Templates suggested to a family with few bots ("Get started"): for a
 *  family with a kid, school ones first; on the free plan (no AI) only those
 *  that work without it; never one they already added. At most `most`. */
export function startTemplates<T extends { key: string; manual: boolean; added?: readonly unknown[] }>(
  ready: readonly T[] | null | undefined,
  { kids, aiOff, most = 5 }: { kids: boolean; aiOff: boolean; most?: number },
): T[] {
  const school = ["homework-helper", "ai-study-planner", "bedtime-stories"];
  const all = ["calorie-tracker", "home-organizer", "trip-planner", "family-movie-finder", "appointment-finder", "lunchbox-ideas", "receipt-keeper"];
  const order = kids ? [...school, ...all] : [...all, ...school];
  const left = (ready ?? []).filter((t) => !(t.added?.length) && (!aiOff || t.manual));
  const rank = (t: T) => {
    const i = order.indexOf(t.key);
    return i < 0 ? order.length : i;
  };
  return [...left].sort((a, b) => rank(a) - rank(b)).slice(0, most);
}

/** The class giving a section its kind's colour ("kind-school"…); none for
 *  a section of the person's own. */
export function kindClass(title: string): string {
  return (KINDS as readonly string[]).includes(title) ? `kind-${title.toLowerCase()}` : "";
}
