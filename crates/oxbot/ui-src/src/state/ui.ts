// The ui area: which bot is open, which dialog is open, and the toast.
// Shared by every screen; each screen's own details live in its area.
import { HOME_LEADS } from "./sidebar";
import type { Action } from "./store";

/** The Home view a bot leads (its Calendar, Meal Plan…), else the plain chat:
 *  a Home bot's chat always opens in its view, whose switcher leads back. */
function pageFor(bot: string | null): UiState["page"] {
  return HOME_LEADS.find((h) => h.id === bot)?.page ?? "chat";
}

/** The page's dialogs, one open at a time (the toast shows inside it). */
export type DialogName =
  | "newBot"
  | "botSettings"
  | "report"
  | "settings"
  | "welcome"
  | "name"
  | "case"
  | "compare"
  | "pieces"
  | "explore";

export interface UiState {
  /** The open bot's id. */
  current: string | null;
  /** A bot to open as soon as it's listed (just made, or remembered). */
  pendingSelect: string | null;
  dialog: DialogName | null;
  /** What the open dialog is about (e.g. the Settings tab, a report id). */
  dialogArg: string | null;
  /** The toast: `n` counts up so the same text shown twice still restarts its timer. */
  /** `wide`: a note across the bottom that stays longer (what needs Pro). */
  toast: { text: string; error: boolean; wide?: boolean; n: number } | null;
  /** The sidebar on a narrow screen. */
  sideOpen: boolean;
  /** What the main column shows: the open bot's chat, or a Home view. */
  /** "view": a bot's own page (see `pageOf`), never stored here. */
  page: "chat" | "calendar" | "notes" | "meals" | "groceries" | "view";
  /** How a Home view and its bot's chat share the screen. Each view keeps its own (none yet: Split). */
  homeMode: Record<string, HomeMode>;
  /** A message to show in a bot's chat (a Meal Plan recipe from the
   *  chat): scrolled to and marked once it's loaded. */
  jump: { bot: string; seq: number } | null;
  /** The bot this chat was on was deleted (or stopped being shared): a
   *  banner says so, until another bot opens or it's dismissed. */
  gone: boolean;
}

/** What the home says when a bot it was asked about isn't there any more. */
export const BOT_GONE = "That bot was deleted, or isn't shared with you any more.";

/** Split: the view and the chat side by side (stacked on a phone); full:
 *  the view alone; chat: the chat alone. */
export type HomeMode = "split" | "full" | "chat";



export const initialUi: UiState = {
  current: null,
  pendingSelect: null,
  dialog: null,
  dialogArg: null,
  toast: null,
  gone: false,
  sideOpen: false,
  page: "chat",
  homeMode: {},
  jump: null,
};

export function uiReducer(state: UiState, action: Action): UiState {
  if (action.kind === "server") {
    const msg = action.msg;
    if (msg.type === "bots" && state.current && !msg.bots.some((b) => b.id === state.current))
      return { ...state, current: null, gone: true };
    // A bot that's gone: the banner, never a pop-up (an older home's words too).
    if ((msg.type === "notice" && msg.message === BOT_GONE) || (msg.type === "error" && msg.message.startsWith("no bot called ")))
      return { ...state, gone: true };
    if (msg.type === "notice") return toast(state, msg.message, false);
    if (msg.type === "notify") return toast(state, msg.text, false);
    if (msg.type === "error") return toast(state, msg.message, true);
    return state;
  }
  if (action.kind !== "local") return state;
  switch (action.type) {
    case "ui/select": {
      const bot = action.bot as string | null;
      // Another bot opens on its own page (a tracker's Today), not on the
      // chat the last one was left on: bots with a page share one mode.
      const fresh = !action.keepPage && bot !== state.current && state.homeMode.view === "chat";
      const kept = fresh ? Object.fromEntries(Object.entries(state.homeMode).filter(([k]) => k !== "view")) : state.homeMode;
      // `mode`: how it opens, said by whoever opens it (its chat, for a
      // new reply or a new bot), after the reset above.
      const homeMode = action.mode ? { ...kept, view: action.mode as HomeMode } : kept;
      // `quiet`: picked by the app (the list came, or the open bot was
      // deleted), not by a tap: a phone stays where it is (its tiles).
      const sideOpen = action.quiet ? state.sideOpen : false;
      return { ...state, current: bot, pendingSelect: null, sideOpen, homeMode, gone: bot ? false : state.gone, page: action.keepPage ? state.page : pageFor(bot) };
    }
    case "ui/page":
      return { ...state, page: action.page as UiState["page"], sideOpen: action.quiet ? state.sideOpen : false };
    case "ui/pendingSelect":
      return { ...state, pendingSelect: action.bot as string | null };
    case "ui/open":
      return { ...state, dialog: action.dialog as DialogName, dialogArg: (action.arg as string | undefined) ?? null };
    case "ui/close":
      return action.dialog && action.dialog !== state.dialog ? state : { ...state, dialog: null, dialogArg: null };
    case "ui/toast":
      return toast(state, action.text as string, Boolean(action.error), Boolean(action.wide));
    case "ui/goneSeen":
      return { ...state, gone: false };
    case "ui/hideToast":
      return state.toast && state.toast.n === action.n ? { ...state, toast: null } : state;
    case "ui/side":
      return { ...state, sideOpen: Boolean(action.open) };
    case "ui/jump":
      return { ...state, jump: action.bot && typeof action.seq === "number" ? { bot: action.bot as string, seq: action.seq } : null };
    case "ui/homeMode":
      return { ...state, homeMode: { ...state.homeMode, [action.page as string]: action.mode as HomeMode } };
    default:
      return state;
  }
}

function toast(state: UiState, text: string, error: boolean, wide = false): UiState {
  return { ...state, toast: { text, error, wide, n: (state.toast?.n ?? 0) + 1 } };
}
