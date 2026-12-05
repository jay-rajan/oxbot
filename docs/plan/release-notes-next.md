# Next app release: notes so far

Collected as changes land, for the next phone app version (after 1.0.3).
Each item says whether it needs the new app or already reached every home.
When releasing: copy the "What's New" lines into App Store Connect and
Play (Play: 500 characters at most), then start a new list here.

## What's New (draft, paste as is)

- Websites you sign in to for your bots are remembered, even after the home has been idle. Settings → Websites shows each one as remembered.
- Administrators can sign the home out of a website, or all of them, from their phone in Settings → Websites.
- A simpler Settings: Plan & usage, Family, Bots, Activity and General.
- Activity shows just the websites your bots visited and their questions to the AI, with repeats grouped and what was masked, never which AI model.
- Bots browse faster: a quick helper clicks through websites for them.

## The changes behind it

### Browsing helper for every bot, Settings fold, Activity (browse-navigator, Dec 5, 2026)
- **Needs the new home image:** bots go to other pages through the
  browsing helper (c16f946); several steps and the helper run on every
  website, and "fine-grained control" is gone, covered by the terms
  instead (6c20b7d, 877575a); Activity keeps only websites and the AI,
  grouped, without models, for 14 days (5ec773c, a93b662; database
  step 40: one way, see the release plan).
- **Needs the new app:** the Settings fold (0bdfc8b) and the new
  Activity screen. A 1.0.3 app on a new home still works: its
  fine-grained checkbox does nothing, its Devices and oxbot chips show
  nothing, and AI rows say "asked the AI".
- Tried on the user's home with a test image and a test build on the
  Pixel (Dec 5): School Email Watch used the helper and found the
  Steelheads trip; Activity grouped 18 questions in one row.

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
