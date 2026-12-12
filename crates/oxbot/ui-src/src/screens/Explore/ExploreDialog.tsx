// Explore: ready-made bots from the home computer, by shelf. Tapping one
// shows what it does, what it uses and what it asks first; the person can
// change its name, then add it (made as New bot does; its instructions are
// oxbot's and never shown,
// shared with the family; its settings can change who sees it). One the
// family already has isn't marked (this is for adding); one whose copy has
// an update offers it.
import { type FormEvent, useEffect, useRef, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { BackIcon, Button, Dialog, DialogForm, DialogFrame, Field, IconButton, Input } from "../../components/ui";
import type { ReadyBot } from "../../net/protocol";
import { local } from "../../state/store";
import { PREMIUM_BOTS, premiumNote } from "../Chat/actions";
import { KINDS, kindClass, kindOfReady } from "../../state/groups";
import { CAPS } from "./catalog";
import "./explore.css";


export function ExploreDialog() {
  const { dispatch } = useApp();
  const open = useSel((s) => s.ui.dialog === "explore");
  const close = () => dispatch(local("ui/close", { dialog: "explore" }));
  return (
    <Dialog id="exploreDlg" open={open} onClose={close} labelledBy="exTitle">
      {open ? <Explore close={close} /> : null}
    </Dialog>
  );
}

function Explore({ close }: { close: () => void }) {
  const app = useApp();
  const { send, dispatch } = app;
  // Your own bot, from what you say it should do (as the sidebar's ＋):
  // Explore closes and New bot opens. The Family Planner says it's Pro.
  const createOwn = () => {
    if (aiOff) {
      premiumNote(app, PREMIUM_BOTS);
      return;
    }
    close();
    dispatch(local("ui/open", { dialog: "newBot" }));
  };
  const ready = useSel((s) => s.home.readyBots);
  // Before any early return: hooks run the same every time.
  const aiOff = useSel((s) => !!s.home.profile?.ai_off);
  const [open, setOpen] = useState<ReadyBot | null>(null);
  // A bot's details slide in from the right; Back slides the list in from the left.
  const [move, setMove] = useState<"push" | "pop" | null>(null);
  const show = (b: ReadyBot | null) => {
    setMove(b ? "push" : "pop");
    setOpen(b);
  };
  // Opened on one template (the home screen's "Get started"): its details
  // first, once the list is here; Back shows them all.
  const arg = useSel((s) => s.ui.dialogArg);
  const opened = useRef(false);
  // Opened from a section's + ("kind:Fun"): straight to that section.
  useEffect(() => {
    if (opened.current || !arg?.startsWith("kind:") || !ready) return;
    opened.current = true;
    const kind = arg.slice(5);
    requestAnimationFrame(() => document.querySelector(`#exploreFrame [data-kind="${CSS.escape(kind)}"]`)?.scrollIntoView({ block: "start" }));
  }, [arg, ready]);
  useEffect(() => {
    if (opened.current || !arg || !ready) return;
    const t = ready.find((b) => b.key === arg);
    if (!t) return;
    opened.current = true;
    setOpen(t);
  }, [arg, ready]);
  const status = useSel((s) => s.connection.status);
  // A home computer too old to know Explore never answers: say so.
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    if (status !== "open") return;
    send({ type: "list_ready_bots" });
    const t = setTimeout(() => setSlow(true), 8000);
    return () => clearTimeout(t);
  }, [send, status]);

  if (open) {
    return (
      <Details
        bot={open}
        back={() => show(null)}
        close={close}
        onAdded={() => {
          show(null);
          // The home answers with it among the added.
          send({ type: "list_ready_bots" });
          // Straight to the new bot: Explore closes, and the bot opens as
          // soon as the home has made it (Sidebar, `created`).
          close();
        }}
      />
    );
  }

  // Ready-made bots in sections by kind, as the home screen groups bots.
  const sections = KINDS.map((k) => [k, (ready ?? []).filter((b) => kindOfReady(b.kind) === k)] as const).filter(([, bots]) => bots.length > 0);
  return (
    <DialogFrame id="exploreFrame" title="Bot templates" titleId="exTitle" onClose={close} closeId="exClose" className="explore" bodyClassName={move === "pop" ? "explore-body pop" : "explore-body"}>
      <p className="explore-lead">
        {aiOff
          ? "Templates for the family's bots. Those marked “Works without AI” keep a page you fill in yourself; the others come with Pro."
          : "Templates for the family's bots. Open one to see what it does, make it yours, and add it."}{" "}
        <button type="button" className="explore-own-link" id="exploreOwnTop" onClick={createOwn}>
          Or create your own ＋
        </button>
      </p>
      {ready === null ? (
        <p className="explore-lead">{slow ? "The home computer needs oxbot's latest update to show ready-made bots." : "Getting the bots…"}</p>
      ) : null}
      {sections.map(([kind, bots]) => (
      <section key={kind} className={`explore-section ${kindClass(kind)}`} aria-label={kind} data-kind={kind}>
      <h3 className="explore-section-title">{kind}</h3>
      <ul className="explore-grid">
        {bots.map((b) => {
          // What's already added isn't shown here: this is for adding.
          const update = (b.added ?? []).some((a) => a.update);
          return (
            <li key={b.key}>
              <button type="button" className="explore-card" data-bot={b.key} onClick={() => show(b)}>
                <b className="explore-name">{b.name}</b>
                <span className="explore-blurb">{b.blurb}</span>
                {b.view ? <span className="explore-has">{b.view} page</span> : null}
                {aiOff ? <span className={b.manual ? "explore-free" : "explore-premium"}>{b.manual ? "Works without AI" : "Needs Pro"}</span> : null}
                {update ? <span className="explore-update">Update available</span> : null}
                <span className="explore-go">See more ›</span>
              </button>
            </li>
          );
        })}
      </ul>
      </section>
      ))}
      {ready !== null ? (
      <section className="explore-section" aria-label="Your own">
      <h3 className="explore-section-title">Your own</h3>
      <ul className="explore-grid">
          <li>
            <button type="button" className="explore-card explore-own" id="exploreOwn" onClick={createOwn}>
              <span className="explore-plus" aria-hidden="true">
                ＋
              </span>
              <b className="explore-name">Create your own</b>
              <span className="explore-blurb">Say what it should do, in your own words: oxbot makes the bot.</span>
              <span className="explore-go">{aiOff ? "Needs Pro" : "Start ›"}</span>
            </button>
          </li>
      </ul>
      </section>
      ) : null}
    </DialogFrame>
  );
}

