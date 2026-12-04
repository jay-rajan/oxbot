// Settings → Memory: the family's memory (every bot gets it with every
// request; bots add to it too), then what bots remember about each person,
// as lists to add to and take from. Bots get the asker's list with each
// task, never their name. Administrators see everyone's list and change the
// family's; anyone else sees the family's and their own.
import { type FormEvent, useEffect, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { Button, CloseIcon, IconButton, Input, Section, vars } from "../../components/ui";

export function MemoryTab({ hidden }: { hidden: boolean }) {
  const settings = useSel((s) => s.connection.settings);
  const people = useSel((s) => s.home.people);
  const admin = !!settings?.admin;
  const you = settings?.you;
  const shown = admin ? people : people.filter((p) => p.name === you);
  return (
    <div id="setMemory" className="settings-pane" role="tabpanel" hidden={hidden}>
      {hidden ? null : (
        <Section className="memory-section" title="Whole family">
          <p className="note-text">Every bot knows these, like "Arjun is allergic to peanuts" or "We shop at Costco". Bots add to it when you tell them something every bot should know.</p>
          <FamilyList admin={admin} />
        </Section>
      )}
      <p className="note-text">Things bots should keep in mind when someone asks them for help, like "Vegetarian" or "Speaks Malayalam". Bots see the list of whoever is asking, never their name.</p>
      {hidden ? null : shown.map((p) => (
        <Section
          key={p.name}
          className="memory-section"
          title={
            <span className="memory-who">
              <span className="person-dot maker-dot" style={vars({ person: p.color })} />
              {p.name === you ? `${p.name} (you)` : p.name}
            </span>
          }
        >
          <MemoryList person={p.name} />
        </Section>
      ))}
      {!hidden && !shown.length ? <p className="field-hint">Add people in People first.</p> : null}
    </div>
  );
}

function MemoryList({ person }: { person: string }) {
  const { send } = useApp();
  const items = useSel((s) => s.home.memory[person]);
  const [text, setText] = useState("");
  useEffect(() => {
    send({ type: "get_memory", person });
  }, [person, send]);
  const add = (ev: FormEvent) => {
    ev.preventDefault();
    const t = text.trim();
    if (!t) return;
    send({ type: "add_memory", person, text: t });
    setText("");
  };
  return (
    <div className="memory" data-person={person}>
      {items?.length ? (
        <ul className="memory-list">
          {items.map((m) => (
            <li key={m.id}>
              <span>{m.text}</span>
              <IconButton label={`Forget: ${m.text}`} className="memory-x" onClick={() => send({ type: "remove_memory", person, id: m.id })}>
                <CloseIcon />
              </IconButton>
            </li>
          ))}
        </ul>
      ) : items ? (
        <p className="field-hint">Nothing yet.</p>
      ) : null}
      <form className="add-site" onSubmit={add}>
        <Input value={text} onChange={(e) => setText(e.target.value)} placeholder={`Something to remember about ${person}`} aria-label={`Something bots should remember about ${person}`} autoComplete="off" maxLength={200} />
        <Button type="submit" disabled={!text.trim()}>
          Add
        </Button>
      </form>
    </div>
  );
}

function FamilyList({ admin }: { admin: boolean }) {
  const { send } = useApp();
  const items = useSel((s) => s.home.familyMemory);
  const [text, setText] = useState("");
  useEffect(() => {
    send({ type: "get_family_memory" });
  }, [send]);
  const add = (ev: FormEvent) => {
    ev.preventDefault();
    const t = text.trim();
    if (!t) return;
    send({ type: "add_family_fact", text: t });
    setText("");
  };
  return (
    <div className="memory" data-person="family">
      {items?.length ? (
        <ul className="memory-list">
          {items.map((m) => (
            <li key={m.id}>
              <span>
                {m.text}
                {m.from ? <span className="field-hint"> · from {m.from}</span> : null}
              </span>
              {admin ? (
                <IconButton label={`Forget: ${m.text}`} className="memory-x" onClick={() => send({ type: "remove_family_fact", id: m.id })}>
                  <CloseIcon />
                </IconButton>
              ) : null}
            </li>
          ))}
        </ul>
      ) : items ? (
        <p className="field-hint">Nothing yet.</p>
      ) : null}
      {admin ? (
        <form className="add-site" onSubmit={add}>
          <Input value={text} onChange={(e) => setText(e.target.value)} placeholder="Something every bot should know" aria-label="Something every bot should know" autoComplete="off" maxLength={200} />
          <Button type="submit" disabled={!text.trim()}>
            Add
          </Button>
        </form>
      ) : null}
    </div>
  );
}
