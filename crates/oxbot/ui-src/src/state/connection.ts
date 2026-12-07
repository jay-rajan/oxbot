// The connection area: whether we're connected, to which server, and the
// app settings it sent.
import type { AppSettings, ServerMsg } from "../net/protocol";
import type { SocketStatus } from "../net/socket";
import type { Action } from "./store";

export interface ConnectionState {
  status: SocketStatus;
  /** Whether a connection ever opened (a lost one shows as lost). */
  everConnected: boolean;
  /** A message waits to go once the home computer is awake (sent while
   *  it slept: sending woke it). */
  sendWhenOpen: boolean;
  /** Other changes made on a phone while it slept, waiting to go (sending
   *  them woke it; see net/held.ts). */
  heldChanges: number;
  /** New things are on their way from the home (a phone that missed some,
   *  waking it): the top of the screen says "Updating…" until they're in. */
  updating: boolean;
  /** The server's name, e.g. the Mac's name; empty until `hello`. */
  serverName: string;
  serverVersion: string;
  /** When the server started; a change means it restarted. */
  startedMs: number | null;
  /** Newer messages the server understands (its hello's `features`): a
   *  newer app sends them only to a server that lists them. */
  features: readonly string[];
  settings: AppSettings | null;
}

export const initialConnection: ConnectionState = {
  status: "connecting",
  everConnected: false,
  sendWhenOpen: false,
  heldChanges: 0,
  updating: false,
  serverName: "",
  serverVersion: "",
  startedMs: null,
  features: [],
  settings: null,
};

/** Drops the `type` tag from a message that carries a whole struct. */
function untagged<T extends { type: string }>(msg: T): Omit<T, "type"> {
  const { type: _type, ...rest } = msg;
  return rest;
}

function onServer(state: ConnectionState, msg: ServerMsg): ConnectionState {
  switch (msg.type) {
    case "hello":
      return {
        ...state,
        serverName: msg.server_name,
        serverVersion: msg.server_version,
        startedMs: msg.started_ms,
        features: msg.features ?? [],
      };
    case "settings":
      return { ...state, settings: untagged(msg) };
    default:
      return state;
  }
}

export function connectionReducer(
  state: ConnectionState,
  action: Action,
): ConnectionState {
  if (action.kind === "server") return onServer(state, action.msg);
  if (action.kind === "local" && action.type === "connection/sendWhenOpen") {
    const on = action.on === true;
    return on === state.sendWhenOpen ? state : { ...state, sendWhenOpen: on };
  }
  if (action.kind === "local" && action.type === "connection/held") {
    const n = typeof action.n === "number" ? action.n : 0;
    return n === state.heldChanges ? state : { ...state, heldChanges: n };
  }
  if (action.kind === "local" && action.type === "connection/updating") {
    const on = action.on === true;
    return on === state.updating ? state : { ...state, updating: on };
  }
  if (action.kind !== "status") return state;
  if (action.status === state.status) return state;
  return {
    ...state,
    status: action.status,
    everConnected: state.everConnected || action.status === "open",
    // Nothing's coming while it's off.
    updating: state.updating && (action.status === "open" || action.status === "waking" || action.status === "connecting"),
  };
}
