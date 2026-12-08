// The browser entry: reads the page's address and key, connects, feeds the
// store and draws App. Browser-only code lives here and in web/; net/ and
// state/ stay platform-neutral.
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { type App as AppApi, AppContext } from "./app/context";
import { Held } from "./net/held";
import { connect, socketUrl } from "./net/socket";
import { sendWhenAwake } from "./screens/Chat/actions";
import { keepDrafts } from "./state/drafts";
import { createStore, local } from "./state/store";
import { keepCached, loadCache } from "./state/cache";
import { deviceBridge, sessionStore, takeKey } from "./web/address";
import { LOGO } from "./components/brand";
import { enableTestBridge, expose, exposeFn } from "./web/testBridge";
import { fitToVisible } from "./web/viewport";
import { openFromPush } from "./web/push";
import { initTheme } from "./theme/theme";
import "./theme/tokens.css";
import "./theme/base.css";
import "./components/ui/index";

const key = takeKey(location, sessionStore(), (url) => history.replaceState(null, "", url));
// Test mode only: ?as=Name connects as that person (the server ignores it otherwise).
const as = new URLSearchParams(location.search).get("as");
const url = socketUrl({ host: location.host, secure: location.protocol === "https:", key, as });
const device = deviceBridge(window);

fitToVisible();
initTheme();

/** How long in the background before it hangs up. */
const PARK_AFTER_MS = 30_000;

// The phone app opens on the family's data as last seen, and keeps it as
// the home sends changes (state/cache.ts).
const store = createStore((device && loadCache(globalThis.localStorage)) || undefined);
if (device) keepCached(store, globalThis.localStorage);
// Each bot's unsent typing, kept on this device.
keepDrafts(store, globalThis.localStorage);
// "Updating…" goes once the home's catch-up has had a moment to arrive.
const UPDATED_AFTER_MS = 2500;
let updatedTimer: ReturnType<typeof setTimeout> | undefined;
function updatedSoon() {
  clearTimeout(updatedTimer);
  updatedTimer = setTimeout(() => store.dispatch(local("connection/updating", { on: false })), UPDATED_AFTER_MS);
}
const socket = connect({
  // The phone app wakes a sleeping home computer as it opens, and as it
  // comes back on screen (below), so the home is up by the time you've
  // read and typed. A few cents a family a month, for a quick app.
  open: (wake) => (device ? device.socket({ wake }) : new WebSocket(url)),
  phone: Boolean(device),
  wakeFirst: Boolean(device),
  // A phone in the background can't reach the network anyway: wait until
  // it's opened again (visibilitychange below) instead of draining battery.
  holdRetries: () => Boolean(device) && document.hidden,
  onUpdates: () => {
    store.dispatch(local("connection/updating", { on: true }));
    // Already connected (the answer came late): the catch-up is under way.
    if (store.getState().connection.status === "open") updatedSoon();
  },
});
window.addEventListener("online", () => socket.reconnectNow());
// In the background a while, it hangs up: a connection nobody looks at
// would keep a cloud home awake (an Android phone, a forgotten tab). Not
// while a change is still on its way.
let parkTimer: ReturnType<typeof setTimeout> | undefined;
document.addEventListener("visibilitychange", () => {
  clearTimeout(parkTimer);
  if (!document.hidden) {
    if (device) socket.wake();
    else socket.reconnectNow();
    return;
  }
  parkTimer = setTimeout(() => {
    if (document.hidden && held.changes() === 0 && store.getState().connection.status === "open") socket.park();
  }, PARK_AFTER_MS);
});
// A web link that opens in a new tab (a bot's page, a chat, a recipe): an
// iPhone's app never opens a new tab, so the tap went nowhere. The phone
// app follows it in place instead, which hands it to Safari or the phone's
// browser (the app's window itself never leaves oxbot's page).
if (device) {
  document.addEventListener("click", (ev) => {
    if (ev.defaultPrevented || ev.button !== 0) return;
    const a = (ev.target as Element | null)?.closest?.("a[href]");
    if (!(a instanceof HTMLAnchorElement) || a.target !== "_blank" || !/^https?:/i.test(a.href)) return;
    ev.preventDefault();
    window.location.href = a.href;
  });
}

