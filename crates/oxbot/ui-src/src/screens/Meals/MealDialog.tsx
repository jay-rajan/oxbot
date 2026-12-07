// A dish on the plan: its day, meal, name, notes and who it's for; or a new
// one, its day and meal picked where it was added. Remove takes it off.
import { type FormEvent, useEffect, useRef, useState } from "react";
import { useApp } from "../../app/context";
import { Button, Dialog, DialogForm, Field, Input, Select, TextArea } from "../../components/ui";
import type { MealInfo, MealInput } from "../../net/protocol";
import { chatRecipe, recipeLink, SLOTS, splitChatRecipe } from "../../state/meals";
import { PHONE } from "../Calendar/HomeMode";
import { openChatAt } from "../Chat/actions";
import { longDay } from "../Calendar/CalendarView";

export interface MealDraft {
  day: string;
  slot: string;
  /** The dish being changed; none for a new one. */
  meal?: MealInfo;
}

export const SLOT_NAME: Record<string, string> = { breakfast: "Breakfast", lunch: "Lunch", dinner: "Dinner" };

export function MealDialog({ draft, onClose }: { draft: MealDraft | null; onClose: () => void }) {
  return (
    <Dialog id="mealDialog" open={!!draft} onClose={onClose} size={draft?.meal ? "md" : "lg"} className={draft && !draft.meal ? "dlg-page" : ""} labelledBy="mealTitle">
      {draft ? <MealForm draft={draft} onClose={onClose} /> : null}
    </Dialog>
  );
}

function MealForm({ draft, onClose }: { draft: MealDraft; onClose: () => void }) {
  const app = useApp();
  const { send } = app;
  const m = draft.meal?.meal;
  // A recipe in a bot's chat shows as Recipe, above the notes (it's kept
  // as the notes' first line).
  const kept = splitChatRecipe(m?.notes);
  const [chatLine, setChatLine] = useState<string | null>(kept.line);
  const [title, setTitle] = useState(m?.title ?? "");
  const [day, setDay] = useState(m?.day ?? draft.day);
  const [slot, setSlot] = useState(m?.slot ?? draft.slot);
  const [notes, setNotes] = useState(kept.rest);
  // Who it's for isn't asked here any more: a dish keeps what it had.
  const who = m?.people ?? [];
  const [error, setError] = useState("");
  const nameRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (draft.meal) return;
    const t = setTimeout(() => nameRef.current?.focus());
    return () => clearTimeout(t);
  }, [draft.meal]);

  const submit = (ev: FormEvent) => {
    ev.preventDefault();
    if (!title.trim()) return setError("What's the dish?");
    const meal: MealInput = { day, slot, title: title.trim(), notes: [chatLine, notes.trim()].filter(Boolean).join("\n"), people: who };
    send(draft.meal ? { type: "change_meal", id: draft.meal.id, meal } : { type: "add_meal", meal });
    onClose();
  };

  return (
    <DialogForm
      titleId="mealTitle"
      title={draft.meal ? "Meal" : `${SLOT_NAME[slot] ?? "Meal"} · ${longDay(day || draft.day, { weekday: "short", month: "short", day: "numeric" })}`}
      onClose={onClose}
      onSubmit={submit}
      className="event-form"
      footer={
        <>
          {draft.meal ? (
            <Button
              kind="danger"
              className="event-delete"
              id="mealRemove"
              onClick={() => {
                if (draft.meal) send({ type: "remove_meal", id: draft.meal.id });
                onClose();
              }}
            >
              Remove
            </Button>
          ) : null}
          <Button kind="secondary" onClick={onClose}>
            Cancel
          </Button>
          <Button kind="primary" type="submit" id="mealSave">
            Save
          </Button>
        </>
      }
    >
      <Field label="Dish" error={error || undefined}>
        <Input
          id="mealName"
          ref={nameRef}
          value={title}
          maxLength={200}
          placeholder="Chicken tacos"
          onChange={(x) => {
            setTitle(x.target.value);
            setError("");
          }}
        />
      </Field>
      <div className="event-when">
        <Field label="Day">
          <Input type="date" value={day} onChange={(x) => setDay(x.target.value)} required />
        </Field>
        <Field label="Meal">
          <Select value={slot} onChange={(x) => setSlot(x.target.value)}>
            {SLOTS.map((s) => (
              <option key={s} value={s}>
                {SLOT_NAME[s]}
              </option>
            ))}
          </Select>
        </Field>
      </div>
      {chatLine || recipeLink(notes) ? (
        <div className="field meal-recipe-row">
          <span className="field-name">Recipe</span>
          {chatLine ? (
            <div className="meal-recipe-line">
              <Button
                kind="secondary"
                size="sm"
                onClick={() => {
                  const at = chatRecipe(chatLine);
                  if (!at) return;
                  onClose();
                  openChatAt(app, at.bot, at.seq, !!globalThis.matchMedia?.(PHONE).matches);
                }}
              >
                Open in the chat
              </Button>
              <Button kind="quiet" size="sm" onClick={() => setChatLine(null)}>
                Remove link
              </Button>
            </div>
          ) : (
            <a className="meal-recipe open" href={recipeLink(notes) ?? undefined} target="_blank" rel="noreferrer">
              Open the recipe ↗
            </a>
          )}
        </div>
      ) : null}
      <Field label="Notes" hint={draft.meal?.made_by ? `Planned by ${draft.meal.made_by}` : "A recipe link, what to prep, who's cooking."}>
        {/* A written-out recipe shows whole (up to 14 lines before it scrolls). */}
        <TextArea value={notes} rows={Math.min(14, Math.max(3, notes.split("\n").length + 1))} maxLength={8000} onChange={(x) => setNotes(x.target.value)} />
      </Field>
    </DialogForm>
  );
}
