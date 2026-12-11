// The cards area: open approval requests and sign-ins (the cards above the
// message box, each in its own bot's chat), schedule cards being changed, the open bot's reports and
// schedules (its ··· settings), and the owner's developer tools for
// comparing models (ratings, test cases, runs, scoreboard).
import type {
  Approval,
  BatchEstimate,
  BotEvent,
  CaseDraft,
  Day,
  BotNoteInfo,
  ReportInfo,
  RunInfo,
  ScheduleInfo,
  ScheduleRule,
  ScoreRow,
  SignInButton,
  SignInChoice,
  SignInField,
  SignInRequest,
  TestCaseInfo,
} from "../net/protocol";
import type { Action } from "./store";

/** A card numbered by when it first came (`at`); one sent again keeps its place. */
export type CardApproval = Approval & { at: number };
export type CardSignIn = SignInRequest & { at: number };
/** A picture of a sign-in page (see `sign_in_frame`). */
export interface SignInFrame {
  id: number;
  image: string;
  width: number;
  height: number;
  url: string;
  /** Its sign-in boxes (none from an older home computer). */
  fields?: SignInField[];
  /** Its choices ("Text me", "Email me"), from a home with sign-in steps. */
  choices?: SignInChoice[];
  /** Its main button ("Next"). */
  button?: SignInButton | null;
  /** The page's heading. */
  heading?: string;
  /** The whole page, a step to answer (not the screen to tap on). */
  full?: boolean;
}

/** A schedule card being changed before Create. */
export interface SchedEdit {
  open: boolean;
  task: string;
  kind: ScheduleRule["kind"];
  time: string;
  date: string;
  days: Day[];
  day: number | string;
}

export interface BatchProgress {
  batch: string;
  bot: string;
  done: number;
  total: number;
  status: string;
  paused_reason: string | null;
}

export interface RunDetail {
  run: RunInfo;
  events: BotEvent[];
  original: RunInfo | null;
  original_events: BotEvent[];
}

export type CmpTab = "cmpScore" | "cmpCases" | "cmpRuns";

/** The Compare dialog's bot and what the server sent about it. */
export interface CompareState {
  bot: string | null;
  tab: CmpTab;
  cases: TestCaseInfo[];
  runs: RunInfo[];
  rows: ScoreRow[];
  batch: BatchProgress | null;
  detail: RunDetail | null;
  /** The estimate line, and whether Start may be pressed. */
  estimate: string;
  canStart: boolean;
}

export interface CardsState {
  seq: number;
  approvals: Readonly<Record<number, CardApproval>>;
  signIns: Readonly<Record<number, CardSignIn>>;
  /** The newest picture of each open sign-in's page, for a device that
   * can't see the window (it asks for them while the card shows one). */
  signInFrames: Readonly<Record<number, SignInFrame>>;
  /** Each open sign-in's step: its whole page and what it asks for. */
  signInSteps: Readonly<Record<number, SignInFrame>>;
  schedEdits: Readonly<Record<number, SchedEdit>>;
  /** The bot whose ··· settings are open, with its reports and schedules (null: loading). */
  settingsFor: string | null;
  reports: ReportInfo[] | null;
  /** Its notes (null: loading). */
  notes: BotNoteInfo[] | null;
  schedules: ScheduleInfo[] | null;
  /** Every schedule this client may see (Settings → Schedules); null until asked. */
  allSchedules: ScheduleInfo[] | null;
  /** Bumped on `schedules_changed`: the open settings ask again. */
  schedulesChanged: number;
  /** Per bot: the owner's thumbs (by turn_done seq) and turns kept as test cases. */
  rated: Readonly<Record<string, { ratings: Record<number, boolean>; cases: number[] }>>;
  /** The "Keep as a test case" sheet; `n` counts drafts so each one opens it. */
  caseDraft: (CaseDraft & { n: number }) | null;
  cmp: CompareState;
  /** Free questions kept for live bots, in percent (null until sent). */
  reservePct: number | null;
}

