// A bot's own page (a ready-made bot's Plan, To-do or Progress): what the
// bot keeps in view.md, shown beside its chat like a Home view, with the
// same switch (Split on a wide screen, the page or the chat). It's asked
// for when it opens, on (re)connecting, when the home says it changed (the
// bot rewrote it, or someone ticked an item on another device), when the
// app comes back to the screen, and whenever the bot finishes a turn.
import { useEffect, useMemo, useRef } from "react";
import { useApp, useSel } from "../../app/context";
import { Button, IconButton, MenuIcon, vars } from "../../components/ui";
import { avatarColor, avatarSvg } from "../../components/brand";
import { local } from "../../state/store";
import { HomeMode, useHomeMode } from "../Calendar/HomeMode";
import { askAttachMenu, canAttach, PHONE_FILES } from "../Chat/actions";
import { MdView } from "../Chat/Log";
import { type Ctx, PageView } from "./layouts";
import { brokenPage, readPage } from "./page";
import "./layouts.css";
import "../Calendar/calendar.css";
import "./botpage.css";

export function BotPage() {
  const app = useApp();
  const { send, dispatch } = app;
  const id = useSel((s) => s.ui.current);
  const info = useSel((s) => (s.ui.current ? s.bots.byId[s.ui.current] : undefined));
  const text = useSel((s) => (s.ui.current ? s.home.botViews[s.ui.current] : undefined));
  const status = useSel((s) => s.connection.status);
  const mode = useHomeMode();
  const changed = useSel((s) => (s.ui.current ? (s.home.botViewChanged[s.ui.current] ?? 0) : 0));
  const busy = !!info?.busy;
  const wasBusy = useRef(busy);

  // Asked for when it opens, when connected, when it changed, and after each turn.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `changed` is the cue to ask again
  useEffect(() => {
    if (id && status === "open") send({ type: "get_bot_view", bot: id });
  }, [id, status, changed, send]);
  // Back on screen (a phone woken, the app reopened): it may have changed meanwhile.
  useEffect(() => {
    if (!id || status !== "open") return;
    const again = () => {
      if (document.visibilityState === "visible") send({ type: "get_bot_view", bot: id });
    };
    document.addEventListener("visibilitychange", again);
    return () => document.removeEventListener("visibilitychange", again);
  }, [id, status, send]);
  useEffect(() => {
    if (wasBusy.current && !busy && id && status === "open") send({ type: "get_bot_view", bot: id });
    wasBusy.current = busy;
  }, [busy, id, status, send]);

  const page = useMemo(() => readPage(text), [text]);
  // The last page that read: a page half-written by the bot keeps showing it.
  const lastGood = useRef<{ id: string; page: NonNullable<typeof page> } | null>(null);
  if (page && id) lastGood.current = { id, page };
  const shown = page ?? (brokenPage(text) && lastGood.current?.id === id ? lastGood.current.page : null);

  if (!id || !info?.view) return null;
  const toChat = () => dispatch(local("ui/homeMode", { page: "view", mode: "chat" }));
  const settingsLabel = info.can_manage ? "Bot settings" : "Reports";
  const openSettings = () => dispatch(local("ui/open", { dialog: "botSettings" }));
  const ctx: Ctx = {
    say: (words) => {
      if (status !== "open" || !send({ type: "send", bot: id, text: words, files: [], ai_files: [], notes: [] })) {
        app.toast("Not connected yet: try again once you're back on.", true);
        return;
      }
      toChat();
    },
    tick: (item) => {
      if (!item.id) return;
      if (!send({ type: "edit_bot_view", bot: id, edit: { kind: "tick", item: item.id, done: !item.done } })) app.toast("Not connected yet.", true);
    },
    clear: (all) => {
      if (!send({ type: "edit_bot_view", bot: id, edit: { kind: "clear", all } })) app.toast("Not connected yet.", true);
    },
    attach: () => {
      if (!canAttach(app)) {
        app.toast(PHONE_FILES, true);
        return;
      }
      // The page alone (a phone): show the chat first.
      if (mode === "full") toChat();
      askAttachMenu();
    },
  };
  return (
    <main className="cal botpage" id="botPage" aria-label={`${info.name}: ${info.view}`}>
      <header className="cal-head">
        <IconButton className="menu cal-menu" label="Bots" onClick={() => dispatch(local("ui/side", { open: true }))}>
          <MenuIcon />
        </IconButton>
        {/* The bot's icon and name open its settings (or its reports), as in its chat. */}
        <button type="button" className="botpage-who" id="botPageWho" title={settingsLabel} aria-label={`${info.name}: ${settingsLabel}`} onClick={openSettings}>
          {/* biome-ignore lint/security/noDangerouslySetInnerHtml: oxbot's own SVG */}
          <span className="avatar botpage-avatar" style={vars({ tint: avatarColor(id) })} dangerouslySetInnerHTML={{ __html: avatarSvg(id, false) }} />
          <h1>{info.name}</h1>
        </button>
        <HomeMode where="view" view={info.view} />
      </header>
      <div className="cal-body botpage-body">
        {text === undefined ? (
          <p className="botpage-empty">Getting the {info.view.toLowerCase()}…</p>
        ) : text === null ? (
          <div className="botpage-empty">
            <p>
              No {info.view.toLowerCase()} yet. {info.name} makes it in the chat: tell it what you need, and it appears here.
            </p>
            <Button kind="primary" onClick={toChat}>
              Go to the chat
            </Button>
          </div>
        ) : shown ? (
          <PageView key={id} page={shown} ctx={ctx} />
        ) : brokenPage(text) ? (
          <p className="botpage-empty">
            {info.name} is updating the {info.view.toLowerCase()}…
          </p>
        ) : (
          <article className="botpage-doc md">
            <MdView text={text} />
          </article>
        )}
      </div>
    </main>
  );
}
