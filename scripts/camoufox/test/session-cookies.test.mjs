import assert from "node:assert/strict";
import { mkdtemp, readFile, stat } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import {
  FILE,
  restoreSessionCookies,
  saveSessionCookies,
} from "../session-cookies.mjs";

// A browser context with just the cookie calls.
const context = (cookies = []) => ({
  jar: [...cookies],
  async cookies() {
    return this.jar.map((c) => ({ ...c }));
  },
  async addCookies(list) {
    for (const c of list) {
      if (c.name === "refused") throw new Error("Firefox said no");
      this.jar.push({ expires: -1, ...c });
    }
  },
});

const session = { name: "sid", value: "s3cret", domain: ".shop.example", path: "/", expires: -1, httpOnly: true, secure: true, sameSite: "Lax" };
const lasting = { name: "pref", value: "dark", domain: "shop.example", path: "/", expires: 2_000_000_000 };

test("a sign-in kept in a session cookie outlasts the browser", async () => {
  const profile = await mkdtemp(join(tmpdir(), "oxbot-profile-"));
  const before = context([session, lasting]);
  assert.equal(await saveSessionCookies(before, profile), 1);
  // Only the session cookie is kept (Firefox keeps the other itself), and
  // only its owner can read the file.
  const kept = JSON.parse(await readFile(join(profile, FILE), "utf8"));
  assert.deepEqual(kept.map((c) => c.name), ["sid"]);
  assert.equal((await stat(join(profile, FILE))).mode & 0o777, 0o600);

  // The next start: Firefox has its lasting cookie back, not the session one.
  const after = context([lasting]);
  assert.equal(await restoreSessionCookies(after, profile), 1);
  const sid = (await after.cookies()).find((c) => c.name === "sid");
  assert.equal(sid.value, "s3cret");
  assert.equal(sid.domain, ".shop.example");
});

test("a signed-out site stays signed out, and nothing kept is nothing restored", async () => {
  const profile = await mkdtemp(join(tmpdir(), "oxbot-profile-"));
  assert.equal(await restoreSessionCookies(context(), profile), 0);
  const ctx = context([session]);
  await saveSessionCookies(ctx, profile);
  ctx.jar = []; // signed out of the site
  await saveSessionCookies(ctx, profile);
  const next = context();
  assert.equal(await restoreSessionCookies(next, profile), 0);
  assert.equal((await next.cookies()).length, 0);
});

test("a cookie the browser won't take doesn't lose the others, and none is doubled", async () => {
  const profile = await mkdtemp(join(tmpdir(), "oxbot-profile-"));
  await saveSessionCookies(context([{ ...session, name: "refused" }, session]), profile);
  const next = context([session]);
  assert.equal(await restoreSessionCookies(next, profile), 0);
  assert.equal((await next.cookies()).filter((c) => c.name === "sid").length, 1);
  const fresh = context();
  assert.equal(await restoreSessionCookies(fresh, profile), 1);
});
