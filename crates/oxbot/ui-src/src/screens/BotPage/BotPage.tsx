// A bot's own page (a ready-made bot's Plan, To-do or Progress): what the
// bot keeps in view.md, shown beside its chat like a Home view, with the
// same switch (Split on a wide screen, the page or the chat). It's asked
// for when it opens, on (re)connecting, when the home says it changed (the
// bot rewrote it, or someone ticked an item on another device), when the
// app comes back to the screen, and whenever the bot finishes a turn.
import { type FormEvent, useEffect, useMemo, useRef, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { Button, IconButton, MenuIcon } from "../../components/ui";
import { avatarSvg } from "../../components/brand";
import { local } from "../../state/store";
import { HomeMode, useHomeMode } from "../Calendar/HomeMode";
import { askAttachMenu, canAttach, PHONE_FILES } from "../Chat/actions";
import { MdView } from "../Chat/Log";
import { type Ctx, PageView, type Where } from "./layouts";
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

  const aiOff = useSel((s) => !!s.home.profile?.ai_off);
  // Where the page is open (a day, an itinerary's day, a tab): where the bar adds.
  const [where, setWhere] = useState<Where>({});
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
    add: (title, at) => {
      const t = title.trim();
      if (!t) return;
      const edit = {
        kind: "add" as const,
        title: t,
        ...(at?.day ? { day: at.day } : {}),
        ...(at?.step !== undefined ? { step: at.step } : {}),
        ...(at?.tab !== undefined ? { tab: at.tab } : {}),
      };
      if (!send({ type: "edit_bot_view", bot: id, edit })) app.toast("Not connected yet.", true);
    },
    addStep: (label) => {
      if (!send({ type: "edit_bot_view", bot: id, edit: { kind: "add_step", label } })) app.toast("Not connected yet.", true);
    },
    remove: (item) => {
      if (!item.id) return;
      if (!send({ type: "edit_bot_view", bot: id, edit: { kind: "remove", item: item.id } })) app.toast("Not connected yet.", true);
    },
    removePage: (index) => {
      if (!send({ type: "edit_bot_view", bot: id, edit: { kind: "remove_page", index } })) app.toast("Not connected yet.", true);
    },
    pickWhere: setWhere,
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
          {/* The same icon as in its chat's header, so switching doesn't change it. */}
          <span className="avatar head-avatar" dangerouslySetInnerHTML={{ __html: avatarSvg(id, !!info.central) }} />
          <h1>{info.name}</h1>
        </button>
        <HomeMode where="view" view={info.view} />
      </header>
      <div className="cal-body botpage-body">
        {text === undefined ? (
          <p className="botpage-empty">Getting the {info.view.toLowerCase()}…</p>
        ) : text === null ? (
          <div className="botpage-empty">
            {aiOff ? (
              <p>Nothing on the {info.view.toLowerCase()} yet. Add the first item below.</p>
            ) : (
              <>
                <p>
                  No {info.view.toLowerCase()} yet. Ask {info.name} below and it makes it, or add items yourself.
                </p>
                <Button kind="primary" onClick={toChat}>
                  Go to the chat
                </Button>
              </>
            )}
          </div>
        ) : shown ? (
          <PageView key={id} page={shown} ctx={ctx} />
        ) : brokenPage(text) && busy ? (
          <p className="botpage-empty">
            {info.name} is updating the {info.view.toLowerCase()}…
          </p>
        ) : brokenPage(text) ? (
          // Not working on it, and it doesn't read (the home shows the last
          // good one when it has one): say so, and ask in one tap.
          <div className="botpage-empty" id="botPageBroken" role="alert">
            <p>The {info.view.toLowerCase()} page didn't save properly.</p>
            <Button kind="primary" onClick={() => ctx.say(`Please fix the ${(info.view ?? "").toLowerCase()} page.`)}>
              Ask {info.name} to fix it
            </Button>
          </div>
        ) : (
          <article className="botpage-doc md">
            <MdView text={text} />
          </article>
        )}
      </div>
      <PageBar
        botName={info.name}
        view={info.view}
        aiOff={aiOff}
        layout={shown?.layout ?? null}
        where={where}
        ask={ctx.say}
        add={ctx.add}
        toast={app.toast}
      />
    </main>
  );
}

/** Where something added by hand from a page's bar goes: the open day,
 *  itinerary day or tab; a plan or calendar with none open: today. */
export function barPlace(layout: string | null, where: Where, today: string): Where {
  if (layout === "plan" || layout === "calendar") return { day: where.day ?? today, label: where.label ?? "today" };
  return where;
}

/** What the bar says when adding by hand. */
export function barLabel(layout: string | null, at: Where, view: string): string {
  if (layout === "reader") return "Write a page…";
  return at.label ? `Add to ${at.label}…` : `Add to ${view}…`;
}

const ymdToday = () => {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};

/** The one bar at the foot of a bot's page: with AI, ask the bot (its
 *  chat opens) or add by hand; on the Family Planner, add by hand, and the
 *  ask button says asking comes with Premium. */
function PageBar(props: {
  botName: string;
  view: string;
  aiOff: boolean;
  layout: string | null;
  where: Where;
  ask: (text: string) => void;
  add: (title: string, where?: Where) => void;
  toast: (text: string, error?: boolean) => void;
}) {
  const { botName, view, aiOff, layout, where, ask, add, toast } = props;
  const at = barPlace(layout, where, ymdToday());
  const [asking, setAsking] = useState(!aiOff);
  const [draft, setDraft] = useState("");
  const askNow = asking && !aiOff;
  // The plan's AI went away (or came): follow it.
  useEffect(() => setAsking(!aiOff), [aiOff]);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const t = draft.trim();
    if (!t) return;
    if (askNow) ask(t);
    else add(t, at);
    setDraft("");
  };
  const toggle = () => {
    if (aiOff) {
      toast(`Asking ${botName} comes with Premium. Your ${view.toLowerCase()} works without it: add and tick things here.`);
      return;
    }
    setAsking(!asking);
  };
  const label = askNow ? `Ask ${botName}…` : barLabel(layout, at, view);
  return (
    <form className="page-bar" id="pageBar" onSubmit={submit}>
      {aiOff ? null : (
      <button
        type="button"
        className={`page-bar-ask${askNow ? " on" : ""}${aiOff ? " locked" : ""}`}
        aria-pressed={askNow}
        aria-label={aiOff ? `Ask ${botName} (comes with Premium)` : askNow ? "Asking: switch to adding by hand" : `Adding by hand: switch to asking ${botName}`}
        onClick={toggle}
      >
        ✦
      </button>
      )}
      <input id="pageBarText" value={draft} onChange={(e) => setDraft(e.target.value)} placeholder={label} aria-label={label} autoComplete="off" />
      <button type="submit" className="page-bar-go" aria-label={askNow ? `Send to ${botName}` : `Add to ${view}`} disabled={!draft.trim()}>
        {askNow ? "↑" : "＋"}
      </button>
    </form>
  );
}
