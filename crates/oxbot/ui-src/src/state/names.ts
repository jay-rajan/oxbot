// How the app names people: by first name ("Akhila", not "Akhila Madhu
// Kumar"), as the bots do. The whole name stays when two people in the home
// share a first name, so they can still be told apart.

/** A name's first word. */
export function firstWord(name: string): string {
  return name.trim().split(/\s+/)[0] ?? "";
}

/** `name` as the app shows it, given everyone's names in the home. A name
 *  that isn't one of them (a bot's, "Meal Plan") stays whole. */
export function shortName(name: string, everyone: readonly string[]): string {
  const first = firstWord(name);
  if (!first || first === name.trim() || !everyone.some((n) => n.trim() === name.trim())) return name.trim();
  const same = everyone.filter((n) => n.trim() !== name.trim() && firstWord(n).toLowerCase() === first.toLowerCase());
  return same.length ? name.trim() : first;
}
