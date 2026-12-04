# Next app release: notes so far

Collected as changes land, for the next phone app version (after 1.0.3).
Each item says whether it needs the new app or already reached every home.
When releasing: copy the "What's New" lines into App Store Connect and
Play (Play: 500 characters at most), then start a new list here.

## What's New (draft, paste as is)

- Websites you sign in to for your bots are remembered, even after the home has been idle. Settings → Websites shows each one as remembered.
- Administrators can sign the home out of a website, or all of them, from their phone in Settings → Websites.

## The changes behind it

### Sign-ins are remembered (oxbot fd1b293, Dec 3, 2026)
- **Already on every home (no app needed):** session sign-ins (cookies
  without an expiry) are kept when the bots' browser stops and put back
  when it starts, so sites stop signing the home out. After a sign-in, the
  home tells the person it's remembered and where to sign out.
- **Needs the new app:** Settings → Websites shows "remembered" on each
  row and, for administrators on phones, **Sign out** per site and **Sign
  out of all sites** (before, only a home computer had them, and cloud
  homes have none). The chat line after signing in says it's remembered
  until signed out in Settings → Websites.
- Tried on the Pixel with a test build of the Oxbot Family app (Dec 3).

### Home-side fixes since 1.0.3 (already live, no app needed)
- Bots save to their own pages again: the page tools (log_add, list_add,
  plan_add, doc_add, page_set and the rest) were refused by the safety
  check, so a Calorie Tracker meal didn't save (oxbot 602367c).
