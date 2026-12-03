// Attaching files in Records: each file with a title to give it (more
// details folded away). Save files them (and sends anything typed in the
// box). On Premium the bot reads each file and fills in what's left (its
// date, topic, tags, a summary); the Family Planner (no AI) files it with
// only what's typed here.
import { type FormEvent, useEffect, useRef, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { Button, Dialog, DialogForm, ErrorText } from "../../components/ui";
import type { NoteInput } from "../../net/protocol";
import type { Chip } from "../../state/chat";
import { topics as topicsOf } from "../../state/notes";
import { local } from "../../state/store";
import { removeChip, sendMessage, sizeText } from "../Chat/actions";
import { EMPTY_NOTE, NoteFields } from "./NoteFields";

const NO_CHIPS: Chip[] = [];

export function FileDialog({ bot }: { bot: string }) {
  const app = useApp();
  const chips = useSel((s) => s.chat.drafts[bot]) ?? NO_CHIPS;
  const notes = useSel((s) => s.notes.notes);
  const status = useSel((s) => s.connection.status);
  const [open, setOpen] = useState(false);
  const count = useRef(chips.length);
  const live = chips.filter((c) => c.state !== "error");

  // New files: ask about them (and get the topics in use).
  useEffect(() => {
    if (chips.length > count.current) {
      setOpen(true);
      if (status === "open") app.send({ type: "home_notes" });
    }
    // Stays open while any file is there, one that failed too: it says why
    // (the chat's box, where it'd show, may be off screen).
    if (!chips.length) setOpen(false);
    count.current = chips.length;
  }, [chips.length, status, app]);

  const cancel = () => {
    for (const c of chips) removeChip(app, bot, c.key);
    setOpen(false);
  };
  const save = (ev: FormEvent) => {
    ev.preventDefault();
    if (live.some((c) => c.state === "uploading")) return;
    sendMessage(app);
    setOpen(false);
  };
  const waiting = live.some((c) => c.state === "uploading");
  const topics = topicsOf(notes);

  return (
    <Dialog id="noteFileDialog" open={open && !!chips.length} onClose={() => setOpen(false)} size="lg" className="dlg-page" labelledBy="noteFileTitle">
      <DialogForm
        titleId="noteFileTitle"
        title={chips.length <= 1 ? "Keep in Records" : `Keep ${chips.length} files in Records`}
        onClose={() => setOpen(false)}
        onSubmit={save}
        className="note-file-form"
        footer={
          <>
            <Button kind="secondary" onClick={cancel}>
              Cancel
            </Button>
            <Button kind="primary" type="submit" id="noteFileSave" disabled={waiting || status !== "open" || !live.length}>
              {waiting ? "Uploading…" : status !== "open" ? "Waking the home…" : "Save"}
            </Button>
          </>
        }
      >
        {chips.map((c) =>
          c.state === "error" ? (
            <section className="note-file" aria-label={c.name} key={c.key}>
              <p className="note-file-name">
                <span>{c.name}</span>
              </p>
              <ErrorText>{c.error || "The file didn't upload."}</ErrorText>
              <Button kind="quiet" size="sm" onClick={() => removeChip(app, bot, c.key)}>
                Remove
              </Button>
            </section>
          ) : (
            <FileForm key={c.key} c={c} topics={topics} />
          ),
        )}
      </DialogForm>
    </Dialog>
  );
}

function FileForm({ c, topics }: { c: Chip; topics: readonly string[] }) {
  const app = useApp();
  // The Family Planner (no AI): nothing reads the file; what's typed here
  // is all it's filed by.
  const aiOff = useSel((s) => !!s.home.profile?.ai_off);
  const note = c.note ?? EMPTY_NOTE;
  const patch = (p: Partial<Chip>) => app.dispatch(local("chat/chip", { bot: c.bot, key: c.key, patch: p }));

  const stem = c.name.replace(/\.[^.]+$/, "").replace(/[_-]+/g, " ").trim();
  const progress = c.state === "uploading" ? (c.progress >= 1 ? "checking…" : `${Math.round(c.progress * 100)}%`) : sizeText(c.att?.size ?? c.size);
  return (
    <section className="note-file" aria-label={c.name}>
      <p className="note-file-name">
        {c.state === "uploading" ? <span className="spin" aria-hidden="true" /> : null}
        <span>{c.name}</span>
        <span className="note-file-size">{progress}</span>
      </p>
      <NoteFields
        note={note}
        onChange={(n: NoteInput) => patch({ note: n })}
        placeholder={stem || "Title"}
        dayHint={aiOff ? "Empty: today, the day it was uploaded." : "Empty: the date in the document, or today."}
        folded
        topics={topics}
        idPrefix={`note${c.key}`}
      />
    </section>
  );
}
