# AGENTS.md

Read this before changing oxbot. It covers how changes reach families once the
apps are in the App Store and Google Play. Getting this wrong strands families
on broken or untruthful apps that can't be fixed quickly.

## The apps are released: every change is either a store release or not

The phone apps (iPhone, Android: "Oxbot Family") carry their **own copy of the
screens** (`crates/oxbot/ui-src`, bundled at build time). A change there
reaches families only through a store release, days later, and some phones
lag for weeks. Everything else ships without the stores.

| Change | Lives in | Needs a store release? | How it ships |
|---|---|---|---|
| Ready-made bots: catalog, instructions, pages | oxbot-cloud accounts (`catalog_bots`, edited in its admin); `oxbot-bots` keeps the format and two starters for a Mac | No | Homes read the catalog hourly and on waking |
| Home behavior: schedules, idle, sync, tools, pacing | The home (this repo's server crates, oxbot-cloud's home image) | No | New home image; homes move to it when they restart |
| Plans, prices, trials, AI allowance | oxbot-cloud accounts | No | Deploy accounts or change a setting |
| AI provider (OpenRouter → Vertex AI) | oxbot-cloud Router (and little in the home) | No | Deploy the Router |
| Screens, layouts, words in the app, Explore UI | `crates/oxbot/ui-src` (bundled) | **Yes** | Store release |
| Pairing, camera, notifications, sign-up, native code | `app/src-tauri` | **Yes** | Store release |
| Terms of use and Privacy policy (full text) | `site/oxbot/terms.html`, `privacy.html`, served at laughtr.ai/oxbot/terms and /privacy | No | Publish the page (see "Terms and privacy") |
| The in-app summary of them | `ui-src/src/screens/Settings/Legal.tsx` | Yes | Store release: keep it short and stable |

Prefer the server or home side for anything likely to change. Put in the app
only what must be there.

## Checks before a UI change ships

`npm run build` in `crates/oxbot/ui-src` (which the phone build scripts run)
type-checks, then lints with **Biome** (`biome.json`), then builds. Biome
fails the build on mistakes that crash the app at run time: a hook after an
early return or in a condition (`useHookAtTopLevel`: Explore crashed this
way), a list item without a key, a test left focused. Its warnings
(array-index keys, effect dependencies) are guidance. Also run
`npx vitest run`, which includes a test that the phone app's first screen
(`app/dist/device.html`) parses.

## Old apps must keep working

Families run different app versions against the same, newer home.

- Changes between the app and the home (`oxbot-protocol`, the WebSocket
  messages) must be **backward-compatible**: add optional fields with defaults
  (`#[serde(default)]`); never rename or remove a field, a message, or change
  a field's meaning, while released apps still use it.
- The home must cope with an app that doesn't know a new message, and the app
  with a home that sends one it doesn't know.
- Need to drop support for an old app? Use a **minimum-version check**
  (accounts tells an app that's too old to ask for an update). [To build
  before store release.]

## Releasing an app update

1. Bump the version (`app/src-tauri/tauri*.conf.json`; iOS `bundleVersion`;
   Android `versionCode`). Each upload needs a higher build number.
2. Build release builds with `scripts/ios-store-build.sh <build> [<version>]`
   (an App Store .ipa; Xcode must be signed in to team 3P46AD5J2K) and
   `scripts/android-store-build.sh <code> [<version>]` (a Play .aab signed
   with the upload key `~/Documents/Oxbot/android.jks`); both land in
   `target/store/`. Never ship the debug builds made by
   `scripts/ios-cloud-build.sh` and `scripts/android-build.sh`. **The app
   carries the screens from `crates/oxbot/ui-dist`, built from `ui-src` by
   `npm run build`**: the build scripts run it first; any other build must
   too, or it ships old screens. Commit `ui-dist` with the `ui-src` change.
3. **Test on our own devices first:** TestFlight internal testers (no Apple
   review) and Google Play internal testing.
