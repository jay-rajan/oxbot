// Bot settings → Notes: the facts the bot saved with `remember`, which it
// gets with every request. Everyone who may open the bot reads them; those
// who manage it add, edit and remove them. A note saved after reading a web
// page says where from until someone edits it.
import { type KeyboardEvent, useState } from "react";
import { useApp } from "../../app/context";
import { Button, Hint, Input, List, ListRow, Note, Section } from "../../components/ui";
import type { BotNoteInfo } from "../../net/protocol";

const MAX_TEXT = 200;
const MAX_NOTES = 40;

export function BotNotes({ bot, notes, manage }: { bot: string; notes: BotNoteInfo[] | null; manage: boolean }) {
  const { send } = useApp();
  const [draft, setDraft] = useState("");
  const [editing, setEditing] = useState<{ id: number; text: string } | null>(null);
  const [armed, setArmed] = useState<number | null>(null);
  const list = notes ?? [];

  // Enter saves here, never the whole settings form around it.
  const onEnter = (ev: KeyboardEvent<HTMLInputElement>, go: () => void) => {
    if (ev.key !== "Enter") return;
    ev.preventDefault();
    go();
  };
  const add = () => {
    const text = draft.trim();
    if (!text) return;
    send({ type: "add_bot_note", bot, text });
    setDraft("");
  };
  const save = () => {
    if (!editing) return;
    const text = editing.text.trim();
    if (text) send({ type: "edit_bot_note", bot, id: editing.id, text });
    setEditing(null);
  };

  return (
    <Section className="notes-box" title="Notes" titleId="bdNotesTitle" hidden={!manage && !list.length}>
      <Hint>What the bot saved to remember. It gets these with every request.</Hint>
      <List id="bdNotes">
        {notes && !list.length ? (
          <li>
            <Note>None yet. The bot saves facts here as it learns them, and says so in the chat.</Note>
          </li>
        ) : null}
        {list.map((n) =>
          editing?.id === n.id ? (
            <ListRow
              className="note-row"
              key={n.id}
              title={
                <Input
                  id="bdNoteEdit"
                  aria-label="Note"
                  maxLength={MAX_TEXT}
                  value={editing.text}
                  autoFocus
                  onChange={(e) => setEditing({ id: n.id, text: e.target.value })}
                  onKeyDown={(e) => onEnter(e, save)}
                />
              }
              trail={
                <span className="btn-row">
                  <Button kind="quiet" size="sm" onClick={save}>
                    Save
                  </Button>
                  <Button kind="quiet" size="sm" onClick={() => setEditing(null)}>
                    Cancel
                  </Button>
                </span>
              }
            />
          ) : (
            <ListRow
              className="note-row"
              key={n.id}
              title={n.text}
              sub={noteSub(n)}
              trail={
                manage ? (
                  <span className="btn-row">
                    <Button kind="quiet" size="sm" onClick={() => setEditing({ id: n.id, text: n.text })}>
                      Edit
                    </Button>
                    <Button
                      kind="quiet"
                      size="sm"
                      onClick={() => {
                        if (armed !== n.id) {
                          setArmed(n.id);
                          return;
                        }
                        setArmed(null);
                        send({ type: "remove_bot_note", bot, id: n.id });
                      }}
                    >
                      {armed === n.id ? "Yes, remove" : "Remove"}
                    </Button>
                  </span>
                ) : null
              }
            />
          ),
        )}
      </List>
      {manage && list.length < MAX_NOTES ? (
        <div className="note-add">
          <Input
            id="bdNoteNew"
            aria-label="New note"
            placeholder="Add a note, e.g. Pickup is at the Erin Mills store"
            maxLength={MAX_TEXT}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => onEnter(e, add)}
          />
          <Button size="sm" id="bdNoteAdd" disabled={!draft.trim()} onClick={add}>
            Add
          </Button>
        </div>
      ) : null}
    </Section>
  );
}

/** When it was saved, and where it was learned if nobody checked it yet. */
export function noteSub(n: BotNoteInfo): string {
  const day = new Date(n.added_ms).toLocaleDateString([], { month: "short", day: "numeric" });
  return n.source ? `${day} · learned from ${n.source}, not checked` : day;
}