const initialCmp: CompareState = {
  bot: null,
  tab: "cmpScore",
  cases: [],
  runs: [],
  rows: [],
  batch: null,
  detail: null,
  estimate: "",
  canStart: false,
};

export const initialCards: CardsState = {
  seq: 0,
  approvals: {},
  signIns: {},
  signInFrames: {},
  signInSteps: {},
  schedEdits: {},
  settingsFor: null,
  reports: null,
  notes: null,
  schedules: null,
  allSchedules: null,
  schedulesChanged: 0,
  rated: {},
  caseDraft: null,
  cmp: initialCmp,
  reservePct: null,
};

function without<T>(map: Readonly<Record<number, T>>, id: number): Record<number, T> {
  const next = { ...map };
  delete next[id];
  return next;
}

/** The estimate in words, as the Compare dialog shows it. */
export function estimateText(e: BatchEstimate): string {
  const parts = [`${e.runs} run${e.runs === 1 ? "" : "s"}`];
  if (e.openrouter_requests)
    parts.push(
      `≈ ${e.openrouter_requests} free questions${e.openrouter_left != null ? ` of ${e.openrouter_left} left today (${e.reserve} kept for live bots)` : ""}`,
    );
  parts.push(e.paid ? "paid models count against your daily limit" : "0 paid");
  let text = parts.join(" · ");
  if (e.refused?.length) text += `. Not run: ${e.refused.join("; ")}.`;
  if (!e.fits && e.runs) text += " That doesn't fit what's left today: pick fewer cases or models.";
  return text;
}

