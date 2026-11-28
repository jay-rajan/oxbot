// A bot's own page (a ready-made bot's Plan, To-do or Progress): what the
// bot keeps in view.md, shown beside its chat like a Home view, with the
// same switch (Split on a wide screen, the page or the chat). It's asked
// for when it opens and again whenever the bot finishes a turn.
import { useEffect, useRef } from "react";
import { useApp, useSel } from "../../app/context";
import { Button, IconButton, MenuIcon, vars } from "../../components/ui";
import { avatarColor, avatarSvg } from "../../components/brand";
import { local } from "../../state/store";
import { HomeMode } from "../Calendar/HomeMode";
import { MdView } from "../Chat/Log";
import "../Calendar/calendar.css";
import "./botpage.css";

export function BotPage() {
  const { send, dispatch } = useApp();
  const id = useSel((s) => s.ui.current);
  const info = useSel((s) => (s.ui.current ? s.bots.byId[s.ui.current] : undefined));
  const text = useSel((s) => (s.ui.current ? s.home.botViews[s.ui.current] : undefined));
  const status = useSel((s) => s.connection.status);
  const busy = !!info?.busy;
  const wasBusy = useRef(busy);

  // Asked for when it opens, when connected, and after each turn.
  useEffect(() => {
    if (id && status === "open") send({ type: "get_bot_view", bot: id });
  }, [id, status, send]);
  useEffect(() => {
    if (wasBusy.current && !busy && id && status === "open") send({ type: "get_bot_view", bot: id });
    wasBusy.current = busy;
  }, [busy, id, status, send]);

  if (!id || !info?.view) return null;
  const toChat = () => dispatch(local("ui/homeMode", { page: "view", mode: "chat" }));
  return (
    <main className="cal botpage" id="botPage" aria-label={`${info.name}: ${info.view}`}>
      <header className="cal-head">
        <IconButton className="menu cal-menu" label="Bots" onClick={() => dispatch(local("ui/side", { open: true }))}>
          <MenuIcon />
        </IconButton>
        {/* biome-ignore lint/security/noDangerouslySetInnerHtml: oxbot's own SVG */}
        <span className="avatar botpage-avatar" style={vars({ tint: avatarColor(id) })} dangerouslySetInnerHTML={{ __html: avatarSvg(id, false) }} />
        <h1>{info.name}</h1>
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
        ) : (
          <article className="botpage-doc md">
            <MdView text={text} />
          </article>
        )}
      </div>
    </main>
  );
}
