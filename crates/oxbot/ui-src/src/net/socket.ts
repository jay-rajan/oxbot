// The WebSocket to the oxbot server: the same address, key and back-off as
// the hand-written page (crates/oxbot/ui/index.html, "connection").
//
// Platform-neutral: no DOM or browser-only APIs here (only WebSocket and
// timers), so a phone app can share it. The page's address, key and
// browser events come in from main.tsx (see ../web/).
import type { ClientMsg, ServerMsg } from "./protocol";

/** Where the connection is. `waking`: still connecting, but the home
 *  computer is being woken first (a cloud home asleep), which takes a while.
 *  `asleep`: the home computer sleeps and nothing asked to wake it (see
 *  [`Socket.wake`]); no retries until then. */
export type SocketStatus = "connecting" | "waking" | "open" | "closed" | "asleep";

/** The phone app's socket also says when the home computer is asleep, or
 *  being woken. */
type PhoneSocket = WebSocket & { onwaking?: () => void; onupdates?: () => void; onasleep?: () => void };

/** WebSocket's readyState values (not read from a global, to stay neutral). */
const OPEN = 1;
const CLOSED = 3;

/** The WebSocket address: `/ws` on `host`, with the key, or (test mode
 *  only) `as`, the person the page names. */
export function socketUrl(opts: {
  host: string;
  secure: boolean;
  key: string;
  as?: string | null;
}): string {
  const q = new URLSearchParams();
  if (opts.as) q.set("as", opts.as);
  else if (opts.key) q.set("k", opts.key);
  const scheme = opts.secure ? "wss" : "ws";
  const query = q.toString();
  return `${scheme}://${opts.host}/ws${query ? `?${query}` : ""}`;
}

/** How long to wait before try number `retry` (0, 1, 2…). */
export function backoffMs(retry: number, phone: boolean): number {
  return Math.min(phone ? 5000 : 10000, 500 * 2 ** retry);
}

/** Asleep: how often to ask again (the phone app checks, without waking
 *  it, whether anything changed there; if so it wakes it to catch up). */
export const ASLEEP_CHECK_MS = 2 * 60 * 1000;

/** How to connect. */
export interface ConnectOptions {
  /** Opens a new WebSocket (or a WebSocket-like object from the phone app).
   *  `wake`: whether to wake a home computer that sleeps (only the phone
   *  app's socket tells; a browser's always connects). */
  open: (wake: boolean) => WebSocket;
  /** On a phone: retries come faster. */
  phone: boolean;
  /** After a drop, whether to wait for `reconnectNow` instead of retrying
   *  on a timer (a phone app in the background can't reach the network). */
  holdRetries?: () => boolean;
  /** The first connection wakes a home computer that sleeps (the phone
   *  app on opening: it's ready by the time you've read and typed). */
  wakeFirst?: boolean;
  /** The phone app is waking the home and this phone missed something
   *  there: new things are on their way. */
  onUpdates?: () => void;
}

/** A live connection that reconnects by itself. */
export interface Socket {
  /** Sends if connected; says whether it went. */
  send(msg: ClientMsg): boolean;
  /** Calls `fn` for every message from the server; returns a stop function. */
  onMessage(fn: (msg: ServerMsg) => void): () => void;
  /** Calls `fn` whenever the connection opens or closes. */
  onStatus(fn: (status: SocketStatus) => void): () => void;
  /** Tries now instead of waiting out the back-off (the network or the app
   *  is back). Does nothing while connected or connecting. */
  reconnectNow(): void;
  /** Connects, waking a home computer that sleeps (something is to be
   *  sent). Does nothing while connected or connecting. */
  wake(): void;
  /** Hangs up and stays off until `reconnectNow` or `wake` (the app went to
   *  the background: a connection nobody looks at keeps a cloud home
   *  awake). */
  park(): void;
}

/** Connects, and keeps reconnecting. */
export function connect(opts: ConnectOptions): Socket {
  const messageFns = new Set<(msg: ServerMsg) => void>();
  const statusFns = new Set<(status: SocketStatus) => void>();
  let ws: WebSocket | null = null;
  let retry = 0;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;

  const setStatus = (status: SocketStatus) => {
    for (const fn of statusFns) fn(status);
  };

  const send = (msg: ClientMsg): boolean => {
    if (!ws || ws.readyState !== OPEN) return false;
    ws.send(JSON.stringify(msg));
    return true;
  };

  let asleep = false;
  let parked = false;
  const open = (wake = false) => {
    asleep = false;
    parked = false;
    setStatus("connecting");
    ws = opts.open(wake);
    (ws as PhoneSocket).onwaking = () => setStatus("waking");
    (ws as PhoneSocket).onupdates = () => opts.onUpdates?.();
    (ws as PhoneSocket).onasleep = () => {
      asleep = true;
      clearTimeout(retryTimer);
      setStatus("asleep");
      if (!opts.holdRetries?.()) retryTimer = setTimeout(() => open(), ASLEEP_CHECK_MS);
    };
    ws.onopen = () => {
      retry = 0;
      setStatus("open");
      send({ type: "list_bots" });
    };
    ws.onclose = () => {
      setStatus("closed");
      clearTimeout(retryTimer);
      if (parked || opts.holdRetries?.()) return;
      retryTimer = setTimeout(open, backoffMs(retry++, opts.phone));
    };
    ws.onmessage = (e: MessageEvent) => {
      let msg: ServerMsg;
      try {
        msg = JSON.parse(String(e.data)) as ServerMsg;
      } catch (err) {
        console.error(err);
        return;
      }
      for (const fn of messageFns) {
        try {
          fn(msg);
        } catch (err) {
          console.error(err);
        }
      }
    };
  };

  open(opts.wakeFirst ?? false);
  return {
    send,
    onMessage(fn) {
      messageFns.add(fn);
      return () => messageFns.delete(fn);
    },
    onStatus(fn) {
      statusFns.add(fn);
      return () => statusFns.delete(fn);
    },
    reconnectNow() {
      if (ws && ws.readyState !== CLOSED) return;
      clearTimeout(retryTimer);
      retry = 0;
      open();
    },
    wake() {
      if (ws && ws.readyState !== CLOSED && !asleep) return;
      clearTimeout(retryTimer);
      retry = 0;
      open(true);
    },
    park() {
      parked = true;
      clearTimeout(retryTimer);
      if (ws && ws.readyState !== CLOSED) ws.close();
    },
  };
}