4. Promote **the same build** to production, with Apple's phased release and
   Google Play's staged rollout. Pause or halt if something's wrong.
5. Expect 1–3 days from build to most families; review can add more.

Never change released app identities: the app ids (`identifier`,
`applicationId`) are permanent once published. The name families see is
**Oxbot Family** (`CFBundleDisplayName` in `app/src-tauri/Info.ios.plist` and
`gen/apple/.../Info.plist`; `app_name` in Android `strings.xml`).

## Home updates

Homes move to the current home image (accounts' `HOME_IMAGE`, from
oxbot-cloud's `home_image` in Terraform) **the next time they wake**: accounts
checks each sleeping home's image before waking it, sets the new one, and the
home starts fresh on it (`families/compute.py`, `update_image`). A home that's
awake moves on a later wake. So a home release reaches every family within
about a day, with no store involved.

- A home that goes idle while behind (a new image, boot script or machine)
  isn't suspended: it powers off and accounts starts it on the current one
  two minutes later, while nobody waits, so a family's next wake is a quick
  resume (~15 s), not a fresh start (~65 s). Stopping a VM by hand and
  starting it with `gcloud` skips the image switch: wake it through accounts
  (open the app) instead.
- A home asleep when a release ships moves too, by itself: each minute
  accounts looks at a few homes not yet checked against the new image and
  starts any sleeping one that's behind, while nobody waits
  (`families/refresh.py`; about 600 homes an hour). To do them all at once,
  run `refresh_homes` (the migrate job with `--args="^|^refresh_homes"`).
- Test a new home image on our own home first (switch it by hand), then set
  `home_image` for everyone.
- The home must keep working with apps already in families' hands (above).

### Releasing a home image: steps

1. Merge `origin/main` (oxbot and oxbot-cloud) into what you release; run
   `cargo test --workspace`, the UI checks and the e2e tests.
2. **Check for database migrations:** `git diff <production commit>..HEAD --
   crates/oxbot-core/src/store/migrations.rs`. If it adds a step, follow
   "Database migrations are one way" below before going on: build and tag
   the rollback image, test the migration off real homes, and mark the
   release one way in the release notes. The same goes for a Mac release
   (`v0.x` on GitHub): it upgrades the Mac's database too.
3. Build the image from a clean copy of the merged commits (no `-dirty`).
4. Try it on our own home (switch it by hand) — unless it adds a migration
   (step 2): then only after the rollback image exists.
5. Check the live image against main's `terraform.tfvars`, set
   `home_image`, apply; publish the terms and privacy pages if they changed.
6. Watch every home's logs for a day ("couldn't open", a container
   restarting); roll back with the rollback image if needed.

### Database migrations are one way: take care