function onServer(state: CardsState, action: Extract<Action, { kind: "server" }>): CardsState {
  const msg = action.msg;
  switch (msg.type) {
    case "hello":
      // Open cards are sent again after hello.
      return { ...state, approvals: {}, signIns: {} };
    case "approval_needed": {
      const { type: _t, ...a } = msg;
      const old = state.approvals[a.id];
      const seq = old ? state.seq : state.seq + 1;
      return { ...state, seq, approvals: { ...state.approvals, [a.id]: { ...a, at: old ? old.at : seq } } };
    }
    case "approval_resolved": {
      const approvals = without(state.approvals, msg.id);
      // Changes to a schedule card go with it.
      const schedEdits: Record<number, SchedEdit> = {};
      for (const [id, e] of Object.entries(state.schedEdits)) if (Number(id) in approvals) schedEdits[Number(id)] = e;
      return { ...state, approvals, schedEdits };
    }
    case "sign_in_needed": {
      const { type: _t, ...s } = msg;
      const old = state.signIns[s.id];
      const seq = old ? state.seq : state.seq + 1;
      return { ...state, seq, signIns: { ...state.signIns, [s.id]: { ...s, at: old ? old.at : seq } } };
    }
    case "sign_in_resolved":
      return {
        ...state,
        signIns: without(state.signIns, msg.id),
        signInFrames: without(state.signInFrames, msg.id),
        signInSteps: without(state.signInSteps, msg.id),
      };
    case "sign_in_frame": {
      const { type: _t, ...f } = msg;
      if (!state.signIns[f.id]) return state;
      return f.full
        ? { ...state, signInSteps: { ...state.signInSteps, [f.id]: f } }
        : { ...state, signInFrames: { ...state.signInFrames, [f.id]: f } };
    }
    case "reports":
      return msg.bot === state.settingsFor ? { ...state, reports: msg.reports } : state;
    case "bot_notes":
      return msg.bot === state.settingsFor ? { ...state, notes: msg.notes } : state;
    case "schedules":
      // No bot: every schedule this client may see.
      if (!msg.bot) return { ...state, allSchedules: msg.schedules };
      return msg.bot === state.settingsFor ? { ...state, schedules: msg.schedules } : state;
    case "schedules_changed":
      return { ...state, schedulesChanged: state.schedulesChanged + 1 };
    case "ratings":
      return { ...state, rated: { ...state.rated, [msg.bot]: { ratings: { ...(msg.ratings ?? {}) } as Record<number, boolean>, cases: msg.cases ?? [] } } };
    case "case_draft": {
      const { type: _t, ...d } = msg;
      return { ...state, caseDraft: { ...d, n: (state.caseDraft?.n ?? 0) + 1 } };
    }
    case "test_cases":
      return msg.bot === state.cmp.bot ? { ...state, cmp: { ...state.cmp, cases: msg.cases } } : state;
    case "batch_estimate": {
      if (msg.bot !== state.cmp.bot) return state;
      const { type: _t, ...e } = msg;
      return { ...state, cmp: { ...state.cmp, estimate: estimateText(e), canStart: e.fits } };
    }
    case "batch_progress": {
      if (msg.bot !== state.cmp.bot) return state;
      const { type: _t, ...p } = msg;
      return { ...state, cmp: { ...state.cmp, batch: p } };
    }
    case "trial_run": {
      const { type: _t, ...run } = msg;
      let cmp = state.cmp;
      if (run.bot === cmp.bot) {
        const i = cmp.runs.findIndex((r) => r.id === run.id);
        const runs = i >= 0 ? cmp.runs.map((r, k) => (k === i ? run : r)) : [run, ...cmp.runs];
        cmp = { ...cmp, runs };
      }
      if (cmp.detail && cmp.detail.run.id === run.id) cmp = { ...cmp, detail: { ...cmp.detail, run } };
      return cmp === state.cmp ? state : { ...state, cmp };
    }
    case "trial_event": {
      const d = state.cmp.detail;
      if (!d || d.run.id !== msg.run) return state;
      return { ...state, cmp: { ...state.cmp, detail: { ...d, events: [...(d.events ?? []), msg.event] } } };
    }
    case "runs":
      return msg.bot === state.cmp.bot ? { ...state, cmp: { ...state.cmp, runs: msg.runs } } : state;
    case "run_detail":
      return {
        ...state,
        cmp: {
          ...state.cmp,
          detail: { run: msg.run, events: msg.events, original: msg.original, original_events: msg.original_events },
        },
      };
    case "scoreboard":
      return msg.bot === state.cmp.bot ? { ...state, cmp: { ...state.cmp, rows: msg.rows } } : state;
    case "compare_prefs":
      return { ...state, reservePct: msg.reserve_pct };
    default:
      return state;
  }
}

export function cardsReducer(state: CardsState, action: Action): CardsState {
  if (action.kind === "server") return onServer(state, action);
  if (action.kind !== "local") return state;
  switch (action.type) {
    case "ui/open": {
      // Compare opens on a bot ("bot" or "bot:tab"), fresh each time.
      if (action.dialog !== "compare") return state;
      const arg = String(action.arg ?? "");
      const at = arg.lastIndexOf(":");
      const tail = at >= 0 ? arg.slice(at + 1) : "";
      const isTab = tail === "cmpScore" || tail === "cmpCases" || tail === "cmpRuns";
      const bot = isTab ? arg.slice(0, at) : arg;
      return { ...state, cmp: { ...initialCmp, bot: bot || null, tab: isTab ? (tail as CmpTab) : "cmpScore" } };
    }
    case "cards/settingsFor":
      return { ...state, settingsFor: (action.bot as string | null) ?? null, reports: null, notes: null, schedules: null };
    case "cards/schedEdit":
      return { ...state, schedEdits: { ...state.schedEdits, [action.id as number]: action.edit as SchedEdit } };
    case "cards/cmpTab":
      return { ...state, cmp: { ...state.cmp, tab: action.tab as CmpTab } };
    case "cards/cmpEstimate":
      // A changed pick: the old estimate no longer holds.
      return { ...state, cmp: { ...state.cmp, estimate: (action.text as string | undefined) ?? "", canStart: false } };
    case "cards/cmpStarted":
      return { ...state, cmp: { ...state.cmp, canStart: false, tab: "cmpRuns" } };
    case "cards/cmpBack":
      return { ...state, cmp: { ...state.cmp, detail: null } };
    default:
      return state;
  }
}

