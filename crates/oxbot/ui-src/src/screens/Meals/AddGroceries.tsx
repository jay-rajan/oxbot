// Groceries' +: a full page to say what's needed, in any words ("milk, eggs,
// bread", "everything for tacos for 4"), or one tap on a common ask. On
// Premium the Groceries bot fills the list (quantities, aisles, what a meal
// needs), and the Meal Plan bot adds what the week's meals need; the
// Family Planner (no AI) adds each line or comma-separated item as written.
import { type FormEvent, useEffect, useRef, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { Button, Dialog, DialogForm, TextArea } from "../../components/ui";
import { guessAisle, splitItems } from "../../state/meals";

const GROCERIES_BOT = "home-groceries";
const MEALS_BOT = "home-meals";

/** One-tap asks: what to say, and which bot says it best. */
const QUICK: { id: string; label: string; sub: string; bot: string; text: string }[] = [
  {
    id: "groceriesForMeals",
    label: "What this week's meals need",
    sub: "From the Meal Plan, skipping what's on the list",
    bot: MEALS_BOT,
    text: "Add to Groceries everything this week's meals need that isn't on the list yet.",
  },
  {
    id: "groceriesStaples",
    label: "Our weekly staples",
    sub: "Milk, eggs, bread, fruit and the like",
    bot: GROCERIES_BOT,
    text: "Add our usual weekly staples for the family (milk, eggs, bread, fruit and the like) that aren't on the list yet.",
  },
  {
    id: "groceriesHousehold",
    label: "Household basics",
    sub: "Soap, paper towels, detergent…",
    bot: GROCERIES_BOT,
    text: "Add the household basics a family runs out of (dish soap, paper towels, toilet paper, laundry detergent) that aren't on the list yet.",
  },
];

export function AddGroceries({ open, onClose }: { open: boolean; onClose: () => void }) {
  return (
    <Dialog id="groceriesAdd" open={open} onClose={onClose} size="lg" className="dlg-page" labelledBy="groceriesAddTitle">
      {open ? <AddForm onClose={onClose} /> : null}
    </Dialog>
  );
}

function AddForm({ onClose }: { onClose: () => void }) {
  const app = useApp();
  const aiOff = useSel((s) => !!s.home.profile?.ai_off);
  const has = useSel((s) => s.bots.byId);
  const [text, setText] = useState("");
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const t = setTimeout(() => box.current?.focus());
    return () => clearTimeout(t);
  }, []);

  const ask = (bot: string, words: string) => {
    const to = has[bot] ? bot : GROCERIES_BOT;
    if (app.store.getState().connection.status !== "open" || !app.send({ type: "send", bot: to, text: words, files: [], ai_files: [], notes: [], thumbs: [] })) {
      app.toast("Not connected yet: try again once you're back on.", true);
      return;
    }
    app.toast(to === MEALS_BOT ? "The Meal Plan bot is adding them to the list…" : "The Groceries bot is adding them to the list…");
    onClose();
  };

  // Each line or comma-separated item as typed, no AI: the Family Planner's
  // way, and a quick one on Premium.
  const addPlain = () => {
    const items = splitItems(text);
    if (!items.length) return;
    for (const name of items) app.send({ type: "add_grocery", item: { name, qty: "", aisle: guessAisle(name) } });
    app.toast(items.length === 1 ? `Added ${items[0]}.` : `Added ${items.length} items.`);
    onClose();
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const t = text.trim();
    if (!t) return;
    if (aiOff) addPlain();
    else ask(GROCERIES_BOT, `Add to the list: ${t}`);
  };

  return (
    <DialogForm
      titleId="groceriesAddTitle"
      title="Add to Groceries"
      onClose={onClose}
      onSubmit={submit}
      footer={
        <>
          <Button kind="secondary" onClick={onClose}>
            Cancel
          </Button>
          <Button kind="primary" type="submit" id="groceriesAddGo" disabled={!text.trim()}>
            {aiOff ? "Add" : "Add to the list"}
          </Button>
        </>
      }
    >
      <TextArea
        id="groceriesAddText"
        ref={box}
        rows={4}
        value={text}
        maxLength={2000}
        aria-label="What do you need?"
        placeholder={aiOff ? "One item per line, or separate them with commas: milk, 2 dozen eggs, bread" : "What do you need? milk, eggs, bread… or “everything for tacos for 4”"}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) e.currentTarget.form?.requestSubmit();
        }}
      />
      {aiOff ? null : (
        <Button kind="quiet" size="sm" id="groceriesAddPlain" className="groceries-plain" disabled={!text.trim()} onClick={addPlain}>
          Just add as written
        </Button>
      )}
      {aiOff ? (
        <p className="add-lead">With Premium, the Groceries bot fills the list for you: quantities, aisles and everything a meal needs.</p>
      ) : (
        <>
          <p className="add-lead groceries-or">Or let the bots fill it:</p>
          <div className="add-choices">
            {QUICK.map((q) => (
              <button key={q.id} type="button" className="add-choice" id={q.id} onClick={() => ask(q.bot, q.text)}>
                <span className="add-choice-icon" aria-hidden="true">✦</span>
                <span>
                  <b>{q.label}</b>
                  <small>{q.sub}</small>
                </span>
              </button>
            ))}
          </div>
        </>
      )}
    </DialogForm>
  );
}
