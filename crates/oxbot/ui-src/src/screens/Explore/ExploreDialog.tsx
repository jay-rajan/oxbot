// Explore: ready-made bots from the home computer, by shelf. Tapping one
// shows what it does, what it uses and what it asks first; the person can
// change its name and instructions, then add it (made as New bot does,
// shared with the family; its settings can change who sees it). One the
// family already has says what it's called now, opens it, offers the
// ready-made bot's update when it changed, and can be added again.
import { type FormEvent, useEffect, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { BackIcon, Button, Dialog, DialogForm, DialogFrame, Field, IconButton, Input, TextArea } from "../../components/ui";
import type { ReadyBot } from "../../net/protocol";
import { local } from "../../state/store";
import { PREMIUM_BOTS, premiumNote } from "../Chat/actions";
import { addedText, CAPS, KINDS } from "./catalog";
import "./explore.css";

type Shelf = "All" | (typeof KINDS)[number];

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
  // Explore closes and New bot opens. The Family Planner says it's Premium.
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
  const [shelf, setShelf] = useState<Shelf>("All");
  const [just, setJust] = useState<string[]>([]);
  const [open, setOpen] = useState<ReadyBot | null>(null);
  // A bot's details slide in from the right; Back slides the list in from the left.
  const [move, setMove] = useState<"push" | "pop" | null>(null);
  const show = (b: ReadyBot | null) => {
    setMove(b ? "push" : "pop");
    setOpen(b);
  };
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
          setJust((j) => [...j, open.key]);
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

  const shown = (ready ?? []).filter((b) => shelf === "All" || b.kind === shelf);
  return (
    <DialogFrame id="exploreFrame" title="Explore bots" titleId="exTitle" onClose={close} closeId="exClose" className="explore" bodyClassName={move === "pop" ? "explore-body pop" : "explore-body"}>
      <p className="explore-lead">
        {aiOff
          ? "Ready-made bots for the family. Those marked “Works without AI” keep a page you fill in yourself; the others come with Premium."
          : "Ready-made bots for the family. Open one to see what it does, make it yours, and add it."}{" "}
        <button type="button" className="explore-own-link" id="exploreOwnTop" onClick={createOwn}>
          Or create your own ＋
        </button>
      </p>
      <div className="explore-shelves" role="group" aria-label="Kind">
        {(["All", ...KINDS] as const).map((k) => (
          <button key={k} type="button" className="explore-shelf" aria-pressed={shelf === k} onClick={() => setShelf(k)}>
            {k}
          </button>
        ))}
      </div>
      {ready === null ? (
        <p className="explore-lead">{slow ? "The home computer needs oxbot's latest update to show ready-made bots." : "Getting the bots…"}</p>
      ) : null}
      <ul className="explore-grid">
        {shown.map((b) => {
          const added = b.added ?? [];
          const have = added.length > 0 || just.includes(b.key);
          const update = added.some((a) => a.update);
          return (
            <li key={b.key}>
              <button type="button" className="explore-card" data-bot={b.key} onClick={() => show(b)}>
                <span className="explore-kind">{b.kind}</span>
                <b className="explore-name">{b.name}</b>
                <span className="explore-blurb">{b.blurb}</span>
                {b.view ? <span className="explore-has">Has a {b.view} page</span> : null}
                {aiOff ? <span className={b.manual ? "explore-free" : "explore-premium"}>{b.manual ? "Works without AI" : "Needs Premium"}</span> : null}
                {update ? <span className="explore-update">Update available</span> : null}
                <span className={have ? "explore-go have" : "explore-go"}>{have ? `${addedText(added.map((a) => a.name)) || "Added"} ✓` : "See more ›"}</span>
              </button>
            </li>
          );
        })}
        {ready !== null ? (
          <li>
            <button type="button" className="explore-card explore-own" id="exploreOwn" onClick={createOwn}>
              <span className="explore-plus" aria-hidden="true">
                ＋
              </span>
              <b className="explore-name">Create your own</b>
              <span className="explore-blurb">Say what it should do, in your own words: oxbot makes the bot.</span>
              <span className="explore-go">{aiOff ? "Needs Premium" : "Start ›"}</span>
            </button>
          </li>
        ) : null}
      </ul>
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
  const [instructions, setInstructions] = useState(bot.instructions);
  const add = (ev: FormEvent) => {
    ev.preventDefault();
    if (locked) {
      toast(`${bot.name} works by chatting with AI, which comes with Premium.`);
      return;
    }
    const n = name.trim() || bot.name;
    send({ type: "create_bot", name: n, instructions: instructions.trim() || bot.instructions, private: false, engine: null, models: [], view: bot.view, ready: bot.key });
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
          <IconButton label="Back to Explore" id="exBack" className="set-back" onClick={back}>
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
            {locked ? "Needs Premium" : added.length ? "Add another" : "Add to my bots"}
          </Button>
        </>
      }
    >
      <p className="explore-lead">{bot.blurb}</p>
      {locked ? (
        <p className="explore-note" id="exLocked">
          {bot.view
            ? `${bot.name} writes its ${bot.view} page itself, with AI: it comes with Premium.`
            : `${bot.name} works by chatting, with AI: it comes with Premium.`}
        </p>
      ) : aiOff ? (
        <p className="explore-note">Works without AI: you fill in its {bot.view ?? "page"} yourself, and it syncs to everyone in the family.</p>
      ) : null}
      {added.length ? (
        <section className="explore-part explore-added" id="exAdded">
          <h3>Already added</h3>
          <ul className="explore-added-list">
            {added.map((a) => (
              <li key={a.bot}>
                <b>{a.name}</b>
                {a.update ? <span className="explore-update">Update available</span> : null}
                <span className="explore-added-actions">
                  {a.update ? (
                    <Button
                      size="sm"
                      onClick={() => {
                        send({ type: "update_ready_bot", bot: a.bot });
                        toast(`${a.name} has the new instructions.`);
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
          {added.some((a) => a.update) ? <p className="explore-note">Update gives it this bot's latest instructions and page. Its name stays; any changes you made to its instructions are replaced.</p> : null}
        </section>
      ) : null}
      <Field label="Name">
        <Input id="exName" value={name} onChange={(e) => setName(e.target.value)} autoComplete="off" />
      </Field>
      <section className="explore-part">
        <h3>What it does</h3>
        <ul className="explore-list">
          {bot.does.map((d) => (
            <li key={d}>{d}</li>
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
            <li key={d}>{d}</li>
          ))}
        </ul>
      </section>
      <details className="explore-part explore-instr">
        <summary>Instructions (you can change them)</summary>
        <TextArea id="exInstr" rows={12} value={instructions} onChange={(e) => setInstructions(e.target.value)} />
      </details>
    </DialogForm>
  );
}
