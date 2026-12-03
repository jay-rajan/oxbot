// The round red + at the bottom right of a page (Calendar, Meal Plan,
// Groceries, Records; a bot's Log a meal): the one way to add something.
import { IconButton } from "./Button";
import { PlusIcon } from "./icons";

export function Fab({ id, label, onClick }: { id?: string; label: string; onClick: () => void }) {
  return (
    <div className="fab-spot">
      <IconButton className="fab" {...(id ? { id } : {})} label={label} title={label} onClick={onClick}>
        <PlusIcon />
      </IconButton>
    </div>
  );
}
