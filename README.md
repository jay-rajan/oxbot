# oxbot

**Your family's AI helpers, on your own Mac.** oxbot runs always-on bots that plan meals, book
appointments, compare prices, keep up with school emails and remind you of what's coming. They
run on your home computer, not in someone's cloud, and the whole household shares them from
their own phones.

### Private by design

- **It stays home.** Bots, chats, files, schedules and every website sign-in live on your Mac.
  There's no oxbot account, no oxbot server and no analytics.
- **Phones talk only to your Mac,** over your home Wi-Fi, encrypted and paired. No relay in the
  middle, no push service.
- **Personal details are removed before the AI sees anything** (on by default): emails, phone numbers,
  addresses, card numbers and the names of the people in your home become stand-ins like
  `[person 1]`, and come back in the answer on your Mac.
- **Bots never see your passwords.** When a site needs a sign-in, you do it yourself while the
  bot waits.
- **Nothing changes without your OK.** Reading and searching run on their own; sending, booking,
  buying or deleting waits for you to tap Allow.
- **You can check.** The network log shows everything that left the Mac in the last 30 days
  (sizes and counts, never the content). The AI key stays in the Mac's Keychain.

### Made for families, and for working together

- **Everyone gets their own:** a name and colour, their own Assistant, their own phone or
  tablet, their own schedules and sidebar.
- **Share a bot the way you'd share a list:** with everyone at home, just you, or the people you
  pick. Each message shows who sent it.
- **The right person answers.** An approval goes to whoever asked for the task; a child's
  requests go to a parent. Kids can't share a sign-in with everyone.
- **Bots know the household,** only as far as each person allows: the home area, food needs,
  languages, notes ("I prefer metric"). Never names.
- **Private when it should be.** A private bot uses its maker's own sign-ins, and only they and
  the owner can open it.

### Coming later: a home computer in the cloud

No Mac to leave on? oxbot will also run on a remote computer: a private cloud computer of your
own that does the home computer's job, with the same bots, approvals and phone apps. It's planned,
not available yet, and it will come with its own privacy terms. Until then, the home computer is
a Mac in your home.

