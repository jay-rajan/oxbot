// The Meal Plan: the week's dishes and the grocery list as the server last
// sent them, the week being looked at, and a count bumped when the
// Home changed (the screen then asks again). Also the grouping the screen
// and its tests share.
import type { GroceryInfo, MealInfo } from "../net/protocol";
import type { Action } from "./store";

export const SLOTS = ["breakfast", "lunch", "dinner"] as const;
export type MealSlot = (typeof SLOTS)[number];

export interface MealsState {
  /** A day in the week being looked at ("2026-11-16"); empty: this week. */
  day: string;
  /** The last answer: its range and dishes. */
  from: string;
  to: string;
  meals: MealInfo[];
  groceries: GroceryInfo[];
  /** Whether a grocery list came yet. */
  loaded: boolean;
  /** Bumped when the server says the Home changed (ask again). */
  changed: number;
}

export const initialMeals: MealsState = { day: "", from: "", to: "", meals: [], groceries: [], loaded: false, changed: 0 };

export function mealsReducer(state: MealsState, action: Action): MealsState {
  if (action.kind === "server") {
    const msg = action.msg;
    switch (msg.type) {
      case "home_meals":
        return { ...state, from: msg.from, to: msg.to, meals: msg.meals };
      case "groceries":
        return { ...state, groceries: msg.items, loaded: true };
      case "home_changed":
        return { ...state, changed: state.changed + 1 };
      default:
        return state;
    }
  }
  if (action.kind !== "local") return state;
  switch (action.type) {
    case "meals/day":
      return { ...state, day: action.day as string };
    default:
      return state;
  }
}

/** The week's dishes by day, then meal: `byDay.get(day)?.[slot]`. */
export function byDaySlot(meals: readonly MealInfo[]): Map<string, Record<MealSlot, MealInfo[]>> {
  const out = new Map<string, Record<MealSlot, MealInfo[]>>();
  for (const m of meals) {
    const day = out.get(m.meal.day) ?? { breakfast: [], lunch: [], dinner: [] };
    const slot = (SLOTS as readonly string[]).includes(m.meal.slot) ? (m.meal.slot as MealSlot) : "dinner";
    day[slot].push(m);
    out.set(m.meal.day, day);
  }
  return out;
}

/** The list by aisle (A-Z, "Other" last); a ticked item stays in its
 *  aisle, after what's still to get. Also what's got, for Clear got. */
export function byAisle(items: readonly GroceryInfo[]): { aisles: [string, GroceryInfo[]][]; got: GroceryInfo[] } {
  const groups = new Map<string, GroceryInfo[]>();
  for (const g of [...items.filter((g) => !g.done), ...items.filter((g) => g.done)]) {
    const aisle = g.item.aisle || "Other";
    groups.set(aisle, [...(groups.get(aisle) ?? []), g]);
  }
  const aisles = [...groups.entries()].sort(([a], [b]) => (a === "Other" ? 1 : b === "Other" ? -1 : a.localeCompare(b)));
  return { aisles, got: items.filter((g) => g.done) };
}

/** The recipe's link in a dish's notes (the first web address), if any. */
export function recipeLink(notes: string | undefined): string | null {
  const m = /https?:\/\/[^\s<>"')\]]+/.exec(notes ?? "");
  return m ? m[0].replace(/[.,;:!?]+$/, "") : null;
}

/** A recipe in a bot's chat, as the home links it in a dish's notes
 *  ("Recipe in the chat: oxbot://chat/home-meals/98"). */
export function chatRecipe(notes: string | undefined): { bot: string; seq: number } | null {
  const m = /oxbot:\/\/chat\/([a-z0-9_-]+)\/(\d+)/i.exec(notes ?? "");
  return m?.[1] && m[2] ? { bot: m[1], seq: Number(m[2]) } : null;
}

/** A dish's notes as its chat-recipe line (if any) and the rest: the
 *  dish's screen shows the first as Recipe, above the notes. */
export function splitChatRecipe(notes: string | undefined): { line: string | null; rest: string } {
  const lines = (notes ?? "").split("\n");
  const at = lines.findIndex((l) => /^\s*Recipe in the chat:\s*oxbot:\/\/chat\//i.test(l));
  if (at < 0) return { line: null, rest: (notes ?? "").trim() };
  const line = lines[at]?.trim() ?? null;
  return { line, rest: lines.filter((_, i) => i !== at).join("\n").trim() };
}

/** Whether a dish's notes hold a recipe written out (no link): several
 *  lines, or its ingredients named. */
export function writtenRecipe(notes: string | undefined): boolean {
  const text = (notes ?? "").trim();
  if (!text || recipeLink(text)) return false;
  return text.split("\n").filter((l) => l.trim()).length >= 4 || /\bingredients?\b/i.test(text);
}

/** Items typed in one go: one per line or comma ("milk, eggs\nbread"), trimmed,
 *  without "and" at the front, empty ones and repeats dropped; at most 50. */
export function splitItems(text: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of text.split(/[\n,;]+/)) {
    const name = raw.trim().replace(/^and\s+/i, "").replace(/[.\s]+$/, "").slice(0, 120);
    if (!name || seen.has(name.toLowerCase())) continue;
    seen.add(name.toLowerCase());
    out.push(name);
    if (out.length >= 50) break;
  }
  return out;
}

const AISLE_WORDS: [string, RegExp][] = [
  ["Produce", /\b(apples?|bananas?|oranges?|lemons?|limes?|berries|strawberr\w*|grapes?|avocados?|tomato\w*|potato\w*|onions?|garlic|carrots?|lettuce|spinach|cucumbers?|peppers?|broccoli|mushrooms?|celery|herbs?|cilantro|ginger|fruit|vegetables?|veggies)\b/i],
  ["Dairy", /\b(milk|cheese|butter|yogh?urt|cream|eggs?|paneer|ghee)\b/i],
  ["Meat & fish", /\b(chicken|beef|pork|lamb|mutton|turkey|bacon|sausages?|ham|fish|salmon|tuna|shrimp|prawns?|mince)\b/i],
  ["Bakery", /\b(bread|buns?|bagels?|rolls?|tortillas?|naan|croissants?|muffins?|cake)\b/i],
  ["Frozen", /\b(frozen|ice cream|ice)\b/i],
  ["Drinks", /\b(juice|water|soda|pop|coffee|tea|beer|wine)\b/i],
  ["Household", /\b(soap|detergent|paper towels?|toilet paper|tissues?|napkins|foil|wrap|bags|sponges?|bleach|cleaner|shampoo|toothpaste|diapers?|batteries)\b/i],
  ["Pantry", /\b(rice|pasta|flour|sugar|salt|oil|vinegar|beans|lentils|dal|cereal|oats|sauce|spices?|honey|jam|peanut butter|nuts|snacks?|chips|crackers|cookies|canned|tins?)\b/i],
];

/** A guess at the aisle for an item typed by hand ("" when unsure: Other). */
export function guessAisle(name: string): string {
  return AISLE_WORDS.find(([, re]) => re.test(name))?.[0] ?? "";
}