// The chat on screen, so the home sends its bot's live page pictures while
// it browses (none in the background). Said again after a reconnect: the
// home forgets it with the connection.
let watched: string | null | undefined;
const sayWatching = () => {
  const s = store.getState();
  // An older home doesn't know "watch" (it would answer "bad message").
  if (!s.connection.features.includes("watch")) return;
  const bot = !document.hidden && s.connection.status === "open" ? s.ui.current : null;
  if (bot === watched) return;
  if (s.connection.status !== "open") {
    watched = undefined;
    return;
  }
  if (socket.send({ type: "watch", bot })) watched = bot;
};
store.subscribe(sayWatching);
document.addEventListener("visibilitychange", sayWatching);
// On a phone, what's sent while the home computer sleeps or starts.
const held = new Held();
let heldWas = store.getState().connection.status;
socket.onStatus((status) => {
  clearTimeout(updatedTimer);
  if (status === "open" && store.getState().connection.updating) updatedSoon();
  const was = heldWas;
  heldWas = status;
  store.dispatch({ kind: "status", status });
  if (status === "open") {
    socket.send({ type: "list_bots" });
    socket.send({ type: "list_engines" });
    const changes = held.changes();
    for (const msg of held.take()) socket.send(msg);
    store.dispatch(local("connection/held", { n: 0 }));
    if (changes > 0) app.toast(changes === 1 ? "Your change is saved." : "Your changes are saved.");
  } else if ((status === "closed" || status === "asleep") && (was === "waking" || was === "connecting") && held.changes() > 0) {
    app.toast(`Couldn't reach ${device?.homeComputer || "the home computer"} yet. Your changes are kept and saved once it's up.`, true);
  }
});
socket.onMessage((msg) => {
  // The server restarted (e.g. dev mode rebuilt it): reload to get its page.
  // Not in the phone app: its page is its own, and the hello it shows from
  // its copy is often from before the home computer last started.
  const known = store.getState().connection.startedMs;
  if (!device && msg.type === "hello" && known !== null && msg.started_ms !== known) {
    location.reload();
    return;
  }
  // Test mode only (a debug build started for tests): the tests' names.
  if (msg.type === "hello" && msg.test) enableTestBridge();
  store.dispatch({ kind: "server", msg });
});

const app: AppApi = {
  store,
  send: (msg) => {
    if (!device || store.getState().connection.status === "open") return socket.send(msg);
    const hold = held.hold(msg);
    if (hold === null) return false;
    if (hold === "change") {
      store.dispatch(local("connection/held", { n: held.changes() }));
      socket.wake();
    }
    return true;
  },
  wake: () => socket.wake(),
  dispatch: (action) => store.dispatch(action),
  toast: (text, error = false) => store.dispatch(local("ui/toast", { text, error })),
  hasKey: key !== "" || as !== null,
  key,
  phone: device ? { ...(device.homeComputer ? { homeComputer: device.homeComputer } : {}), ...(device.person ? { person: device.person } : {}) } : null,
};
// A tapped notification opens its bot's chat (the phone app).
device?.push?.onTap((bot) => openFromPush(app, bot));
// A message sent while the home computer slept goes once it's connected.
let lastStatus = store.getState().connection.status;
store.subscribe(() => {
  const was = lastStatus;
  lastStatus = store.getState().connection.status;
  sendWhenAwake(app, was);
});
exposeFn("send", app.send as never);
exposeFn("toast", app.toast as never);

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <AppContext.Provider value={app}>
        <App />
      </AppContext.Provider>
    </StrictMode>,
  );
}

// The tab icon.
const icon = document.querySelector<HTMLLinkElement>("link[rel=icon]") ?? document.head.appendChild(Object.assign(document.createElement("link"), { rel: "icon" }));
icon.href = `data:image/svg+xml,${encodeURIComponent(LOGO)}`;

// Tests read bots.get(id).info, as on the hand-written page.
expose("bots", () => {
  const byId = store.getState().bots.byId;
  return new Map(Object.entries(byId).map(([id, info]) => [id, { info }]));
});
