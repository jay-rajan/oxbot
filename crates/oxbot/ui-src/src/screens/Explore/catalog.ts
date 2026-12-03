// Explore's words for what a ready-made bot uses, and what the family
// already added from it. The bots come from the home, which downloads them
// from the jay-rajan/oxbot-bots repo, so the Mac and phones show the same list.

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
/** "Added as Divit's Planner", "Added as A and B", "Added as A, B and 2 more"; "" if none. */
export function addedText(names: readonly string[]): string {
  if (!names.length) return "";
  if (names.length === 1) return `Added as ${names[0]}`;
  if (names.length === 2) return `Added as ${names[0]} and ${names[1]}`;
  return `Added as ${names[0]}, ${names[1]} and ${names.length - 2} more`;
}