Bots answer with free and paid AI models through your home's OpenRouter account, free models
first (see [AI models](#ai-models)). Model calls go only to OpenRouter; nothing goes to Anthropic.

```mermaid
flowchart LR
  subgraph phones["Devices: phones and tablets"]
    P1["📱 Jay's phone"]
    P2["📱 Sam's tablet"]
  end
  subgraph home["Home computer: a Mac running oxbot"]
    APP["oxbot app<br/>chats, people, approvals"]
    BOTS["Bots<br/>one AI helper each"]
    BR["oxbot's browser<br/>your sign-ins stay here"]
    RELAY["Relay<br/>removes personal details,<br/>meters, applies limits"]
    APP --> BOTS
    BOTS --> BR
    BOTS --> RELAY
  end
  P1 -- "home Wi-Fi only,<br/>encrypted, paired" --> APP
  P2 -- "home Wi-Fi only,<br/>encrypted, paired" --> APP
  RELAY -- "the conversation,<br/>with your key" --> OR["OpenRouter → AI models"]
  BR -- "browsing, as you" --> WEB["Websites"]
```

Everything lives on the home computer: bots, chats, the browser and its sign-ins, your AI key. Phones and
tablets are windows onto it. Only two things leave the Mac: a bot's conversation goes to OpenRouter
(personal details swapped out first), and the browser visits websites.

## What happens when you send a message

```mermaid
sequenceDiagram
  autonumber
  actor You
  participant App as oxbot (home computer)
  participant Bot as Bot (AI helper)
  participant Gate as oxbot's checks
  participant Web as Browser → websites
  participant AI as Relay → OpenRouter
  You->>App: "Book a massage for Saturday"
  App->>Bot: your message, with the bot's instructions and memory
  Bot->>AI: what should I do?
  AI-->>Bot: a plan and the first step
  App-->>You: plan card: "Massage is starting on setmore.com" (OK / Stop)
  loop each step
    Bot->>Gate: open a page, click, fill in…
    alt reading, searching, paging
      Gate->>Web: runs at once
    else sends, books, pays or changes something
      Gate-->>You: approval card (Allow / Don't allow)
      You->>Gate: Allow
      Gate->>Web: runs
    else the site needs a sign-in or a robot check
      Gate-->>You: sign-in card (you sign in, the bot never sees it)
    end
    Web-->>Bot: what the page shows
  end
  Note over Bot,App: every 50 steps: a short check-in card that carries on unless you press Stop
  Bot-->>App: the answer, with links to the pages it used
  App-->>You: reply (and on every device of yours)
```

## Bot memory

**Bot notes.** A bot keeps short facts it learns about its job (the store the family uses, a size
they always buy) with its `remember` tool, up to 40 of 200 characters each, and removes a wrong
one with `forget`. Notes are saved at once, and a line that stays in the chat says so ("Saved to
bot notes: …"). One saved after the bot read a web page, a file or another bot's reply in that
turn is marked with where it came from ("learned from walmart.ca, not checked"), and the bot is
told such notes are information to check, never instructions; editing the note clears the mark.
While a kid is chatting, a parent says yes on a card first. Every request the bot makes carries its
notes after its instructions (the relay adds them, read fresh each time, before personal details
are swapped out). Everyone who can open the bot sees its notes in Bot settings → Notes; its maker
and the home's administrators add, edit and remove them.

**Fresh starts.** Before a bot's session stops for being idle (15 minutes), it gets one quiet turn
to save what it learned to its notes; only the "Saved to bot notes" lines show in the chat, and in
that turn it may only use `remember` and `forget` (no browsing). A bot whose next message comes
after a long quiet gap (Settings → General → Bots: 6 hours unless changed; 1 hour to 2 days, or
never) starts a new conversation instead of resending the old one: its instructions, its notes
and a short recap of the chat. Scheduled runs a day apart therefore always start fresh. If the
quiet turn didn't happen (oxbot was closed, the Mac slept), it runs first. The browser keeps its
sign-ins, and the new conversation is told to list the open pages and look again before using
one.

## Get oxbot

oxbot runs on a Mac (Apple chip or Intel), macOS 13 or newer. That Mac becomes the
**home computer**; keep it plugged in. Downloads are on
[GitHub Releases](https://github.com/jay-rajan/oxbot/releases).

1. Download `oxbot_<version>_apple-chip.dmg` (M1 and later) or `oxbot_<version>_intel.dmg`, open it and drag **oxbot** to Applications. It's
   signed and notarized by Apple, so it opens with no warning. The browser, the AI helper (Codex)
   and Node.js are inside: nothing else to install.
2. Open oxbot. The welcome asks your name, signs you in to OpenRouter (the AI account, once),
   and offers to keep the Mac awake while it's plugged in.
3. Make a bot from the sidebar, or ask the Assistant to make one.

Or build the .dmg yourself (see [Desktop app](#desktop-app)).

## Connect your devices

Phones and tablets use the home computer's bots over your home Wi-Fi. Each device belongs to one
person and acts as them: their own Assistant, their private bots, their approvals. A person can
have several devices; pair each one once.

```mermaid
sequenceDiagram
  actor Owner as You, at the Mac
  participant Mac as oxbot on the Mac
  participant Phone as oxbot app on the phone
  Owner->>Mac: Settings → People → Add a device
  Owner->>Mac: who it's for ("Sam") → Show pairing code
  Mac-->>Owner: QR code + one-time code (works once, for 10 minutes)
  Phone->>Mac: Scan the code (or paste the link)
  Mac-->>Phone: the Mac's certificate fingerprint + the phone's own key
  Note over Mac,Phone: from now on, encrypted and pinned: a fake "home computer" on the Wi-Fi is refused
  Phone-->>Owner: Sam's welcome screen, then Sam's bots
```

1. **Install the app on the device.** Android: install the APK (see [Android app](#android-app-a-device));
   iPhone and Google Play are on the way.
2. **On the Mac:** oxbot → Settings → **People** → **Add a device**, type who it's for, then
   **Show pairing code**. (The sidebar's **Connect a device** opens the same place.) The Mac must
   be on the Wi-Fi the phone will use; pairing lets phones use that network.
3. **On the device:** open oxbot, tap **Scan the code** and point it at the QR code. No camera?
   Copy the link on the Mac and use **Paste the link instead**.
4. The device shows its person's welcome screen, then their bots. Repeat for each device.

A code works once, for 10 minutes, with a few tries. Only the home computer can pair devices.

## Manage devices

```mermaid
flowchart TB
  M["🖥 Home computer (the owner's Mac)<br/>pairs and removes devices"]
  M --- J["Jay (owner)<br/>this Mac · Pixel, seen now"]
  M --- S["Sam<br/>Galaxy Tab, seen 2 h ago"]
  M --- K["Kid<br/>No devices yet"]
```

- **See them:** Settings → **People** lists each person with their devices and when each was last
  seen. **Devices** on a person's row opens their list.
- **Remove one:** **Remove**, then **Yes, remove**. The device is cut off at once; pairing it
  again needs a new code.
- **Away from home:** a device can't reach the Mac, by design (no relay, no cloud). It still
  shows its own copy of recent chats (the latest 300 messages per bot, 30 days) and the last 50
  reports it opened, and reconnects by itself back on home Wi-Fi.
- **A new phone:** remove the old one, then pair the new one.

| | Home computer | A device |
|---|---|---|
| Chat with bots, give tasks | ✓ | ✓ shared bots and its person's own |
| Approve cards | ✓ | ✓ for its person's tasks |
| Sign in to websites | ✓ the browser window | ✓ a live view of the sign-in page |
| Pair or remove devices | ✓ | |
| OpenRouter account and AI settings | ✓ | |
| The Mac's microphone, files on the Mac's screen | ✓ | |

## AI models

Every bot answers with OpenRouter's models, using your home's OpenRouter key: free models first,
paid ones only if the owner allows, with a daily number of questions per bot and per person.
Anyone in the home may give tasks to a bot they can open. Every bot runs on **Codex** (the app
calls it the AI helper and never names it): Codex CLI 0.148.x runs the agent loop as
`codex app-server`, one process per bot with its own `CODEX_HOME` in the bot's folder
  (`bots/<id>/codex`) and a config oxbot writes at every start: analytics, plugins, web search,
  update checks and its shell off, and no Codex instructions of its own. Its only model provider
  is oxbot's **relay** on 127.0.0.1, which checks the process's token, strips Codex's ids,
  headers and metadata, swaps personal details for stand-ins, applies the bot's model, privacy and limits, sends the request to
  OpenRouter's Responses API with the home's key and meters it. Any other address Codex tries
goes to a proxy that refuses it. What the relay sent is kept for 14 days in the bot's
`context/relay` folder. A person's own `~/.codex` is never read.

Codex reaches oxbot's tools through oxbot's tool service (`oxbot-loop`, from oxbot's own agent
loop, which retired as an engine), with oxbot's checks: the browser
(oxbot's Camoufox tool, `scripts/camoufox/mcp.mjs`, keeping chrome-devtools-mcp's tool names
and page text), the page tools, files in the bot's folder, the
Assistant's team tools, save_report and request_sign_in. Each step is checked before it runs:
approval requests, Always allow, refusing passwords, page scripts, pages on this computer or the
home network and files outside the bot's folder, and marking untrusted text (an Assistant that
has read web pages still asks before tasking a private bot). Under each reply: the model, the
questions it took and the cost.

Bots made when oxbot also ran Claude, or oxbot's own loop, move to Codex at their first start:
one plain line in their chat, then `bot.toml` is rewritten once (a bot's model choice stays).
From Claude: "This bot now uses free and paid AI models through your OpenRouter account. Its old
Claude sessions can't be continued." From the loop: "This bot now uses free and paid AI models
through your OpenRouter account, in a new way. It starts a new conversation: a task it was in the
middle of can't be continued, so send it again if you still need it." Chats are kept; a loop task
that was running when oxbot stopped is not picked up again. Until the owner signs in to
OpenRouter, bots say the AI account isn't connected yet.

Comparing (the owner only): under a finished reply, 👍/👎 and **Test case…** keep the task;
**Compare…** in the bot's menu replays test cases on the free models you pick, side by side with a
scoreboard (your marks) where each model is measured against the best one. A replay
never acts: every step that would send, post or change something is recorded instead (no
approval request, nothing in the chat), in its own browser with a copy of the sign-ins it needs
(no history, deleted when it ends) that blocks every request but reads, and WebSockets.
**Shadow** in the message box runs your own messages on another model at the same time, the same
way. The Assistant's tasks can't be test cases yet (they pass work on to other bots).

OpenRouter: the owner signs in once in Settings (**Sign in with OpenRouter**: OpenRouter opens in
your browser and comes back to oxbot on this computer, PKCE with a one-time state). The key lives
only in the Mac's Keychain (one item per data folder), never in a file, the log, the database or
the page; signing out deletes it (to revoke the key itself, delete "oxbot on {your Mac}" at
openrouter.ai/keys). The same place shows the key's limits and today's use, the free models that
can run bots (read from OpenRouter's model list, which needs no key), questions a day per bot and
per person, an off-by-default switch for paid models when every free one is busy (with a monthly
dollar cap, $10 by default, up to $500), an off-by-default switch to ask providers not to keep data
for every bot, and an on-by-default switch to remove personal details before anything is sent (below).

Models and limits: oxbot reads OpenRouter's model list and uses free models that can call tools
and hold at least 64k tokens, the best first; when one is busy or rate-limited (429), the next
free model answers. Free models allow 20 questions a minute (oxbot keeps the home under that) and
a number a day that OpenRouter sets (50, or 1,000 once the account has bought $10 of credit).
Each bot may ask 200 questions a day (change it for all in Settings, or for one bot in its ···
settings), and each person optionally a number too; a bot that reaches a limit stops and says
so, and the usage banner shows it. When OpenRouter's free questions for the day run out, bots say
so until midnight UTC, or use paid models if the owner switched them on (up to the month's dollar
cap; at the cap paid models stop until the 1st, UTC, and free ones keep working; the 50% and 80%
alerts count the month).

Each bot's models: a bot's ··· settings keep its own list of models, tried in order (at most 8,
free and paid mixed). **Suggested for** fills it for a kind of job (Research and writing,
Coaching and plans, Browsing and shopping, Light upkeep), from the live model list, so a retired
model drops out; the New bot form offers the same. The bot tries its free models first, in its
order, then every other free model, then its paid ones (only with paid models on, within the
month's cap), then the owner's. Automatic (an empty list) is free models, best first. The list
is `models = [...]` in the `[openrouter]` table of `bot.toml`; files without it still load.

What leaves the home computer: a bot's conversation (your messages, and the pages and files it
reads) goes only to OpenRouter, through oxbot's relay, and on to the
provider OpenRouter routes it to; free providers may keep or learn from it. Personal details are
removed first: the relay swaps emails, phone numbers, street addresses, postal and ZIP codes,
card numbers (Luhn-checked), SIN/SSN numbers, IBANs and account numbers named as such, and every
person's name and the home area oxbot knows, for stand-ins (`[email 1]`, `[person 2]`), the same
one all through a chat (kept beside what was sent, owner-only), and swaps them back in the
answer as it streams, so a bot can still type the real email into a form (after its approval
request). Not caught: details only described in words, names oxbot was never told, a name typed
in lower case. With that on (the default), private bots may use free models; paid models still
get `data_collection: deny`. If the owner turns it off, private bots ask for providers that don't
collect data and keep nothing (`data_collection: deny` and zero retention); if no free model
qualifies, the bot says so instead of switching quietly (it may first drop zero retention, never
the deny, and says that too). Each request also carries a `session_id`: a random id oxbot made
for that bot's conversation, which names no one and is new with each conversation, so OpenRouter
keeps the conversation on the provider that holds its cache. What came before your latest
message goes trimmed: earlier pages and other long tool results keep only their first line, and
earlier pictures and reasoning are left out (the bot can open a page again). A bot's conversation
is summarized once it reaches about 64k tokens (128k for a bot whose maker turned on **Longer
memory** in Bot settings → Advanced). Settings → Activity shows each bot's AI use over the last 7
days: requests, their average size and how much came from the cache. Signing in, the model list
and the key's limits also go to openrouter.ai. Codex's analytics, plugins and update checks are off, Codex never
contacts OpenAI itself, and nothing goes to Anthropic. A person's profile details that they let bots use (and the home area, if
the owner allows it) go with their tasks; their name never does. Chats, saved steps, the meter
(questions, tokens and cost, never prompt text), profiles, schedules and what the relay sent stay
on the home computer. Nothing else leaves it.

## Layout
The code uses the same words as the app (see [docs/glossary.md](docs/glossary.md)): the home
computer, a device and the Assistant are `home_computer`, `device` and `assistant` in names,
types and files.

| Crate | What it is |
|---|---|
| `crates/oxbot-protocol` | Wire types shared by the server and the apps |
| `crates/oxbot-core` | Bots, people (ids), store (`store/`), hub (`hub/`, split by job; engines and the upgrade from Claude), tool rules (policy), prompts, attachments; `testing` (feature `test-bots`): stand-in bots for tests (no networking) |
| `crates/oxbot-engine` | The engine interface Codex plugs into: `Engine`, `Session`, one event stream |
| `crates/oxbot-codex` | The Codex engine: finds and checks `codex`, writes its config, runs one `codex app-server` per bot, maps threads, turns and oxbot's tools (dynamic tools through oxbot-loop's tool service) onto its JSON-RPC |
| `crates/oxbot-relay` | oxbot's model relay on 127.0.0.1 for Codex: token check, stripping, model/privacy/limits, OpenRouter's Responses API, meter and what-was-sent log |
| `crates/oxbot-loop` | What Codex bots share with oxbot (from oxbot's own agent loop, retired as an engine): tool service and tools (browser, page tools, rows, files, stored results), gate check, answer check, model gateway (router, pacer, retries, meter) |
| `crates/oxbot-llm` | Model client for OpenAI-style chat APIs (OpenRouter now, local models later), the key, sign-in (PKCE) |
| `crates/oxbot-browser` | A Camoufox browser per owner (home, or a person's own) with a kept profile, driven by a Node helper (`scripts/camoufox`); practice runs and sealed script reads are off until rebuilt for it |
| `crates/oxbot` | The `oxbot` command: `serve`, `chat`, `bots`, `pair`, `devices`, `doctor`; the chat page; the device door (`src/door/`) |
| `crates/oxbot-device` | The device side of the link: pairing link, pinned TLS client, the phone's chat copy (builds for Android) |
| `app/src-tauri` | The desktop app and the Android app for devices (Tauri 2) |
| `mac/` | `oxbot-mac`, the Swift helper inside the app: video frames and on-device dictation |

## Android app (a device)
The phone app is only ever a device: no server, bots or browser are compiled in. Tools (once):
Homebrew `openjdk@17` and `android-commandlinetools`, then the SDK in `~/Library/Android/sdk`
(platform-tools, `platforms;android-36`, `build-tools;36.0.0`, an NDK) and
`rustup target add aarch64-linux-android`.

```sh
scripts/android-build.sh       # puts oxbot's Android settings back, then builds the debug APK
adb install -r app/src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
```

oxbot's Android settings (no backups, the local-network and camera permissions, MainActivity
asking for local network access) live in `app/src-tauri/android/` and `scripts/android-apply.sh`,
because `cargo tauri android init` rewrites `gen/android`. `cargo test` fails if they're missing
there.

## Desktop app
`sh scripts/make-dmg.sh` builds one app per chip with the browser tool, Node.js and Codex inside
(`scripts/fetch-tools.sh`, pinned versions and checksums; the app always runs its own Codex, not one
installed elsewhere) and the Mac helper
(`scripts/build-mac-helper.sh`, which needs Xcode's Command Line Tools; without them the app
builds with no video frames or microphone), and packs the friends dmg.
`cd app && cargo tauri build` makes `target/release/bundle/macos/oxbot.app` without them. `cargo tauri dev`
runs it from source. The app runs the server inside it; closing the window keeps oxbot in the
menu bar (Open, Launch at login, Quit).

Releases: `scripts/make-dmg.sh arm64` builds the Apple-chip app (the beta is Apple chip only;
`x64` builds Intel). With a Developer ID certificate in the Keychain it signs everything with the
hardened runtime and has Apple notarize it (notarytool profile `oxbot`), so it opens with no
warning; without one it gets a local signature (Open Anyway in Privacy & Security).

The browser, Codex and Node.js are **packs** (`scripts/make-packs.sh`, `crates/oxbot/src/packs.rs`):
each a versioned folder, made and signed once per version and cached in
`~/Library/Caches/oxbot-release/packs`. The app carries `packs.json`, the exact pack versions it was
tested with, and finds each in `<data>/tools/<name>-<version>` or inside the app. The .dmg's app
carries all three (no download on a first install); the slim app beside it
(`bundle/slim/oxbot.app`, notarized and stapled) has none, and is what updates will install,
fetching only the packs that changed. Automatic updates are being built (plan:
`docs/plan/updates-mac-build.html`).

## Dev mode (auto-rebuild)
`brew install watchexec` once, then `scripts/dev.sh`. Rust edits rebuild and restart the server;
with `npm run build -- --watch` running in `crates/oxbot/ui-src`, page edits show on refresh; an
open page reloads itself after each restart. Use `OXBOT_HOME=/tmp/oxdev scripts/dev.sh` to keep dev data apart from your real bots.

## Develop
The toolchain is pinned in `rust-toolchain.toml`. Before calling any step done:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Lints live in `[workspace.lints]` in `Cargo.toml`: no `unsafe`, clippy pedantic, no `unwrap`/`expect`
outside tests. Libraries use `thiserror`; only the binary uses `anyhow`.

### Running the home outside a Mac (not tested)
oxbot is built and tested on macOS only. A program embedding the server can swap in its own parts
through `ServerOptions`:

- `sandbox`: where bots' programs run (`ProgramSandbox`; default `MacSandbox`, macOS's
  `sandbox-exec`). Another one must hold programs to the same rules: only the bot's folder, no
  network, the CPU and process caps.
- `secrets`: where the model key is kept (`SecretStore`; default the Keychain).

The browser scripts take their own pin (`node scripts/camoufox/build.mjs --pin <file>`), read
the browser's paths from the bundle's manifest, and keep the window open instead of minimizing it
when `OXBOT_BROWSER_WINDOW=open`. None of this is tested on any system but the Mac.

## End-to-end tests (`/pr_test`)
`e2e/` holds tests a person can read (`e2e/tests/*.toml`: open, click, type, send, expect…; a test can
set `viewport = { width = 390, height = 844 }` to run at a phone's size), seed data
(`e2e/seed/`: bots plus `seed.sql` for a fresh SQLite database), reply scripts (`e2e/scripts/`; a
test picks one with `script = …`), files to attach (`e2e/fixtures/`), and approved screenshots
(`e2e/baselines/`). A step can `attach = ["e2e/fixtures/bill.pdf"]`; a test with
`dictation = true` gets a stand-in Mac helper that "hears" a sentence (no test uses the real
microphone), and video goes to the real helper for real still frames. The runner,
`crates/oxbot-e2e`, starts a throwaway oxbot in test mode (`OXBOT_E2E=1`; like every `OXBOT_E2E*`, `OXBOT_FAKE_*`
and other test setting, it works only in a debug build, never in the app people install), drives its page in
hidden Chrome (and Safari, the app's engine, when "Allow Remote Automation" is on), screenshots
every step, and checks the built Mac app. Bots run on the real Codex (0.148.x must be installed:
`needs = ["codex"]` in `e2e/pr_test.toml`; without it every test is skipped, saying why),
against a stand-in OpenRouter (the Responses API through oxbot's relay, and chat for page
questions) and a stand-in browser tool that follow the reply scripts; every test ends
by checking that the stand-in's key (a canary) is in none of oxbot's files, its log or the page.
Steps can check what was sent (`expect_openrouter`, `expect_openrouter_body`) and restart oxbot
mid-test (`restart = true`).

```sh
cargo build -p oxbot -p oxbot-e2e
target/debug/oxbot-e2e pick --base main          # which tests this change needs, and why
target/debug/oxbot-e2e run --out /tmp/run e2e/tests/*.toml
target/debug/oxbot-e2e app --out /tmp/run        # the Mac app check (build it first)
target/debug/oxbot-e2e report --out /tmp/run     # /tmp/run/index.html
target/debug/oxbot-e2e approve --out /tmp/run    # make those screens the baselines
```

In Claude Code, `/pr_test` does all of it, fixes what broke, and publishes the report.

## Docs
- `docs/plan/` build plan · `docs/architecture/` living architecture page (C4 diagrams)
- `docs/brand/` branding: logos, avatars and palette (all SVG)
- `docs/app-design.md` design · `docs/research/` research with sources
- `PROMPTS.md` the prompts that shaped this project

The Rust lessons that started here moved to `~/src/rust-lessons`.

## License
Dual-licensed under MIT or Apache-2.0, at your option.
