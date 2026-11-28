// Explore's words for what a ready-made bot uses, and whether the family
// has one already. The bots themselves come from the home computer
// (crates/oxbot-core/catalog), so the Mac and phones show the same list.

export const CAPS: Record<string, { label: string; about: string }> = {
  web: { label: "Browses the web", about: "Looks things up in the home computer's own browser." },
  photos: { label: "Reads photos", about: "Understands pictures and PDFs you send it." },
  schedule: { label: "Runs on a schedule", about: "Can do its job on its own, e.g. every week." },
  accounts: { label: "Uses your signed-in sites", about: "Reads sites you sign it in to (like email or Drive); asks you first." },
  files: { label: "Keeps notes", about: "Keeps what it learns in its own folder on the home computer." },
  calendar: { label: "Adds to the Calendar", about: "Puts dates it finds on the family Calendar." },
  groceries: { label: "Adds to Groceries", about: "Puts what's needed on the shared grocery list." },
  records: { label: "Files in Records", about: "Files documents in the family's Records." },
};

/** The shelves, in order (the same as the home computer's). */
export const KINDS = ["School", "Learning", "Home", "Health", "Fun", "Work"] as const;

/** Whether a bot named `name` is already in `names` (any case). */
export function added(name: string, names: readonly string[]): boolean {
  const n = name.trim().toLowerCase();
  return names.some((m) => m.trim().toLowerCase() === n);
}