function Details({ bot, back, close, onAdded }: { bot: ReadyBot; back: () => void; close: () => void; onAdded: () => void }) {
  const { send, toast, dispatch } = useApp();
  // An older home sends no list.
  const added = bot.added ?? [];
  const openBot = (id: string) => {
    dispatch(local("ui/select", { bot: id }));
    close();
  };
  const aiOff = useSel((s) => !!s.home.profile?.ai_off);
  const locked = aiOff && !bot.manual;
  const [name, setName] = useState(bot.name);
  const add = (ev: FormEvent) => {
    ev.preventDefault();
    if (locked) {
      toast(`${bot.name} works by chatting with AI, which comes with Pro.`);
      return;
    }
    const n = name.trim() || bot.name;
    // It knows its job already (oxbot's, never shown); its own
    // instructions start empty, for the family to add to in Bot settings.
    send({ type: "create_bot", name: n, instructions: "", private: false, engine: null, models: [], view: bot.view, ready: bot.key });
    toast(`${n} is in your bots.`);
    onAdded();
  };
  return (
    <DialogForm
      id="exploreBot"
      className="explore"
      bodyClassName="explore-body push"
      titleId="exTitle"
      title={
        <>
          <IconButton label="Back to Bot templates" id="exBack" className="set-back" onClick={back}>
            <BackIcon />
          </IconButton>
          {bot.name}
        </>
      }
      onClose={close}
      closeId="exClose"
      onSubmit={add}
      footer={
        <>
          <Button kind="secondary" onClick={back}>
            Back
          </Button>
          <Button kind="primary" type="submit" id="exAdd" disabled={locked}>
            {locked ? "Needs Pro" : "Add to my bots"}
          </Button>
        </>
      }
    >
      <p className="explore-lead">{bot.blurb}</p>
      {locked ? (
        <p className="explore-note" id="exLocked">
          {bot.view
            ? `${bot.name} writes its ${bot.view} page itself, with AI: it comes with Pro.`
            : `${bot.name} works by chatting, with AI: it comes with Pro.`}
        </p>
      ) : aiOff ? (
        <p className="explore-note">Works without AI: you fill in its {bot.view ?? "page"} yourself, and it syncs to everyone in the family.</p>
      ) : null}
      {added.some((a) => a.update) ? (
        <section className="explore-part explore-added" id="exAdded">
          <h3>Update available</h3>
          <ul className="explore-added-list">
            {added.filter((a) => a.update).map((a) => (
              <li key={a.bot}>
                <b>{a.name}</b>
                {a.update ? <span className="explore-update">Update available</span> : null}
                <span className="explore-added-actions">
                  {a.update ? (
                    <Button
                      size="sm"
                      onClick={() => {
                        send({ type: "update_ready_bot", bot: a.bot });
                        toast(`${a.name} is up to date.`);
                      }}
                    >
                      Update
                    </Button>
                  ) : null}
                  <Button size="sm" kind="primary" onClick={() => openBot(a.bot)}>
                    Open
                  </Button>
                </span>
              </li>
            ))}
          </ul>
          {added.some((a) => a.update) ? <p className="explore-note">Update brings it this bot's latest know-how and page. Its name, notes and chat stay; any instructions you wrote are kept in its folder.</p> : null}
        </section>
      ) : null}
      <Field label="Name">
        <Input id="exName" value={name} onChange={(e) => setName(e.target.value)} autoComplete="off" />
      </Field>
      <section className="explore-part">
        <h3>What it does</h3>
        <ul className="explore-list">
          {bot.does.map((d) => (
            <li key={d}>
              <Bold text={d} />
            </li>
          ))}
        </ul>
      </section>
      <section className="explore-part">
        <h3>What it uses</h3>
        <ul className="explore-uses">
          {bot.uses.map((u) => (
            <li key={u}>
              <b>{CAPS[u]?.label ?? u}</b>
              <span>{CAPS[u]?.about ?? ""}</span>
            </li>
          ))}
        </ul>
      </section>
      {bot.view ? (
        <section className="explore-part">
          <h3>Its {bot.view} page</h3>
          <p className="explore-page">
            Besides chatting, it keeps a <b>{bot.view}</b> page you can switch to, like the Calendar's: switch between <b>{bot.view}</b> and <b>Chat</b> at the top.
          </p>
        </section>
      ) : null}
      <section className="explore-part">
        <h3>It asks first</h3>
        <ul className="explore-list">
          {bot.asks.map((d) => (
            <li key={d}>
              <Bold text={d} />
            </li>
          ))}
        </ul>
      </section>
      <p className="explore-note" id="exYours">
        Once it's added, tell it anything it should know as you chat, or add your own instructions in its Bot settings.
      </p>
    </DialogForm>
  );
}

/** A template's line with its **bold** words bold (the catalog's files are
 *  Markdown), never showing the asterisks. */
function Bold({ text }: { text: string }) {
  return (
    <>
      {text.split(/(\*\*[^*]+\*\*)/).map((part, i) =>
        part.startsWith("**") && part.endsWith("**") && part.length > 4 ? (
          // biome-ignore lint/suspicious/noArrayIndexKey: parts in order
          <b key={i}>{part.slice(2, -2)}</b>
        ) : (
          part
        ),
      )}
    </>
  );
}