/** Sign-ins and approvals together, oldest first, so the newest sits right above the box. */
export type CardItem =
  | { key: string; kind: "sign_in"; m: CardSignIn }
  | { key: string; kind: "approval"; m: CardApproval };

export function cardList(state: CardsState): CardItem[] {
  const list: CardItem[] = [];
  for (const m of Object.values(state.signIns)) list.push({ key: `s:${m.id}`, kind: "sign_in", m });
  for (const m of Object.values(state.approvals)) list.push({ key: `a:${m.id}`, kind: "approval", m });
  return list.sort((x, y) => x.m.at - y.m.at);
}

/** What the open chat shows: the open bot's own cards (`here`), and the
 *  other bots waiting for an answer, oldest request first (`others`). A
 *  card for a bot the list doesn't show, or with no bot open, shows here. */
export function splitCards(
  list: readonly CardItem[],
  current: string | null,
  listed: (bot: string) => boolean,
): { here: CardItem[]; others: { bot: string; signIn: boolean }[] } {
  const here: CardItem[] = [];
  const others = new Map<string, { bot: string; signIn: boolean }>();
  for (const c of list) {
    const bot = c.m.bot;
    if (!current || bot === current || !listed(bot)) here.push(c);
    else {
      const o = others.get(bot);
      if (!o) others.set(bot, { bot, signIn: c.kind === "sign_in" });
      else if (c.kind !== "sign_in") o.signIn = false;
    }
  }
  return { here, others: [...others.values()] };
}

/** The bots with a request waiting for an answer. */
export function waitingBots(state: CardsState): Set<string> {
  const bots = new Set<string>();
  for (const m of Object.values(state.signIns)) bots.add(m.bot);
  for (const m of Object.values(state.approvals)) bots.add(m.bot);
  return bots;
}

export const SCHED_KINDS: [ScheduleRule["kind"], string][] = [
  ["once", "Once"],
  ["daily", "Every day"],
  ["weekdays", "Every weekday"],
  ["weekly", "Some days of the week"],
  ["monthly", "Once a month"],
];
export const DAYS: [Day, string][] = [
  ["mon", "Mon"],
  ["tue", "Tue"],
  ["wed", "Wed"],
  ["thu", "Thu"],
  ["fri", "Fri"],
  ["sat", "Sat"],
  ["sun", "Sun"],
];

/** A schedule card's changes so far, or its proposal as it came. */
export function editOf(state: CardsState, a: Approval): SchedEdit {
  const kept = state.schedEdits[a.id];
  if (kept) return kept;
  const r = a.schedule?.rule;
  if (!r) return { open: false, task: "", kind: "daily", time: "09:00", date: "", days: [], day: 1 };
  const at = r.kind === "once" ? r.at.split("T") : ["", ""];
  return {
    open: false,
    task: a.schedule?.task ?? "",
    kind: r.kind,
    time: ("time" in r ? r.time : "") || at[1] || "09:00",
    date: at[0] || "",
    days: r.kind === "weekly" ? [...(r.days ?? [])] : [],
    day: r.kind === "monthly" ? r.day : 1,
  };
}

/** The rule a changed schedule card sends. */
export function ruleOf(e: SchedEdit): ScheduleRule {
  switch (e.kind) {
    case "once":
      return { kind: "once", at: `${e.date}T${e.time}` };
    case "weekly":
      return { kind: "weekly", days: DAYS.map((d) => d[0]).filter((d) => e.days.includes(d)), time: e.time };
    case "monthly":
      return { kind: "monthly", day: Number(e.day) || 1, time: e.time };
    default:
      return { kind: e.kind, time: e.time };
  }
}
