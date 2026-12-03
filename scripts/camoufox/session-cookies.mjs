// Sign-ins that last: many sites keep a sign-in in session cookies (no
// expiry), which Firefox drops when it closes, and oxbot closes the bots'
// browser whenever it's idle. So the session cookies are kept in the
// profile (owner-only, next to Firefox's own cookies.sqlite) when the
// browser stops, every few minutes while it runs, and after a sign-out,
// and put back when it starts. Signing out of a site in Settings clears
// them like any other cookie.
import { readFile, rename, writeFile } from "node:fs/promises";
import { resolve } from "node:path";

export const FILE = "oxbot-session-cookies.json";

const isSession = (c) => !(typeof c.expires === "number" && c.expires > 0);

/** The context's session cookies, written over the profile's file. */
export async function saveSessionCookies(context, profile) {
  const cookies = (await context.cookies()).filter(isSession).map((c) => {
    const keep = { ...c };
    delete keep.expires;
    delete keep.partitionKey;
    return keep;
  });
  const path = resolve(profile, FILE);
  const tmp = `${path}.tmp`;
  await writeFile(tmp, JSON.stringify(cookies), { mode: 0o600 });
  await rename(tmp, path);
  return cookies.length;
}

/** Puts back the session cookies kept from the last run (none: 0). A cookie
 *  the browser already holds again isn't replaced. */
export async function restoreSessionCookies(context, profile) {
  let kept;
  try {
    kept = JSON.parse(await readFile(resolve(profile, FILE), "utf8"));
  } catch {
    return 0;
  }
  if (!Array.isArray(kept) || kept.length === 0) return 0;
  const key = (c) => `${c.name}\u0000${c.domain}\u0000${c.path ?? "/"}`;
  const have = new Set((await context.cookies()).map(key));
  const missing = kept.filter(
    (c) => c && typeof c.name === "string" && typeof c.domain === "string" && !have.has(key(c)),
  );
  let added = 0;
  // One at a time: a cookie Firefox won't take mustn't lose the rest.
  for (const c of missing) {
    try {
      await context.addCookies([c]);
      added++;
    } catch {}
  }
  return added;
}