A home image with a new step in `crates/oxbot-core/src/store/migrations.rs`
upgrades the family's `oxbot.db` the first time it starts, and an older
image then refuses to open it ("this database was upgraded by a newer
oxbot") and restarts every few seconds: the family's home is down. Accounts
puts the current `home_image` back whenever a home sleeps or wakes, so this
happens by itself after a test, or after a rollback. On Dec 5, 2026 a test
image with migration 40 took our own home down for half an hour this way.

- **Avoid a migration when you can.** Prefer changes old code reads fine:
  a new column with a default, a new table, a new JSON field old code
  ignores. Never reshape or drop what the current image reads.
- **Never put an image with a new migration on a real home as a test**
  (not even our own): test migrations with `cargo test`, the e2e tests and
  a local Mac build. To test the rest of the change on a home, use a build
  without the migration.
- **Before releasing one, build its rollback image first:** the current
  production commit plus a step that accepts the new version (marks it back,
  when the new step changed no table's shape; see the tag
  `rollback-before-step40`). Tag the image in the registry so cleanup keeps
  it, and say in the release notes that the release is one way.
- **A step that rebuilds tables (`Step::Rebuild`) saves `oxbot.db.v<N>.bak`
  first;** a data-only step (`Step::Sql`) doesn't, so its rollback image is
  the only way back. SSH to homes is closed: there is no fixing the file by
  hand.
- After a release with a migration, watch every home's logs for a day for
  "couldn't open" or a container restarting.

## Rules for bots

What every bot is told, and what the home holds it to. The home enforces
what it can in code; the prompt says the rest. Prefer code: models forget.

**Who it's talking to.** Every message says who is writing (by stand-in
name: real names never reach the model) and whether they're a grown-up or a
child. A bot made for one person (a child's homework helper) answers
whoever writes as themselves (`hub/kids.rs`, `who_line`).

**Its page is data, kept as rows.** Bots don't write page files. Every bot
shares four types in the home's database, each row tagged with its bot
(`store/bot_data.rs`, migration 36):

| Type | Table | Shown as | Bots |
|---|---|---|---|
| Documents | `documents` | reader | Bedtime Stories |
| Lists | `list_items` | list (layouts checklist, cards) | Movie Finder, the checklists and cards bots |
| Logs | `log_entries` | tracker (layout calendar; next: feed) | Calorie Tracker |
| Plans | `plan_steps` | list (layout plan), trip (layout trail) | Study and Trip planners |

The app draws checklist, cards and plan as **one List page** that adapts to
what's on it (`ui-src/.../BotPage/list.ts`): progress when things tick,
to-dos under date headings, big cards when items have pictures, tabs only
for several lists. Homes keep sending those three layout names, so older
apps draw them as before; nobody picks among them.

`bot_pages` says which type a bot's page holds and how it shows (its
layout). Storing is one part, showing another: the home builds the page the
app draws from the rows (`bot_pages.rs`), so a custom layout for one bot
reads the same rows. A type that doesn't fit becomes a new table beside
these; `extra` (JSON) holds a field until it earns a column. Bots change
rows through tools (`doc_add`, `list_add`, `page_set`, …), one item at a
time, each checked as it's kept, so a page can't break. A bot may keep more than
one type (a trip's plan, with stays to compare on a list beside it). A
page's style can change (the bot's `page_style` tool when the person asks:
list, trip, tracker or reader; a list asked for on a list or plan changes
nothing): its rows move to the new layout's
type in one transaction, through list items (`store/bot_data/page_style.rs`),
and the bot's next message starts its session with the new tools. A log's
totals, ring and bars are added up by the home, never the bot. An old
`view.json` moves into rows by itself the first time it's read (mended if a
model wrote bad JSON); the file stays, unread. A page still in a file (a
layout the home doesn't build yet) is mended, shown as it last read well,
and the bot asked once to fix it (`view::read`, `checkpoints.rs`).

**Links are tested.** Only links the bot opened and saw load; a post's own
page, never a search. After each turn the home opens every new link
(`linkcheck.rs`); a dead one comes off the page, the chat says so, and the
bot is asked at once to find the real page. Sites that refuse checks
(403, 429) are left alone.

**Math is LaTeX** (`\( \frac{3}{4} \)`, `\[ … \]`); the app draws it.

**A photo of someone's work** is written out as read, answer by answer,
before it's marked; unclear writing is asked about, not guessed.

**Pushback gets a fresh look.** "That's wrong", "you didn't help", or the
same question again (spotted in code, no model): the bot is told to set
aside what it found and look again, and that one turn runs on Flash; the
next goes back to Lite (`hub/pushback.rs`, the Router's `pushed_back`).
Photos the family sends are read by Flash too.

**Programs in a cloud home run without asking**: its sandbox (bubblewrap)
gives them the bot's folder only and no network. A Mac still asks.

## Working in this repo

- **Tests need Codex 0.148.** Without it, every test that runs a bot skips
  and says so, and a skip hides failures. Run them with the pinned one:
  `OXBOT_CODEX=$PWD/target/tools-bundle/codex/bin/codex cargo test`
  (`scripts/fetch-tools.sh` fetches it). Homebrew's `codex` is newer and
  isn't used.
- **Commit only your own changes.** Others may have work in progress in the
  same tree: stage your files by name, never `git add -A`, and check a
  shared file's diff for lines that aren't yours. Test what you staged in a
  clean copy, never by stashing the rest: someone may be editing those files
  right then (a stash once left another session's work half-restored).
  `git worktree add --detach /tmp/oxbot-check HEAD`, then
  `git diff --cached | git -C /tmp/oxbot-check apply`, test there, and remove
  the worktree.
- **Build a home image from a clean copy** of the commit, so nobody's
  unfinished work ships: `git worktree add --detach /tmp/oxbot-clean HEAD`,
  then `OXBOT_SRC=/tmp/oxbot-clean home/build.sh x64 push` in oxbot-cloud;
  its log must name the commit without `-dirty`. Remove the worktree after.
- Don't run `cargo fmt` over whole crates: the tree isn't fmt-clean.

## Terms and privacy must stay true

- **The full text is on the web**: laughtr.ai/oxbot/terms and
  laughtr.ai/oxbot/privacy, one page each, with Oxbot Family (cloud, `#family`)
  first and oxbot on your own Mac (`#mac`) after. Source: `site/oxbot/`.
  Publish:
  `gcloud storage cp site/oxbot/privacy.html gs://laughtr-platform-oxbot/oxbot/privacy --content-type=text/html --cache-control="public,max-age=300"`
  (and `terms`), then
  `gcloud compute url-maps invalidate-cdn-cache laughtr-urlmap --path "/oxbot/privacy" --project laughtr-platform`.
  Change the effective date when the meaning changes.
- The app shows a **short summary** of Oxbot Family's terms and privacy on
  cloud homes, linking to those pages (`CloudTermsText`, `CloudPrivacyText` in
  `Legal.tsx`, chosen by `profile.ai_from_service`); a Mac home shows the Mac
  text. The owner accepts them at their first sign-in. Keep the summary to
  things that rarely change: the pages carry the detail.
- They must describe **what the service actually does**. When a change
  affects what data is collected, where it's kept (regions: Toronto today),
  who processes it (Google Cloud, Vertex AI, SendGrid, the app stores), what
  bots can do, kid accounts, or deletion, **update the terms and privacy in
  the same change**, and the draft for legal review
  ("Oxbot Family: Privacy Policy and Terms", Google Docs).
- Don't name a provider or promise a protection that isn't live. (They say
  Vertex AI: the move from OpenRouter must be done before strangers sign up.)
- Store disclosures (Apple's privacy label, Google Play's Data safety form)
  must match the privacy policy.

## Secrets on the release Mac

Everything secret lives in `~/Documents/Oxbot` (private to the user, not
synced to iCloud; `~/.oxbot-release` links there for old scripts): the
Android upload key `android.jks` (its password in the Keychain, "oxbot
android key"), the Mac update key `update.key` (password in the Keychain,
"oxbot update key"), the App Store Connect API key `AuthKey_56PLH86BWL.p8`
(Admin; Apple lets it be downloaded only once: back it up), and the user's
own notes. Never copy them into a repo, a log or a chat. Cloud secrets stay
in Secret Manager (oxbot-platform).

## The store accounts and records (as of Dec 2026)

- **Google Play:** personal developer account "Jayadev Rajan" (ID
  5820444820450099344), signed in as the Google account jayadevpr@gmail.com
  (in a browser with several Google accounts it's not the first: use
  `play.google.com/console/u/1/...`, or the account switcher). App
  **Oxbot Family** (`ai.laughtr.oxbot`, app 4975890871343131206). Testing →
  Internal testing → list "Family testers" (up to 100 Google accounts).
  Testers join at https://play.google.com/apps/internaltest/4701298514951054918
  (only accounts on the list). Version codes used: 1 (1.0, Nov 21), 2 (1.0.1), 3–5 (1.0.2), 6 (1.0.3), 7 (1.0.4, Dec 5: closed testing), 8 (1.0.5, Dec 7), 9–11 (1.0.6, Dec 9), 12 (1.0.7, built, never sent), 13 (1.0.8, Dec 11: closed testing, Alpha).
- **Apple:** individual team "Jayadev Rajan" (3P46AD5J2K). App Store
  Connect app **Oxbot Family** (`ai.laughtr.oxbot`, Apple ID 6841252254, SKU
  oxbot-family); its App ID is registered in Certificates, Identifiers &
  Profiles (explicit; the debug builds use the wildcard `*`). TestFlight
  builds: Tauri numbers them `<bundleVersion>.<build>` (`1.1` for build 1),
  so the next upload is build 2 (`1.2`). Uploaded: 1.0.1 (1.1), 1.0.2 (builds 2–4), 1.0.3 (5); 1.0.4 (6), 1.0.5 (7, Dec 7; its name becomes "Oxbot: The Family Assistant"), 1.0.6 (8–10), 1.0.7 (11), 1.0.8 (12, Dec 11); next: 13. Internal
  group "Laughtr team" (automatic distribution; the account holder);
  Test Information has the description, feedback email support@laughtr.ai
  and the privacy URL. The old app
  "Oxbot" (`dev.oxbot.gate`, 6837721984) was removed from sale on
  2026-11-30; keep it removed.

## Releasing to testers: step by step

What was done for 1.0.1; do the same, with the next numbers.

1. **Pick the numbers.** Version name (e.g. 1.0.2) and, for each store, a
   build number above every earlier upload (Play: the version code; Apple:
   the build number). Record them in "The store accounts" above.
2. **Android bundle:** `scripts/android-store-build.sh <code> <version>` →
   `target/store/oxbot-family-android-<version>-<code>.aab` (64-bit only,
   ~7.5 MB; macOS asks once to let it read the "oxbot android key" password).
3. **Play upload:** Play Console → Oxbot Family → Test and release → Internal
   testing → Create new release → upload the .aab (Play App Signing accepts
   our upload key) → release name "Oxbot Family <version>" and short notes →
   Next → the only expected warning is "no debug symbols" → Save and publish.
   Internal testers have it within minutes; no review. (Browser automation
   can upload at most ~10 MB per file: the 64-bit-only bundle fits.)
4. **iPhone build:** `scripts/ios-store-build.sh <build> <version>` → an App
   Store .ipa in `target/store/`. Signing needs either Xcode signed in to the
   team (Xcode → Settings → Accounts/Apple Accounts) or an App Store Connect
   API key (`~/Documents/Oxbot/AuthKey_<id>.p8`, Admin) for
   `xcodebuild -exportArchive -allowProvisioningUpdates -authenticationKey…`.
5. **TestFlight upload:** Apple's Transporter app (drag in the .ipa), or
   `xcrun altool --upload-app -f <ipa> -t ios --apiKey <id> --apiIssuer <issuer>`
   with the API key. Processing takes 5–30 minutes.
6. **TestFlight testers:** internal testers (App Store Connect users) get it
   without review; for friends and family use an external group with a
   public link: the first build of each version goes through Beta App Review
   (hours to a day). Beta information: feedback email, privacy policy URL
   https://laughtr.ai/oxbot/privacy, and the reviewer's sign-in (below).
7. **Check on our own phones** (`/phone_test`), then tell testers.

Store listing text (Play's default listing; reuse for Apple): name **Oxbot
Family**; short: "Your family's calendar, meals, groceries and records,
shared on every phone."; the full description is in Play Console → Grow
users → Store listings. It must stay true (no OpenRouter, AI only with
Premium).

## App Store submission (1.0.1, Dec 2026)

Submitted 2026-11-30 23:16 (Waiting for Review), manual release. Answered:
age rating 9+ (parental controls and messaging yes); App Privacy published
(name, email, phone, photos/videos, other user content, device ID, product
interaction: all App Functionality, linked, no tracking; email also
Developer's Marketing for the lead emails); content rights yes; free in all
175 countries. After approval: press Release only once AI is on Vertex.

Done: screenshots (iPhone 6.3" 1206×2622 and iPad 13" 2048×2732 from
`node e2e/phone/store-shots.mjs` against `target/debug/oxbot-e2e preview`,
sample data only), promotional text, description, keywords, support URL
https://laughtr.ai/oxbot/support, version 1.0.1 with build 1.1, copyright,
review notes, **Manually release this version** (approved builds wait for
Release), category Productivity / Lifestyle, subtitle, price Free.

Declarations the owner answers (legal statements, not for an agent):
- Content Rights: the app accesses third-party content (bots read and sign
  in to websites for the family): "Yes ... and I have the necessary rights".
- Age rating: Parental controls yes (kid accounts); unrestricted web
  access no (no in-app browser for people); user-generated content and
  messaging yes (family chats, private to the family); the rest none.
- App Privacy: data collected, linked to the user, not for tracking:
  contact info (email; phone if given at sign-up), user content (the
  family's messages, files, calendar, lists), identifiers (device ids),
  usage data (AI usage counts). No ads, no tracking, no data sold.
- Availability: the countries to sell in (data stays in Toronto).
- Review contact and sign-in (`appreview@laughtr.ai` + the review code).

First review (2026-12-01): "Guideline 2.1 – Information Needed", not a
rejection of the app. Apple wants the Review Notes (version page → App
Review Information → Notes, max 4000 chars) to hold, numbered: (1) a link
to a screen recording on a real iPhone, latest iOS, starting at app launch,
showing sign-up, sign-in, typical use and **account deletion** (Settings →
Delete family…), plus any paid content; (2) purpose and audience; (3) setup
steps and login; (4) external services (Google Cloud, SendGrid, the AI
provider; no payments/ads/analytics); (5) regional differences (none); (6)
regulated-industry papers (none). Say there's no purchase anywhere and
Premium isn't sold yet (3.1.1: when it is, it must be In-App Purchase).
Record on the phone (Control Centre → Screen Recording) with your own
email, not the review address (the code would be on screen), and share it
as an iCloud/Drive "anyone with the link" URL. Then Resubmit to App Review
from the submission page. Include all six items from the first submission
of every new app.

1.0.2 (2026-12-01): iOS build 4 (shows as 1.4; build 2 never reached Apple)
and Play code 4, both from `scripts/ios-store-build.sh 4 1.0.2 upload` /
`scripts/android-store-build.sh 4 1.0.2` (the version now defaults to
tauri.ios.conf.json / tauri.android.conf.json). The rejected 1.0.1 version
was renamed 1.0.2 in place. The review recording is in the owner's Drive
("Oxbot Family - App Review recording (1.0.2).mp4", anyone with the link);
item 1 of the notes links it. New families start on a free Premium trial:
the notes say so (the reviewer's AI works). Builds, the review notes and
the version's build can all be set with the App Store Connect API (the
same key; a JWT signed ES256, 20 minutes at most).

## Before store submission (open)

- Release builds and signing: scripts above; app ids final (ai.laughtr.oxbot).
- Store reviewers sign in with the review address `appreview@laughtr.ai` and
  its fixed code (the `review-sign-in` secret in oxbot-platform, read with
  `gcloud secrets versions access latest --secret review-sign-in --project oxbot-platform`).
- AI on Vertex before strangers sign up (the terms say Vertex).
- Production: screenshots, privacy label / Data safety, content rating,
  and the listing reviewed.
