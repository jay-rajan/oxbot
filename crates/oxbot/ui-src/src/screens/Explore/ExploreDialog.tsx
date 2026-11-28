// Explore: ready-made bots from the home computer, by shelf. Tapping one
// shows what it does, what it uses and what it asks first; the person can
// change its name and instructions, then add it (made as New bot does,
// shared with the family; its settings can change who sees it).
import { type FormEvent, useEffect, useMemo, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { BackIcon, Button, Dialog, DialogForm, DialogFrame, Field, IconButton, Input, TextArea } from "../../components/ui";
import type { ReadyBot } from "../../net/protocol";
import { local } from "../../state/store";
import { added, CAPS, KINDS } from "./catalog";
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
  const { send } = useApp();
  const ready = useSel((s) => s.home.readyBots);
  // The bots as the store keeps them (one object, so no endless redraws),
  // then their names.
  const byId = useSel((s) => s.bots.byId);
  const names = useMemo(() => Object.values(byId).map((b) => b.name), [byId]);
  const [shelf, setShelf] = useState<Shelf>("All");
  const [just, setJust] = useState<string[]>([]);
  const [open, setOpen] = useState<ReadyBot | null>(null);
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
        back={() => setOpen(null)}
        close={close}
        onAdded={(name) => {
          setJust((j) => [...j, open.name, name]);
          setOpen(null);
        }}
      />
    );
  }

  const shown = (ready ?? []).filter((b) => shelf === "All" || b.kind === shelf);
  return (
    <DialogFrame id="exploreFrame" title="Explore bots" titleId="exTitle" onClose={close} closeId="exClose" className="explore" bodyClassName="explore-body">
      <p className="explore-lead">Ready-made bots for the family. Open one to see what it does, make it yours, and add it.</p>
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
          const have = added(b.name, names) || just.includes(b.name);
          return (
            <li key={b.key}>
              <button type="button" className="explore-card" data-bot={b.key} onClick={() => setOpen(b)}>
                <span className="explore-kind">{b.kind}</span>
                <b className="explore-name">{b.name}</b>
                <span className="explore-blurb">{b.blurb}</span>
                {b.view ? <span className="explore-has">Has a {b.view} page</span> : null}
                <span className={have ? "explore-go have" : "explore-go"}>{have ? "Added ✓" : "See more ›"}</span>
              </button>
            </li>
          );
        })}
      </ul>
    </DialogFrame>
  );
}

function Details({ bot, back, close, onAdded }: { bot: ReadyBot; back: () => void; close: () => void; onAdded: (name: string) => void }) {
  const { send, toast } = useApp();
  const [name, setName] = useState(bot.name);
  const [instructions, setInstructions] = useState(bot.instructions);
  const add = (ev: FormEvent) => {
    ev.preventDefault();
    const n = name.trim() || bot.name;
    send({ type: "create_bot", name: n, instructions: instructions.trim() || bot.instructions, private: false, engine: null, models: [], view: bot.view });
    toast(`${n} is in your bots.`);
    onAdded(n);
  };
  return (
    <DialogForm
      id="exploreBot"
      className="explore"
      bodyClassName="explore-body"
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
          <Button kind="primary" type="submit" id="exAdd">
            Add to my bots
          </Button>
        </>
      }
    >
      <p className="explore-lead">{bot.blurb}</p>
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
