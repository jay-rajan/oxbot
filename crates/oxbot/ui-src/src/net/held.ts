// On a phone, what's sent while the home computer sleeps or is starting:
// held, and sent once it's connected. A change (adding a person, a setting)
// wakes it; asking for something to show doesn't, it's asked once it's up.
// Platform-neutral, like socket.ts.
import type { ClientMsg } from "./protocol";

/** What holding a message did: a change (wake the home computer), an ask
 *  (sent once it's up anyway), or nothing (it only makes sense now). */
export type Hold = "change" | "ask" | null;

/** Asks for something to show: no reason to wake the home computer. */
const ASKS = new Set(["home_events", "deleted_events", "home_meals", "groceries", "home_notes", "scoreboard"]);
/** Only make sense live (a view opening, dictation, a sign-in window). */
const LIVE = new Set(["subscribe", "older", "dictate", "cancel", "sign_in_frame", "sign_in_input", "sign_in_done", "cancel_sign_in"]);

function kind(msg: ClientMsg): Hold {
  const type = msg.type;
  if (LIVE.has(type) || type.startsWith("open_")) return null;
  if (ASKS.has(type) || type.startsWith("list_") || type.startsWith("get_")) return "ask";
  return "change";
}

/** At most this many held (a phone left asleep for long can't pile up). */
const MAX = 100;

export class Held {
  private msgs: ClientMsg[] = [];

  /** Holds `msg` unless it only makes sense now; the same ask twice is
   *  held once. */
  hold(msg: ClientMsg): Hold {
    const k = kind(msg);
    if (k === null || this.msgs.length >= MAX) return null;
    const text = JSON.stringify(msg);
    if (k === "ask" && this.msgs.some((m) => JSON.stringify(m) === text)) return k;
    this.msgs.push(msg);
    return k;
  }

  /** How many changes wait (asks aren't counted: nothing to show for them). */
  changes(): number {
    return this.msgs.filter((m) => kind(m) === "change").length;
  }

  /** Everything held, in order, and none left. */
  take(): ClientMsg[] {
    const all = this.msgs;
    this.msgs = [];
    return all;
  }
}
