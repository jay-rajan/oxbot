// The grocery list by aisle: a tap ticks an item off (it stays, crossed
// out, until "Clear got"); × takes it off. The + adds (AddGroceries).
import { useApp, useSel } from "../../app/context";
import { Button } from "../../components/ui";
import type { GroceryInfo } from "../../net/protocol";
import { byAisle } from "../../state/meals";

export function Groceries() {
  const { send } = useApp();
  const items = useSel((s) => s.meals.groceries);
  const loaded = useSel((s) => s.meals.loaded);
  const { aisles, got } = byAisle(items);

  return (
    <div className="groceries">
      {!loaded ? null : !items.length ? (
        <p className="cal-empty">Nothing on the list. Tap + to add things, or let the bots fill it from this week's meals.</p>
      ) : (
        <>
          {got.length ? (
            <div className="grocery-got">
              <span>{got.length} got</span>
              <Button kind="quiet" size="sm" id="groceryClear" onClick={() => send({ type: "clear_groceries" })}>
                Clear got
              </Button>
            </div>
          ) : null}
          {aisles.map(([a, list]) => (
            <section key={a} className="grocery-aisle" aria-label={a}>
              <h3>{a}</h3>
              <ul>{list.map((g) => <Item key={g.id} g={g} />)}</ul>
            </section>
          ))}
        </>
      )}
      <div className="fab-room" />
    </div>
  );
}

function Item({ g }: { g: GroceryInfo }) {
  const { send } = useApp();
  return (
    <li className={`grocery${g.done ? " got" : ""}`}>
      <label>
        <input type="checkbox" checked={g.done} onChange={() => send({ type: "set_grocery", id: g.id, done: !g.done })} />
        <span className="grocery-name">{g.item.name}</span>
        {g.item.qty ? <span className="grocery-meta">{g.item.qty}</span> : null}
        {g.for_meal ? <span className="grocery-meta">for {g.for_meal}</span> : null}
      </label>
      <button type="button" className="grocery-x" aria-label={`Remove ${g.item.name}`} title="Take it off the list" onClick={() => send({ type: "remove_grocery", id: g.id })}>
        ×
      </button>
    </li>
  );
}
