// Words and numbers the Settings window shows, as the hand-written page
// wrote them. Pure, so they're tested on their own.
import type { DoorState, DeviceInfo, SetupCheck, SetupReport, SiteInfo } from "../../net/protocol";

/** Each bot's share of the busiest bot's use, 0–100: by cost, or by
 *  questions when nothing cost money (free models only). */
export function botShares<T extends { cost_usd: number; requests: number }>(bots: T[]): { byCost: boolean; rows: (T & { share: number })[] } {
  const byCost = bots.some((b) => b.cost_usd > 0);
  const size = (b: T) => (byCost ? b.cost_usd : b.requests);
  const top = Math.max(0, ...bots.map(size));
  const rows = bots
    .filter((b) => size(b) > 0)
    .map((b) => ({ ...b, share: top ? (size(b) / top) * 100 : 0 }))
    .sort((a, b) => b.share - a.share);
  return { byCost, rows };
}

/** Dollars: "<$0.01" for a sliver, else two decimals. */
export const money = (c: number): string => (c > 0 && c < 0.01 ? "<$0.01" : `$${c.toFixed(2)}`);

export function bytes(n: number): string {
  if (!n) return "0 B";
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(n < 10240 ? 1 : 0)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

const SWAP_WORDS: Record<string, [string, string]> = {
  email: ["email", "emails"],
  phone: ["phone number", "phone numbers"],
  person: ["name", "names"],
  place: ["place", "places"],
  address: ["address", "addresses"],
  postal: ["postal code", "postal codes"],
  card: ["card number", "card numbers"],
  account: ["account number", "account numbers"],
  id: ["ID number", "ID numbers"],
};

/** "swapped out: 2 emails, 1 name", or "" when nothing was. */
export function swappedText(sw: { [k in string]?: number } | null | undefined): string {
  const parts = Object.entries(sw ?? {})
    .filter((e): e is [string, number] => (e[1] ?? 0) > 0)
    .map(([k, n]) => {
      const w = SWAP_WORDS[k] ?? [k, `${k}s`];
      return `${n} ${n === 1 ? w[0] : w[1]}`;
    });
  return parts.length ? `swapped out: ${parts.join(", ")}` : "";
}

export const NET_KINDS: Record<string, string> = { ai: "AI", website: "Website", device: "Device", oxbot: "oxbot" };

export const plural = (n: number, word: string): string => `${n} ${word}${n === 1 ? "" : "s"}`;

/** A token count as people read it: 950, 12k, 1.4M. */
export function tokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${Math.round(n / 1_000)}k`;
  return `${Math.round(n)}`;
}

/** One bot's AI use as a line: requests, average size, cache share. */
export function usageText(u: { requests: number; prompt_tokens: number; cached_tokens: number }): string {
  const each = u.requests ? u.prompt_tokens / u.requests : 0;
  const cached = u.prompt_tokens ? Math.round((100 * u.cached_tokens) / u.prompt_tokens) : 0;
  return `${plural(u.requests, "request")} · about ${tokens(each)} tokens each · ${cached}% from cache`;
}

/** A device: "connected now", or when it was last seen. */
export function seenText(g: DeviceInfo): string {
  return g.online
    ? "connected now"
    : `seen ${new Date(g.last_seen_ms).toLocaleString([], { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" })}`;
}

/** The network the home computer is on, and whether phones may use it. */
export function doorHere(door: DoorState | null): { here: DoorState["current"]; listed: boolean } {
  const here = door?.current ?? null;
  return { here, listed: !!(here && door?.networks.some((n) => n.id === here.id)) };
}

// ---------- setup

/** Whether nothing needed is missing (optional parts may be off). */
export function setupReady(setup: SetupReport | null): boolean {
  return !setup || setup.checks.every((c) => c.ok || c.optional);
}

/** The checks to list: what's missing, and optional ones too when asked. */
export function missingChecks(setup: SetupReport | null, withOptional: boolean): SetupCheck[] {
  if (!setup) return [];
  return setup.checks.filter((c) => !c.ok && (!c.optional || withOptional));
}

/** A fix's words, with commands (between two spaces) marked as code. */
export function fixParts(fix: string): { text: string; code: boolean }[] {
  return fix.split(/ {2}/).map((text, i) => ({ text, code: i % 2 === 1 }));
}

// ---------- websites

export interface SiteRow {
  site: SiteInfo;
  /** One of your private sites (your private bots'). */
  mine: boolean;
  /** Set to fine-grained control, and nobody's signed in to it yet. */
  stepOnly: boolean;
}

/** One list: the home's sites (shared bots) first, with sites set to
 *  fine-grained control that nobody's signed in to, then your private ones. */
export function siteRows(homeSites: SiteInfo[], mySites: SiteInfo[], fineSites: string[]): SiteRow[] {
  const home = new Map<string, SiteRow>(homeSites.map((s) => [s.site, { site: s, mine: false, stepOnly: false }]));
  for (const site of fineSites)
    if (!home.has(site)) home.set(site, { site: { site, signed_in_ms: 0, icon: null }, mine: false, stepOnly: true });
  const mine = mySites
    .filter((s) => !home.has(s.site) || home.get(s.site)?.stepOnly)
    .map((s) => ({ site: s, mine: true, stepOnly: false }));
  return [...home.values(), ...mine];
}
