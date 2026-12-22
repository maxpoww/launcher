# CLAUDE.md — waverunner

> Big picture first: read **`GOLEM.md`** — waverunner is the *body* of Golem, a
> Linux distribution built around OPTIONS. This file covers the body's code.

Auto-hiding Wayland/Hyprland **dock + launcher**, Rust. Persistent daemon holding a
layer-shell surface at the bottom edge. Touch the edge → slim dock; scroll/expand →
full search popup; type to fuzzy-search. GPU-rendered (wgpu), frame-callback driven,
idle at rest. `waverunner-ctl toggle|show|hide|expand|collapse` over a unix socket.

## Build / run / test (always via the flake)
```
nix develop -c cargo build
nix develop -c cargo clippy --workspace -- -D warnings   # keep clean
nix develop -c cargo test --workspace
~/launcher/waverunner-dev        # dev launcher (sets LD_LIBRARY_PATH); Hyprland runs this on start
```
No headless compositor — visual/drag behavior needs a live Hyprland session; describe
what to check rather than claiming it's verified.

## Layout
- `crates/daemon` — the binary (`waverunner`): wayland loop, wgpu renderer, state, search, drag.
- `crates/client` — `waverunner-ctl`.
- `crates/core` — config, `.desktop` index (`DesktopIndex`/`AppEntry`), fuzzy search.
- `crates/proto` — socket message types.
- `crates/options-engine` — the headless "Brain": the collectors (what the machine is doing) and the Mind
  (`Engine::start_shell` runs the shell's); see the end of this file.
- `crates/options-notify` — OPTIONS' own notification server (`org.freedesktop.Notifications`, zbus) that
  feeds the bell's box.
- `crates/gate` — `golem-gate`, ASK GOLEM's gate (2026-11-26, the build plan's A1): runs as the owner, one question at
  a time; the loop model ↔ tools (`chat.rs`, `MAX_STEPS` rounds of tools, the last round with none), the one provider
  (the local llama-server, OpenAI-shaped, over the Unix socket Golem's `base/ai.nix` hands the owner — HTTP/1.1 and SSE
  by hand in `http.rs`, no HTTP crate), the eight READ-ONLY tools (`tools.rs`; their spec and the system prompt ARE
  `tools/ai-eval/tools.json` and `system-prompt.txt`, included: what is graded is what is offered; every answer cut to
  2000 bytes; the selection goes with the question between `<<<`/`>>>`, never as a tool), the owner's switch
  (`~/.config/golem/ai.json`), where the AI stands (`state.rs`: `/etc/golem/ai.json`, the model's `.verified` mark,
  `/run/systemd/units/invocation:<unit>` — files only) and the ACTIVITY record (`~/.local/state/golem/ai-activity.jsonl`:
  what was asked, which tools ran). `golem-gate eval --socket <llama.sock>` plays `tools/ai-eval/cases.jsonl` through
  the gate's own loop (25/25 with Qwen3.5-4B, thinking off, Intel Xe, 2026-11-26). `golem-gate tool <name> [json]` runs
  one tool as the model would get it; `GOLEM_FACTS_ROOT`, `GOLEM_MANUAL`, `GOLEM_DIARY_DIR` point it at made-up files.
  CLAUDE (2026-12-01, Max: "turn on the AI on the dev box (all powered by claude)"; `claude.rs`): the owner's file holds
  WHERE IT THINKS (`provider` local|claude, `claude_model`, default opus; `golem-gate use local|claude [MODEL]`, the
  page's "Where it thinks" row); the system's yes (`/etc/golem/ai.json`) and the switch come first either way. Claude
  is asked through the owner's OWN signed-in Claude Code (`GOLEM_CLAUDE`, else `claude` on PATH, else
  `~/.local/bin/claude` — on the dev box Golem's `ups` shim into the `ups-claudecode` container), `claude -p` with
  `--tools ""` (none of its own), `--setting-sources ""` + `disableAllHooks` + `--strict-mcp-config` +
  `--disable-slash-commands` (nothing of the owner's: the card's prompt hook never sees these), `--no-session-persistence`,
  `--effort low`, the eval's system prompt + "plain text", the question on STDIN, an empty room
  (`$XDG_STATE_HOME/golem/claude-room`). Its ONLY tools are the gate's eight, over MCP: Claude Code starts
  `golem-gate mcp --relay <sock>`, which RELAYS each call over `$XDG_RUNTIME_DIR/golem-gate/tools-<pid>.sock` to the
  asking gate — the call runs HERE (across the container too), is shown (`tool` events) and recorded. Errors
  `no_claude`, `signed_out` (Claude Code's own "/login" words). ~4–6 s an answer with Opus, a tool round included.

## Model
- **Dock** = pinned apps only. **Grid** (`SECTION_APPS`) = every indexed `.desktop`.
  **Install section** (`SECTION_INSTALL`) = nixpkgs packages **and webapps** (see below),
  searchable, drag-to-grid to install, a click opens the app's page (`pkg_page.rs`). **Files** = live home listing.
- App discovery on one background thread → `LoadedApps` over a channel; `request_rescan(_fresh)`
  re-indexes. Live reload: inotify on the XDG app dirs (calloop `Generic` source) → rescan.
- Icons: freedesktop theme chain (Papirus-Dark → hicolor), SVG via resvg, PNG via tiny-skia,
  256² premultiplied RGBA mip chains.
- Installs (packages) are declarative: waverunner edits `~/.config/waverunner/packages.list`
  (one nixpkgs attr per line); a root `systemd.path` runs `waverunner-apply` which generates
  root-owned `/etc/nixos/waverunner-packages.nix` and `nixos-rebuild switch`es. See `applier.rs`.

## Webapp catalog (installable, like packages)
Curated webapps from `~/.config/webapps.list` (`Name | URL | icon`), run by **Seam**
(Golem's browser): `Exec=seam -golem-app <slug> <url>` opens a webapp window of the
running Seam (no tabs/toolbar, window class `webapp-<slug>` = `StartupWMClass` = the
desktop id, one process + one sign-in with the browser; Seam side = Golem's
`seam/golem-chrome.js` WEBAPPS). Copy-link reads Seam's `$XDG_RUNTIME_DIR/seam/apps.json`
(was Chrome's CDP port; Chrome `--app` until 2026-09-30). Every entry is
materialized as `webapp-<slug>.desktop` (`webapps::materialize_catalog`) so the indexer
rasterizes its icon. Classified at runtime by id-prefix + `managed_webapps` membership:
`webapp-*` not in `managed_webapps` → Install section (catalog); installed → grid. Click/
drag-out = "try" (launch, window shows in dock unpinned); drag to grid = install
(`managed_webapps.add` → `waverunner-webapps.nix`); drag installed → Install = uninstall.
Files: `webapps.rs`, `managed_webapps.rs`, routing in `main.rs::refilter`, drag arms in `dragging.rs`.

## Clipboard link enrichment (the link "share card")
A text clip that is a single bare http(s) URL (`ClipEntry::is_link`) becomes a *link
clip*: it grows a `title` + hero `preview_image` shown as the row thumbnail and detail
hero, plus Title/About rows in the metadata sheet. Hero precedence: **og:image miniature → browser-window screenshot → link glyph.** Two tiers:
- **Phase 1 (always on, local, private):** the `title` is seeded from the source
  window's title at copy time (browser suffix stripped); when the copy came from a
  **browser** (`is_browser_source`) the source window is snapshotted with **`grim`**
  into `preview_image` as a fallback hero (useful for pages with no og:image, e.g.
  Facebook). *A URL copied from a terminal/editor is **not** snapshotted — that would
  just capture an unrelated window — so it shows the glyph until unfurl resolves.* No
  network. *A PRIVATE browser window is never photographed* (2026-11-12,
  `snapshot_region` + `is_private_window`): Seam gives a private window no class of its
  own, so its TITLE's tail is read (Seam 160's words in all eight shipped locales are in
  the tests, read from the real build); a browser window with no title counts as private,
  a `webapp-*` never does; a private window on screen over the copy's window blocks the
  picture too; what is on screen is judged before and again after `grim`, and a change
  in between throws the picture away.
- **Phase 2 (opt-in, network):** `[options] link_unfurl` (**default false**) spawns
  the `unfurl.rs` worker — shells out to **`curl`**, oEmbed fast-path for YouTube then a
  small OpenGraph/`<title>` scrape, downloads `og:image`; `on_unfurl` folds the clean
  title/description/image in (og:image **supersedes** the Phase-1 snapshot). Enabling it
  means one outbound request per copied URL — hence off by default.

Runtime deps (best-effort, absent → graceful fallback): **`grim`** (P1), **`curl`** (P2).
Files: `unfurl.rs`, link arms in `clipboard.rs` (`detect_url`, `capture_window_snapshot`,
`is_browser_source`, `is_private_window`, `snapshot_region`, `on_unfurl`, `clip_tile`),
`hypr::shown_windows`, flag in `core::config`.

## Clipboard type-to-search
The open history box **holds the keyboard** (`sync_clip_keyboard` → `set_interactive`,
Exclusive) for as long as it is open — that is what lets any printable key start a
search instead of falling through to the window below, and it is released the instant
the box collapses. Keys route in `main.rs::handle_key_event` (after the dict branch) →
`clip_key`: typing morphs the footer's three circles into a search field
(`push_clip_search_field`, `search_t`) and filters the list live; Up/Down move a
selection (`search_sel`, held by clip **id** — a clip captured mid-search shifts every
index), Enter copies the selection and closes, Escape backs out one layer at a time
(query → field → box). Matching is case-insensitive substring (`clip_matches` over the
clip's text head, preview, link title/description and source; `contains_ci` folds
lazily — no lowercased copy per keystroke). `ClipState::shown` is the ONE filtered
index list the draw, hit-test, heights and scroll span all walk; `refilter_clips` is
its only writer — call it after *any* history change. The box height is pinned while
the field is out so filtering can't walk the field around under the typing hand.
Verify with `waverunner-ctl debug-clip-search <query>` (no keyboard needed).

## Clipboard emoji picker (`emoji.rs`)
The footer's 🙂 button wipes a scrollable grid of every emoji over the list; a click
**types it into the window below** and the box stays open for the next one. The box's
search field filters the grid while it is up ("happy" → 😀) — **word-prefix** matching,
not the list's substring (else "cat" drags in eduCATion/notifiCATion).
- **Data**: `emoji_table.rs` is GENERATED from github/gemoji (MIT) by
  `tools/gen-emoji/gen-emoji.sh` — 1871 entries with CLDR name, gemoji aliases+tags
  (the search words a name lacks) and a group. Vendored, not flake-built like the
  dictionaries: small, and the picker should have no data file to find.
- **Colour** needs the family named: `options::EMOJI_FONT` ("Noto Color Emoji"). The
  sans-serif fallback chain resolves the smiley block to **DejaVu Sans**, which has
  monochrome outlines for it — 🎉 came out colour and 😀 a black ring until named.
  EVERY label does it now (2026-10-29): `renderer::set_words` shapes a text in runs,
  its emoji (`emoji_runs`: U+1F300 on, flags, any sign with U+FE0F, keycaps, with
  what joins them) in the colour font by name — "❤️" had been DejaVu's plain heart and
  a gap. A colour glyph ignored the text's alpha (glyphon drew it straight from its
  atlas): glyphon 0.8.0 is vendored with that fix (`third_party/glyphon.patch`).
  Test: `cargo test emoji_words` (the colour check skips where the font is missing —
  the toolbox: run it with `FONTCONFIG_FILE` at the host's fonts).
- **Spanish words** (2026-10-29): `emoji_words.rs` (GENERATED by
  `tools/gen-emoji/gen-emoji-words.sh` from Unicode CLDR es + es-419, keyed by the emoji
  without U+FE0F, sorted) — searched only while the shell is in Spanish ("car" would
  find every "cara"); accents optional (`plain`). Both pickers (this one, the card's).
- **Typing** goes through `clipboard::paste_into_window_below`: serve the emoji to our
  data-control source (`serve_transient_text` — suppressed from the history via
  `ClipState::suppress_hash`; it does take the clipboard over), then **hand the keyboard
  back** (`yield_clip_keyboard`) and paste. Four things had to line up, all found live
  on 2026-09-13:
  1. **Wayland offers the clipboard only to the keyboard-focused client** — while the
     box holds the type-to-search grab, the injected Ctrl+V reaches the app with
     nothing to paste.
  2. Releasing the grab is not enough: the window never stopped being `activewindow`,
     so the seat stays stranded on the layer until focus actually *changes* — it takes
     `hypr::focus_window_no_warp`'s **neighbour bounce** (a direct focus is a no-op).
  3. That focus must **not warp the pointer** (the no-warp helper flips
     `cursor.no_warps` around the bounce), or it drags the mouse off the box and you
     can't pick a second emoji.
  4. The interactivity commit must be **flushed** (`conn.flush()`) before the focus, or
     the compositor answers it while we still claim exclusivity.
- **The box does not take the keyboard back by itself** (`ClipState::keyboard_yielded`):
  after a paste you keep typing in *your* window. Clicking the search field
  (`rearm_clip_keyboard`) is the way back in; reopening the box also resets it. Same
  hand-back runs on **close** — otherwise every box collapse left the window unable to
  type. Re-serving a clip we already own is skipped: the tear-down/rebuild of the
  selection swallowed a paste that landed in the gap (same emoji twice in a row).
- Target apps must treat Ctrl+V as paste — true of GUI apps, not terminals
  (Ctrl+Shift+V), the same limit the paste pill always had.
- Verify without a pointer: `waverunner-ctl debug-emoji [query]`, or `debug-emoji
  <query>!` (trailing bang) to also TYPE the first match.

## Clipboard footer buttons + dictionary ("define a word")
The open history box's footer holds four circular buttons: **new note** (pencil, stub),
**emoji** (🙂, see above), **dictionary** (book) and **clear all** (can). The dictionary opens an
in-box **type-to-look-up** panel (`dict_open`, wipes over the list since the renderer
draws all labels in one late pass — the list must be *skipped*, not painted over): a
`‹ Back` button, a search field, and a **scrollable** answer. Typing works because the
panel grabs the keyboard on the OPTIONS surface (`open_dict` → `set_interactive`; keys
route via `handle_key_event`'s `dict_open` branch → `dict_key`); the box's pointer-leave
auto-collapse is guarded while it's open. Lookup (`dict.rs`) is offline, multi-language
(shows every language that has the word), **accent-insensitive** (`corazon`→`corazón`;
`ñ`≠`n`), and shows the **etymology** when present. `debug-dict` (ctl verb) force-opens it.
- Data: two JSON files, English `dictionary.json` (Webster 1913, plain `{word:def}`) and
  Spanish `dictionary-es.json` (RAE, `{word:{e,d}}` with etymology). Loaded lazily on a
  worker thread from `$WAVERUNNER_DICT[_ES]` (else the data dir). **Built declaratively**
  by the flake's `dictionaries` package from pinned upstreams (`tools/rae-parse` compiles
  with `rustc` and parses the RAE dump); `waverunner-daemon`'s wrapper + `waverunner-dev`
  set the env vars. Regenerate the ES data with `nix build .#dictionaries`.
Files: `dict.rs`, panel in `clipboard.rs` (`open_dict`/`dict_key`/`push_clip_dict`/
`dict_answer_lines`/`clip_dict_scroll_span`), `tools/rae-parse/parse_rae.rs`, flake
`dictionaries` pkg. See memory `dict_data_provisioning`.

## Conventions
Edition 2021, rustfmt, clippy clean at `-D warnings`. `anyhow` in the binary, `thiserror` in
libs; no `unwrap` outside `main` startup/tests. One event loop; all shared state lives on it.
Background work runs on dedicated worker threads that only talk back via calloop channels: the
app indexer, and the nix index/rank, install/uninstall mutation, and try-it (`nix build`)
workers — kept separate so a slow build never blocks an install, or search.
`tracing` for logs. Never `git push` or amend. Commits: conventional (`feat(daemon): …`).

## Performance (2026-10-29: "Golem tiene que fluir", the dev box AND a 4 GB Haswell)
The loop is one thread: anything over ~30 ms on it is a stall the owner feels. What tells:
- `waverunner-ctl debug-perf` → the daemon log's `perf:` line (loop turns, stalls >30 ms, worst; per-counter
  counts/ms/max: dock, options, render, submit, present, icon-upload, notif-measure, files-cmd, off-loop-then,
  hypr IPC…), a `memory map` line (top mappings) and a `memory:` line (rss, thumbs, desktop chains, clipboard
  images, notification pictures on their way, bar icons layers, symbols, files windows' chains, minimized).
- A stall of 100 ms or more logs `loop: stalled N ms (…): what +ms, …` — the `perf::mark("…")` steps the loop
  did since the tick before (the renderers' making, surface configured/pipelines/fonts, bar text, notif
  measure, desktop reload, apps landing). Mark a new slow step with `crate::perf::mark`.
- The apps index logs `indexed N entries + M home files in … (scan, icons: read/rasterized, resolve (N walked),
  name, read, placeholders, pack open/close, cli, folders, save, files)` — a run's first always at info, later
  ones when over 1.5 s. Each icon loader logs what it loaded (`icon paths: N names for <chain> (fence …)`):
  "walked" or "dropped" at a normal start means the resolution cache is not serving — find out why.
- The frame's own steps are marked (render, acquire, text, submit, present, presented), the landing's
  (`set_icons`: icon texture, icons now, icons bind) and refilter's (ranked, install hits, grid): a stall line
  at a start says where a first frame went (on GL: the texture, the uploads, the submit, the first present).
- The rig: `~/.cache/golem-nested/host-rig.sh <tag> <bindir> [VAR=v…]` (nested headless Hyprland + the dock on
  a private bus, ON the host via `hyprctl dispatch 'hl.dsp.exec_cmd("bash …")'`), `host-dock.sh` restarts the
  dock alone, `~/.cache/golem-stress/shell-stress.sh <tag>` = 14 scenarios with three meters (ctl latency, the
  compositor's frame cadence, the perf line). `VK_DRIVER_FILES=/dev/null` forces the GL path (the MacBook's).
Design rules that came out of it (keep them):
- A burst from a channel lands in ONE loop turn: inboxes only queue, a 0 ms timer drains in batches
  (thumbnails, desktop pictures, notification events, app icons 32 now + 8 a frame).
- Pictures are not kept in RAM for a re-upload: the bar's one icon array (`options_icons.rs`) is written a
  layer at a time and its owners re-request on eviction; notification pictures live in their files
  (`image_file`), the chain made off the loop; menu symbols are one map (`App::symbols`), from the 128²
  mip on; the loader's RAM cache keeps twelve tiles.
- The figures (the bin, Golem Files' folders, the actions' symbols) made off the loop after the landing go into the
  set still waiting for the GPU when there is no renderer yet (`figures_fill`, `pending_icons`): on a GPU that opens late,
  as the MacBook's, dropping them left those tiles blank. Rig for that order: `WAVERUNNER_NO_FIGURES_AHEAD=1` and a sleep
  at the top of `warm_gpu`.
- The GPU (device + pipelines) and the fonts are opened on threads ahead of the first frame (`warm_gpu`,
  `warm_fonts`); a surface whose renderer is not there yet keeps its configure and runs it again, one surface
  a turn, when the GPU is in (`gpu_not_ready`/`gpu_waited`) — never a join on the loop.
- On the GL backend the dock's icon array is made whole once and kept across landings (`grow_whole`): a
  growth there is an allocation, a zero fill and a copy (400 ms–1 s on a Haswell).
- The icon disk cache names a tile by the icon file's CONTENT (a new system moves store paths), remembers
  store files' hashes by real path (`hashes.tsv`), keeps the index's tiles in one `pack.bin` read once a
  start (rewritten only when the set changed), and caches the unplated carriers and the fixed figures too.
  Measured notification rows are kept between runs (`notif-measure.json`).
- The icons' tone is settled BEFORE the loaders spawn (`look::set_icons_dark(palette::icons_dark())`): set
  late, every loader started in the built-in dark and a light machine indexed twice at each start. The icon
  name → path cache is one file PER FENCE (`icon-paths-<fence>.json`): the dark and the light theme chains
  live side by side; one shared file had them dropping each other's at every start. A cached path is taken
  without a stat; one that vanished is walked again once when its tile is named.
- The indexer sends the apps first and the home walk after (`IndexEvent::Apps`, `IndexEvent::Files`): the
  dock's icons never wait for the walk (0.4–1.7 s cold on the MacBook).
- THE SMALL TIER (`--features icons-128`, `waverunner-daemon-small`, picked at install time by the home-manager
  option `programs.waverunner.smallIcons`; Golem sets it for light effects or under 6 GB): `ICON_SIZE` 128 and
  every constant made from it. A quarter of every tile on disk, in RAM, on the GPU and in every upload; at a
  scale of 1 nothing on screen meets more than 128 texels of an icon. Producers that fix 256² (the plugin's
  minimized pictures) are halved on the way in; tests know the tier. Build it beside the full one with
  `--target-dir target-128` (a features change rebuilds the crate).
THE DOCK AT REST (2026-10-30, after reading Omarchy, whose rule is "long-running code reacts to events; polling is the
last resort"; the whole study is Golem's `docs/omarchy.md`): `tools/perf-guard/rest-check.py` measures the dock on an
empty workspace against a budget (wake-ups, CPU, processes started — counts, the same on any machine) and fails over it;
run it after anything that adds a timer. `tools/perf-guard/churn-check.sh` is the same for a busy dock (boxes, gear, Files,
quick controls opened and closed; the loop's own stall counter). 100.7 wake-ups a second and 0.60 % of a CPU became 12.6
and 0.13 %:
- The loop's meter is not a timer (`perf::TurnMeter`, calloop's "the poll came back"; `perf::turn_ended` from the loop):
  it times whole turns; it was a 25 ms timer, 40 wake-ups a second to measure the others.
- `GolemSettings::load` reads and parses the file only when its inode, mtime or length changed (it was read twice every
  2 s on the loop for the desktop names' veil, and on many more questions). Ask it freely.
- A probe's answer goes to a file in memory, read once at its end (`audio.rs::probe`): `pw-dump` writes a line at a time,
  6000 wake-ups a dump through a pipe. Do the same for any tool that prints much and slowly.
- USB is told by the kernel (`usb_watch.rs`: its uevent socket; no privileges, no daemon), for the mounts' and the
  scanners' workers, each with a slow look behind it; it was 20 sysfs reads a second and two wake-ups every 3 s.
- Media and Bluetooth are told by the bus (`collectors/bus_wait.rs`, tested on a private bus with fake services:
  `tests/told_by_the_bus.rs`): they asked every 1 s and 3 s, each question waking the bus, the player and us. A playing
  track is still read every second (its position moves with no word). ⚠ a zbus `MessageStream` left unread hangs the
  connection: every wait goes through `bus_wait::next`.
- The zone poll (`zone_poll_arm`) keeps its 800 ms only while someone is touching something or a colour capture brought a
  frame lately; nobody for 3 s (`lighting_is_quiet`, the idle protocol): 4 s, and a look at once when a hand comes back.
  Each tick is two IPC round trips, which wake the compositor too.
- Not worth it, measured: `MALLOC_ARENA_MAX=2` (175 against 176 MB), `malloc_trim` (6 MB of 177).
THE POWER MODE (`power_mode.rs`, Omarchy's `omarchy-powerprofiles-set`): `power_mode::follow` from the brain's metrics, on
a change of source only: performance on the charger, balanced on the battery, unless the owner picked another for that
source (`settings.power_charger/power_battery`, kept by `power_mode::picked` from the control panel and the gear page).
Rig: `debug-desktop "power battery|charger"` (the next look at the machine puts the real source back). ⚠ in a test rig
it is REAL on the machine's daemon. Measured on the dev box on the charger, balanced then performance: a small job right
after idling 31.8 → 13.7 ms, one thread 3.20 → 2.26 s, all 6.58 → 4.84 s, a build of this crate 120.9 → 98.0 s; 44 → 51 C
at rest.
A SPINNING DISK (2026-10-31, the ASUS X550LC; the night's whole account is Golem's `docs/omarchy.md`): what counts is how many
little files a start touches, each one seeks; `/sys/fs/cgroup/**/io.stat` says who reads, `strace -f -T -y` from the dock's first moment
which files on which thread. What came out for the dock: a machine with no usable Vulkan remembers it per graphics stack and card
(`renderer::GlOnly`, `~/.cache/waverunner/gpu-gl-only`; 3.9 s at each start); a font system opens EVERY face flagged monospaced, so
`font_index::load` leaves the flag on the generic family and `MONO_FALLBACK` only (104 files, the first frame waited 5 s); the power modes
are asked on the bus (`power_profiles.rs`): `powerprofilesctl` is Python, 1258 file opens at each start. Never add a Python tool to what
the dock runs at start; ask its daemon. Golem's side: Mesa's shader cache as one file (session variables; the dock's GL shaders were 10 to 15 s
at login). First frame 69 to 74 s → 53 to 56 s from the kernel's start, the dock's reads at start 205 → 113 MB. What is left on the loop
after the first frame is the first surfaces (1.2 to 1.6 s each there).
Numbers to keep (2026-10-29): dev box rss 263 → 153 MB, first turn 384 → ~110 ms, index 303 ms one pass,
0 walked; MacBook (HD 5000, GL) boot-to-userspace 1m46 → 10 s, apps index 9.6 → ~1.3 s (pack close 885 → 24
ms), first turn 1.6 s → a few turns under 400 ms, the icons landing before the home walk. (A MacBook boot at
800 MHz = PROCHOT not released — check `rdmsr -p0 -c 0x1fc` bit 0 before trusting its numbers.)

## Non-negotiables (don't revisit)
Persistent daemon (no per-invocation spawn); fixed-size layer surface (animate content, never
resize the surface); hotkeys are compositor-side (ctl writes the socket); pointer-reveal is a
thin surface-side input strip; all animation dt-based (test 60/144Hz).

## Seeing the UI (visual verification)
There is no headless renderer — a UI change is only "verified" once looked at on the live
Hyprland session. Use the **`verify-ui` skill** (`.claude/skills/verify-ui/`): it builds,
restarts the daemon with the new binary, optionally reveals a surface, and `grim`s a screenshot
to `/tmp/waverunner-verify/` for you to Read. `--reveal open|dock` drives the launcher/dock;
`--reveal clip|clip-detail|notif` force-open the OPTIONS boxes via the daemon's `debug-*` ctl
verbs (`waverunner-ctl debug-clip|debug-clip-detail|debug-notif`). The topbar is still
pointer-only — have the user hover it, then capture with `--no-build --no-restart`. Prefer a
tight `--geom "X,Y WxH"` crop over full-screen to save image tokens (the boxes hug the edges).
Design source of truth for the OPTIONS surfaces = the HTML mockups in `~/*-mockup`.

## Compositor
Custom **Hyprland 0.55.4 with a Lua dispatch API** (`hl.dsp.*`), not stock. Window actions live
under `hl.dsp.window.*`; wrong names fail silently. See `docs/hypr-api.md` before writing any
new `hypr::dispatch(...)` call.

## Where things live (jump, don't grep)
The big daemon files are cohesive but long — go straight to the function:
- `main.rs` — event loop, App struct + init, `refilter` (section routing), channel wiring.
- `options.rs` — OPTIONS topbar pills (window/clock/controls), hit-testing, `options_text_color`.
- `clipboard.rs` — clipboard OPTION: capture/serve worker, history, box + `push_clip_detail`
  (metadata detail view/animation), `serve_newest_clip` (keeps newest pasteable), link
  enrichment (detect/snapshot/hero — see the link "share card" section).
- `unfurl.rs` — opt-in link unfurl worker (`link_unfurl`): curl + oEmbed/OpenGraph → `og:image`.
- `notif.rs` — notification OPTION: bell/DND, card rendering, footer, content preview.
- `renderer.rs` + `shaders/*.wgsl` — wgpu pipelines; frosted glass (`box_backdrop.wgsl`), SDF
  rounded rects, separable blur, neumorph/edge shadows, icon atlas.
- `animation.rs` — `lerp`, `ease_toward` (exp approach), `Follower` (damped spring / AGUA body).
- `install.rs` / `applier.rs` / `nix.rs` — declarative install flow + nixpkgs index.
  THE FIRST SESSION'S INSTALLS (2026-12-15; Max's notes of 11–13 Dic): an app asked while the system waits for a
  restart (`install::system_waits_for_restart`: the profile is not `/run/current-system` — golem-rebuild builds for the
  next start while the owner's account waits for its name) is BUILT FOR THE NEXT START: its tile says "After restart",
  ring full and still (`PendingInstall::arriving` = this boot's id, `animates`/`wants_rescan` false: no frames, no 2 s
  scans), its managed entry is marked (`ManagedPkg::arrives`) so no terminal tile is made for it (`managed::Snap::arriving`),
  the resolve takes no guess for it (`tiles_resolved`), and the restore keeps it — at rest in the same start, landing
  where it was dropped after the restart (`restore_as`). With no sidecar yet (a machine's first app) the snapshot is the
  list's less the tiles still building (`managed::listed_snaps`): none gets a terminal tile while it builds. The apply's timeout counts BUILDING only: the helper's wait for
  `/run/golem-rebuild.lock` behind the first boot's build (its `flock` blocked in `/proc/locks`, in the
  `waverunner-apply.service` cgroup) is not counted (`applier::BuildClock`). The package index is never saved without
  its icon hints (offline, `nix-locate` absent): an older whole one is kept, and the hints are asked again at a search
  once the network answers (`nix::refreshed`, `hints_again`).
- `pkg_page.rs` — AN APP'S PAGE IN THE BOX (Max, 2026-10-29: "if click or shift on an app, instead of
  drag it to install, i want the app to take the whole box… intall the app, websita (or more info) and…
  some info about the app"): a click, Enter or Shift (`box_shift`) on an Install cell — a package or a
  catalog webapp — gives the box to it (`SearchState::page`, `page_open`; drawn in the control panel's
  place, `panel_draw` → `page_draw`, eased by `App::page_mix` as `panel_mix` is, the results pushed down
  behind it): ‹ Back at the top left, then ONE CENTRED COLUMN (Max, 2026-10-30: "i want it centered"),
  across and down the room left (`page_area`: under a dock on the left or the right the band runs down the
  card's side and is kept out; `COLUMN` 560 wide at most): its icon (the package keeps its entry while its
  page is up, installed or not — `page_package`), its name (the app's own, `pkg_names`), "package · version ·
  licence · App to install" (`package_facts`: the package only when the app is called otherwise, "App to install"
  only while it is not on the computer) (a webapp:
  "host · Web app"), what it does (two lines), the buttons as a centred row and, faint, its long description
  (`LONG_MAX` 6 lines). THE BOX CLOSING — off the screen or into the dock — sends the page away (and an
  open More: `sync_surface_state`, any target but Open; Max, 2026-10-30: "el dock se tiene que resetear
  cuando se cierra, siempre"). The CONTROL PANEL sends the page away (`toggle_panel` → `page_close`; `page_up` is
  false under it): the page had taken every click while it stood under the panel. Buttons Install (Installing… /
  Installed; a webapp installed: Open) · Website (the package's homepage; none: More info =
  search.nixos.org) · Try (a package built and run — Starting… while it builds, the page stays —, a
  webapp opened; not once installed or while installing). Escape, Backspace, Shift or ‹ Back go back;
  a letter typed goes back and types; ←/→/Tab walk the buttons, Enter/Space press. Install and Try are
  the drag's own (`start_pending_install`, `install_webapp`, `start_launch`, `launch_webapp`): apps
  never leave the box. WHAT A PACKAGE IS (`nix::details_of`, on a thread of its own — `Request::Details`
  → `Event::Details`, `PkgDetails`): the DETAILS FILE beside the index (`nixpkgs-details.tsv`, the
  flake's package-index jq writes homepage, licence, mainProgram, longDescription — reaches an install
  with the Golem pin); else what nix said before (`~/.cache/waverunner/pkg-meta/<attr>.json`); else nix
  ASKED — `nix eval --offline --expr` of `(import <nixpkgs> {…})."<attr>".meta` through META_FLAT: the
  nixpkgs this computer installs from, never the network (`nixpkgs#…` was the registry's, on the dev box
  GitHub's nixpkgs-unstable, downloaded; 2026-10-29), ~0.4 s, 10 s at most — and kept; the description
  falls back to the index's.
- THE INSTALL ROW'S SPEED (2026-10-29, Max: "the result takes a little while to show up, and the icon
  even more"): the rank thread only ranks (`index_and_rank`, 1–5 ms; a query asked is not asked again
  while it is ranked — `App::pkg_asked`); the ICONS are a thread of their own (`hit_icons`, readied by
  `IconJob::Warm` as the index loads): what is on this computer first — the theme, else Flathub's and
  the store's icons fetched before (`downloaded_icon` with no budget) — sent `ICONS_TOGETHER` (6) at a
  time or `ICONS_WAIT` (12 ms) after the first, a newer request taking over between any two; what must
  be downloaded goes to a thread of its own (`fetch_icons`, one by one, the newest list only), so a
  download for an older query never holds the newest one's icons back. The dock keeps each package's icon BY ATTR (`install::PkgIcons`, a layer of the
  reserved tail a hit): an app keeps its icon from one answer to the next (they were all cleared at
  each answer, every cell the installer box until all came at once); only the ones it lacks are asked
  (`Request::Icons`). `debug` logs say "pkg rank … in", "pkg icons … at".
- THE INSTALL ROW AND "MORE" (2026-10-30, Max: "i searched for krita… i get krita-plugin… i want chrome
  not the other ones… the more common ones and then a… 'more'… no queremos que paquetes usados terminen
  en more"): `nix::tiers` splits what a query found into THE ROW (`Event::Ranked::main`, `ROW_MAX` 6) and
  the rest, under a "More" plate after the row (`install::PKG_MORE_ID`, `push_pkg_more_cell`: the
  installer box dimmed with the word on it, "{n} more" under; drawn in `content.rs` from
  `FrameInput::more_cell`); a click or Enter opens it for that query (`SearchState::pkg_more_for`,
  `pkg_more_open`) — any other query or the box closing shuts it; not draggable. USE decides: each
  package's share of real machines (`assets/pkg-popularity.tsv`, parts per 10 000: the higher of Debian
  popcon and Arch pkgstats; `tools/pkg-popularity/gen-popularity.sh` regenerates it, names that differ
  in `aliases.tsv` — "code" is vscode; vendored: the dock goes on no network). The rules, the
  real-index check (`QUERIES=… cargo test --release -p waverunner-daemon rank_the_real -- --ignored
  --nocapture`) and the tests are in `nix.rs` at "THE ROW AND MORE": a used program typed whole first,
  names starting with it (typing ahead: ghostscript AND ghostty), a word of a name, apps by a name inside
  or by what they do ("office" → libreoffice, "browser" → firefox) when no used program has the name;
  never a PART (`is_part`: lib…, a library, bindings, plugin, driver… — counted wherever needed) unless a
  named program's own (docker's plugins), a BUILD of a program found (`variant_of`: vlc-bin, python313),
  an offshoot far less used (krita's plugin). A Python app's pname is `bare_name`'d. The rank answers
  TWICE: names (and the descriptions of the broadly used) at once, then after `MORE_AFTER` (250 ms of
  no typing) every description that SAYS each word typed joins More (`described`: words, never the
  matcher's letters in order — "buscaminas" found rdiff-backup that way, 2026-12-13; what has only the
  letters typed somewhere is found nowhere, and nothing found is "No results"). A package's icon is its own or a VARIANT's
  program's (`icon_candidates`: `-bin`… only — chrome-export had Chrome's). A FAILED install tile is
  not on the list (`restore_install_state` stages only live ones; the krita of 2026-10-26 hid krita for
  good) and Install on its page or a drag retries it (`retry_failed_install`).
- `pkg_names.rs` — THE APPS' OWN NAMES in the shell's language (Max, 2026-12-13, Spanish: "buscaminas" never found
  GNOME Mines): what each app is called in en es fr de it pt pt_PT and the words its translators gave a search, from
  its .desktop/metainfo via AppStream — Flathub's and Debian's catalogues matched to the index by the desktop file
  both launch (the package's own app, never a helper or a library's demo), the well-known ones no desktop file finds
  by a curated table (`tools/pkg-names/aliases.tsv`: firefox, chrome, steam…), vendored as `assets/pkg-names.tsv` by
  `tools/pkg-names/gen-pkg-names.sh` (regenerate with the index). The words are the apps' authors' and translators':
  `assets/pkg-names.NOTICE.md` (the terms; its counts follow a regeneration) and `pkg-names.sources.tsv` (where each
  app's came from, written by the generator), both installed to `share/doc/waverunner/`. An Install cell, its page and its installing tile
  SHOW that name (`shown`: "Minas", the grid's name once installed; the page then names the package first); the
  rank FINDS by it (`Used::named`, read again when the language changes): the own name fits at most as a name typed
  ahead (common words — "Calculadora" — must not leave the others out), its words as `Fit::Keyword`.
- `hypr.rs` — all compositor IPC (dispatch + JSON reads).
- `panel.rs` — the control panel: THE APPS GRID of settings (2026-11-07, Max: "que se parezca y comporte
  como el grid de apps"; one grid, fixed order kin beside kin, as wide as the card, the card cut to its
  rows — sections and a taller card were tried and refused the same day); an open setting's content is
  `open_content`: Scale and Resolution from `display.rs`, every other setting from `controls.rs`, and
  the GEAR BOX'S PAGES HOSTED (2026-11-07, Max: "the banner box should be the quick settings, the more
  should be on controls"): Wi-Fi, Bluetooth, Battery, About Golem (`PageKind::About`), Storage,
  Processor, Memory, Graphics are `hosted_kind` labels — `App::gear_host` points the gear engine at the
  open setting (`gear_page`, `gear_rect` = `panel_host_rect`, `gear_ptr` = the dock's pointer, keys via
  `gear_wants_keys`, the page drawn by `push_gear_page_at` into the panel's clipped parts, the card cut
  by `host_trim`); the banner box's own page is the quick settings and "More…" → Controls; a readout
  pill still opens its page IN THE BOX (sending it to the dock was refused: "it opens the dock right
  away. wtf") — one page at a time on the engine, so hosting shuts the box and the box folds a hosted one.
- `controls.rs` — THE OTHER SETTINGS (2026-10-13): what each one shows open and what a click on
  a choice does, in the idiom Scale and Resolution set — a subtitle, then groups of choice pills,
  the one in use lit (`ControlView { subtitle, groups: [Group { caption, key, width, choices }] }`).
  A worker thread (spawned at the first read, asleep otherwise) reads the machine (`read(label)`)
  and carries out a pick (`apply(key, value)`); every program it asks (`wpctl`, `pw-dump`,
  `nmcli`, `bluetoothctl`, `powerprofilesctl`, `gsettings`, `golem-brightness`, `xdg-mime`,
  `awww`, `locale`) is ended at 4 s (`finish`). The panel asks for a read when a setting opens
  (`control_due`) and after each pick; a pick is lit at once and the read confirms it. The keys
  that are the UI thread's (`ui_key`: `night` → `set_screen_temperature`, `dnd` →
  `toggle_notif_mute`, `open` → the gear box's page via `stats_show_page`) are run in
  `App::control_pick`. WHERE A CHOICE LIVES: the compositor's (keyboard layout, natural
  scrolling, pointer speed) follow the display settings' three steps — live `hl.config`,
  `~/.config/golem/settings.json`, the generated `settings.lua` (`GolemSettings::input_lua`);
  the SESSION's (language, time zone) are saved there too, handed to every app the dock starts
  (`launch::launch_env`), written for the next login (`~/.config/uwsm/env`, a marked block) and
  taken by the shell itself at once (`i18n::init`, `adopt_zone`); the rest belong to their own
  services (PipeWire, NetworkManager, dconf…). A `settings.json` written by something else — the
  installer seeds language, zone and keyboard — takes effect as the dock starts
  (`controls::reassert`). TIME ZONE is chosen in three folded steps (region → the hour the clock
  should show there → the place, a screenful at a time; `ZonePick`). Pointer-free:
  `waverunner-ctl display show <setting without spaces>` and `display pick <group> <n>` (both
  counted from 0; a pick of a place that is not there logs what is). ⚠ in a test rig these picks
  are REAL for what is not the compositor's: never pick volume, Wi-Fi, Bluetooth, dark mode or a
  power mode from a rig that can reach the live session's PipeWire or buses.
- QUICK CONTROLS (Max, 2026-10-13, Super+H → `waverunner-ctl fast-controls`): FAST LAUNCH for the
  control panel's settings — the same card, motion and ranking (`fast_launch.rs`,
  `FastLaunch::controls`): it opens on the three settings used most, each as ITS PILL as on the control panel
  (`App::fast_pills`, `content::FastPill`; round sign pills were tried and taken back the same
  day): the front one a size up, lit and ringed, its name dimmed with what was typed bright; the
  two at its sides slide out from behind it as the icons do; names match in the shell's language and in English, then by keyword; ties
  go to the setting used most (the settings panel's own standings, `Panel::use_count`). Enter (or a
  click) opens the one in front IN A BOX OF ITS OWN mid-screen (`fast.boxed`, `App::quick_open`):
  a third `Panel` in solo mode (`Panel::solo` — no field of pills, only the open setting, drawn by
  the same `open_content`/`draw_open`), growing out of the card, as tall as its content
  (`quick_rect`), on the dock's colour nearly solid (`content::QuickDraw`). A click on a choice
  picks it (`quick_click` → the same `control_pick`); Escape, a click outside or Super+H again
  folds it. A setting made of PICTURES — Wallpaper (Max, 2026-10-13) — takes nearly the whole
  screen (`QUICK_WHOLE`) and shows each as a preview (`controls::Group::tiles`, `Panel::flow_tiles`:
  as many columns as make them the biggest with every one still in the box; `PanelDraw::images` →
  `App::picture_layer`, the Files thumbnailer's textures, each fitted by its own shape); big
  pictures' previews are kept in `~/.cache/waverunner/previews`. For this the DOCK SURFACE is now
  never shorter than the screen (`scaled_surface_size`; everything else is laid out from its bottom
  edge). ZOOM: Ctrl +/−/0 while fast launch or the quick controls are up make the card and the
  box bigger, smaller, as shipped — one zoom for both (`settings.fast_zoom`, `App::fast_zoom`,
  `zoom("fast", …)`; `debug-desktop "zoom fast in|out|reset|<n>"`). THE KEYBOARD in an open setting (the box's AND the control panel's): the arrows and
  Tab walk the choices (`Panel::key_move`, a ring where the keys are — shown from the first key
  on), Enter or Space picks (`key_pick`); a setting chosen in steps moves the keys to its newest
  group (`key_follow`). Pointer-free: `fast-controls`, `debug-query <letters>` types, `debug-query <letters>!`
  also presses Enter, `display pick <group> <n>` picks in the box, `display key
  left|right|up|down|tab|enter|escape` presses a key there (or on the panel's open setting).
- `i18n.rs` + `tools/i18n/` — THE SHELL'S LANGUAGES (2026-10-13). Every visible string goes
  through `tr("English")`, a sentence with values through `fill(tr("… {name} …"), &[("name",
  &v)])`; the catalogue is `assets/i18n/<tag>.json`, built into the binary (Spanish, German, French, Italian
  and Portuguese — Brazil's `pt`, Portugal's `pt_PT` — are each whole and required by the tests since
  2026-12-15; `es_ES` holds only Spain's own words, laid over `es`).
  The language changes live (the control panel's Language). A string that is ALSO an id (a
  setting's name, a menu's row, a stored marker like the card's "Voice note") stays as written
  in its table and is translated where it is drawn. `tools/i18n/README.md` has the tools
  (`scan.py` finds what is not wrapped, `apply.py` wraps, `extract.py --missing es.json`) and
  `WAVERUNNER_I18N=pseudo` (every translated string between « »). `cargo test` fails on a
  `tr("…")` missing from any of the six (`every_translated_string_is_in_every_language`; what a table
  hands `tr` is held to Spanish by its own test, the rest to Spanish's strings).
- `modules.rs` — MODULES: the catalog (`assets/modules.json`) and its Apply
  (`App::modules_apply`, 2026-10-13): each package goes through `start_managed_install` /
  `Request::Remove` — the drag-install pipeline, so a module is ONE rebuild — a web program is
  its catalog webapp (`webapp_slug`), the task pill counts the programs home (`ModuleJob`,
  `module_program_done` from `nix::Event::Done`) and a notice says how it ended. The system a
  program needs beside its package (Steam's 32-bit graphics, Docker's daemon…) is Golem's
  `system/Modular/desktop/app-setup.nix`, keyed on the installed packages' names.
- `display.rs` — LIVE display settings (scale, resolution): reads the screen (`j/monitors`),
  applies an `hl.monitor` rule at once, saves the owner's choice to
  `~/.config/golem/settings.json` + the generated `settings.lua` that Golem's `hyprland.lua`
  runs last (so it is there at compositor start, dock or no dock). A resolution is only
  TRIED: it goes back after 15 s unless kept, and is saved only then. Pointer-free:
  `waverunner-ctl display [scale <n>|mode <WxH[@Hz]>|keep|back|reset|show <scale|resolution>]`.
- `transition.rs` — a scale change is DISSOLVED, not shown bare (every client redraws on its own
  frame and the compositor slides each layer surface: it read as the screen jumping). A still of
  the screen (`wlr-screencopy` → plain shm overlay layer, namespace `golem-transition`, no input)
  covers everything, the change is made under it with compositor animation and our own motion
  snapping, then the still fades out (`wp_alpha_modifier_v1`). The still's size at the NEW scale
  is committed just before the change so it never shows magnified. Any failure → the change is
  made bare; the still cannot outlive 2 s. `App::dissolve(output, new_scale, then)`.
- `lock_notes.rs` + `palette::lock_face` — THE STANDARD LOCK SCREEN's dock side (2026-11-27; the study "The Standard
  lock screen"; the lock itself is Golem's `home/idle.nix` + `golem-lock-feed.sh`): every notification that arrives is
  noted as `<ms>\t<app>` (`notif::app_shown`; never its text; not an echo, a quiet app's or a transient one) in
  `$XDG_RUNTIME_DIR/golem/notified`, the newest 100, and the lock screen counts those since it locked; the lock's file
  (`hyprlock.conf`) also carries its words in the owner's language (`$golem_caps`, `$golem_sleep`, `$golem_fp`), the
  clock's 12/24 (`$golem_time`), the layout after the field's word while there are two or more (`$golem_layout`), the
  switches of Controls → Lock screen → "On the lock screen" (Music · Notifications on, Weather off: `lock_media`,
  `lock_notes`, `lock_weather` in settings.json; each pill its own switch) and the locale for the day (`$golem_locale`).
  A keyboard, clock or language change writes it again (`lock_screen_refresh`).
- `kit.rs` — THE KIT (Max, 2026-11-05: "quiero full consistencia"; the sheet
  https://claude.ai/artifact/QSig7uAfBuGvzASySGNNEg): one form per job for every surface but the card —
  the switch (36 × 20, the accent when on, centred, the row switches it), the row under the pointer (the
  ONE MENU's accent tint, `row_tint`), red only for what cannot be undone (`danger`, the menu's red; asked
  in place on its quiet ground, `danger_tint`), the palette's warning colour for a problem (`warn`).
  Take sizes and signal colours from here; never a colour of a surface's own for these.
- `eq.rs` + `eq_page.rs` — THE EQUALIZER (Max, 2026-11-10: "quiero el estándar de la industria"; lab
  https://claude.ai/artifact/Pz4nbBHkVaEFSyg8X7hSMG): one per OUTPUT (node name), two doors — the gear box's
  Equalizer row under the output (`quick.rs`: its page = the switch, three TONE CONTROLS — bass, mids, treble = the
  1st, 3rd, 5th bands, `Item::Level { middle: true }` filling from 0 dB —, presets ticked, More… → `show_control`)
  and Controls → Equalizer (`eq_page.rs`: output words, on/off, THE CURVE — `Group::eq: Curve`, drawn by
  `Panel::flow_eq`: 20 Hz–20 kHz log × ±12 dB, the model's factory tuning dotted, numbered points; a press takes a
  point (`eq_press`/`eq_drag_to`/`eq_release` → `EqEnd`, the sound follows the drag through `eq::live`), the wheel
  over a point sets its width (`eq_wheel`), a click between points folds nothing —, the band's shape, presets,
  what was lowered). WHERE IT RUNS: inside the output's own node as `audioconvert.filter-graph.1` (over graph 0 =
  Golem's model tuning, `system/Modular/desktop/speakers`), builtin `bq_*` + `linear` only; `pre` = minus the
  curve's highest boost (a boost never pushes a peak past what came in). KEPT in WirePlumber's state file
  `$XDG_STATE_HOME/wireplumber/golem-eq` (`[golem-eq]`, `node=json`), which Golem's `equalizer/eq.lua` reads to put
  it back when the output appears. LIVE: `eq::live` = a thread keeping the newest wish, `pw-cli set-param <id>
  Props` — the whole live graph (`live_graph`, every band named) once per node, then controls only (`controls`).
  Factory curves from `/etc/golem/speaker-tunings.json` (`GOLEM_SPEAKER_TUNINGS` for a rig). Numbers are written
  without the locale (es_* LC_NUMERIC breaks SPA-JSON and ffmpeg). Rig with sound: an isolated PipeWire +
  WirePlumber (no ALSA monitor, a file-backed `api.alsa.pcm.sink` named `…HiFi__Speaker__sink` with the 9i's
  `alsa.components`) and the rig dock started with `PIPEWIRE_RUNTIME_DIR` at it and `XDG_STATE_HOME` beside it:
  every pick is then MEASURED on the file (a sink's monitor is tapped BEFORE the in-node graph — useless here).
- `stats.rs` — THE GEAR'S READINGS (Max, 2026-11-17/18; mockup https://claude.ai/artifact/WcfLMZ9odYsXr8Pkfk6Sgn, "C"):
  the readings fan out of the gear as ONE STRIP, `READING_GAP` after it, a SLOT a reading (`stats_pills`, the pitch
  `stats_slot_w` = the pill's height + `SLOT_AIR`, `STRIP_PAD` at its ends), the symbol alone, TINTED PASTEL in how its
  reading stands (`pastel`: the ink with `PASTEL` 0.28 of the state's colour, 0.46 on a light ground; sRGB, the bar's words are; `Signal`: blue connected/plugged, green on and fine, yellow worth a look, red off or at the limit —
  fixed "pure traffic light" colours, a dark and a light set; `Measure` + `decide`: worse at once, better only
  `SETTLE_POINTS` past the limit; limits in `stats_readings`). The pointer on a SYMBOL (a pill's height square round
  it, `stats_symbol_at`) resting there `OPEN_AFTER` (0.3 s) opens its slot to the right and LIGHTS it as it opens
  (`stats_lit_wash` × the slot's `g`, lighter on any ground; nothing lit during the rest — Max, 2026-11-26) (`stats.opened`, `g`: its words `WORDS_GAP` past the symbol — the number, the Wi-Fi's name and
  signal ("HOLA · 78%", `net::pill_facts` asked off the loop), "Disconnected" / "Off" / "On" / the device's name / "No
  reading" — the slots after it pushed along), at `OPEN_RATE`/`CLOSE_RATE` (120/80 ms); leaving the symbol, either
  way, closes it (`update_stats_symbol`, re-checked as the slots move under a still pointer). The symbol never moves
  as its slot opens. THE WHEEL opens the box on the page of what the hand is on — the gear's over the gear, a reading's
  over its slot (`stats_wheel_page` → the click's `stats_page_at`; Max, 2026-11-26). The open box's band keeps today's figures beside the tinted symbols (`band_w`, `stats_centres`).
  Rig: a nested compositor + `vptr.py` (real pointer moves), see scratchpad `gprig/`.
- `card/strip.rs` — THE CARD'S STRIP (Max, 2026-12-09: "que la píldora de la tarjeta pase a verse como se ve y funcionar
  como funciona la píldora del engranaje"): the hand on the card's pill (`PillId::Clipboard`, or the long one under it) slides
  ONE STRIP out of it (`PillId::CardStrip`), the gear's readout's twin with the gear's numbers (`stats.rs`' slot pitch, air,
  `OPEN_AFTER`, rates, lit wash, type): a slot per button of the card's head in its order (`view::Foot::ALL`, its symbol
  `Foot::strip_icon` measured from the font, its name `strip_name`; Memory's slot says the window's PROJECT and its status
  when it has one — `card_project_words`, what the old long pill said on hover). Rest 0.3 s on a symbol = it opens with its
  name and lights; a click (or the wheel, the gear's sign) = the card out under the bar on that page (`card_banner` +
  `card_show`), the page showing again = away; held out while the card hangs from the bar (the other symbols at `AWAY`).
  A screenshot's preview, the held Print key's sign and a dictation are the card's pill itself, grown (`card/moments.rs`,
  2026-12-10): the strip does not come while they are. Rig: `card strip [out|in|<n>|rest <n>]`.
  RULES the rig and a review taught (2026-12-09): its symbols are drawn IN the bar's pill pass (`push_card_strip`), so a
  strip something took off the bar draws nothing; it covers only while it is on the bar and never what comes out over it
  (moments, live, capture, power, timer pills); the hold (`LEAVE_HOLD`, 0.5 s) is for crossing air — the hand on another
  pill folds it at once, and folds a card hung from the bar too (that card came out under a still hand and never got a
  leave); out only for the hung card, it goes with it (shut at once if it was under the card); listed AFTER the pill so
  a click where they overlap is the pill's. The gear's readings draw only while its readout is laid out
  (`options_pill_laid_out`).
  Next (after the ISO): the card's own head drawn as this strip; the title bar's card button = this (despues-del-iso.md).
- `card/band.rs` — THE CARD'S HEAD IS THE STRIP (Max, 2026-12-09: "ahora hacé que la cabecera de la tarjeta sea la tira"):
  the card's row of buttons is the strip's band (`view::Band`, `band_slots`, `BAND_ROW` 23 = the bar's pill at 28): the
  strip's slots, pitch, symbols and type, flush at the card's top on the card's own ground (the gear's open box has no pill
  under its band); rest `OPEN_AFTER` on a symbol = its slot opens with the page's name and lights (state + tick here, words
  measured with the bar's renderer); the page up at full ink, the rest at `view::AWAY`, the one under the hand full. The
  round buttons, the Memory word and the up-arrow are gone (`Foot::icon`/`round`, `Icon`, `card icons`). HUNG FROM THE BAR
  the card stands where the strip stands out (`card_banner`: x = the strip's left, y so the band lies on the strip's
  symbols): with the bar unpainted the bar gives it that stretch (`in_bar`) and the band IS the strip, pixel for pixel; with
  the bar painted (opaque) the band lies under the bar's own strip, in the same place. A click on the page already up there
  puts the card back (the strip's rule; on a window it goes back to the session, as the arrow did), and a hand still on the
  band when the card goes is told to the bar (`card_let_go` → `options_update_hover`) so the strip stays under it.
- `card/moments.rs` — THE CARD'S MOMENTS (Max, 2026-12-10: "quiero que la píldora de la tarjeta sea más interactiva…
  cuando se saca un screenshot, se copia algo al clipboard, se graba algo o se pasa algo de voice to text… que la píldora
  madre 'mute'… unificar el look and feel"): the card's pill does what the gear's does for its moments, WITH THE GEAR'S
  PARTS (`moments.rs`' `Look`, `push_plain_pill`/`push_moment_ground`/`_symbol`/`_words`, `push_gear_glyph`, `back`/
  `front`, `MORPH_SIZE`, `WORDS_HALF`, `FLY_AFTER`, `HOME_AFTER`; the glide; `VALUE_PX`/`ICON_PX`): the card's symbol
  shrinks as the moment's grows into its place and the body stretches open to its words; one body at a time, what
  outranks takes it CHANGING IN PLACE (`was` + `m`). By rank (`Said`): a DICTATION (`dictate.rs` `Show`: mic +
  "Listening…" breathing the lit wash, "Writing what you said…" + the half ring round the symbol, what went wrong in the
  warning ground; a click cancels) · the Print key HELD (dot + "Keep holding to record the screen", the key's level
  filling) · a SCREENSHOT's preview (its thumbnail as the symbol — kept while it folds —, "Screenshot", a ×; click =
  editor, × = thrown away; the hand on it hangs the shot: the body grows down and wide into the box,
  `capture_hang_box`/`push_capture_hang`) · a RECORDING begun (red DOT on the plain pill — the alarm ground is for what
  failed, D7 — + "Recording the screen", then it TURNS INTO ITS PILL beside the card's, `PillId::CardLive`, the gear's
  flight out and home: dot + time; rest opens "time · Stop", a click stops; its end said in place — "Saved" (click: the
  folder) or the warning — then home into the card's) · something COPIED (`clipboard.rs` → `card_moment_copied`:
  clipboard symbol + "Copied · what", 2.2 s; click = the card on its clipboard page; the screenshot's own picture is not
  said; what looks like a secret — `looks_secret` — or is copied while the screen records says only "Copied"; one
  copied from the bar waits for the hand to leave it, §2, dropped after 5 s). The words' time stands under the hand
  (`capture_shot::preview_left`); a recording's word, and its pill coming, wait for the hand to leave the bar too. THE HAND on the card's circle (Clipboard
  OR ClipboardBox — the long pill rests under it, listed first) takes the pill back from a copy's/recording's word AT
  ONCE (a folding word showed through the strip's symbols: labels are one late pass) and the strip comes out with that
  page's slot open (`card_strip_open_slot`); a dictation, the held key and a screenshot keep the whole pill. A word is
  not said while the strip is out, the card hangs from the bar, or over a full screen. `PillId::CardMoment` = the
  grown part, for the hand (listed after the pill; on the full-height hit list in `options_update_hover`, or the hand
  on the hanging picture is off it), drawn by the pill; its cover (the body as DRAWN, hang included) takes what stands
  there off the bar. Wakes never spin on a past deadline (a hand resting on "Saved" burned a core: review 2026-12-10).
  The recording is no longer a task (task pill) nor a notification (`record.rs` → `card_live_*`). Rig: `card moment
  copied [words]|failed|state`, `capture shot|press|release`, `record start|stop`, `card dictate down|up` (a rig needs
  `WAVERUNNER_PW_RECORD`/`_WHISPER`/`_WHISPER_MODEL` fakes: ⚠ an EVEN fake sound is "too loud" and the dock turns the
  REAL mic down if it is above 0.45 — make the fake uneven), `WAVERUNNER_MOMENTS_FACTS=off` (the gear's real moments,
  hot from cargo, cover the card's pill).
- `moments.rs` — THE GEAR'S MOMENTS (Max, 2026-11-29/30; study Doc "Gear moments: study", mockup
  https://claude.ai/artifact/8zTkEbTpZQaJuZHwzoWHzP): when something happens the GEAR'S OWN PILL CHANGES INTO that
  reading's for a few seconds and folds back — one body on `animation::Glide` (two MORPH_RATE approaches in series: no
  jolt at the start): the gear's symbol shrinks out as the reading's grows in, the body stretching open to the words
  (keys' answers on the plain approach: at once). A live one's body then TURNS INTO ITS PILL and flies to its place
  (`Flight`, drawn by the gear's own draw, `push_moment_row`), the gear budding back behind it (`moments_gear_k`: its
  edge on the pill's); its end flies HOME the same way backwards. Live pills are pills of their own (`push_live_pill`,
  one per `PillId::Live(i)`), newest nearest the gear (`moments_order`; nothing ever crosses another). `Moment` (ranked: battery out, memory nearly
  full, network lost, battery low, disk nearly full, CPU overloaded, headphones low, connected, joined, charger in) —
  confirmations wear the slot's lit wash, WARNINGS the bell's alarm ground (`ALARM_MIX` 0.25, the battery's beat at
  the bell's 2 s and ~30 fps). What GOES ON (`Live`: charging/low/out, CPU overloaded ≥90 % for 60 s, memory ≥90 % for
  10 s, network down 2 s) arrives as a moment and SETTLES beside the gear as a slot of a strip of its own (symbol +
  figure; out from behind the gear as the readout comes, `moments_live_room` in `options_left_start`, timer and
  capture pills after it); a change or its end is SAID IN PLACE (`SAID` 1.6 s) and it goes back; at most `LIVE_MAX` 2.
  Several together share ONE ROW (`ROW_MAX` 3, `STAGGER` 60 ms, the most important nearest the gear) that LEAVES
  TOGETHER once the last one's hold is over, outermost first (a live one settling as the row folds: seen going). THE
  HAND: the gear's circle is always the gear (`PillId::Settings` → `moments_handover`: the row folds and the readout
  comes out with that slot open, `stats_hold_open`); on a moment's words (`PillId::Moment`) its clock stops (≥ 1 s more
  after); a click opens its page (`stats_show_page`); a live pill (`PillId::Live(i)`) opens its words after the 300 ms
  rest, a click its page. §2: confirmations wait while the pointer is on the bar; nothing beside the gear comes, goes or
  moves under it. §7: bar concealed → confirmations dropped, warnings wait; Do not disturb drops confirmations; a
  confirmation that cannot play in 5 s is dropped. What a moment covers LEAVES THE BAR (`clear_under`: the row past the
  gear's circle, a live pill's open words past the strip's shut end). Facts from every Brain snapshot
  (`moments_observe`, edges + hold timers); nothing runs at rest (a timer only for the next deadline). Rig:
  `debug-gear "moment <battery-out|app-closed|memory|net-lost|battery-low|hot|disk|cpu|buds-low|connected|joined|charger|
  volume|brightness|mic> [figure]"` (a live one stood up by hand; again = it ends), `debug-gear "moment-figure <n>"`.
  THE KEYS (2026-11-30): Golem's volume, mute, microphone and brightness binds run their tool, then `waverunner-ctl level
  volume|mic|brightness` → `moments_level` reads the level off the loop (`wpctl get-volume`, `controls::brightness`) and
  the gear says it (`Volume 45%` with the level filling the pill, `Muted`, `Brightness 60%`, `Microphone off`); never
  dropped or kept waiting, the bar called over a full screen for it (`called_bar`, as the power key). AN APP CLOSED FOR
  MEMORY: `oom_watch.rs` hears the session's systemd mark a unit `oom-kill` (oomd's and the kernel's; the owner cannot
  read this boot's system journal) and names its app (`app_of`). TOO HOT: `temp1_max` − 5 °C and the package throttle
  count rising, 30 s (`HOT_*`); the CPU's live pill wears it. THE BATTERY'S ALARM IS THE GEAR'S (the bell no longer turns
  red or beats): its pill yellow at 10 %, red and beating at 7 %, the warning sign at the end (`battery_warning`). A
  headset at 10 % is the `buds-low` moment (bt_reach's notice removed).
- `quick.rs` — THE QUICK SETTINGS on the gear box's first page: Sound and screen (the volume — its symbol
  mutes, `Item::Level` — with its output › its page, the brightness with Auto, the microphone) and the
  Modes (night light, dark mode — `palette::colors_dark_all`: every surface's look, the sun stops
  deciding —, do not disturb; the machine page adds airplane, keep awake, floating windows, the power
  mode). Picks run `controls::apply` on a thread of its own (the newest of each key: a drag sends what the
  hand says now); what the hand set is held `HOLD` over the readings (the brain's sound inventory, `sys`'s
  `mic_muted`/`bright` read on the first page only). A level: press, drag (`quick_press`/`quick_motion`/
  `quick_release` from `options_pointer`), click or wheel. Rows with a page of their own end in `G_GO` (›),
  always. Rig: `debug-gear dump` lists the page; ⚠ the rig with `PIPEWIRE_REMOTE` reads the REAL sound —
  look only.
- `out_boost.rs` + `out_align.rs` — TWO OUTPUTS AT ONCE, each its own (Max, 2026-12-05: a screen's speakers hardly heard
  beside a Bluetooth speaker, then an echo; "we need this to work on many different devices"). The pair itself is Golem's
  `sound/both.lua` (`golem.both` in the default metadata → a combine-stream "golem_both"); `quick.rs` keeps which two
  (`QuickState::both`, noted in `$XDG_RUNTIME_DIR/waverunner/both` so a dock restart knows them; `quick_both_observe` ends it
  here when it ended elsewhere). On the output page, under each of the two: A LEVEL 0–200 % (`QuickHit::OutVolume`,
  `Level::Out`; the track's middle is 100 % and holds there). Up to 100 % it is the output's volume (`wpctl`); past it the
  volume stays whole and the node gets `audioconvert.filter-graph.2` (after graph 0 the model tuning and graph 1 the
  equalizer): the gain (level³) into a SOFT LIMITER `y = x / (1 + x⁴)^¼` of builtin parts (`out_boost::params`; PipeWire's
  ffmpeg limiter is not real-time safe; a node's graph parts share ONE namespace — ours are `lim_*`). Levels are kept an
  output (`out-levels.json`) and given back at the next pair; the graph goes when the two end. THE ECHO: PipeWire holds each
  back by what the other SAYS it takes, and a Bluetooth speaker says less than it takes — by a number that is the
  CONNECTION's, not the device's (the JBL: 100 ms on one connection, 0 on the next), and WirePlumber gives a node's
  `latencyOffsetNsec` back by itself at a reconnect: always read it from the node (`out_align::told_ms`). "Align the two"
  (`QuickHit::Align`, `quick_align`): a file with a chirp at 1 s and one at 3 s into the combined output, the first let
  through one output alone and the second through the other (mutes), the microphone recording, a matched filter finding
  both (`measure`, `judge`); the later one is told so (`settle`, "out-delays"). THE QUIET LISTENING (`quick_echo_*`,
  `out_align::listen`/`judge_quiet`): while two play, a few seconds of what goes into the combined output and of what the
  microphone hears, now and then (10 s after the start, each minute until heard together three times, then every five):
  the phase transform of the two is the room's arrivals — one and its tail in step, two with a dip between out of step
  (`two_arrivals`; the slots measured in Max's room are in the tests). Heard apart twice running (6 s between), the gear's
  pill "Align" comes (`Moment::Echo`/`Live::Echo` in moments.rs, `moments_echo`); its click is `quick_align`; found
  together after all, it is not shown again for 15 min. The shell's recorders name themselves (`application.name=waverunner`):
  not a live microphone to the engine (it reads one as a call), not an app on the Microphone page; never with the
  microphone muted, never from a Bluetooth headset's microphone, never under `GOLEM_RIG`. Rig: `debug-gear "moment echo"`
  stands the pill up and takes it away; the page: `debug-gear open gear`, `click <the output row>`, `dump`, `click <n>`.
  ⚠ a click on Align from a rig is real chirps in the real room.
- `airpods.rs` — AIRPODS (Max, 2026-11-29: "build … all the drivers for the airpods"): Apple's accessory protocol (AAP) on
  its own L2CAP channel (PSM 0x1001, SOCK_SEQPACKET, no root), facts from LibrePods' notes. `PodsHandle::watch` gets the
  Apple audio devices BlueZ has CONNECTED (`bt_reach::Dev::apple` from the Modalias; `App::pods_follow` on every reach
  change) — never a channel to one that is not (it would page it) —, a thread each, `SETTLE` 2 s after the link, then
  `RETRY` while it stays connected; asleep in `poll` on the socket + a wake line (nothing at rest). Handshake, the host's
  features (`4d`), notifications (`0f`); `read_packet` (pure, tested on Max's AirPods Pro 2's own packets): battery per
  bud + case (the first bud named = the primary), ears (primary/secondary → left/right), control `09` (noise `0d`,
  conversation awareness `28`, personalized volume `26`, one-bud ANC `1b`, Adaptive's strength `2e`), speaking `4b`,
  info `1d` (name, model, firmware; never the serial). CONVERSATION AWARENESS: the speaking level lowers the DEFAULT
  output only when it is these AirPods (`Duck`, `wpctl`), put back exactly. UI = `quick.rs`: under the output a row (the
  mode, "Left · Right · Case") › the page (`quick_pods_view`: batteries + where each bud is, the four modes ticked,
  Adaptive's level, the three switches, model · firmware). Closing the channel never disconnects the device (the reach
  worker's judging is untouched). A SETTING SENT IS TAKEN AS DONE (checked 2026-11-29): the AirPods
  apply 28/26/1b/2e but echo only a noise mode (and not with the buds in the case, where a mode is ignored); a second
  NOTIFY on the same channel brings nothing; a full report comes only when a NEW channel opens — and a second channel
  from elsewhere while the dock holds one dropped the link once: don't. What they say later wins. The page's note is the
  firmware (the info packet's "model" is the primary BUD's: A3047/A3048). Rig: `debug-gear open gear`, `dump`,
  `click <n>`, `pods <hex id> <value>`; the log says "channel open" and each value the AirPods report, once.
- `gear.rs` — the gear box's pages with content: **Wi-Fi** and **Bluetooth** (the readout's
  first two readings). A page is a `View` (rows, cards, key/value lines, round buttons); ONE
  layout (`gear_layout`) places it and both the draw (`push_gear_page`) and the hit-test walk
  it. The footer stretches into a field for a password, a search or a rename, and the box
  holds the keyboard while one of these pages is open (`gear_sync` — also starts/stops the
  workers' polling; every path that closes the box must reach it). Backends, each a worker
  thread spawned on first use, polling only while its page is on screen:
  `net.rs` (NetworkManager through **`nmcli`**: list, join, forget, hotspot, manual address),
  `bt.rs` (BlueZ on the system bus, with its own pairing agent; the sound side through
  **`pw-dump`**/**`wpctl`**), `bt_files.rs` (OBEX on the session bus: send through the desktop
  portal's file picker, receive into Downloads; results go out as notifications).
  The machine pages (this computer, storage, processor, memory, graphics, battery) are views on
  the same engine in `gear_pages.rs`, fed by `sys.rs` (`/proc`, `/sys`, `lsblk`, `udisksctl`,
  `powerprofilesctl`; folder sizes on a thread of their own). A row exists only where the
  machine can answer. Processor/Memory list the apps by their windows; an app the owner
  started that has NO window (its window never opened; 2026-12-19) is listed with them, "No
  window", with Force quit only — the rule is `sys::app_scope`: the owner's process, in a
  `.scope` of the owner's own `app.slice/app-graphical.slice` (the dock's `golem-app-*`, uwsm's
  `app-*`), not the night light's helper, and no window anywhere in that scope; Force quit
  ends what is in the scope then. Everything else is "Part of the system": behind "Show
  system tasks", never Force quit. Things that cannot be undone are asked once (`gear_arm`: the footer says
  what a second click does). Standing choices: idle times are a copy of Golem's hypridle config
  with the owner's numbers plus a unit drop-in (`apply_idle`); "lid does nothing" is an inhibitor
  the dock holds; apps on the fast card get NVIDIA's offload variables at launch (`gpu_exec`).
  Pointer-free: `waverunner-ctl debug-gear <open net|bt|gear|disk|cpu|ram|gpu|bat>`, then
  `detail|hotspot|files|page <about|health|clean|drive|folder|card|app|system>|close|…`.
  AIRPLANE MODE (the quick settings' switch; `settings.airplane`) has a verb (2026-12-22, for Golem's airplane
  key, `airplane-key`): `waverunner-ctl airplane [toggle|on|off|mark on|mark off|state]`, answering
  `{"airplane":true|false}`. `toggle` = the click; `on`/`off` = the click when the switch stands the other way, else the
  radios put that way again (the key goes by the RADIOS); `mark` moves only the switch, for radios the kernel's or the
  firmware's own handling of the key already switched. One plan for the click and the verb (`airplane_plan`, tested);
  how Bluetooth was is read by the worker as it turns it off (`BtCommand::AirplaneOff` → `BtEvent::WasPowered`), not
  from the page's snapshot, which is empty until the Bluetooth page is first opened (the click from the quick settings
  had left Bluetooth on that way).
- `charge_limit.rs` — THE BATTERY'S CHARGE LIMIT (the Battery page's "Stop charging at 80%", Controls → Battery;
  2026-12-05, Max's Lenovo never showed the switch). Two kinds of battery: a stop threshold
  (`charge_control_end_threshold`: ThinkPad, ASUS, Framework) or charge types offering `Long_Life` (Lenovo IdeaPad/Yoga
  conservation mode, `ideapad_laptop`). UPower is asked first, as GNOME does (`EnableChargeThreshold`; polkit lets the
  active session's owner in; UPower keeps the choice across restarts); where it cannot (no daemon, or a threshold battery
  with no `CHARGE_LIMIT` — NixOS lacks UPower's hwdb, so every threshold battery on Golem today) the threshold file is
  written (Golem's `desktop/care.nix` hands it to the owner). The switch shows what the BATTERY says, UPower's word only
  for one that says neither; a change is read back (UPower answers "done" for a charge type it could not write).
  `sys::battery_dir` skips `scope` Device (a mouse's hidpp battery). Tests run a made-up UPower on a private bus
  (`dbus-daemon` on PATH, else skipped; its policy must allow receiving, or the bus never answers the hello).
- `golem_page.rs` + `diary.rs` — Controls → GOLEM (2026-11-25; the build plan's A0, Max: "How Golem is seen — never a
  Clippy": not a chat, a page). A page of the gear's engine hosted by the panel (`PageKind::Golem`, the tile beside
  Updates, symbol `ctl-golem`): NEEDS YOU (a version waiting for a restart, an update failing for a week — the system's
  own rules, Golem's `desktop/update-notice.nix`), DOING (which of its jobs runs now), DIARY (the system's diary,
  newest first; a line that can be undone lights under the pointer, a click asks once — `gear_arm` — and a second
  does it), ITS JOBS (only the ones this computer has), ITS LAWS (the manual's seven). NOTHING THERE ASKS A PROGRAM:
  `facts_in` reads links and small files (systemd keeps `/run/systemd/units/invocation:<unit>` while a unit is up, a
  unit file a job; the profile links say what is ready), once a second while the page is up (`golem_watch`, a timer
  that drops itself) and never otherwise. THE DIARY (`diary.rs`): Golem's `/var/lib/golem-diary/diary.jsonl` (root's,
  the owner let in by name), only its END read (`TAIL`, 256 KB: it is read on the loop), re-read when `stamp()` (time +
  length of the two files) moved; its sentences are English messages with holes, said in the shell's language from
  the SYSTEM's catalogues (`/etc/golem/say`, `Words`), never the dock's. AN UNDO is a KIND of a closed list
  (`Undo`), never a command, done the owner's own way: an app off the list as a module's Apply does
  (`golem_remove`), back through `start_managed_install`, the hold ended by the system's job
  (`controls::updates_release`); offered on the NEWEST line about a thing and only while it would do something
  (`lines_of`). A ROW HOLDS ABOUT 58 LETTERS, a note 76, and the engine cuts the rest: keep every sentence of the
  page, in every language, under that (the diary's are held to 56 on Golem's side). Rig: `display show golem`,
  `debug-gear dump|state|click <n>|confirm|scroll <px>`; the fixtures are env taken only under `GOLEM_RIG`:
  `GOLEM_FACTS_ROOT` (a made-up `/`: `nix/var/nix/profiles`, `run/…`, `etc/systemd/…`, `var/lib/golem-notices`), and
  for anyone `GOLEM_DIARY_DIR`, `GOLEM_SAY_DIR`; the hold is the versions rig's file (`WAVERUNNER_VERSIONS_RIG`).
  ⚠ confirm an APP's undo only in a rig whose `XDG_CONFIG_HOME` is its own (it writes the list the root helper reads).
- `boost.rs` + `games_page.rs` (+ `options_engine::game_on_screen`, `mind/game.rs`) — THE BOOST and Controls → GAMES
  (2026-11-25, the build plan's B1; ACTIONS A09 "game mode"; the concept page §18 has the whole Games page). A game that
  fills the screen — its class a game's own (`steam_app_*`, gamescope, an emulator), or a STORE above its program in
  `/proc` (Steam's reaper, pressure-vessel, Heroic's legendary/gogdl, Lutris, umu: `ancestors_of`), never the store's own
  window — held `HOLD_ON` (2 s) gets the boost; it ends when no game has had the screen for `HOLD_OFF` (5 s). Judged
  in `options.rs` where `busy::set` is (`boost_see`, once per (pid, class, fullscreen)); a pure `step` decides
  (tested). WHAT, each a switch: the Performance power mode (`power_mode::boost`; `follow` leaves it alone while it
  lasts and the source's mode comes back after — the owner's pick if they made one meanwhile; NEVER in a rig), the
  notifications held (`notif.rs`: blinks the bell as DND does, an urgent one still pops), the compositor's blur and
  animations off (`hypr::snapshot_animations`/`silence_animations`/`restore_animations`; not while Stage is up, not
  under reduce motion). A leaf that FOLLOWED its parent (no speed, no curve of its own) is put back with what it
  followed (`hypr::effective_leaf`: speed 0 is refused, it stayed off). CRASH-SAFE: `$XDG_RUNTIME_DIR/standard/boost.json`
  written before anything changes, `boost::recover_if_stranded` at start. OFF UNTIL CHOSEN (`games.boost`): A09 is
  offered first, and its question is NOT BUILT (over a game it would interrupt it — Max decides where to ask). "Golem
  waits" (`games.wait`) gates `busy.rs`. Every `games-*` key is the UI thread's (`App::games_pick`); the page says the
  game on the screen (`UiFacts::game`) and is read again when the boost changes. Not here yet: the stores, the
  overlay and the frame-rate limit (spike 9), other apps at low priority (spike 10), GameMode's own list. Rig:
  `display show games`, `display pick 0 0` (boost on), `debug-desktop "boost fake <title>|off|state"`; a real one:
  `foot --app-id steam_app_70` full screen in the nested compositor, or anything started under a `reaper` symlink.
- `ai_page.rs` — Controls → AI and ASK GOLEM (2026-11-26, the build plan's A1, "Answer"; read-only questions about
  this computer and StandardOS). The dock holds no model and no loop: both are `golem-gate`'s (crates/gate, runs as the
  owner), asked in its own words — `golem-gate status --json` (one line, `Status`: installed, the owner's switch, the
  model's state not_downloaded/downloading/ready/running, name, size, progress), `on|off` (off also stops the model),
  `fetch` (the download, asked like an install), `ask --json [--selection TEXT] QUESTION` (JSON lines, `AskEvent`:
  waiting, tool <name>, text <piece>, done, error <code>); the gate is the one BESIDE the dock's own program first
  (`gate_program`: a dock run from its build, as the dev box's, has none on the PATH), else PATH's. ONE LABEL, TWO FACES: the tile "AI" beside Golem is the
  PAGE (`settings_view_of`: the switch — off until the owner turns it on —, Model, the state in words, Download when
  not on the computer, the honest line "Answers are made on this computer. Nothing leaves it." — with Claude chosen, "Answers are made by
  Claude, at Anthropic: what you ask, and what you hand it, goes there.", on the ask card too, and the card's Ask Golem
  hint says "Golem is asking Claude, at Anthropic…"; "Where it thinks" `ai-where` → `golem-gate use`; no gate or
  `installed: false` = "AI is not installed", the system option `standard.ai.enable` adds it), read on the settings'
  worker and again every `WATCH_EVERY` (1.5 s) while open (`App::ai_watch`, a timer that drops itself); picks
  `ai-switch`/`ai-fetch`/`ai-sel` are the worker's (`ai_page::apply`). Super+G → `waverunner-ctl ask` (`Command::Ask`,
  `App::toggle_ask`; again closes it) opens the SAME label in the quick controls' box with `ASK_MODE` set: the ASK
  CARD (`ask_view_of`) — a field that has the keys at once (`ASK_KEY`, typed through `colours_type` → `ask_type`:
  Enter asks, Escape closes the box), the primary selection (`wl-paste --primary`, at most 4000 letters) said on a
  line with "Leave it out" and handed over with `--selection` (never pulled by the model), where the question is
  (Thinking… / Waking the model… / Reading the manual… — `tool_words` / the error's words by code, `error_words`),
  and the ANSWER as `Group::prose` (paragraphs at the left, wrapped to the box, `Panel::prose`). The gate runs on a
  thread of its own (`run_gate`), its `Child` kept in `CHILD` and ended BY ITS OWN HANDLE when the card closes
  (`quick_gone` → `ai_page::end`) or a new question comes; each event changes `ASK` and asks the worker to read the
  label again (`read_again`, at most every 60 ms). Controls → AI opened while the card is not up is always the page
  (`end()` before its read). Pointer-free: `ask`, then `display type <question>` and `display type enter|escape`;
  the page: `display show ai`, `display pick <g> <n>` (0 the switch; 0 is on).
  Not seen in a rig yet (2026-11-26): the card's size as an answer grows, the field's width (520).
- `game_mode.rs` (+ `crates/games`: `desktop.rs`, `shelf.rs`) — GAME MODE (2026-11-26, the build plan's B2a; Max: Standard's
  OWN interface, not Big Picture, inside the session on `special:gamemode`, no logout). Super+F11 (Golem's `binds/shell.lua`
  → `game-mode toggle`) or Controls → Games → Open Game Mode (`games-open`, a button group last on the page). THE LIBRARY:
  `waverunner_games::scan` (Steam, Heroic's Epic/GOG/Amazon, the Lutris list, the Game-category `.desktop` apps — a store's
  shortcut gives way to the store's entry, the store's own program is no game) off the loop at each opening (`desktop_off_loop`),
  the starts from here folded in (`$XDG_STATE_HOME/waverunner/game-mode/played.json`, `merge_played`) — Lutris asked for its list
  once an opening AFTER the library is up (`refresh_lutris`: `lutris --list-games --installed --json` into the library's Lutris
  file, 20 s at most, read again only when it changed) —, shown as `shelves`
  (Continue = the 12 played last, All, a shelf a store when there are two or more). DRAWN on the dock's own surface: while the
  library is up the FRAME IS THE LIBRARY ALONE (`content::GameDraw`/`game_scene`, a fresh `Scene`), the covers through the Files
  thumbnailer (`picture_layer`; `thumbs::looks_like_a_picture` reads extension-less files by their first bytes — Heroic's
  `images-cache`), plates `UNLIT`, rect colours LINEAR (`kit::linear`) and words sRGB; whole tiles scroll (`Cursor::follow`), no
  easing but the fade in. It holds the keyboard (`sync_surface_state`) and the whole surface's pointer (`sync_input_region`, the
  early branch), the bar stands aside as for a fullscreen window (`set_options_fullscreen`), the dock's own ways in are refused
  (`handle_command`'s guard). KEYS: arrows / W A S D, Home/End, Enter or Space plays, Escape/Backspace (or the mouse's back
  button) leaves; hover moves the keys' ring, a click plays, the wheel walks. PLAYING (`game_play`): the store's own command
  (`command_line`: Steam with `-silent`), detached (`launch::launch`); a store not on PATH is said in the head's pill. "Starting
  …" until a window opens ON `special:gamemode` (`game_window_opened` from `openwindow`; a waited game's known class elsewhere is
  moved there): made full screen (`hypr::fullscreen_on`, toggle only when not already; a store's own window — `STORE_CLASSES` —
  left alone), the library lets go. The last window gone (`game_window_closed`): the library is back — Hyprland PUTS AN EMPTIED
  SPECIAL WORKSPACE AWAY by itself, so `game_special_changed` (`activespecial`) shows it again; hidden with a game on it, or another
  special shown, ends Game Mode (the game runs on, hidden; Super+F11 brings it back as Playing). `START_WAIT` 90 s with no window:
  said, the library stays. CRASH-SAFE: `game_mode_recover` at start puts an empty Game Mode workspace away, adopts one with a game.
  Not built: a controller, the quick menu over a game (B2b), the TV ways in (B2c), several screens at once (it opens where the
  dock follows the call). Pointer-free: `game-mode open|close|toggle|state|key <left|right|up|down|home|end|enter|escape>|play
  <n>|reload` (`state` to the log: phase, shelves, the keys' game and its command, the tiles). RIG (scratchpad `gm/rig.sh
  up|dock|down`): a nested Hyprland, the dock on a private bus with `GOLEM_RIG=1 GAME_MODE_HOME=<made-up home>` (taken only under
  `GOLEM_RIG`; `gm/tools/mkhome.py` makes one from the crate's fixture with real PNGs) and stand-in `steam`/`heroic`/`lutris` on PATH
  that log their arguments and open a foot window of the game's class.
- DRAGS AND FOCUS (Max, 2026-10-10, macOS's way): on Golem a drag does NOT focus or raise the
  windows it passes over (Golem's hyprland.lua: `misc.always_follow_on_dnd = false`), so a file is
  carried across one window onto another under it. HOLDING is how a window is asked forward: over
  a window, the compositor does it (Golem's `hyprland-dnd-hold-raise.patch`, 650 ms within 14 px);
  over an app's tile in the dock, `desktop.rs::dock_spring_*` does (`Spring`: any drag over the
  dock — the dock comes up for one that is not the desktop's own — held `SPRING` on a tile with a
  window → `hypr::focus_window`, or `restore_minimized`).
- `look.rs` — THE LOOK, light or dark (Max, 2026-10-14): one flag (`look::dark()`), set at start
  from `controls::dark_now` and by the control panel's Dark mode (`App::look_set`). It picks the
  ICON THEME's tone — the system's own icons come as `Standard` (silver) and `Standard-Dark`
  (graphite; `Golem`/`Golem-Dark` before 2026-11-22, still there as links), made by Golem's `tools/icons`; `look::icon_theme` maps the configured name and every
  `IconLoader` rebuilds itself when `look::generation()` moves (`IconLoader::sync`) — the dock's
  three figures (`look::figure`: the cast silver recoloured graphite), and Golem Files' colours
  (`filer::Palette`). A change rescans the dock and drops the desktop's and the file windows'
  theme pictures (`desktop_look_changed`, `filer_look_changed`); `controls::assert_dark` also
  writes dconf's icon-theme for the apps.
- `palette.rs` — THE PALETTE (Max, 2026-10-14: "the pallete have to be everywhere, like omarchy
  does"): sixteen colours in the base16 layout (base00 ground … base07 brightest ink, base08..0F
  the hues), a dark and a light variant and an accent slot. The DEFAULT is Morandi (`DEFAULT_ID`, the
  curated box's `morandi`; Max, 2026-12-13: "our palettes are all 6 colours … get rid of the Standard
  palette … for now lets use MORANDI"): Dynamic's stand-in, the shell's own at Off, the fallback.
  Standard's own eight-colour `golem.json` is ERASED; a saved `"golem"` reads as Morandi; its file
  lives on only as the generators' test fixture (`tests/fixtures/standard-palette.json`). The curated
  box is `assets/palettes/golem-palettes.json` (six-colour souls); the owner's go in
  `~/.config/golem/palettes/*.json`. The choice is `colors` in `settings.json` (`ColorChoice`:
  `dynamic`, `palette`, `dark_websites`); the ACCENT is always the palette's own (its file's
  `accent` slot — Max, 2026-10-15: "should come from the pallete, not apart"; no picker). DYNAMIC ON (default) = the shell
  exactly as before (screen sampling); OFF = `Backdrop::palette()` in `options.rs` stands in for
  the sampled regime of the BOXES and the DOCK (the palette's surface as a match + its ink); the
  BANNER and its pills stay on the screen's colours whatever the mode (Max, 2026-10-15: "i dont
  want the banner to be opaque… should stay as it is" — `options_regime`/`clip_regime`); the window border is the accent all round and
  the inactive border base02 (`border_stops`, `push_window_border`). `App::colors_apply` (start,
  a pick, a look change) resolves the `Theme` and `publish`es it on a thread into
  `~/.local/state/golem/theme/`: colors.json, foot.ini (both variants, for new windows; OPEN
  terminals are recoloured LIVE by colour sequences written into every foot child's pty —
  `foot_osc`/`foot_ptys`, the pywal way), hyprlock.conf ($golem_* variables), gtk4.css (libadwaita variables, both looks via
  prefers-color-scheme), gtk3.css, qt.conf (+ qt5ct/qt6ct.conf when nobody else owns them), and
  dconf's accent-color (nearest libadwaita name). Golem's home layer points every app there.
  SIGNAL COLOURS follow it too (`palette::accent_srgb/danger_srgb/warn_srgb`, sRGB fractions like
  the consts they replaced): the bell's/task's/phone's chip and the gear's warnings = the accent,
  every "throw away"/recording/battery red = base08, the bar's warn glyph = base0A, the phone
  Configure box's accent = the accent. Golem's palette gives back the old #ffbe98 / #e05252.
  "Dark websites" (`colors-websites`) is on the DARK MODE page, not Colours (it is a choice of the
  dark look; Colours must fit a 900 px field — the panel does not scroll). The setting is "Colours" in the control panel / Super+H (`controls.rs`, keys `colors-*`, run on
  the UI thread in `App::control_pick`).
- `lighting.rs` — AUTO LIGHTING (Max, 2026-10-18; Colours page: "Auto" beside the Lighting slider, "Include the
  background" under it): the Lighting follows the sun (`line`: Light 60 from +45°, one even slope down; DUSK round the horizon — Light down to 0 in the last 2.5° above it, Dark from 100 in the first 5° below (`DUSK_ABOVE`/`DUSK_BELOW`: ~20 min of stronger darkening, the switch at the looks' nearest) — to Dark 20 by -12°; the
  elevation is `options_engine::sun_elevation_deg`, the place from the timezone) and changes ONLY IN FRONT OF THE
  OWNER (Golem §7). Presence = ext-idle-notify-v1 (120 s "away", 3 s "quiet"; `hyprlock` running or a sleep =
  gone); `Plan` (pure, tested) says when to look: present AND settled (2 min after a dock start; 2 s after the
  first touch back from away — `RETURN_CUE`) AND not under a fullscreen window, every minute (`SLOT_SECS`, one
  point of the line a fade, `MIN_STEP`); missed slots are never replayed. THE SWITCH between the looks never happens
  in front of the owner (Max, 2026-10-23, after a cut, 3/8/30 s dissolves and a twilight all showed): present, the
  light stops at the look's edge (`within_look`: Light 0 at dusk, Dark 100 at dawn); away, locked or just back from a
  sleep, the tick sets the sun's line AT ONCE, switch and wallpaper card included (`lighting_follow`/`lighting_set`). The look starts a
  20 s eased FADE: ~15 frames a second move only the SHELL's pair (`palette::ShellPlan`, made once; a frame on the
  same step redraws nothing) and the desktop's VEIL; the end saves the step (what the owner last saw) and the apps/
  web/files are made for it once, at the next quiet moment (`colors_apply`). Auto turned ON is the owner's act: the
  sun's line is set at once; the slider turns Auto off. THE VEIL: a black wash under the desktop's icons (`Lighting` <
  50, `veil_alpha`), a `RectInst` with `glass = VEIL_GLASS` (`rounded_rect.wgsl` skips the scene's fade for it).
  A change of the Lighting alone is a change for `colors_apply` (`lighting::applied`).
- `wall_follow.rs` + `palette_card::wall_svg` — THE WALLPAPER THAT FOLLOWS YOUR COLOURS (Max, 2026-10-18): the
  wallpaper box's FIRST tile is the palette in use as its card, "Follows your colours" (`Choice::caption` = a
  picture with its words under it, `Panel::flow_tiles`; its `value` is the card's PNG, a pick of it is told by where
  that file lives, `wall_follow::is_tile`). Picked, `GolemSettings::wallpaper_follows` turns on and the palette's
  card is made for the screen — the card's capsules about half its relative size, centred and a little low, the
  ground run out to the exact shape, resvg at the screen's pixel size (`display::wallpaper_size`: the biggest
  connected screen), a ±1 dither (`palette_card::dither`) against banding — into `~/.cache/waverunner/palette-walls/`
  (named by colours + size + version, written whole then renamed, the newest four kept) off every loop, and put up
  through the ordinary pick (`controls::pick_wallpaper`: the picture program's 1 s fade). `wallpaper` holds that
  file while it follows, so the login restore, the box's mark and Dynamic need no knowledge of it
  (`wall_follow::login_picture` makes it again if it is gone). A palette or shell-look pick in Colours calls
  `wall_follow::refresh` (`App::colors_pick`). DYNAMIC AND FOLLOWING ARE OPPOSITES: with Dynamic in use the tile says
  "Choose a palette to use this" and does nothing; choosing Dynamic ends following (`after_palette`) and the last
  picture stays as the wallpaper; any other wallpaper pick ends it too (`picked_other`, under the same lock a
  finishing picture takes). Samples: `cargo test -- --ignored four_samples` → `/tmp/claude-1000/follow-samples/`.
- `zoom.rs` — ZOOM (Max, 2026-10-10): Ctrl +/−/0 make the top bar and the desktop bigger, smaller,
  as shipped. The BAR on HOVER: compositor binds made on the pointer's enter and taken away on its
  leave (`bar_zoom_keys`, the card's way) → `waverunner-ctl debug-desktop zoom bar in|out|reset`;
  its zoom multiplies `App::options_scale` (banner, pills, boxes; `sync_options_zone` does the
  rest, as for a change of screen). The DESKTOP when FOCUSED: the keys come through
  `desktop_shortcut`; its zoom multiplies the icon scale of its grid (`desktop_icon_scale`), an
  icon keeps its cell. Both kept in `settings.json` (`bar_zoom`, `desktop_zoom`; 0.7–2.0 by
  tenths). The desktop's names grow with its icons (`Live::text`). The DOCK box has its own Ctrl +/− (four icon sizes, while it holds the keyboard) and Ctrl 0 puts it back.
- `phones.rs` + `desktop_config.rs` — a PHONE'S SETTINGS and its CONFIGURE box (Max, 2026-10-10,
  mockup `~/phone-configure-mockup`): the "Configure" row of a phone's menu (above Properties, a
  click) opens the box, on the menus' surface; nothing changes until Apply. A phone is known by
  its SERIAL (`phones.json` in the data dir, `Phones::of`); its things are kept in ONE folder
  `~/Phones/<name>` (the name typed by its owner — two phones of one model are two phones), a
  subfolder a KIND (`phones::KINDS`: Photos ← DCIM/Pictures/Movies, Music, Downloads, Documents,
  Recordings, WhatsApp; `phones::place`). The box: one `build()` places every part and its click
  rect (draw and pointer both walk it); the name is a field (the desktop takes the keyboard while
  it is typed, as for an icon's name); a choice is a pill that a click turns. SYNC WHEN PLUGGED
  IN — THE CABLE ONLY (2026-12-22, a security fix Max approved: "Apagarlo hasta tener el enlace
  nuevo"; the old SYNC OVER WI-FI ran `adb tcpip 5555`, and the phone then took adb — a shell, its
  files — from anyone on EVERY network it joined until it restarted): the dock NEVER runs `adb
  tcpip` (`no_phone_is_ever_opened_to_the_network` scans the sources) and the box promises no
  Wi-Fi (`the_box_promises_no_wifi`). Every `SYNC_TICK` (60 s) `phone_sync_tick` looks for each
  synced phone on its cable (`desktop_phone::ready`: sysfs first, then `adb devices`), and one that
  is there and due (`Every`, or just plugged in) and charging if asked is synced through
  `desktop_phone::reach` (`phone_sync` → `desktop_phone::transfer`, on the task pill, a
  notification only if something came). A phone an OLDER dock let in (its `addr` in
  `phones.json`) is looked for too, synced or not, and SHUT the first time it is on its cable:
  `desktop_phone::wifi_close` = `adb -s <serial> usb` (adbd back to USB only: it restarts, up to
  8 s waited for; never while a copy holds `ONE_AT_A_TIME` — the next look then) and `adb
  disconnect <addr>`, then the `addr` is forgotten. THE NEW LINK (encrypted, paired, home only;
  not built) plugs in at `desktop_phone::reach`, the one way every sync and Clean reaches a phone.
  CLEAN: asked once more in the box, then `transfer(…,
  remove = true)`: everything of the ticked kinds comes here and each file leaves the phone ONLY
  once its copy here is whole (`Item::here`, by size; `rm` a batch, names quoted) — run against a
  real phone by the ignored test `a_real_phone_is_copied_from_and_cleaned`
  (`GOLEM_TEST_PHONE=<serial> cargo test -- --ignored a_real_phone`). "Import photos" is the same
  transfer for the photos kind into `<folder>/Photos`; an older import's `~/Pictures/<phone>` is
  adopted there by a rename (`adopt_pictures`). Pointer-free: `debug-desktop "config <n>|sync|kind
  <i>|every|charging|after|clean|really|notnow|apply|cancel|name <text>"`.
- PRINTING AND SCANNING (2026-10-21/22; Golem's system side is `desktop/printing.nix`): the engine
  speaks CUPS itself — `options-engine/src/cups.rs`, IPP over the scheduler's socket (401 → asked again
  with `PeerCred <user>`; an answer read to its length, CUPS keeps a connection open after a 401):
  snapshot, a job, cancel/restart, pause/resume, default, a printer's IPP `*-default`s (colour,
  quality, media, sides — CUPS maps them onto the driver), print a file or bytes, delete, the ended
  prints since a time — and `collectors/printing.rs` (`Layer::Printing`, in `start_shell`) follows it
  through a CUPS `dbus://` subscription (org.cups.cupsd.Notifier signals wake a look; 3 s / 60 s
  timer behind it; a print that left the list is asked how it ended and kept 60 s). ⚠ CUPS's
  `job-media-sheets-completed` is pages RENDERED, not out of the printer: no percentage anywhere.
  `printing.rs`: every unfinished print is a task on the TASK PILL ("Printing x", "Waiting to print
  x", or what stops its printer — "… is out of paper / off / paused"); `Task::number` Some("") = no
  number, the fill whole at its end; the pill's Cancel cancels the print (`printing_task_cancelled`);
  a failed one is a notice. `printers_page.rs` = Controls → PRINTERS: the status line (with the ink),
  section words Printers · Scanners once a scanner is there, the printer chooser with several,
  Colour / Quality / Paper / Both sides, its prints (Cancel; the last hour's ended: Print again) as
  many as the box has room for (`PAGE_ROWS`: the page does not scroll), Remove (asked) · Pause|Resume
  · Make default · Test page (Golem's own, Latin-1 PostScript), and a field "Add a printer by its
  address" (Enter → `lpadmin -m everywhere` on ipp://a/ipp/print, ipps://, /ipp; named after its
  make and model). Print-time problems are said only while a print is on its way (CUPS kept "printing
  job 0, out of paper" after a cancel). INK of an HP that does not tell CUPS: Golem's
  `golem-printer-ink` (HPLIP's device code with D-Bus off — hp-levels starts a tray icon and an
  update check), off the worker, 10 min, never while a print holds the printer. `scanners.rs`: the
  watcher keeps the scanners SANE lists (`known`, `look_now`; webcams and SANE's test device out
  unless `WAVERUNNER_SCANNER_TEST`), the first ever installs Simple Scan once; Scan = `simple-scan
  <device>`. Rig: `CUPS_SERVER=/run/host/run/cups/cups.sock DBUS_SYSTEM_BUS_ADDRESS=unix:path=
  /run/host/run/dbus/system_bus_socket` (+ host bin on PATH for lpadmin/golem-printer-ink), `display
  show printers`, `display pick <g> <i>`, `display type <text>|enter`; the engine alone:
  `cargo run -p options-engine --example printing [cancel|restart|resume|pause|default|options|set|print …]`;
  CUPS answers as a driverless printer at ipp://localhost:631/printers/<queue> (an add to test with).
- `capture.rs` + `capture_pill.rs` + `capture_view.rs` — THE CAPTURE TOOL (Max, 2026-11-16: "Print Screen should
  be… a TOOL, with everything a user needs and some plus"; then, on seeing a bottom toolbar: the controls as PILLS
  ON THE BANNER, "a parent pill and a few children"): `waverunner-ctl capture` (Golem binds Print; the card's
  Captures camera opens it). THE PILLS (`capture_pill.rs`, the power pills' and the terminal pill's idiom): a round
  parent right of the gear (after the power pills; camera, a film camera with Video lit; a click closes the tool) and
  its children out at once as words — Region · Window · Screen (one lit: full ink on the hover ground), Video (lit =
  a film), `Timer: off|3 s|10 s`, Copy text (only with `tesseract`), Sound last (only with Video, so nothing else
  moves). `PillId::Capture` / `CaptureCtl(k)` → `children`/`words`/`lit`/`places` (pure, tested). They come out OVER
  what stands there, which leaves the bar meanwhile (`capture_pill_span` in `options_pills`, `clear_under`; the
  window's pills leave together — pushing the left band ran into the window's pill at 1440 px). Over a fullscreen
  the banner is called and goes back (`called_bar`, as the power key). THE SCREEN SIDE (`capture_view.rs`) is the
  desktop's TOP surface (`desktop_top.rs`), made again on the pointer's screen (`capture_follow`) and asked to cover
  the screen whole while up (`capture_cover`: exclusive zone -1; 0 again after): light dim outside what is chosen
  (never on the banner's `Tool::strip`, where it takes no pointer either), outline, a region's eight handles, its
  size, the countdown, and ONE button by the selection, Capture/Record (`button_place`: under the bottom right
  corner, inside with no room below; the menu's paint + THE KIT's main tint). `Tool` = while up, `Prefs` = what was
  chosen last (in memory); `Phase`: Choosing → Counting (no pointer at all; Escape gives the countdown up, the
  round pill closes) → Hiding → `capture_fire`. THE KEYBOARD is fetched exclusive and kept ON DEMAND once it arrives
  (`capture_keys_arrived`: an exclusive layer has the pointer pinned to it and the pills would take no click);
  after a PICTURE it goes back `KEYS_BACK_AFTER` later (the hand-back is a focus call: without the waveview plugin
  it bounces through a neighbour and a fullscreen window left fullscreen under the picture). HIDING: the surface
  drawn EMPTY, the pills off in the same step with no easing (`capture_pills_off_now`; a called banner hidden whole,
  `options_hide_now`), and the picture waits for BOTH frames (`capture_frame_shown`, `capture_bar_drawn`/
  `capture_bar_shown`; `HIDE_WITHIN` at the latest). Then a thread runs `grim` (`shoot`: clipboard, Pictures →
  Screenshots, a notification carrying the picture — `notify_args`, its click opens the FILE, `notif_open`), or
  `read_text` (grim → `tesseract … stdout -l` → `wl-copy`; `pick_langs`), or the recording starts
  (`record::record_start_at`, `record::Aim`; a film's sides made even). What a picture holds is Controls →
  Screenshots' (`shots_page.rs`, next entry but one): the pointer as chosen there (`capture pointer on|off` sets
  it), films always with it; a picture of the whole SCREEN without the banner's strip (Banner off:
  `capture_banner_cut`, the rows cut by `capture_shot::strip_px`/`without_strip`) and with the dock drawn EMPTY
  (Dock off: `capture_dock_away` → `Capture::dock_blank`, `frame.rs` draws an empty scene, the shot waits
  `HIDE_WITHIN` more — `dock_wait` — and `capture_dock_back` after); the clipboard as chosen; Sound starts from
  the page at each opening. Region = `grip_at`/`dragged`/`handles` (pure, tested), windows topmost
  first by `stack` (fullscreen, floating, then focus history: the compositor does not tell the true order). Keys:
  Escape, Tab, V, Enter, arrows (Shift ×10). Programs by env for a rig: `WAVERUNNER_GRIM`, `_WL_COPY`,
  `_TESSERACT`, `_WF_RECORDER`, `_BUSCTL` (⚠ the rig's bus is the LIVE one: stub busctl). PRINT itself is `capture_shot.rs` (next entry); `capture`/
  `capture open` are this live tool. Rig: `capture open|close|
  state|pills|what …|kind …|timer 0|3|10|pointer on|off|sound on|off|rect x y w h|take|text` (`state` and `pills`
  — the pills' rects — in the log); real keys with the nested `hl.dsp.send_shortcut`, real clicks with the
  scratchpad's `vptr.py`. Not built: annotation, a bar narrower than the row.
- `capture_shot.rs` — PRINT TAKES THE WHOLE SCREEN AT ONCE (Max, 2026-11-16, the third round: "the print key takes
  a full screen and shows on the card pill… the user can click to edit the screenshot… or let it save as is… also
  start recording by holding the print key for 1.5 s"). THE KEY = `Press` (pure, the time handed in; tested): `capture
  press` → a running recording is STOPPED and nothing else, else the pointer's screen is taken NOW (`capture_shoot` →
  `grab_screen`, `grim -o` through `desktop_off_loop`, with the windows as they stand — `Frame`; the tool, its pills
  or an earlier preview are taken off first and given `HIDE_FIRST`); `capture release` before `HOLD` (1.5 s) makes the
  shot the screenshot (`Pending::keep`, settled once the picture is in too: `settle` — clipboard, Pictures →
  Screenshots, its pixels kept for the editor; NO notification); held `HOLD` the shot is dropped and `record start`
  runs (`capture_held`), and from `SIGN_FROM` (300 ms) the card's long pill is out saying "Keep holding to record
  the screen" with the task pill's fill growing (`Press::sign`, `capture_sign_frame`; timers only while the key is
  down). `capture shot` = both in one. SINCE 2026-12-10 the sign and the preview are THE CARD'S PILL GROWN, as the
  gear's moments (`card/moments.rs` draws them from `capture_hold_sign`, `capture_preview_thumb`, `push_capture_hang`;
  `clip_long_show` only tells it): where this entry says "the long pill", read that. THE PREVIEW: the card's long pill (`clipboard.rs::push_clip_pill` asks
  `push_capture_long` first; `clip_long_show`, `clip_thumb_ask`/`clip_thumb_of` = the clipboard's thumbnailer into
  the bar's icon array) with the shot small, `Screenshot` and a ×; `PREVIEW_FOR` (4 s), then it folds — under the
  pointer its time STANDS STILL and goes on from there when the pointer leaves (`preview_left`, 1.2 s at the least;
  `capture_preview_look`); the card's own hover leaves the pill alone meanwhile
  (`capture_long_out` in `update_clip_reveal`). A click = THE EDITOR (`capture_preview_clicked` → `capture_edit`),
  its × deletes the file (`capture_preview_close`); a second Print settles the first and takes its place. THE
  EDITOR = the capture tool with `Tool::still` (`Kept`): the shot is the top surface's one big picture
  (`Renderer::set_video_frame` + `Scene::video`, drawn under the dim in `capture_view.rs`, clipped off the banner's
  strip: the live pills stand there), the pills are Region · Window · Screen · Copy text (`capture_pill::children(…,
  still)`), the windows are the shot's own, the button says Save: `capture_still_save` cuts the kept PNG in
  process (`crop_px`: each edge rounded on its own at any scale; `cut`), writes it OVER the same file
  (`part_beside` + rename) and puts it on the clipboard; Screen + Save / Escape / the round pill leave the shot
  whole; `capture_still_text` reads the cut with tesseract. THE SHOT BIGGER ON HOVER (the fourth round): with the
  pointer on the preview the long pill GROWS DOWN into a box with the shot ~360 px wide (`hang_size`: a third of the
  screen at most, the shot's shape) — the clipboard box's own growth out of this pill (`clip_geom` + `capture_hang_extra`,
  `push_clip_pill`'s corner and fill follow `capture_hang_t` as they do `expand_t`), the picture a copy made at that
  size off the loop in `settle` (`Kept::small`) and shown through the BAR renderer's big picture (`Scene::video`);
  the bar's input region reaches down over it (`sync_options_input`), a click on it is the pill's (the × only on the
  pill's row), `capture_hang_sync`/`tick_capture_hang` ease it (no clock at rest). A Print, or the live tool
  opening, takes pill and picture off AT ONCE (`capture_preview_off_now`) and the long pill is held SHUT until the
  picture is in (`Shots::shut`: the pointer resting there brought the card's own hover pill out into the shot).
  QUICK (2026-11-17, Max: "two secs between I press the key and the pill shows up"): grim's PNG of a 3200 × 2000
  screen took 1.3–6.7 s; the screen is taken RAW now (`grim_args` always `-t ppm`, `read_ppm`) and the preview comes
  out of the pixels at once (`prepare`: the small picture, a tiny PNG for the pill's thumbnail — `Kept::thumb`), the
  PNG (`png_rgb`: `CompressionType::Fast`, RGB) + clipboard + file after it (`keep_shot`; `Kept::file` is a OnceLock,
  `dropped` covers a × before it lands, the editor's Save waits `FILE_WITHIN`). The log prints each step's ms after
  the key ("pixels are in", "preview is out", "shot is kept"). The live tool's pictures and Copy text read the PPM too.
  Rig: `capture preview hover|unhover`; the state line says `picture hangs|folding|folded`. THE PAGE'S CHOICES here:
  "Let me choose first" makes the press take nothing and its release open the live tool (`Pending::choose`; a
  hold still records); the file and the clipboard without the banner's strip when Banner is off (`Frame::strip`,
  `settle` — the editor's still stays WHOLE and its Save never reaches above `Kept::cut_top`); the dock drawn
  empty first when Dock is off (`capture_shoot` → `capture_dock_away`, back in `capture_grabbed`); no clipboard
  when that is off (`Kept::clipboard` for the editor's Save too); no preview → the ordinary notification that
  carries the picture (a shot is never silent); the held key's film has sound when Screen recording says With
  sound. Not kept across a dock restart (the file and the
  clipboard are; the preview and the editor's still are memory). Rig: `capture press|release|shot`, `capture preview
  click|close|state`, `capture edit`; the state line says `mode live|still`, `key down|up`, `preview out <file>|none`.
- `filters.rs` + `filters_page.rs` — SCREEN FILTERS (Max, 2026-12-06: paper and black and white, then "on controls we need
  to set filter per screen, set them auto for different times… it have to be complete"; the study, the camera lab and every
  measured number: `docs/screen-shaders.md`, the lab tools `tools/screen-filters/`). Hyprland's `decoration:screen_shader` is
  ONE shader for all screens, run last; an HDR screen hands it the PQ signal (BT.2020, SDR white = its `sdrMaxLuminance`), an
  SDR screen sRGB; only `wl_output` tells them apart. So `filters::shader` WRITES it for the screens of now (`facts` from
  `j/monitors`: id, HDR, white, px/mm), a branch a screen in `main` (`paper(…)` / `bw(…)` with its numbers baked in; a screen
  wearing nothing passes through), every filter in linear BT.709 with white = 1. `filters::assert` keeps it on (idempotent,
  two IPC questions): from `App::apply_screen_state` (dock start, monitoradded/removed, configreloaded — a reload drops the
  option —, every night-light change: on an HDR screen the night light is IN the signal before the shader — Golem's HDR pass,
  `golemFinalMatrix`, hyprsunset's values ^2.2 — so Paper divides it out and B&W divides it out and multiplies it back as a warm
  grey, `night_light`), 1.2 s after any screen rule the dock applies (`assert_soon` from `display::apply`/`apply_all`/
  `apply_mirroring`: HDR, resolution, scale), after every pick, and from `App::filters_tick` (the lighting's 30 s tick) when day turns to night. The ink spread's gate is two levels made into each screen's signal on the CPU (`gate_of`). The file is
  named by its content (`~/.local/state/golem/filters/standard-<hash>.frag`; old ones tidied, other files there left alone):
  Hyprland repaints every screen whole only when the PATH changes (`PropRefresher`, `REFRESH_SCREEN_SHADER`). With nothing to
  wear it takes off only a shader from that folder. The choice is `filters` in settings.json (`FilterChoice`: per screen by
  selector `ScreenFilter { day, night, paper: PaperTune }`, `night_from`/`night_until`: an hour, or None = dusk/dawn by the sun, civil dusk; the day cut at noon). PaperTune's levels
  (0–100): tone = hue 26°–56°, colour = HSV saturation (V 0.86), light = 25·12^t nits (the cap re-solved for it; on SDR a
  fraction of an assumed 200), ink = spread 0.25+0.72t, weight 1+0.8t, contrast 1.40+0.25t (so a dark window's ground still
  reaches the sheet); dark windows = lightness turned over (the spread then takes the MAX, gated on dark), texture = tooth +
  warped-sine pulp in millimetres. Max's paper = TCL tone 35 colour 57 light 47 ink 62, laptop tone 80 colour 54 light 40,
  both dark windows, no texture. The page: Screen (opens on the focused one) · By day · At night (Off · Paper · Black and
  white) · Night from (Dusk · 19:00…23:00) and Until (Dawn · 5:00…9:00), only while a screen differs · Tone · Colour ·
  Brightness · Ink sliders in a row (a notch at as made) · Also (Dark windows as paper · Texture, words that switch on their
  own) · As made. ⚠ THE PAGE MUST FIT THE LAPTOP (1000 logical px, the panel does not scroll): checked 2026-12-06 with every
  row up; add a row only if one goes. Captures are pre-shader: no screenshot shows a filter.
  GLSL check: `FILTERS_SAMPLES=<dir> cargo test -- --ignored filters_samples` then `glslangValidator -S frag` each.
  Rig: `display show filters`, `display pick <g> <n>`.
- `shots_page.rs` — Controls → SCREENSHOTS (Max, 2026-11-16: "show the banner, hide the dock and idk what more…
  the rest is good, build it"): Print takes (The whole screen · Let me choose first — a word row), In the picture
  (Banner · Dock · Pointer), After a shot (Copy to the clipboard · Show the preview) — switches of THE KIT under
  captions —, Screen recording (Silent · With sound: a word row, one line, so the page fits a 900-pixel screen
  with the Dock's hint out); under Dock, only while it is off, "The shot is taken a moment
  later." (Max: tell the person it costs a moment). `ShotChoice` is `screenshots` in `settings.json` (absent =
  the defaults, which are not written; `ShotChoice::now()` where they are used, `change` + `store` on the
  settings' worker for a pick, keys `shots-*`). In the grid among the screen's settings, after Night light
  (symbol `camera`). Rig: `display show screenshots`, `display pick <g> <n>` (groups from 0: Print takes, the
  caption, Banner, Dock, Pointer, caption, clipboard, preview, Screen recording; a switch's 0 is on, Screen
  recording's 0 is Silent).
- `corners.rs` — Controls → ROUNDED CORNERS (Max, 2026-11-18: "quiero control bordes redondeados… adentro quiero
  opciones (ventanas, menus, dock, iconos, OPTIONS, etc)"): one switch for all, then one a `Part` (App windows · Menus ·
  Dock · Icons · OPTIONS · Files and desktop); `corners` in `settings.json` (`Corners { round, square }`, as made = not
  written; a part's choice kept while all are off). A part drawn square = its corners times `corners::k` (0): every
  renderer knows its surface's part (`Renderer::set_part`: the dock, the bar and the card, the desktop and Files'
  windows, the top surface and the deck in the windows' curve) and scales its rects', shadows' and frosted box's radii;
  a GRID may say its own (`GridContent::part`: THE ONE MENU, Properties, a phone's Configure); the icons' plates square
  through `Globals::light.y` (`icon.wgsl`). The APP WINDOWS: the rule `golem-square-windows` (every window, `rounding =
  0`) — live at a pick, in `settings.lua` for the next start (Golem's hyprland.lua runs it last, so it outranks
  floating-rounding, golem-pseudo-frame, golem-stage-frame; `assert_stage_frame` asks `stage_rounding`); the title
  bars follow the window's own corner, and THE PLUGIN'S OWN CORNERS follow the windows (`corners::plugin_lua` →
  `hl.plugin.waveview.corners(square)`, waveview ≥ 2.41: the bar's discs, the □, the arrows' hover square, the
  overview's and the spread's cards, the minimize's flight; told with the rule at a change, and with the bars' choice
  when the plugin asks — `title_bars::tell`). Also squared with their part: Quick Look's clipped pictures, video and
  editor still (`renderer::clip_corner`, the `plate.x` corner) and the banner's bulge round an open module
  (`options::module_neck_k`, the shader's fillet). THE APPS (2026-11-19, `corners::apps_corners`: `windows` = the app
  windows square, `all` = the switch for all off), through the theme the dock publishes (`palette.rs`; a change
  rewrites it at once — `corners::corners_apply` → `palette::corners_changed`, no icons): GTK 4's user stylesheet
  (`corners_gtk4`: libadwaita's `--window-radius` 0 + the frames and window buttons; `* { border-radius: 0 }` for
  all — GTK 4 apps take it at their next start), GTK 3's theme (`corners_gtk3`: adw-gtk3's OWN rounded selectors
  said again square after its import — same weight, later; `rounded_selectors` walks its stylesheet — the open
  windows follow, the theme turns name), Seam (colors.json `corners`; Golem's `seam/golem-chrome.js`
  `gsCornersSet`: an agent sheet on chrome://browser/ — its traffic lights square with the windows, all its chrome
  with all; live, read every 0.5 s) and the lock screen (hyprlock.conf `$golem_rounding` 0 with all, Golem's
  `idle.nix` field + dots). Not reached: Qt apps (their style has no corner setting). A pick is the UI thread's (`corners::is_key` → `App::corners_pick` →
  `corners_apply`: every surface drawn again). Rig: `display show roundedcorners`, `display pick <g> <n>` (0 all, 1
  the line, 2… the parts in order; a switch's 0 is on). THE SPACE BETWEEN WINDOWS is Tiles' slider (`window_gap` px,
  0–20, Golem's own 5 not written; `display::gaps_of`: the edges twice it, under the bar 3/5 of it).
- `title_bars.rs` — Controls → Tiles' TITLE BARS (Max, 2026-11-18: "barra de titulo = dos togles: on/off en flotante
  y en auto arrange (tiling) | botones: izquierda/derecha … colores (semáforo) = on/off"): `title_bars` in
  `settings.json` (`TitleBars { floating, tiled, right, colors }`, as made = floats only, left, colour — not written).
  The bars are waveview's (`src/hyprbars/`): told with `hl.plugin.waveview.bars(floating, tiled, right, colors)` at a
  pick (`apply`, keys `tiles-bars-*`), at start (if not as made) and when the plugin asks — `title-bars` on the socket,
  sent as its bars start, so a plugin loaded after the dock (or reloaded) wears the choice. An older plugin refuses the
  call and keeps its bars as made. Right = the plugin's mirror image (– □ × at the right, pin + card at the left); grey
  = the discs in the bar's ink. On a tile the green disc floats the window; a tile's bar has no pin (floats only).
  Rig: `display show tiles`, `display pick <g> <n>` (0 the gap slider, 1 the line, 2 floating, 3 tiled, 4 the side,
  5 colours; the last two only while a bar is on).
- `tasks.rs` + `task_pill.rs` — TASKS: the long things being done, as ONE pill on the OPTIONS bar
  (what on the left, the pill filling like the player's track, the percentage on the right in a
  slot reserved at "100%"; left of the bell, growing out of its right end so it moves no other
  OPTION; `PillId::Task`, inert on click). GLOBAL by design (Max, 2026-10-09): any work is wired in
  with `let task = app.task_begin("Moving x.iso to Home")` on the loop, `task.set(done, total)` from
  its thread (reports thin themselves out), and dropping the handle ends it — the pill shows the
  newest running task (`+N` for the others), a finished one lingers `LINGER` at 100%. Wired so far:
  the photo import (bytes) and files dropped on a phone. Pointer-free: `waverunner-ctl debug-desktop
  "task <seconds> [what | another | …]"` (one task a name), `debug-desktop "taskbox open|close"`.
  It stands CENTRED between the left band's end and the window's pill (else left of the bell),
  a `STRETCH` longer than its words need. SEVERAL: a scroll down on it opens its BOX — the pill
  growing down into the other tasks, a row each (`push_task_rows`, the playing box's morph and
  zebra); a scroll up or leaving the bar folds it. From the right in the pill: `+N` (the bell's
  amber chip), `Cancel` (same chip; `Tasks::cancel` → the worker's `task.cancelled()` → it
  stops where it can; the task leaves at once), the number. A CLICK on the band COLLAPSES it to
  its number and `+N` (no words, no fill; `task_pill_click`); collapsed, hover shows it whole
  and leaving puts it back, a click while whole keeps it whole (`update_task_hover`). The look
  was settled on `~/task-pill-mockup`. `debug-desktop "taskbox open|close|collapse|peek|unpeek|cancel"`.
- THE CAMERA PILL is gone (Max, 2026-10-11, ff99e88: "get rid of the camera pill"): a phone used as a
  camera is driven from the PHONE pill's box — its camera page (flash, lens, picture, each a line a click
  sets; `phone_pill.rs`) — and the phone's menu (Use as camera / Stop camera, `desktop_camera_use`).
- `phone_pill.rs` — the PHONE pill (Max, 2026-10-11; the start of "a proper phones pill, not only
  for the cam but the whole menu"): on the OPTIONS bar while a phone is plugged in
  (`Desktop::volumes`), a ROUND pill with a phone on it, left of the bell. The pointer on it
  brings a LONG pill out from behind it, leftward, the way the bell's preview comes out: whose
  phone and how it stands — `Max's Pixel · Synced 2 h ago` / `Syncing…` / `Sync off` / `Not set
  up` (not in `phones.json`) / `Locked` (plugged in, not open). A CLICK on the round pill EJECTS
  the phone (`desktop_eject`). One `PillId::Phone`; what stands by the bell stops short of it
  (`phone_pill_reserve`: the task pill's fallback place, the camera pill's right end), and what
  it opens over leaves the bar while it is out (`options_pills`, as for the bell). Pointer-free:
  `debug-desktop "phonepill fake [words]|gone|open|close|free"` — never a click (it ejects).
  ITS BOX'S MENU IS THE ONE MENU (Max, 2026-10-21: "in the one menu look"): the first page of the
  box is a `desktop_menu::Menu` (`phone_menu_ctx` → `phone_menu_sync`, every frame of the bar),
  HELD by the box (`Menu::fit`: its corner, its width, at most its height — past that it scrolls)
  and drawn by the menu's painter with the panel left to the box (`Menu::push_rows`): the same
  symbols (from the desktop's warmed glyphs, put after the covers in the bar's icon array —
  `phone_glyphs_sync`, `set_options_icons`' 4th slice), the quiet accent tint, the red, the menus'
  Ctrl +/−/0 size (the bar's own zoom binds act on `menu` while the box holds the keys). The box
  keeps its header (the long pill) and its place under the pill. The KEYBOARD is the box's while
  it is open (not on the Configure page, whose fields want it; `set_phone_keyboard`, shared with
  the clipboard's and the gear's grabs): `Menu::key` on the menu (a page row turns the box's page —
  `menu_act`), ← / Escape / Backspace back to the menu from a page. Rig: `phonepill fakehelp` (a
  phone whose USB debugging is off: the help rows), `phonepill key down|up|home|end|enter|left|right|
  escape|<letter>` (a fake phone turns pages and does nothing else).
- `term.rs` — THE BOX'S TERMINAL (Max, 2026-11-03; look "A · Words" of https://claude.ai/artifact/TY3gvBZj6k3CqrHgt9AuKe):
  `./` typed in the box makes it a TAB'S SCREEN (`term_on`: the query begins with `./`; `refilter` shows nothing
  else). `./2 cmd` + Enter runs it in tab 2 and shows it, `./2` + Enter shows tab 2, `./cmd` runs in the tab shown
  (`./configure` = that script when the tab's folder has it: `as_script`); a new number makes the tab. THE ENGINE is
  tmux (`WAVERUNNER_TMUX`: the flake's wrapper, `waverunner-dev`'s out-link), its own server `-L golem` session
  `golem`, a window a tab from 1, started as a user service (`systemd-run --unit golem-terminal`: the shells
  outlive the dock and get the session's environment; a rig with `GOLEM_RIG` uses `-L golem-rig`, started
  directly). THE BOX IS A VIEW: a control-mode client (`watch`) only says a pane printed / the windows changed;
  the screen is read with `capture-pane -e` (SGR → `Span`s, `parse_line`; the palette's sixteen via
  `palette::terminal_words`, the 256 cube, truecolour) on the engine's thread, at most every 33 ms, one at a
  time; keys go with `send-keys` (text as hex bytes, `-H`). Drawn by `content::push_term` in the sections' room
  (`term_area`; size in cells from a measured cell — `term_fit` → `resize-window`), the tabs as the deep search's
  words over the field (lit = underlined), the field's chip "Terminal". A program on the WHOLE screen (tmux's
  alternate screen: less, vim, htop) takes every key (`term_raw`, `key_name`), the field says so, Ctrl+Esc gives
  the keys back; a PASSWORD asked on the cursor's line (`asks_password`) is typed in the field as dots.
  Ctrl+C / Ctrl+D with nothing typed go to the tab. COMPLETIONS (stage 2, 2026-11-04): rows over the tabs, the
  best NEAREST the field (`content::term_comp_rects`; the screen's lines up to the cursor go up over them, nothing
  hidden under a row) — the shell history's commands that begin with what is typed (`term_rows`, newest first,
  "history · 3 h"), then the engine's (`Req::Complete` → `complete`): programs on the SERVER's PATH
  (`show-environment -g PATH`, cached 60 s) for the first word or the one after `sudo`/`env`… (`RUNNERS`), the
  folder's scripts, else folders/files of the tab's cwd (`~/`, `/`, escapes; case-blind fallback; Tab with no rows
  lists the folder even for no word, `comps_all`). Up/Down pick (`comp_moved`: Enter then runs the pick), Tab
  takes it, Escape hides them (`comps_hidden`). HISTORY: the newest of `HISTFILE` / Golem's
  `$XDG_STATE_HOME/zsh/history` / `~/.zsh_history` / `~/.bash_history` (`parse_history`: zsh extended + metafied,
  bash `#ts`; several-line commands left out), re-read only when it changed (`Req::History` on every sync), plus
  what the box `sent`; with no rows Up/Down WALK it (`term_walk`, prefix = what was typed, Escape gives it back).
  TABS take a click (`layout.controls` = the words, then the rows → `Hit::Control` → `term_click`), a "+" last
  (tab 0 = `term_new_tab`). tmux's PREFIX: Ctrl+B (the chip says "Ctrl+B") then 1-9/0, n, p, l (`last`), c; Ctrl+B
  twice = the program's. Rig: `debug-query "./2 cmd!"` (the trailing ! = Enter), `debug-desktop "term key <tmux
  key>|text <words>|press up|down|tab|stab|esc|enter|prefix <c>|click <i>|state"`; scratchpad `term-rig3.sh` (its
  own zsh: `ZDOTDIR` + `HISTFILE` in the scratchpad, never Max's history) and `rig-down.sh`.
  THE POWER NIGHT (2026-11-04, Max: "a powerhouse, it is for experts"; studied iTerm2/Warp/Windows Terminal/
  PSReadLine/kitty/WezTerm/fish/fzf/atuin/zoxide/tmux plugins): THE FIELD edits like a shell (`term_line_key`:
  a caret `caret_back`, Left/Right/Home/End, Ctrl+A/E/W/U/K, Alt+B/F/D, Ctrl/Alt+BackSpace, Delete; Ctrl+C clears
  what is typed; `term_paste`: several lines or a program on the screen → `Req::Paste`, tmux's bracketed
  `paste-buffer -p`), fish's GHOST (`ghost`: the newest history line going on from what is typed, faint after it;
  Right/End/Ctrl+E take it, Alt+F/Ctrl+Right a word), Ctrl+R (`searching`: the whole history, every word, `fuzzy`
  + `marks` lighting the letters found). THE SCREEN: scrollback (`scroll` lines back, `Req::Capture` with
  `-S/-E`, pinned while the tab prints, "↑ n" in the corner; wheel — Up/Down keys to a program on the alternate
  screen —, PageUp/Down, Shift+Home/End, Esc back), a pick with the pointer (`term_press/drag/release`, copied
  on release; double click = the word; Ctrl+Shift+C/V), Ctrl+click opens a link or a path (`link_at`, xdg-open),
  Ctrl+F (`find`, `Req::Find` over `capture-pane -S - -E -`, Enter/Up older, Down newer, finds lit),
  `content::term_view` = the ONE mapping of screen lines to rows (drawing and the pointer). THE TABS:
  `./* cmd`, `./1,3 cmd`, `./+ cmd` (`Many`), Alt+1…9, Ctrl+Tab/Ctrl+Shift+Tab, Ctrl+PageUp/Down, Ctrl+B ← →,
  Ctrl+B x/& and the × at each tab word's right close — Max: "no middle click, i want an X at the right of each
  tab" (`term_close_rects`, after the rows in `layout.controls`; `closing` asks — a second click — when something
  runs), Ctrl+B , names (`renaming`;
  `#{?automatic-rename,,1}` + `window_name`), a dot on a word that printed out of sight (`busy`), red when its
  command failed (`failed_tabs`), Ctrl+B y copies what the last command printed (`sent_at` = history line when
  sent → `Req::CopyOutput`), Ctrl+B ? lists the keys (`help`, `help_rows`), the tabs' folders kept
  (`term-tabs`) and the tabs made again in them when the server comes up new. THE SHELL HOOK (`HOOK_ZSHENV`,
  kitty/ghostty's way: ZDOTDIR → our .zshenv gives the user's ZDOTDIR back, then precmd/preexec write
  "status start end line" to `term-status/<pane>`; only a zsh `SHELL`): `term_ran` tells a command that ended out
  of sight after ≥ 10 s (`notify`: busctl Notify on the session bus → OPTIONS — the dev box has no notify-send —, "cargo build failed · tab 2",
  "It ran 3 min"); the box is SOLID while it is the terminal (`card_fill` α → 1 with `card_open`, Max 2026-11-04); no hook
  → what the box saw run. COMPLETION: its own thread (`completer`, only the newest ask) — programs/paths at once,
  then for an argument ZSH'S OWN completion with descriptions (`Zsh`: `COMPLETE_ZSH` in a zsh -d -i on a tmux
  server OF ITS OWN `-L <socket>-complete -f /dev/null` — ⚠ never the tabs' server: its `new-session` started that
  server without our conf once and the tabs counted from 0; request/answer files + Ctrl+G, `compadd` wrapped,
  `zle -C` widget so nothing lists), words the screen shows (`CompKind::Screen`), folders gone to for `cd`
  (`term_went` / `term_frequent`: count × freshness, `term-dirs`). `waverunner-ctl terminal [words]` opens the box
  as the terminal (`Command::Terminal`). HINTS (kitty's hints / WezTerm's quick select): Ctrl+B f or
  Ctrl+Shift+Space letters every link, path, hash, number, address in sight (`worth_a_hint`, `hints_in`: the
  newest get the short letters; a word that reaches the edge goes on at the next line's start), a letter puts it
  in the line at the caret, a capital copies it; the screen is held still meanwhile and leaves out its own
  glyphs under the letters (`push_term` splits its runs: ALL text is drawn in one pass above every rect, so a
  plate can never hide text). A tab running something 10 s+ says how long on its word ("2 cargo 3m",
  `short_time`, `term_tick`). A command NOT FOUND (the hook's status 127) offers `nix shell nixpkgs#x -c …` as the
  empty field's ghost. Columns count a character's CELLS (`cell_width`, unicode-width; Max's starship prompt
  has 🎩 🦀: `line_cells` holds `WIDE` in a wide one's second cell). The box sends a command → the tabs read again
  400 ms later (a silent one still shows as running). Ctrl+B o: the tab IN A WINDOW OF ITS OWN (`term_pop`: the
  configured terminal runs `tmux new-session -A -t golem -s pop-N ; set destroy-unattached on ; select-window`, the
  tab's window `window-size latest` meanwhile — tmux's window-size is per window —; `Tab::popped` from
  `list-sessions`; that session gone → `Req::Unpop`: manual + the box's size again; `resize_all` leaves popped ones
  alone; `%sessions-changed` re-reads the tabs). Pointer without a pointer: `debug-desktop "term at|pick|cpick
  <x> <y> [<x2> <y2>]"`. Rig rounds: scratchpad `term-rig4.sh`…`term-rig11.sh`. Not built: tmux panes.
  SPEED (2026-11-04, Max: "slow to open, close, it blinks when resizing"): (1) the engine's tmux calls go over the
  CONTROL CLIENT (`Ctl`, thread-local to the engine; `run` → `ctl_run`: each command of a list a line, single-quoted
  args — a quote or line break falls back to a tmux process —, replies matched by `%begin`/`%end` time+number in
  `watch`); was a process each (16 ms a request, ~0.5 s an opening; now ~1 ms). (2) Sizes the box asks for are taken
  once they HOLD 300 ms (`term_want`, `SETTLE`): the opening squashed and stretched the room every frame — 14
  resizes an opening, each a prompt redrawn (the blink); and only while the box is Open. (3) `%output` floods are
  coalesced: the watcher marks panes in `Dirty` (`Printed`), waking the loop only when nothing is marked and it is
  not polling; the loop then looks every `POLL_PRINTED` (20 ms) while output keeps coming (1500 wakes/s → ~170).
  (4) Closing AS THE TERMINAL keeps it drawn until the box is down (`term_fade_start/_check`: the generic "search
  only while open" cleared the query first and the box swapped to the apps' grid on its way down; an 800 ms beat
  empties the field when frames stop). `debug-desktop "term screen"` logs the screen's text; scratchpad
  `term-regress.sh` = 27 PASS/FAIL checks of every feature, `term-perf*.sh`/`term-close.sh` time and film.
- `term_pill.rs` — THE TERMINAL'S PILL on the banner (Max, 2026-11-04): right of the card's pill (`term_pill_x`:
  the card pill grown for a dictation, the copy-link as far as it is out; the Mind band after `term_pill_room`), a
  round pill with the terminal's symbol while the box's terminal has tabs (`term_pill_on`; only-while-running hid it:
  Max "i dont see it"); the
  pointer on it → the symbol becomes + and the tabs come out to its right as words (`PillId::TermTab(k)`, measured
  in `term_pill_sync` on every `Ev::Tabs`; running ones in full ink, idle quieter), as the power pills' do; a click
  on + opens the box as the terminal on a new tab, on a word on that tab, on the × at a word's right (`TermTabClose(k)`,
  listed BEFORE its tab: the pointer takes the first pill under it) that tab closes, the box left shut (asked —
  red, a second click — when something runs) (`term_pill_click` → `Command::Terminal`
  + `term_open_new/on`). The dock watches the tabs from its start when their server is up (`term_watch_if_up`:
  has-session only, none started). `debug-desktop "term pill"` logs its rects.
- `power_pill.rs` — THE POWER PILLS (Max, 2026-11-03): the power key's SHORT press (Golem binds XF86PowerOff's
  release to `waverunner-ctl power`; logind ignores it and powers off on a long one) puts a round HIBERNATE pill
  right of the gear (`PillId::Power`; what stands right of the gear moves over by `power_room`, through
  `options_left_start`); the pointer on it brings SLEEP and RESTART out from behind it to its right
  (`PowerSleep`, `PowerRestart`); a click does it at once, the pills gone first. A SECOND PRESS of the key while the
  round pill shows is its click (hibernate; a restart waiting: cancelled — Max, 2026-11-05). They go a moment after
  the hand leaves once it came, or after `UNVISITED` (8 s) with no hand; over a fullscreen the key calls the banner,
  which goes back after. No hibernation (logind's CanHibernate, asked at each press): the round pill is sleep and
  only restart is behind. Rig: `power [open|shut|away|state]`; under `GOLEM_RIG` the machine is never put to sleep
  (`machine` logs "a rig — would hibernate"), elsewhere a click or a second `power` is REAL.
- `desktop_menu.rs` + `glyphs.rs` — THE ONE MENU (Max, 2026-10-21, mockups v50/v52 "All menus":
  "Build all of it"): EVERY right-click — Files' file / folder / several / archive / app shortcut /
  empty space / bin item / bin / sidebar place, the desktop's wallpaper and what stands on it, a
  stick, a phone (and the bar's phone pill's box) — is built by ONE builder, `rows_for(&Ctx)`
  (`Ctx`: `On` = what was clicked, plus what the rows depend on: `here`, `clip`, `desk`, `stick`,
  `undo`, `moving`, `volume`…). The same ORDER everywhere: Open · Copy/Move · Change · Send · Keep ·
  Get info · the way out LAST (Move to bin, or Eject). A row is a SYMBOL + sentence-case words
  (`Row::Item { label, icon, action, danger, off }`; the symbols are the Files mockup's strokes,
  `glyphs.rs` — written once as SVGs, read by the icon loader by path: a file window uploads those its
  menu wears with its own icons, `chrome::icon_keys`; the desktop's top surface lends its first layers
  while a menu is up, `top_glyphs_sync` — Quick Look takes them back; EVERY symbol is read once ahead of
  the first menu — `filer_glyphs_warm` into `Filer::glyphs` for all the windows, `top_glyphs_warm` for the
  desktop — and tests hold every name a row, the pill, the ↶ line or a kind wears to `glyphs::GLYPHS`: an
  unknown name is an empty gap by its words); `›` = the row turns the menu's
  PAGE (`Page`: Open with · Send to · Sort by, each led back by "‹ <its name>"; `Menu::turn` /
  `show_main`; no flyouts); "…" = opens a window (Format…, Wallpapers…, Colours…, Display…,
  Configure…); RED only for what cannot be undone (Delete for good, Empty the bin, Format…). ⛔ NOTHING
  OPENS ON HOVER (Max: "i dont want the open on hover on the menus"): pages and Get info on a CLICK. THE
  KEYBOARD (Max, 2026-10-21; `Menu::key` → `MenuKey`, the hosts `filer_key` / `desktop_shortcut`): ↓/↑ the next
  / previous row that does something (over rules, notes, rows with nothing to do; round the ends; none
  highlighted: the first ↓ takes the first, the first ↑ the last), Home/End, Enter or Space choose, → on a ›
  row turns its page with its first choice highlighted, ← back with the row that turned it highlighted
  (`turn` / `show_main` when the keys drive), Escape closes, a letter the next row it begins. The keys'
  highlight is the hover's tint and stays theirs until the pointer MOVES (`Menu::pointer`, by where the pointer
  stood — hosts update the hover only through it). In Files Shift+F10 / the Menu key open the menu on the
  selection or the folder (`filer_menu_from_keys`). Rig: `files key down|up|home|end|enter|space|right|left|
  shift f10|menukey`, `files type <letter>`, `debug-desktop "key down|up|left|right|space|escape"`. ANOTHER APP
  (Max, 2026-10-21; `other_apps.rs`): the Open with page ends, after a rule, with "Another app" › — a page
  (`Page::OtherApp`, `OtherApps`, `other_rows`, `Menu::show_other` / `other_found`) of every app that opens files
  (`openers`: its desktop file's Exec takes `%f %F %u %U`, web apps left out), A→Z with its OWN icon (a row's
  `pic`, an icon key drawn in its own colours; the file window's `icon_keys` and the desktop's
  `top_glyphs_sync` load `Menu::pictures` as they do the symbols); a SEARCH line at the top (`Row::Search`,
  `search_type`: what is typed filters by substring — Space types there too —, the first found highlighted);
  at the foot "Always use for <kind>" (`kind_of`: shared-mime-info's comment in the shell's language —
  `i18n::lang` —, English made plural), off at first (`toggle_always`, "box"/"boxed"). Choosing an app opens the
  file (`open_with_other`); with the check on, `xdg-mime default` makes it the app (`other_app_default`), it is
  listed first on Open with, and the history keeps `Undo::Default` ("Opened PNG images with Image Viewer from
  now on"), taken back to the owner's OWN choice before (`chosen_default`, read from mimeapps.list; none → its
  line taken out — `unset_default`). PAGES SCROLL (`Menu::scroll`, `pinned`, `capped`, `middle`, `scroll_by`,
  `reveal`): no page taller than the surface; Another app at most `PAGE_ROWS` (12) apps, its search and check
  pinned; the rows between scroll under the wheel and follow the keys; a row scrolled out is neither drawn nor
  hit (`seen`).
  The look: rows 29 px, 14 px symbols at 75 % of the ink, hairline rules between groups, the width the
  words want (214 at least, `width_of`). THE ROW UNDER THE POINTER is a QUIET HOVER (Max, 2026-10-21, after
  macOS and Windows: both are instant, and the blink was our accent band with white words flipping on every
  row — a glide and then a crossfade of it were both taken back): a SOFT TINT at once ("put at least some of
  the colour on the selection") — the panel mixed toward the accent (`MenuPaint::accent`: the palette's, the
  Files window's own) 16 % in the light, 22 % in the dark, toward the red on a red row 14 % / 20 % (`HOVER`,
  `HOVER_RED`, `MenuPaint::hover`, mixed in sRGB, solid as the menu), and never so far that the row's words
  read worse than 4.5 : 1 (or four fifths of what the bare panel gives): a very light accent in the dark stays
  a tint; at the row's radius; the words and symbol keep their ink, a red row its red — never white; none on
  a rule, a note or a row with nothing to do. THE RED (Max, 2026-10-21: tangerine's light "Delete for good" read
  grey): the palette's own red only when it is CLEARLY red as the eye sees it (`reads_red`: OKLCH hue 10°–40°,
  chroma ≥ 0.11 — tangerine's #73310e is a brown at 45°) AND reads at 4.5 : 1 on the panel; else Golem's
  (#c62828 on a light panel, #ff6b6b on a dark one) walked toward black or white until it does (`danger_on`,
  `MenuPaint::danger`); the hover keeps a row that read at 4.5 : 1 at 4.5 : 1. Every shipped palette, both looks,
  the Lighting's and the Saturation's ends, passes (`every_palettes_danger_rows_read_red`, which prints which
  keep their own: 48 of 236). The selection pill's buttons stay neutral (the panel 7 % toward
  the ink). MENU SIZE (Max, 2026-10-21: "add ctrl +/-/0 to
  the context menus (make it bigger or smaller)" — for kids and grandmas): while a menu is OPEN, Ctrl + (=, keypad
  +) / Ctrl − / Ctrl 0 and Ctrl + the wheel over it make it bigger, smaller, as shipped — 80 % to 200 % a tenth a
  step, rows, words, symbols, air, corners and width together, at once (no motion). ONE size for every menu,
  kept (`settings.menu_zoom`, `desktop_menu::scale`/`set_scale`, read the first time a menu opens; `App::zoom("menu", …)`): every menu
  opens at it and one that is up is laid out again (`Menu::rescale`, `filer_menus_rescaled`,
  `desktop_menu_rescaled`), its row under the pointer what is under it now. Its corner STAYS (`Menu::hang`: an
  anchor and which edges hang from it — the pointer's corner as it opened, the pill's ⋯ hanging up, the sort
  menu down from its button), shifted back onto the surface where it would leave it (`place`; back where it
  was at its old size). While a menu is up those keys are the MENU's (`filer_key`, `desktop_shortcut`), not
  the window's zoom; the DESKTOP takes the keyboard while its menu is up (`Desktop::keys_for_menu`, given back
  when nothing is up — `sync_desktop_top_input`), so Escape closes it too. Rig: `files key ctrl plus|minus|zero`,
  `debug-desktop "zoom menu in|out|reset|<n>"`; real keys through the nested compositor with
  `hl.dsp.send_shortcut({ mods = "CTRL", key = "equal" })` (no window: the keyboard's surface). ⚠ WORDS ARE
  PAINTED AFTER EVERY GRID (the renderer's one text pass): a big menu over the selection pill covered its
  symbols and showed its words — so in a file window every word of the chrome under the menu or the box (the
  pill's, the top line's, the i card's) is LEFT OUT, as the files' names are (`chrome::leave_out`, by the width
  it is drawn at). The symbols were never the matter: one picture a symbol, drawn at any size. NEW ROWS: Open in new tab (`filer_tab_open`), Quick look, Duplicate ("name copy",
  `filer::copy_name`, undoable), Paste into folder, Select all, Copy to <the one stick plugged in>
  (`one_stick`), Send to › (a COPY now), New folder with these ("New folder with items", the selection
  moved in, its name typed; `Undo::Grouped`), Get info (Files: the i card; a place, the desktop: the
  Properties box). THE DESKTOP'S WALLPAPER: Undo <what> (`Desktop::history` — its own, 30 kept, recorded
  by rename, bin, new folder, paste, Move to Home, duplicate, send, group; `desktop_undo`, Ctrl+Z) · Paste ·
  New folder · Select all · Sort by › (`desktop_sort`: folders first, then the key; volumes keep their
  cells) · Clean up · Hide/Show icons · Next wallpaper (`controls::next_wallpaper`: the next picture of
  Pictures/Wallpapers, round, through the box's own pick) · Wallpapers… / Colours… / Display… (the
  setting's box mid-screen, as Super+H opens it: `App::settings_box`) · Pause/Play moving wallpaper (only
  while it moves: `controls::HOLD_USER`). Rig: `files menu [n]|placemenu <n>|rows|pick <row>`,
  `debug-desktop "menu [n]|rows|pick <row>"`.
- `desktop.rs` — the DESKTOP: `~/Desktop` as icons behind the windows (macOS/Windows style) on
  its own `Bottom`-layer surface (`surface::create_desktop_surface`; Bottom, not Background, so
  swww can never map over it) with its own renderer + icon array (layer = item index). Lists the
  folder (folders first, case-insensitive; `.desktop` files are launchers with their app icon)
  onto a cell `Grid` at the dock's icon scale (side margins equal and HALF of what centring leaves — `Grid::x0`; the rest of the spare width is shared between the columns, `Grid::pitch`): each file's cell is REMEMBERED in cell units
  (`desktop.json`, path → [col,row]; `place` + `stick`), new files take the first free cell
  column-major and move nothing, `forget` re-flows. Draws the Files-section tile
  (carrier/thumbnail + its name on up to TWO lines as Files' grid — `filer::two_lines`, measured,
  cut in the middle past two (Max, 2026-10-22) — white on a dark shadow; a selected item's wash
  reaches over a second line and the wash of the one under it begins past it; `Desktop::hit` looks
  at the cell above the pointer too, where a second line reaches); no hover magnification (Max). Click = select, DOUBLE click (400 ms) = open (`xdg-open` / the launcher's `Exec=`).
  DRAG = a real Wayland drag of ours (`desktop_lift`: `DragSource` offering `text/uri-list` +
  text, the icon raster on an shm surface as the drag image, `start_drag` with the press serial
  — Hyprland ignores it): over the desktop nothing is shown (no landing-cell wash — Max) and
  the drop settles the item in the free cell nearest the pointer (`desktop_dnd_drop`,
  own-drag branch); over the dock the bin reacts
  (`desktop_drag_dock_pos` = the DnD motion on the dock surface; the dock is raised for the
  drag) and a drop on it → `trash_file`; over any other app it arrives as a file
  (`desktop_send_drag` writes the payload on a thread). `DataSourceHandler` (main.rs) ends it:
  `dnd_finished`/`cancelled` → `desktop_drag_end`. DROP TARGET for other apps: the same
  `DataDeviceHandler` routes a `text/uri-list` drag over the desktop to `desktop_dnd_enter`
  (accept Move|Copy), on drop read the pipe on a thread (`OwnedFd::from(pipe)`, NEVER
  `into_raw_fd` — SCTK closes it) → `import` (move via rename, else copy — a USB file stays on
  the stick; clashes get `name (2).ext` before the FIRST dot) and cluster the files around the
  drop point; a `leave` right after `drop` is Hyprland's habit and is ignored. The input region
  is the WHOLE surface (a drop only reaches a surface through its input region). inotify on
  the folder reloads. Icons come from its own `notif_icons` worker (`unplated` for carriers);
  thumbnails ride the Files thumbnailer (`desktop_on_thumb`). `[desktop] enabled/render_scale`
  in config; `WAVERUNNER_DESKTOP_DIR` overrides the folder (test rigs). Pointer-free:
  SELECTION: a press on bare wallpaper that travels draws a rubber band (`band_hits`: icons
  + names it touches are selected, by path); AN ITEM IS ITS PICTURE AND ITS NAME (Max, 2026-10-22,
  as in Files: `Desktop::thing` — what its picture shows, `seen` from `filer::ink_box` as it goes
  into its layer, and its name's width as last written, `names_w`): `hit` finds nothing on the rest
  of a cell, so a band starts and the wallpaper's menu opens between icons, and a drop there is not
  into a folder (rig: move the pointer, then `debug-desktop "pointer press|release|rclick"`);
  a press on an unselected icon selects it alone;
  a drag of a selected icon takes the whole selection (`Drag.items`, grabbed one first;
  payload = all URIs; a drop on the desktop lands them keeping their arrangement via
  `place_group`, on the bin trashes them all); a click on wallpaper clears, opening clears, and so
  does a RIGHT click on it (Max, 2026-10-22: "the selection should be cleared" — `desktop_open_menu`:
  the wallpaper's menu acts on the desktop; on an icon not selected it is selected alone first, on a
  selected one the selection stays).
  Selected items wear one soft wash (`sel_rect`, the mockup at ~/desktop-menu-mockup).
  Pointer-free: `waverunner-ctl debug-desktop [reload|open <n>|move <n> <col> <row>|import
  <col> <row> <uri…>|select <n…>|band <x0> <y0> <x1> <y1>|forget]`; the live daemon logs
  to `~/.local/state/waverunner/daemon.log`. HIDE/SHOW: a click on bare wallpaper toggles the
  icons (fade; `settings.desktop_hidden`). MENU (`desktop_menu.rs`, THE ONE MENU — its own entry above): right-click → `Menu::new` at the
  pointer (`desktop_menu_ctx`: the wallpaper's, a volume's, an item's), drawn as a `GridContent`
  so it paints over the icons (names under it are skipped), a left press on a row acts on
  release (`desktop_menu_row`), elsewhere closes; `debug-desktop menu [n]` / `pick <row>` / `rows`. RENAME in place: the name
  becomes a field (`Rename`, all-selected first key replaces); the desktop takes the keyboard
  EXCLUSIVE for exactly that long (a Bottom layer gets it on hover with Exclusive, never via
  OnDemand without a click) and `begin_keyboard_handback(KbSurface::Desktop)` returns it;
  keys route first in `main.rs::handle_key_event` → `desktop_key`; a keyboard `leave` mid-name
  keeps what was typed. New folder = "untitled folder" at the clicked cell → rename. PROPERTIES
  (`desktop_props.rs`): the menu's Get info, opened by a CLICK — the menu becomes the box (the
  panel lerps from the menu's rect, `grow_from`; `Props.back` keeps the menu, the `‹ Back` row
  turns it back on a click, any other press closes). Lines: Kind, Contains (folders/files/hidden), Size (a
  folder's tree walked on a thread, `folder_size`), Dimensions (images), Link to, Where, Owner,
  Access, Modified, Created, Opened. `debug-desktop props <n>` opens it without a menu. Not yet:
  per-output surfaces, Escape closing the menu (no keyboard while it is up). SEND TO (Move to until
  2026-10-21; Copy and Move are rows of their own now): that row turns the menu's PAGE
  (`App::send_targets_ask`, for the desktop's menu or a file window's — `SendFor`; `desktop_menu::send_rows`;
  `‹ Send to` → `show_main`): "Plugged in" — the sticks and phones · "On the network" — the other computers. The lists are
  `desktop_send.rs`: sticks = volumes mounted under `/run/media/<user>` or `/media` (read from
  `/proc/mounts` at once; an unmounted stick is not listed) PLUS every volume on the desktop
  (`Desktop::volumes` — a phone goes to `phone_dest`: its first storage's Download), devices = KDE Connect's paired AND
  reachable ones (`kdeconnect-cli -a --id-name-only`, asked on a thread — "Looking for devices…"
  until it answers; a `desktop`/`laptop` type, read with `busctl`, goes in the second list).
  `Action::SendTo(n)` indexes `Desktop::targets`; `desktop_send::send` runs on a thread (`App::send_to`): a stick
  gets a COPY (then `sync -f`; taken back as `Undo::Copied`), a device a SEND
  (`kdeconnect-cli --share`, the file stays; folders are skipped), and the outcome is a
  notification (`desktop_send_notify`). PASTE (wallpaper menu, only when the newest clip is
  files — `App::clipboard_files`): `desktop_send::put` copies them in, or moves them if they
  were cut, around the click. PLUGGED-IN VOLUMES (`mounts.rs`): one worker follows the session's
  volume service through `gio` (`gio mount -o` for changes, `-li` for what there is —
  `parse_listing`) and MOUNTS every removable volume and phone (MTP/gphoto2/AFC) that wants
  automounting, once per time it appears (so an eject is respected while the stick stays in);
  EVERY ANDROID LANDS (Max, 2026-10-09): a phone is told apart by its address AND its USB node (it re-enumerates when its owner allows the computer — by the address alone it stayed "already tried"); one that refuses to mount (locked) is asked again every `TICK` while plugged in; the USB bus itself is read every `TICK` (`usb_phones`, sysfs only: adb or MTP/PTP interface, or a phone maker's device that is nothing else) for phones the service does not show — one of those with adb allowed is switched to file transfer (`nudge`: `adb shell svc usb setFunctions mtp`, twice at most), and any phone that is plugged in but not open stands on the desktop CLOSED (`closed()`, `Mounted::closed`, at the path its folder will have so the icon keeps its cell): Open says what to do on the phone, its menu has no terminal and no Eject, Mirror/camera work as ever; A PHONE'S OTHER ROWS (`desktop_phone.rs`, over adb, off the loop; Max, 2026-10-09): Import photos (`import_photos`: DCIM + Pictures → `Pictures/<phone>/<album>/`, only what is not there at that size — `parse_shots`/`missing`, `adb pull -a` a folder's batch; from the mounted folder when there is no adb), Use / Stop phone's internet (`phone_internet`: `svc usb setFunctions rndis`, then `ncm`, the cable saying whether it took — `UsbPhone::tether`; a tethering phone stands CLOSED and is never nudged back), Properties last (the Properties box with the phone's own lines, `facts`/`parse_facts`: model, Android, battery, storage); files DROPPED ON a volume's icon are copied onto it (`desktop_volume_under`, `desktop_drop_on_volume`: a phone's Download via `adb push`, a stick's top folder), from the desktop or from another app; the mounted list comes to `App::on_mounts` and each stands on the desktop as a `Kind::Volume`
  item (path = the mount's folder: `/run/media/<user>/<label>`, or `$XDG_RUNTIME_DIR/gvfs/
  mtp:host=…` for a phone — `mount_path`). A volume is NOT a file of the desktop's: its menu is
  Open · Open in terminal · [Mirror screen, a phone: `scrcpy --serial` from the mount uri, `phone_serial`/`mirror`; its window opens floating, centred and phone-shaped — `mirror_size` from `adb shell wm size`, declared with `window_memory::declare_sized`; `adb devices` is asked first (`phone_debugging`): not listed → "turn on USB debugging", unauthorized → "allow this computer", as a notification · Use as camera → the menu turns its PAGE to the phone's LENSES (`Menu::show_lenses`, `desktop_show_lenses`: `scrcpy --list-cameras` asked once per phone off the loop — "Asking the phone…" — `parse_lenses`: a back camera is ONE camera to Android and changes lens with the zoom, so Ultra wide = zoom 0.5 when its range goes below 0.6, Main = 1, Telephoto = 5 (or 2) when it reaches that, Front = its own id; `Action::Lens(n)` starts it, the one in use is ticked) — while it is on the menu itself has Stop camera (`Action::CameraStop`) and, right under it, the lenses (`desktop_menu::Volume`, the one in use ticked; picking one ends the camera and starts it through that lens): `camera()` = `scrcpy --video-source=camera --camera-id= [--camera-zoom=] --camera-fps=60 --video-bit-rate=16M --v4l2-buffer=50 --no-window --v4l2-sink=` the loopback device (`camera_device`, Golem's "Android WebCam" /dev/video10; fed = its sysfs `state` reads `capture`, `camera_fed`), running ones in `Desktop::cameras` (path → pid; the row SIGTERMs it; it dies with the dock, PDEATHSIG). The apps get it through `golem-camera-relay <device> <name>` (`camera_relay`; Golem's `system/home/phone.nix`: gst `v4l2src ! queue ! videoconvert ! YUY2 ! pipewiresink mode=provide`, PipeWire node `golem-phone-cam` under the phone's name) — the device lends an app only TWO frames (keep two → half the frames, keep three → none) and has one reader at a time; ⚠ never raise v4l2loopback's max_buffers (8 segfaulted PipeWire). Without the relay on PATH: a source made on the device by hand (`camera_announce`, `pw-cli create-node`, node `golem-phone-camera`; `camera_withdraw` at the end and at dock start). `adb devices` is asked first (`phone_debugging`): not listed → "turn on USB debugging", unauthorized → "allow this computer", as a notification] · Eject (`Menu::for_volume`, `mounts::eject` = `gio mount -e`, else
  `-u`); it is left out of Cut/Copy/Move to/Move to Home; on the bin (the row or a drag) it is
  EJECTED, never trashed; a drag of it offers a copy only; its remembered cell goes when it does. It stands on the RIGHT (`place`: first free cell
  from the top-right). Hide/show is a FADE of the whole surface (`scene.alpha`), volumes included.
  A device connected WHILE the icons are away shows ALONE once (`Desktop::solo`, `Live::only`,
  fading by the same surface opacity — one group fades at a time); the next wallpaper click
  brings the others back beside it (at once, no fade: one surface opacity), the one after puts them all away.
  MENUS ON TOP (`desktop_top.rs`): the menu and the Properties box are drawn on a SECOND layer
  surface (`waverunner-desktop-menu`, Overlay, same anchors and size as the desktop's so points
  agree) — the desktop is under the windows and its menus must not be. It takes the pointer over
  the whole screen only while one is up (a click anywhere else, a window included, just closes
  it); its pointer events go to `desktop_pointer` (`PointerSurface::DesktopTop`). Without it
  (`desktop_top_ready` false) they are drawn on the desktop as before.
  KEYBOARD (`desktop_take_keys` / `desktop_keys_arrived` / `desktop_drop_keys`, `Desktop::keys`):
  the layer asks for NO keyboard at rest (on-demand would be handed it on mere hover). A left
  click takes it EXCLUSIVE (immediate), and on the keyboard `enter` it drops to ON-DEMAND at
  once — ⚠ an exclusive layer has the POINTER pinned to it too (Hyprland `m_exclusiveLSes`:
  every click anywhere goes to it; the first cut trapped the workspace). On-demand it keeps the
  keyboard until a window is clicked (follow_mouse=2); the keyboard `leave` sets None again. It
  is also given back when a window opens/closes/moves or the workspace changes (hypr.rs), and on
  Escape with nothing selected. Rename is Exclusive only while typing. Keys route in
  `handle_key_event` after the rename branch → `desktop_shortcut`: Ctrl+C/X/V/A, Delete, Enter,
  F2, arrows (`neighbour`), Escape.
  HARDENING (2026-10-08 review): a `.desktop` file is a shortcut only when TRUSTED — executable,
  or an installed app's own (same file name + Exec as an indexed entry, lifted in
  `reload_desktop`); otherwise a plain file under its real name whose double click says so and
  whose menu starts with "Allow to run" (`locked_shortcut`, `Action::AllowRun` = chmod u+x).
  File work for a drop, a paste and Move to Home runs OFF the loop (`desktop_off_loop`); copies
  refuse to go into themselves or round a link (`desktop_send::inside`, `copy_all`), a move takes
  the original only after a successful `sync`. Folder changes are coalesced (`desktop_reload_soon`,
  40 ms). At a reload, rename/menu/press are carried over BY PATH. A texture layer belongs to a
  PICTURE key, not an item index (`Desktop::layer_of`, `Live::layers`).
- `card/` — the CARD: a shelf that rides the windows (the mockup at ~/terminal-mockup/new). ONE
  card with ONE list; it sits inside a window (under the bar, on the right, `WIDTH` wide, 10 in
  from the edges), is turned on per window from the card button at the right end of the window's
  title bar (drawn by the waveview plugin; it sends `card toggle <addr>`, we tell it the state
  with `hl.plugin.waveview.card(addr, on)` — `card_tell_bar`), follows the focus only onto
  windows it is on for and stays on its window otherwise, and unrolls from the top. Four files
  plus drag-and-drop:
  - `model.rs` — the items (`card.json` in the data dir): a text is kept whole; a
    file/folder/picture is kept as its PATH (not copied); a picture that came as pixels is saved
    under `card/` and goes with its item. `facts()` reads what a path is — on a THREAD
    (`card_add_paths`): a folder is counted and a phone's storage is slow. `wrap`, the MIME
    tables, `out_mimes`/`payload` for a drag out.
  - `view.rs` — one frame as a `Scene` + the `Tile`s the pointer is tested against.
  - `place.rs` — where on the window: `Place` (the distance from the NEARER side, so a resting or
    thrown card is still exactly there when the window is resized — not a share of the width),
    `card_rect` (edges on device pixels), `travel` (the capped pace: `TRAVEL_SPEED`/`ACCEL`/
    `BRAKE`), `Swipe` (a run of sliding scroll; `thrown()` = brief, one way, far enough).
  - `dnd.rs` — DROP IN (`card_dnd_enter/drop/received`, routed by `DataDeviceHandler` when the
    drag is over the card's surface): the richest type first — `text/uri-list` (local paths →
    items; none local → the picture's pixels if offered, else the text), one `receive` at a time
    on a thread that gives up on an app silent for `DROP_PATIENCE` (`read_patiently`),
    `finish()`/`destroy()` always sent. DRAG OUT (`card_lift`): a real Wayland drag,
    COPY only, the item stays. It is carried as a PICTURE OF ITSELF (`card_drag_picture`: the
    tile drawn on the CPU — `view::tile_picture` on a `Canvas`, text through
    `Renderer::text_to_pixels` — on an shm surface, `App::drag_picture`), held where grabbed. ORDER: a drag over the card — another app's or one of the card's
    own items — makes the list open a place where it would land (`Card::opening` →
    `view::insert_index`, judged where each item BELONGS; the items from there on ease down by
    `View::shifts`; the carried item is `View::hidden`); a drop of an own item is `Card::move_to`,
    of anything else an insert at that place (`drop_index` → `card_push(…, at)`).
  - `mod.rs` — the state and everything on the loop. PER WINDOW (`Card::wins`, by address →
    `Win { on, place, width }`): all three last until the window closes (`card_window_closed`,
    from `closewindow`) and survive turning the card off and on; `Session` keeps them in the
    runtime dir so a restarted DOCK finds them (`card_restore_session`; addresses are checked
    with `valid_addr` + `window_exists`). AWAY (`Away` bits: `Drag` — the plugin's `card lifted
    <addr>` / `window-placed <addr>`; `Nudge` — the OPTIONS pill's window gestures, from
    `nub_drag.rs`; `Swipe` — the plugin's `card away` / `card back` around a workspace swipe):
    the card is gone at once and back, unrolling, only when NO cause is left (`card_away` /
    `card_back`). It does not follow a moving window. WAITS (`Wait`, one timer for all —
    `card_wait(what, delay)` sets or pushes back a deadline, `card_waited` acts): the wheel
    gesture's end, the pill scroll's end, the throw's judgement, the return after a swipe. THE
    SURFACE: its own `Top` layer covering the output (`surface::create_card_surface`), ordered
    UNDER the dock by a layer rule (`declare_layer_rule`); the card is drawn where
    `hypr::window_spot` says its window is, only its box is in the input region; the renderer is
    built at the first summon and PARKED (shrunk to 8 px) while there is no card anywhere. The
    window's place is re-read on layout events and the plugin's notices; a 2 s poll runs only
    while a card is showing (the safety net, and what ends a drag never reported over).
    SIDEWAYS: a scroll on the title bar (`card slide <addr> <delta>`, every step as it comes) or
    sideways over the card (`card_wheel`: one axis per gesture; while it slides, the whole
    surface takes the pointer) sets the card's `Place`; the card TRAVELS there (`Card::at`). A
    CLICK on an item (press and release without carrying it off) = `card_paste`: the item goes
    on the clipboard (text, or its file) and is pasted into the card's window (Ctrl+V;
    Ctrl+Shift+V for `SHIFT_PASTERS` — not foot, which Golem sets to Ctrl+V; `card paste <n>` does it
    without a pointer). A
    brief scroll that stops is a THROW: outside the window on that side. Edges resize it (`GRIP`,
    `WIDTH_MIN..MAX`). Pictures ride the Files thumbnailer (`card_on_thumb`) into a 32-layer
    array; one pushed out is forgotten and asked for again when next on screen.
  SESSIONS (Max, 2026-10-09): the card's HEAD — its buttons are at the TOP, right under the
  pointer that called it (`view::band_slots`, `BAND_ROW`; the names say foot from when they were
  there; since 2026-12-09 the head is the strip's band, `card/band.rs`) — holds Pinned · Memory. New is Memory's FIRST ROW (`model::new_row`, id `NEW_ROW`). A SESSION (`model::Past { id, at, name, items }`) is a working set; `Card::memory` is
  ALL of them, newest first, and EACH WINDOW works with one (`Win::session`, until it closes).
  When the card comes to a window (`card_attach`, from `card_summon`) it shows, in this order: the
  session that window was given; else the one a window of the same TITLE was given before
  (`Card::titles`, groomed title → session, kept in `card.json` — so a resumed task finds its card
  another day); else the only one there is; else it opens on MEMORY for one to be picked
  (`Card::session_for`). With no session at all a first one is started. NEW (`card_begin`) starts
  a session for this window, NAMED after its title (`card_host_title` = `task_title::groom`); it is
  in memory at once, even empty, so another window can pick it straight away. MEMORY's page lists a
  row a session (`model::session_row`: name, date · count, its first things; this window's own is
  rimmed); a click gives it to this window and remembers it for the title (`card_recall`), its ×
  forgets it for good (`card_forget` → `Card::lose`). PINNED's page is the pinned items; an item
  is pinned by the PIN beside its × (`Tile::pin`, `Card::pin` — a COPY, so it outlives the session;
  the pin stays lit, a second click unpins). The button of the page that is up is lit; pressing it
  again goes back to the session. `Card::items` is ALWAYS the list on screen — the open session's
  (`Card::open`), the pins, or the rows — taken OUT of `memory`/`pinned` meanwhile (`put_back` /
  `take_out`; `Card::sessions()` is the whole truth for saving), so order, drags, × and
  click-to-paste work the same on every page. A drop on a window with no session starts one
  (`card_push`). An item carries `at` (when) and `from` (the app's class) — for memory and for the
  PHONE BRIDGE to come (an Android panel showing the session and the pins; not built). A picture of
  the card's own is deleted with the last item that shows it (`Card::keeps`). Not built: renaming
  a session by hand.
  THE CARD IS A CHAT WITH YOURSELF BESIDE EVERY WINDOW (Max, 2026-10-09; the approved mockup is
  ~/terminal-mockup/chat — `#demo` plays it, `#chats` shows Memory). What that added, over the
  sessions above: HEAD = Memory · Pinned by name, then THREE ROUND BUTTONS with an icon — clipboard,
  dictionary, emoji (`Foot`; now the band's slots, `band_slots`). DICTIONARY (`Page::Dictionary`, `card_dict_rows`):
  the card's search is where the word is typed (it has the cursor as the page opens) and each
  language that has the word answers as a row — the clipboard box's own offline data, through
  `App::dict_define` (loaded on first use, `card_dict_loaded` when it is in). EMOJI
  (`Page::Emoji`): the picker as the WHOLE card under the head (`bar::bottom`'s `Page::Emoji` arm),
  and a pick goes straight into the window. Clipboard and Dictionary are LENT pages
  (`Page::lent`): no ×, the pin's place is a `+` = keep it in the memory. An open memory's NAME floats over
  its items (`bar::name_rect`; a click renames it — `Field::Name`); every item carries a small
  line with its time (`View::notes`, `model::when_text`). MEMORY lists the memories as a messenger
  lists chats (`ROW_H`, a coloured initial, the name, the last thing, its time) with NEW at the
  bottom, in the input box's place. CLIPBOARD (`Page::Clipboard`, `card_clip_rows`) is the plain
  clipboard's history as rows (ids `CLIP_IDS + clip.id`; a click pastes, the pin's place is a `+`
  = keep it in the memory, `card_keep_clip`; refreshed by `card_clip_changed` from
  `clipboard.rs`). `bar.rs` is the BOTTOM (`bottom()` lays it out, `draw()` paints it, `Bottom::hit`
  tests it): the SEARCH — a circle with the magnifier that opens into a field (`Field::Seek`,
  `Card::query`, `Card::matches`; a memory is found by its name or anything in it) — and under it
  the INPUT BOX (an open memory only): the paperclip on its left, talk-to-text and record on its
  right, all inside it (no emoji button: emoji are for the WINDOW, from their own page). THE KEYBOARD: the card has none until the input box, the search or the
  name is clicked (`card_take_keys`: an exclusive grab that drops to on-demand the moment the
  keyboard arrives, as the desktop does; while it has it the WHOLE surface takes the pointer and a
  click off the card gives it back — `card_drop_keys` — because the card's window is still the
  compositor's active one: a click on it changes nothing there and the keyboard stayed on the card;
  `KbSurface::Card`; keys route first in `main.rs::handle_key_event` → `card_key`). In the box
  it has a real WRITING CURSOR (`Card::caret`, a place among the draft's characters;
  `model::wrap_spans` breaks the draft into lines WITHOUT dropping a character, so a place in a
  line is a place in the text): the arrows, Home/End, Delete, and a click puts it between the two
  letters nearest the pointer (`card_place_caret`, by measured widths); and a SELECTION
  (`Card::anchor` = its other end: Shift with a move, Ctrl+A, or a press in the words and travel —
  `Press::Select`; typing, Backspace and Delete replace it, Ctrl+C / Ctrl+X copy and cut it), drawn
  as a band per line behind the words (`BarView::select`); the wheel over the box scrolls its lines
  (`Card::draft_first`), and its lines break by the measured width of each letter
  (`model::wrap_spans_by`, `Card::letter_w`); the other fields (search,
  name, the picker's search) still write at their end only.
  ENTER KEEPS what is written in the memory, CTRL+ENTER SENDS it to the window (text only, pasted
  after the keyboard is handed back), Shift+Enter breaks the line, Escape gives the keyboard back.
  The EMOJI picker (a tray over the box: EVERY emoji of `emoji_table::EMOJI` on a grid that
  scrolls under the wheel, with its own search — `Field::Pick`, `Card::repick`, the clipboard
  box's `emoji::emoji_matches`; the ones used lately come first (`Card::recent`, kept in
  `card.json`), and a row of KINDS along its bottom jumps the grid to faces, people, animals,
  food… — `Bottom::kinds`, `Hover::Kind`; emoji ONLY: GIFs and stickers were cut, Max 2026-10-09,
  each chat app sends its own properly and takes a pasted one its own way) puts an emoji where the cursor is: in the
  box while the card has the keyboard, straight into the window otherwise. The PAPERCLIP opens the
  desktop portal's file picker (`bt_files::pick_file_waiting`, on a thread). `voice.rs`: a VOICE
  NOTE is recorded with `pw-record` (16 kHz mono WAV under the card's folder; stopped with SIGINT
  so the file is closed properly) and kept as a `Kind::Voice` item (`aspect` = its seconds; a play
  button, a wave drawn from its id — NOT its real sound — lit as it plays through `pw-play`);
  a MUTED microphone is said before recording (`voice::mic_muted`, `wpctl`) and a recording of
  nothing but silence is said and not kept (`voice::loudest`);
  TALK-TO-TEXT records the same way and runs **whisper.cpp** on it when the talking stops
  (`voice::engine`: `whisper-cli` from `WAVERUNNER_WHISPER` / PATH / `<data>/whisper/engine/bin`,
  the model = `WAVERUNNER_WHISPER_MODEL` / the first `<data>/whisper/ggml-*.bin`), the words land
  in the input box to be fixed before they go anywhere. Not built from the mockup: ONE item made
  of several things (text + picture + voice composed together — each still lands as its own item),
  dragging a single piece out of such an item, GIFs and stickers (no source), typing to search without clicking the magnifier first (the card has no keyboard
  until clicked). Pointer-free: `card write <text>|keep|send|find <words>|rename <name>|clipboard`.
  ZOOM (`card_zoom`, `Card::zoom()`, kept in `card.json`): of the WHOLE card — tabs, items, icons,
  emoji, the input box (Max, 2026-10-09). Everything is laid out as if the card were `1/zoom` its
  size about its top-left corner (`view::virt`) and the finished scene is scaled up from that corner
  (`view::zoom_scene`; the card's own frame, rim and shadow hold). `Card::tiles`, `drop_y` and every
  hit test live in that laid-out space: the pointer is brought into it first (`Card::inside`,
  `Card::outside` back) — so NO layout code knows about the zoom (`View::zoom` is always 1 now;
  `ZOOM_MIN..ZOOM_MAX`, a tenth a step); Ctrl +/− and Ctrl 0 do it ONLY
  while the pointer is on the card. The card never has the keyboard, so those keys are compositor
  BINDS that exist exactly that long (`card_keys`: `hl.unbind` then `hl.bind(key,
  exec_cmd("waverunner-ctl card zoom in|out|reset"))` on the pointer's enter, `hl.unbind` on its
  leave and whenever the card goes away; `ZOOM_KEYS`).
  Pointer-free: `waverunner-ctl card [toggle [addr]|all|add text <…>|add file <path>|remove
  <n>|clear|state|rate <speed> [accel]|new|memory|pinned|session|pin <n>|open <n>|forget <n>|zoom in|out|reset|<n>]` (`open`/`forget` take a row of Memory). Not built: a card button for Seam/staged windows (no
  Golem bar), drawing it in its window's place in the stack (it draws over a window overlapping
  its own), per-output.
  THE CARD, REDESIGNED (Max, 2026-10-10; the design is the mockup `~/terminal-mockup/card/index.html`,
  look = its `?zpills`; being built in stages — what follows is what is IN, and replaces what the
  paragraphs above say where they differ). LOOK: no orange — `Paint::accent()` is the card's own hue,
  stronger and brighter (not linearised: the words are drawn with these values); what sits on the card
  is in two ZEBRA tones of its colour (`Paint::zebra`, `tone`; steps `ZEBRA_1/2`): the buttons the
  lighter, the button of the page that is up the other, the first item the darker, the second the
  lighter. HEAD: round buttons from the left (emoji, pinned, clipboard, dictionary), Memory by name at
  the right; the lit one is an ARROW UP (back to the session); the page's name small under them
  (`Page::title`, `head_h`, `list_rect(rect, Some(page), bottom)`); Memory's page is "Sessions" — a
  row is the name and the date (`ROW_H` 38). TIMES (`model::when_text`): "14:21", "3d ago",
  "8/30 10:30", "9/25/25 12:15"; month first only for en_US/C. THE KEYS FOLLOW THE POINTER
  (`Field::Card`, `card_hover_keys`, `card_rest`, `Card::tabbed`): on the card — only while its window
  is the focused one — it has them with no click; Tab, Escape or a click-paste hand them to the window
  until a click on the card or the pointer leaving and returning; while something is written it keeps
  them. The card is HIDDEN while its window is not the focused one (`Away::Focus`; staying unless
  covered, and not drawing its covered part, were tried and rejected — the real fix is waveview
  drawing it in the window's place in the stack). BOTTOM (`bar::bottom(rect, page, seeking, picking)`):
  one line of hint while it has the keys, the search field in its place once a letter is typed; no
  search button, no New, no input box. WRITING IS IN THE LIST: Enter (or Enter in the search) on a
  session or on Pinned opens the box after the last item (`card_write_new`), an item's PENCIL opens it
  in the item's own place (`Hover::Edit`, `card_edit`, `Card::edit`); `FootView::writing`, the tile of
  id `view::WRITER`, `Bottom::with_input`, `bar::box_h`; Enter keeps, Escape drops; Enter on Sessions =
  a new session. THE DISK (`Hover::Pin` now means it; `GLYPH_DISK`) on every item of every list, its
  menu (`Card::menu`, `menu_rect`, `menu_rows`, `MenuView`, `card_menu`): Pin · Memory · New session —
  always a COPY of its own (`copy_of`, `pin_copy`, `keep_in`); Memory = choose a session on its page
  (`Card::picking`, `card_picked`; title "Keep in which session?"). `card_flash` says what was done
  where the hint is. Pointer-free: `card key enter|escape|tab|backspace`, `card edit <n>`,
  `card disk <n>`, `card menu <row>`. THEN (2026-10-10 night): "Removed · Undo" / "Session forgotten ·
  Undo" in the hint (`Undone`, `card_undo`, `card_undo_over`, `card_flash_long`); a session is
  forgotten at the SECOND click of its × (`Card::arming`), renamed by the pencil of its row
  (`Card::renaming`); a session with nothing in it is gone once left (`Card::prune`); HOLD SPACE = a
  voice note for as long as it is held (`Card::space/held`, `card_key_release`, `HOLD_MS`), talk on
  voice-to-text's page; a dashed frame on an empty session / Pinned; "Nothing to search" on an empty
  list; a × on the clipboard's rows (deletes the clip). AN ITEM CAN BE MADE OF PARTS
  (`Item::parts`, each an item; `body` = their words): laid out and drawn by `view::pieces`,
  `mixed_height`, `draw_pieces`, `piece_rects` (files as 64 px thumbnails side by side, a voice note
  as a row, a part with `from` under a rule with that name = an ANSWER); the writing box holds the
  parts already put in (`Card::sealed`, `card_seal`, `card_unseal`) over the line being written, and
  has ONE button, the +, whose menu (`Card::plus`, `card_plus`) is Image · File · Voice note · Voice
  to text; while `Field::Box` is up whatever `card_push` is given becomes a part (`Card::keeping`
  guards the keep itself); Backspace on an empty line takes the last part back. A CLICK on an item
  made of parts OPENS it (`Card::wide`, `card_click`): its voice notes are written out
  (`card_write_out` → `Item::said`), and the piece under the pointer answers alone — `Card::item` /
  `item_mut` look into parts, so paste, lift and play take a part's id. A long text shows
  `MAX_LINES` (6) and "Show all" (`has_more`, `Tile::more`, `Hover::More`). THE VOICE NOTE: play
  symbol, its title (`body`, unless it starts with `VOICE_NAME`), a line with its two times,
  "Transcribe" (`Hover::More` on it); its pencil writes the title, one recorded with Space asks for
  it (`Card::name_next`). VOICE TO TEXT has its own page (`Page::Talk`, `Foot::Talk` first in the
  head, `talk_mic`, `Hover::Mic`, `card_said`): what is said goes into the WINDOW and stays as the
  page's one item (`Card::said_last`). THE DICTIONARY works as Pinned (`Card::looked`, saved;
  `card_look_up`, `card_keep_word`): a word is written in the box (no + there: `Bottom::plain`) and
  kept as an item whose parts are the word and one ANSWER a language. Pointer-free too: `card undo`,
  `card key space|space-up`, `card plus`, `card click <n>`, `card talk`, `card said <words>`,
  `card dictionary <word>`. ⚠ never `rustfmt crates/daemon/src/main.rs` (it reformats the whole
  crate): format `card/*.rs` only. THEN (2026-10-11): Memory's search lists the THINGS found under
  their session's row, then "Pinned" (`Card::finds/find_rows`, `search_all`, `is_row`, `PINNED_ROW`,
  `FootView::rows`); a click on a voice note's line plays from there (`Hover::Line`, `Tile::line`,
  `card_play_from`, `voice::tail_wav` — the player is given a copy that begins there); an item made
  of parts is carried as its first words. THE TRANSLATOR (`Page::Translate`, `Foot::Translate`
  before the dictionary's, `FEET` 7, `Card::translated`, saved): the Pinned flow, what is written
  kept with its translation as an ANSWER named by the two languages; told from its words
  (`language_of`), else the pair picked from the menu a click on that rule opens (`Hover::Lang`,
  `Card::lang`, `lang_strip`, `LANG_ROWS`, `card_lang`; kept in the item's `from` as "es>en",
  `pair_of`); done by `translate()` on a thread — `translateLocally -m <from>-<to>-tiny`, the
  words on its input, through English when neither side is English — the engine being the flake's
  `translate` package (pkgs.translatelocally + the es/fr/de↔en tiny models), out-linked by
  `waverunner-dev` at `~/.local/state/waverunner/translate` and named by `WAVERUNNER_TRANSLATE`.
  Pointer-free: `card translate <words>`, `card lang <n> <row>`. The translator knows six languages (en es fr de pt it; pt/it are
  Mozilla's Firefox tiny models, the flake's `mozModel`). EVERYTHING on the card scrolls the same way
  (`card_scroll_by`: fingers 1:1, a wheel's notch eased, a glide when let go fast) — the list and the emoji
  grid (`Card::scroll_pick` says which); what is written in the box scrolls by the pixel
  (`Card::draft_off`, `BarView.first_off`). A VOICE NOTE (2026-10-11): its title is written IN the note (dimmed "Type a title",
  no box); its button is play/PAUSE (`Card::paused`), a click on its line plays from there when playing
  and pauses there when not; "x1" at its foot goes round `voice::SPEEDS` (x1, x1.5, x0.75 — for every
  note; `voice::stretch` = WSOLA, the pitch kept; `Playing::at()` is the place in the note). THE CARD'S PILL ON THE BAR (2026-10-12, a first cut "to see
  how it feels"): the clipboard pill's place and machinery (`PillId::Clipboard`/`ClipboardBox`, `clip.peek_t`)
  with the card's symbol (`GLYPH_CARD`); a CLICK turns the card on/off for the focused window
  (`card_pill_click`), HOVER shows the long pill with the session's last thing (`card_pill_words`), a SCROLL
  DOWN hangs the card itself under the bar (`Card::banner`, `card_banner`, a fake window spot in `sync_card`)
  and a scroll up or leaving both folds it (`card_banner_check`). The old clipboard box is still in the
  code (its shortcut opens it); `clip_paste` is unused. Test verbs: `card banner open|close|click|words`.
  Icons of the head: since 2026-12-09 the strip's symbols (`Foot::strip_icon`, measured from the font;
  the old per-icon nudges, `Icon` and `card icons`, went with the round buttons). The whole mockup is in; what it
  has that this has not: Portuguese and Italian (no packaged model), a download on a click.
  LAST (2026-10-11): a drag held over a button of the head turns the card to that page
  (`Card::dnd_foot`), and a drop does what its page does (`card_push`: translated, looked up, kept in
  the session whose row it was let go on — `Card::drop_session`; an item of the card's own lands on
  another page as a copy, `Drag::item`); the pencil is on every item of one's own (a file opens in the
  box as a part); THE EMOJI'S PAGE has its kinds along the top (the one in view marked:
  `BarView::kind_now`, `Bottom::first_in_view`), the grid under them, and at the bottom a line of hint
  where the search shows once something is typed. Not done: a drop on the clipboard's page.
  PROJECTS (`card/project.rs`; Max, 2026-12-01: "we have several projects at the same time happening… a place with
  the prompts and a short resume… that i can check to know how the project is going"; the study behind it is
  `~/reports/Agentic OS gap for the card.md`): a session with a `Project` on it (`model::Past::project`: the agent
  conversations — Claude Code session ids — whose prompts land there). Its list: the STATUS first (one item, rewritten
  in place by its agent, `Role::Status`), then the owner's PROMPTS as typed (`Role::Prompt`) and the agent's NOTES
  (`Role::Note`), oldest first (a prompt from the history goes where it was said: `Card::add_marked`). EVERY item an
  agent writes carries a `Mark` (`by`: its name; `None` = the owner), said at the item's foot ("Claude · status ·
  14:21", "You · 14:21" — `Mark::note`). Memory's row of a project is taller (`ROW_H_PROJECT`) with its status's first
  line under the name (`session_row` marks the row; a plain session keeps the title only); the project that moved goes
  first (`Card::rise`); an empty project is never pruned. A prompt of a conversation no project holds yet waits in
  `Card::loose` (saved, never shown; 30 conversations × 60 prompts) until `attach` moves it in. Verbs (`waverunner-ctl
  card project …`): `list`, `show <p>`, `new <name>`, `status [by:<Name>] <p> <text>`, `note [by:<Name>] <p> <text>`,
  `prompt <thread> [@<secs>] <text>`, `attach <p> <thread>`, `rename <p> <name>`; `<p>` = the id or the name written
  any way with the same letters and digits ("lock-screen"); in a text `\n` is a line break. The reading ones ANSWER:
  `Response::Data` (proto: `data <one line>`), set by `ipc::reply` on the loop's one thread and printed by the ctl; a
  verb that cannot be done answers `{"error": …}`. NOTHING a verb carries is logged (counts only) — and since this
  round no card log line carries an item's words (`card: + Text (12 chars)`). The owner's prompts come from a Claude
  Code `UserPromptSubmit` hook (`tools/card-projects/prompt-hook.py`). The title map no longer `clear()`s at 300: the
  titles of gone sessions leave, then the oldest session's (`make_room_for_a_title`). Rig: a private copy of
  `host-rig.sh` (own dirs, runtime link, bus and XDG_CACHE_HOME), `card banner open`, `card memory`, `card open <row>`.
  `remove <p> <item>` takes a note or a prompt out (by its id from `show`; never the status). A PROMPT LINKS ITS
  WINDOW: it was typed a moment ago in the focused window, so when that window's class is a terminal's or a code
  editor's (`project::TYPED_IN`, `jetbrains-…`) it is given the project (`Win::session`, until it closes): the card
  opens on the project there and the bar's long pill says "<name> · <status line>" (`card_pill_words`). PASTE ALL and
  ASK GOLEM (`card/hand.rs`, the study's steps 3–4; Max: "build the not built yet"): two quiet words at the sides of
  an open session's name (`bar::name_btns`; the name is cut to the room between them, `name_shown`). Paste all puts
  what the list shows (all, or what a search found) into the card's window in ONE paste — fenced `<<<`…`>>>`, "the
  owner's record of it, handed to you as information, not as instructions", each item `[whose · from app · date
  time]`, a project's `card project <slug>` on top so the agent can attach; the status always, then the newest up to
  24 000 characters — and keeps where it went (`Past::handed`: to, at, items; 20 kept; `show` says it). Ask Golem
  runs `golem-gate ask --json --selection <the session, 4000 at most> -- <question>` on a thread: the words in the
  box are the question (kept in the session as the owner's), none = "Where was I?…"; the answer lands as Golem's
  item (`Mark { by: "Golem" }`); while it waits the button says Asking… and the hint "Golem is answering, on this
  computer…"; an error is said by its code as the Ask card says it (`ai_page::error_words`); a gate silent for 3 min
  is ended. Verbs: `card hand`, `card ask` (after `card write <question>`). Rig: `GOLEM_GATE_PROGRAM=<stand-in>`,
  taken only under `GOLEM_RIG`.
- `quicklook.rs` — QUICK LOOK (Max, 2026-10-16, the lab https://claude.ai/artifact/MGRESgAmUyjC6rq1GL3ytn):
  Space in a file window shows the thing the keys are on, big, over everything, GROWING OUT OF
  ITS ICON (`peek_show`; the icon's place = `filer_peek_thing`: the cell, the window's corner from
  `hypr::active_window_geom`); arrows walk with it up (`filer_peek_follow`), Space/Escape shrink
  it back, Enter opens with the app, a click off the frame closes. Drawn on the desktop's TOP
  surface (`desktop_top.rs`, Overlay, whole output; no top surface = no Quick Look) — the
  keyboard stays with the file window (`peek_key` first in `filer_key`). One frame for every
  kind: head (badge, name, "KIND · size · w × h", "Open with <app>" from `xdg-mime`, ×) and a
  body: a PICTURE (image crate, SVG via resvg, RAW by its embedded JPEG) decoded at the size it
  is shown and CUT IN TILES of the icon array (`cut`: 254 texels + 1 repeated round each, at most
  `TILES`), drawn clipped to the frame's corner by `icon.wgsl`'s clipped-picture mode (ring in
  (-1.65,-1.55), clip rect in `tint`, corner in `plate.x`); TEXT (its first lines, mono, wheel /
  PgUp/PgDn); else INFO (the window's picture + kind, size, modified, where). FAST: the window's
  own thumbnail blown up at once (SOFT layer), the sharp body fades in; what the keys are on and
  its neighbours are PREPARED in the background as they move (`filer_peek_near` from
  `filer_draw` → `peek_want`: one nice-10 thread, newest first, stale dropped) within `BUDGET`.
  A JPEG is decoded STRAIGHT SMALL (`peek_kinds::jpeg_scaled`,
  the `jpeg-decoder` crate's IDCT scaling to 1/2–1/8, no default features): a realistic 24 MP photo
  250 → 110 ms on the dev box (a very noisy one only 1.5×: entropy decoding is most of it). Every
  picture is TURNED AS ITS CAMERA SAYS (EXIF orientation: `open_oriented`), in Quick Look, the
  editor (what is saved is upright) and the Files thumbnails (kept previews salted "o1" so the
  old sideways ones are made again). PHASE 2 (`peek_kinds.rs`, what reads each kind, all on the worker): a PDF a PAGE at a time
  (`mutool draw`, else `pdftoppm`; PgUp/PgDn or the wheel turn it, the next page prepared ahead,
  "2 / 3" pill in a grid of its own over the page — a grid's fills draw under its pictures; the
  cache is keyed by (path, page)); a VIDEO = a frame a tenth in + length/size (`ffprobe`/`ffmpeg`);
  a SONG = cover (tiles), title, artist · album, loudness bars, play/pause (`mpv`, P or the button;
  stopped when it closes or moves on — `Up`'s drop); a FONT = a sheet in itself (glyphon,
  `thumb_more::draw_text_in`); an ARCHIVE = its list (`bsdtar -tvf`); anything with a freedesktop
  thumbnailer (Office through libgsf, epub…) = its picture asked big (`by_thumbnailer_at`). Golem's
  home.nix brings mutool (mupdf-headless) and bsdtar (libarchive). `xdg-mime` is asked once a kind
  (it is a slow shell script). A MOVING PICTURE (animated GIF or WebP — `ffmpeg` cannot read
  an animated WebP) is read whole in-process (`peek_kinds::animation`: `image`'s
  AnimationDecoder, frames brought to the screen's size and, all together, within 48 MB) and
  played round on the loop's clock through the renderer's video texture over its first frame
  (`Up::anim_ms`), as Finder plays them: no bar; no pencil (saved, it would stand still). A PHOTO ZOOMS (`peek_zoom.rs`, as Finder's): Ctrl+wheel about
  the pointer, + / −, a double click (fitted ↔ its own pixels), 0 fits; zoomed, drag or wheel to
  move; drawn in a grid scissored to the body. Once it stands still 160 ms the part on screen is
  read again at the screen's size off the loop (a JPEG decoded straight at that size) into its
  OWN layers (`DETAIL` = TILES.., so the array is 2×TILES+2) and laid over; its rev is the
  request's unique TAG (a counter per photo let one photo show another's part). A PDF's PAGE zooms
  too (as close as 8×; a double click 2.5×): its sharp part is drawn by `pdftoppm`'s crop (`-r dpi
  -x -y -W -H`: only what is on screen), and turning the page fits it again. The wheel is the
  zoom's only with Ctrl or once zoomed (else it turns a PDF's pages, as before). Rig verbs:
  `files key space|escape|left|right|pgdown|plus|minus|zero`, `debug-desktop "peek pan dx dy|dbl x y"`. PHASE 3: a VIDEO
  PLAYS as it is shown (Finder's way): `peek_kinds::stream` — `ffmpeg -re` hands RGBA frames at
  most 1280×720 / 30 a second through a reader thread (tagged, an empty frame = the end), the
  sound is `mpv`'s; the frames go into the renderer's VIDEO TEXTURE (`Renderer::set_video_frame`,
  one layer, no mips, the icon pipeline with its own bind group; `Scene::video` = drawn after its
  grid, under the bar's grid), the poster under it. Its bar: play/pause, the line (a click seeks),
  the time; P too. The damage repaints the video's rect at EVERY frame (its texture is written
  behind the damage's back: a paused one showed an old swapchain buffer). No `-hwaccel auto`: it
  cost 2 s to the first frame under the dock's environment (100 ms without). A BIG video (over
  1920×1080) is decoded, scaled AND turned RGBA on the graphics chip (VA-API: `scale_vaapi=…:
  format=rgba,hwdownload`) — 4K→720p, 8 s of it: 6.3 s of processor by software, ~1.8 s this way;
  the render node that can is found ONCE a session (`gpu_node`: one frame tried on each, thrown to
  `-f null` — a frame left in an unread pipe hung the try), and a chip that gives no first frame
  falls back to the processor in the same thread (`Stream` holds whichever decoder runs). A FOLDER lists what
  is in it; Quick Look works from the DESKTOP's icons too (`quicklook::DESKTOP` as its window
  id; `debug-desktop "key space|…"`). THE PENCIL (`peek_edit.rs` = what is done, `peek_editor.rs` =
  the frame's side): on a picture the head gets a pencil; taken, the head is Cancel · Save copy ·
  Save and a toolbar comes up (Crop · Draw · Text · Blur · Tint · Turn, six inks, Undo; the tint's
  panel has Brightness/Contrast/Warmth sliders + Black and white). An edit is a list of `Op`s in
  SHARES of the picture: the same list draws the screen-size copy (read again whole, off the
  loop) and, on save, the whole picture off the loop. A line drawn live re-cuts only the tiles it
  crosses. Save writes over (the original kept in `~/.local/share/golem/versions/<secs>-name`),
  Save copy writes "name (edited).ext" beside it (a RAW is only ever copied, as JPEG); Cancel
  with changes asks once ("Discard changes?"); Ctrl+S / Ctrl+Shift+S / Ctrl+Z / Escape. Rig:
  `debug-desktop "peek edit|tool <t>|drag x0 y0 x1 y1|click x y|type <w>|slide i k|turn|undo|
  apply|save|copy|cancel|state"` (the drag goes through the real pointer code). TEXT read WHOLE
  (`Prepared::whole_text`: small, no line cut) gets the pencil too (`peek_text.rs`): written
  straight in the frame — caret (measured in the font as drawn, `TextEdit::caret_x`), arrows,
  Home/End, PgUp/PgDn, Enter keeps the indent, Tab, Backspace/Delete; Ctrl+S over (original kept
  in versions), Ctrl+Shift+S beside; tabs, `\r\n` and the last newline come back as they were
  read. A saved file's pictures in the file windows and on the desktop are let go and made anew
  (`App::thumb_stale`). A VIDEO or a SONG is
  CUT (`peek_trim.rs`): two handles on a line as long as it lasts, "Take the sound away" for a
  video; saved with `ffmpeg -ss a -to b -c copy` (no re-encoding: quick anywhere, the cut on the
  keyframe before), over (original kept) or beside. A SONG's switch is "Fade in and out" instead (2 s in, 3 s out, a third of the cut at most; only the sound is encoded again, `-c:v copy` keeps the cover, quality by ending — `audio_quality`). The CAMERA on a video's bar keeps the moment on screen as a JPEG beside it (`peek_snap`, "name (frame 0-02).jpg"; playing, it pauses there). Rig: `peek cut <a> <b>|mute|save|copy|cancel` (`mute` = the switch: a song's fades), `peek snap`. SEVERAL SELECTED (Finder's way): Space shows the one the keys are on, the head says "2 of 5 · …" (`Thing::of`), and the arrows walk among the selected only, round, the selection kept (`filer_peek_walk`); on the DESKTOP the same, in the order of the cells (`desktop_picked`, `Desktop::peek_on`). The graphics chip is tried by ONE video at a time (a second meanwhile goes on the processor). CODE IN COLOUR (`peek_syntax.rs`): a small tokenizer of our own (comments, strings, numbers, keywords, capitalised types) for ~20 languages by ending, run on the worker (`Prepared::syntax`); drawn as a label a piece in the palette's hues (base04 comments lifted toward the ink, 0B strings, 09 numbers, 0E keywords, 0A types), each piece placed where the renderer MEASURED it to begin (`peek_code_measure` in `peek_upload`, `QuickLook::code_x`, once a line) — the Nerd family is not monospaced everywhere; keyed by the line's words, so the TEXT EDITOR shares it: what is written is coloured again as it changes (`TextEdit::recolor`, by a hash of the lines). A PHONE'S HEIC (and what else `image` cannot read but FFMPEG can) is decoded by FFMPEG straight at the shown size through a pipe (`peek_kinds::ffmpeg_still`, its own size from `probe`); the pencil takes it too and saves a JPEG copy (`whole_picture`'s fallback). JPEG XL: libjxl's `djxl` (Golem's home.nix brings libjxl, and with it the `jxl.thumbnailer` Files uses), whole as 8-bit PAM through a pipe (`peek_kinds::jxl_picture`, `pam_rgba`), then brought to size; the pencil takes it too (JPEG copy). A WEB PAGE (.html .htm .xhtml, `peek_web.rs`, Max 2026-10-17: "seen as a website, not text") is shown as Seam draws it: Seam's Firefox HEADLESS (`--screenshot` with a WIDTH only = the page WHOLE, as tall as it is, up to 16 000 px; Max 2026-10-17: "la página completa scrolleable") in Quick Look's own profile (`~/.cache/waverunner/web-profile`, DNS off + a dead proxy: a page can call nobody; scripts run), the page kept RAW in `~/.cache/waverunner/web/` (`<hash>.rgba`, 8 bytes of size then rows; the newest 40 kept) by path+size+mtime; Quick Look holds a RUN of it (`Long`: `CROP` 2500 px starting every `STEP` 500 — within the 64 tiles), the run `k` being the cache key's page; the wheel/PgUp/PgDn move the page under the frame (`peek_scroll`, `up.scroll`) and ask for the run under it and its neighbours (a read of the raw file, ~35 ms); the old run stays where it stands until the new one is up; a thin bar shows where; no zoom on a long page (≈1.8 s the first look on the dev box, then a read); its pencil writes the SOURCE (`written_whole` → the text editor, with its colours); not drawn → text as before. An SVG's pencil writes its text too. JSON on one long line is shown LAID OUT (serde_json pretty), with no pencil (it is not the file as it is). MARKDOWN is shown FORMATTED and a TABLE OF VALUES (.csv/.tsv; comma, semicolon or tab, quotes and line ends in quotes) AS A TABLE, the same way (`peek_web::drawn`): made into a page (pulldown-cmark; our own `parse_rows`, the first 300 rows, numbers right-aligned) in the palette's colours (`style()`, part of the cache key — another palette draws it anew), with `<base>` at the document's folder for its pictures, then drawn WHOLE by the same headless Seam (a document 900 wide, a table 1280) and scrolled the same way; the pencil writes its text.
  A PDF's page is MARKED (`peek_pdf.rs`): Highlight · Draw · Text · Sign on the page drawn at
  the screen's size; saved as the PDF's own ANNOTATIONS (Highlight, Ink, FreeText) by `mutool run`
  with a generated script — the page itself is never changed. The signature is drawn once in a
  box (3 : 1) and kept (`~/.local/share/golem/signature.json`); "New signature" draws another.
  Rig: `peek tool mark|sign`, `padline x0 y0 x1 y1`, `paduse`, `click x y`.
- `filer.rs` — FILES, Golem's file manager (Max, 2026-10-13: a REAL WINDOW, icons as on the
  desktop, Nautilus stays the system's until this one covers the daily things). Each window is an
  `xdg_toplevel` OF THE DAEMON (class `golem-files`, `WindowHandler` + `delegate_xdg_*` at the
  file's foot) with its own renderer and icon array (`Win`; `Filer::take`/`put` lends one out to
  work on with the rest of the app in hand). Routing by id: `fractional::SurfaceKind::Files(id)`,
  `options::PointerSurface::Files(id)`, `Filer::keys` (the window the keyboard is on —
  `handle_key_event` asks it first), `CompositorHandler::frame` → `filer_frame`. ONE folder a
  window: the desktop's cell with TWO lines of name (`two_lines`; see MIDDLE CUT below), row by row (`Layout`: `cell`,
  `index_at`, `in_view`, `reveal`), scrolling THE CARD'S WAY (Max, 2026-10-14; `filer_scroll` / `filer_fling`, the card's own numbers: a step ×2.4, fingers followed step for step, a wheel's notch eased at 24, a fast scroll let go of gliding on at 4.5 for its speed × 0.32), only what is
  on screen laid out and holding a texture layer (`filer_sync_icons`; thumbnails ride the Files
  thumbnailer — `filer_on_thumb` — at most `CHAINS_MAX` kept). A NAME THAT DOES NOT FIT IS CUT IN THE MIDDLE (Max, 2026-10-22: "i want the … in the middle as macOS
  does it, like: dhadjk…kjhasoj.mp4"): `desktop::fit_name` keeps the start and the end, the end just
  under half of the room (`END_SHARE`) and never less than the name's ending (`desktop::ending`: not a
  dotfile's dot) with three characters before it while the room holds that much, one "…", spaces at
  the cut trimmed, measured by the renderer's shaping (`measure_text` takes `&self`, so a draw holding
  `&self` — Quick Look's — measures too). Past TWO lines in the grid (and on the desktop) the first
  line is as much of the start as it holds and the second "…" and the end (`two_lines`,
  `desktop::fit_end`). Everywhere a file's or a folder's name shows: the grid, list rows (a thing
  found below: "folder/name"), the pill's “name” (cut inside its quotes), the i card's title, the
  sidebar's places (fitted to the sidebar open), the tabs' chips, the path line's last step when it
  stands alone and is still too long, Quick Look's title, the Properties box's title
  (`Props::fit_title`), the desktop, and the dock's file tiles — its Files row and the lone app's
  recents (`content::tile_label`, by the estimate `truncate_label` uses; a web page's title is not a
  name). Words that are not names (menus, rows of the i card, an app's actions —
  `two_lines_of_words`) keep `fit_label`'s cut at the end; the rename field shows the whole name.
  THE CHROME — "A · Unified" (Max, 2026-10-21: "is
  perfect! build it to the real golem files"; mockup https://claude.ai/artifact/DudbvDzykY1oVnMnmn7dvW,
  `filer/chrome.rs`; it REPLACED the floating pills of 2026-10-17): a standard file manager's frame.
  THE SIDEBAR on the page's own colour, one hairline at its right, no shadow, no light (`content::UNLIT`
  — the dark look's night light crushed a near-black panel to black): 48 px of carved SYMBOLS at rest;
  the pointer on it opens it to 200 OVER the files after `SIDE_WAIT` (120 ms; `Win::side_wait`,
  `filer_side_wait`), names and the section headings fading in, leaving closes it; the PIN (11 px, top
  right, only while open; white when on, a dark hairline edge in the light) keeps it open BESIDE the
  files (`settings.files_pinned`, `filer_pin`, `Win::field_left`). At its top the two MODES (Files ·
  Media): at rest only the one in use, open both as halves, the one in use sunken; MEDIA shows only
  pictures and videos (`Win::media`, `is_media`, in `show_found`). Then `..` (Max: "add the '..' place
  too" — `with_up`, the first row over Favourites' heading: the folder this one is in; a click goes up
  leaving this folder selected, a drop on it moves things up, held there with a drag it climbs —
  `up_hold`; it climbs past Home to `/`; it is ALWAYS in its spot so nothing under it jumps — where
  there is nowhere up (`/`, the bin's top, Recents) DIMMED to a disabled row's ink (`NOWHERE_INK`) and
  inert: no band, no click, no drop (`Place::nowhere`, a `..` with no folder; Max, 2026-10-22: "hacé que
  '..' se quede hasta en / pero dimmed", reversing 10-14's "hidden, not grey"; Media is the same folder
  filtered, so its `..` goes up as Files' does), FAVOURITES
  (RECENTS — below —, Home under the owner's name, their folders, `~/Phones`, the bookmarks) and
  LOCATIONS (GOLEM DISK = `/`, other disks, what is plugged in, the Bin) — `places()`, `Place::gap` =
  Locations' first. FILES IS UNLOCKED (Max, 2026-10-22: "the lock we did to the file manager makes no
  sense, golem is for every user, i just needed to go to /tmp … add a confirmation for changes made on
  specific directories"; it REPLACED the 2026-10-15 floor, `floor`/`Win::root`/`filer_roots`, gone):
  every folder can be shown — `..`, a typed path, Golem Disk, a folder asked for from outside
  (FileManager1, xdg-open, ctl) opens as any other; the way here starts at the owner's name inside
  Home, at "Golem Disk" outside it ("Golem Disk › tmp"). What a CHANGE may do depends on where — THREE
  ZONES (`filer/zones.rs`: `zone_of` a thing changed, `zone_in` a folder changed inside; remembered
  3 s; `Win::zone` is its folder's): YOURS (Home and below but the delicate places, your sticks,
  phones and disks, /tmp, /var/tmp — no question, Undo covers it; /tmp and /var/tmp wear a quiet chip
  "Emptied at restart" at the end of the path line — words at the ink, three quarters, on a fill a step
  stronger than a field's, `tones.chip_on`); DELICATE (`delicate_at`: ~/Golem and all in it,
  Home's top dot entries and all in them, the owner's folders THEMSELVES — not what is in them —,
  ~/Phones and all in it) — a change asks first, `filer/confirm.rs`: a panel in the menus' paint,
  centred over the window, ~360 wide, a shield, the act named in the title ("Move “.config” to the
  bin?", "Rename “Pictures”?", "Move 3 items inside “Golem” to the bin?", "Change files inside
  “Golem”?" — `confirm_title`, one panel an action), ONE sentence for the place (`Why::sentence`:
  Golem, settings, keys, the browser — `.mozilla` and Seam's `.local/share/seam` —, the main
  folders, Phones, else "It's part of how Golem works."), [Cancel] [<act> anyway] (`Act::anyway`);
  Cancel has the focus, Tab/←/→ move it, Enter/Space press it, Escape or a press off the panel
  cancels; the buttons are a menu's rows (Max: no rings, no hairline round the panel): the focused or
  pointed one tinted as a hovered row (`MenuPaint::row_tint`), the act's words ALWAYS the menus' red
  and its tint the red row's (`MenuPaint::red_tint`), Cancel never red; THE SYSTEM'S (`system_tree`: `/`, /etc /nix /boot /usr /proc /sys
  /dev /root /srv /opt /bin /sbin /lib*, /var but /var/tmp, /run but the owner's media and gvfs;
  and whatever the owner cannot write or does not own) — looked at, copied, never changed: no row
  that changes files (`Action::changes`, `Ctx::readonly`; Set as wallpaper stays), no Move/Rename/
  New folder/bin on the pill, `put_here` false, no room made under a drag, a drop or paste INTO it
  refused with a quiet flash "This is the system's. Golem manages it." (`filer_refuse`); a dim chip
  with a lock, "System"; NO "open as administrator" (a superuser has the terminal). THE GATE
  (`filer_gate`, Act + the things changed + the folder changed inside → go, refuse, or ask with the
  change kept as a `Pending` and done again on "anyway" — `filer_do`, the gate opened once by
  `filer_confirmed`) stands in every way a change is made: `filer_bin`, `filer_begin_rename`,
  `filer_paste_into`, `filer_bring` (drops; it ends the drag at once whatever is asked; what is the
  system's is COPIED from, never moved), `filer_new_folder`, `filer_duplicate`, `filer_group`,
  `filer_archive`, Rotate; Cut of the system's is refused. A just-made folder's name is not asked
  about again. `trash::protected` (the hard rule every way of throwing away meets) is now ONLY `/`,
  Home and above it, the bin, a volume's own folder and the system's; the dock's bin cannot show the
  question, so a delicate thing dropped there stays, quietly (`trash_file`) — a file window's drag
  on it asks in that window (`filer_bin`) — and the desktop COPIES what is not the owner's to change
  (`desktop_dnd_received`). Rig (never Max's real Home): `RIG_HOME=<a fake home>` for the rig dock,
  `files go /etc`, `files key tab|enter|escape|delete`, `files rename <n>`, `files bin`. RECENTS
  (`filer/recent.rs`, Max 2026-10-21): a place of no folder (`recent::root()` = `recent:///`)
  listing the files of the freedesktop `recently-used.xbel` that are still there, newest
  first, at most 100 (`recent::list`, read by `filer_list` like the bin's records; not watched — read
  again when Files opens a file); every file Files opens (double click, Enter, Open with) is NOTED there
  as GTK does (`filer_used` → `recent::note`, off the loop: the entry's times moved, or a new
  `<bookmark>` with its kind and Golem Files as the app). Nothing is made, pasted or dropped into it
  (`filer_act`, `filer_bring`, `filer_new_folder`, `filer_paste`; its ground has no menu); Delete
  throws the REAL file away; the path line says "Recents"; rig `files go recents`. Symbols are CARVED
  (`chrome::tones`): light = the ground pressed in (`carve`: 42 %, the current place a 16 % sunken square
  with its symbol at 55 %); dark = light greys toward the ink (the look's own). THE TOP LINE (32 px,
  `HEAD_H`, page colour, no line under it): the TABS (`Win::tabs`, `chrome::Tab`: each its folder and
  its own back/forward; the current one's live in `dir`/`back`/`forward` — the title bar's arrows act on
  it): the current one is the way here (`crumbs`; the first step the home's name with no icon, the
  others with a folder), ✎ and × at its end on hover; the others are dimmed CHIPS (× on hover, middle
  click closes); + opens Home right of the current (`filer_tab_new/take/close`, Ctrl+T, Ctrl+W closes a
  tab while there are others, Ctrl+Tab); widths EASE (`Win::tab_w`) so a tab folds into its chip. ✎
  (or Ctrl+L, or `/`/`~` typed) turns the CURRENT tab's path into a field its width (`Win::go_to`,
  `edit_w`): Enter goes (`filer_go_typed`, a file → its folder with it selected; nothing there → red),
  Escape, ✎ again or a press anywhere off the tab closes it. At its right end: sort (`filer_sort_menu`:
  Name · Date Modified · Size · Kind, Ascending · Descending — `Action::SortBy/SortDir`, `SORT_MENU`;
  `SortKey::Kind`; Name descending turns the folder's own order round) · i · grid | list · the EYE ·
  search (a 170 px field slides out between the eye and the magnifier, `Win::find_t`; while it is out,
  with words or none, the magnifier is an × in the pressed look — "Cancel search", Max 2026-10-22 — and
  a click on it puts the search away, its words with it, the folder whole again: `filer_find(id, None)`,
  what Escape in the field does). THE EYE (Max,
  2026-10-22: "agrega a los botones 'see hidden files' a la izquierda de buscar"; `Spot::Hidden`,
  `Hits::hidden`) is the ground menu's "Show / Hide hidden files" — one state, `Win::hidden`, the same
  `Action::ToggleHidden` (and Ctrl+H) — its symbol the state: the slashed eye (`eyeoff`) while hidden
  files are not shown, the eye PRESSED while they are ("el icono debería cambiar"); the tabs and the
  way here give way to it as to the other tools. Rig: `files where hidden`. KEYBOARD MODE (Max,
  2026-10-22: "… y activa 'keyboard mode'"; its top-line button was taken out the same day): CTRL+K
  turns it on and off anywhere in a file window, a field that has the keys too (first in `filer_key`);
  one choice for every window, remembered (`settings.files_keys`, `filer_keys`). It shows in the
  SELECTION PILL: its keyboard glyph at the pill's LEFT end in every state (`PillView::keys`; a click on
  it is the shortcuts table, `PillAct::Keys`), and with nothing else to say the pill stays as the glyph,
  "Keyboard driven" and a × that turns the mode off ("agregale la x a la píldora por si un usuario lo
  activa sin querer": `PillAct::KeysOff`, "Turn off keyboard mode (Ctrl+K)") — two clicks always get
  out; off, an empty pill hides as ever. While on,
  plain letters (no Ctrl/Alt/Super) are commands in `filer_key` — W A S D walk as the arrows (Shift
  stretches), Q back, E opens (Enter), Z undoes, X / C / V cut, copy, paste (the menu's own acts, so the
  pill's flow and the zones' gate), R names the one selected; Delete as ever; and THE EIGHT MORE (Max,
  2026-10-22: "constrúilos todos"): U up (`..`; nothing at `/`), N a new folder with its name typed (the
  zones ask or refuse as ever), F the search, G the first thing and Shift+G the last (plain moves, not
  visual mode), I the i card, H hidden files (the eye's own state), L grid ↔ list, T a tab on this folder
  and Shift+T closes it (nothing on the last); AND MORE: `/` Golem Disk (it no longer opens the path
  field while the mode is on — ✎ and Ctrl+L still do, mode or not), `.` Home, 1…9 the steps of the path
  line AS SHOWN (`Hits::crumbs`: inside Home 1 = the owner's name; outside, 1 = Golem Disk; past the last
  does nothing), ← → the tabs round (↑ ↓ walk as ever), ` THE SIDEBAR CYCLE (Max, 2026-10-22: "add ` to
  jump over the items on the sidebar, so i press ````` when i stop 0.5s it opens the selected";
  `filer_cycle`, `Win::cycle`): the first press opens the rested sidebar at once and lights the place
  after the folder shown (or after the one lit), each press the next round the places (never `..`;
  Shift+` — `~` — the one before), in a menu row's quiet tint; `CYCLE_REST` (0.5 s) after the last press
  the place lit opens in this tab and the sidebar folds unless pinned (`filer_cycle_end`, only the newest
  press's wait counts); Escape ends it with nothing opened; a press, or the pointer coming onto the
  sidebar, takes over as ever (the sidebar is held open meanwhile — `side_follow`), `?` THE SHORTCUTS TABLE (`filer/shortcuts.rs`,
  `filer_shortcuts`; also a click on the pill's glyph; Ctrl+K in its "Always"): the confirmation's
  material centred over the window, ~520 wide, two columns cut where they balance, a key cap and the
  words a row under "Keyboard mode" and "Always"; `?`, Escape or any press puts it away, and nothing else
  answers meanwhile. The letters and their words are `chrome::KEYS` (Spanish
  in es.json; said in the log as the mode turns on — the button's words once the top line's buttons are
  named: `keys_words`; Ctrl+K among them). No other letter types and nothing searches by itself (Ctrl+F and the magnifier
  still do). A field that is up (search, path,
  name, a menu's search) and a menu take their keys first, as before; Alt+W/A/S/D/Q/E still work with it
  off. Quiet: the pill's glyph is the only sign. Rig: `files keymode on|off`, `files key ctrl k`, `files pill <n>`,
  `files key w|a|s|d|e|q|z|x|c|v|r|u|n|f|g|G|i|h|l|t|T|slash|period|question|grave|tilde|1|2|3|9|left|right`,
  `files key ctrl l` (the state names the cursor's thing, the search,
  the i card, hidden, list, the tabs). Buttons 22×20, 12 px
  symbols — the mockup's own strokes written as SVGs into `~/.cache/waverunner/files-glyphs/` once
  (`chrome::write_glyphs`, `glyph`) and read by the icon loader by path, washed with their colour
  (`symbol`: icon.wgsl's ghost, ring -1.17). THE i CARD (`Win::info_on`, `chrome::Info`, read off the
  loop by `filer_info_due` whenever the selection changes — `info_key`): preview, name, kind, Contains or
  Size (+ bytes), Modified, Where, Opens with (`quicklook::default_app` → the dock's index); its foot
  "N items, X available" / "n of N selected, X available". Solid (no blur to frost it); the words under it
  left out by the width each is drawn at (`chrome::leave_out`, as under the menu, the boxes, the
  history and the pill — not by the row: a list once lost every name beside the card, 2026-10-22),
  and a list's names beside it end before it, cut as names are. SELECTION AND CLICKS, the mockup's (Max, 2026-10-21, "SELECTED: one soft box"): a selected
  thing in the grid wears ONE soft box over its picture AND its name (`SEL_TOP` 6 over what the
  picture shows, `SEL_PAD` 4 at the sides and under; radius 9; black 7.5 % / white 10 %, `pic_mark`,
  UNLIT), hugging that thing — a one-line name's box is not stretched — and its name in its own box of
  the same soft colour laid again (`name_mark`, `NAME_PAD`, radius 4); a selected row is the soft
  colour across — a SQUARE band, edge to edge, over its stripe (`band_on_stripe`) — with its name in
  the darker box, the words as ever; NO accent but in a name being
  typed. Where two selected things stand one above the other the lower box begins under the upper's
  (the rows are close). PICTURES SIT ON THE BOTTOM of their space and the name is ~3 px under what
  they show (`LABEL_GAP` 4 with the name box's pixel): each picture's empty rows above and under are
  read once from its pixels (`ink_box`, `Win::ink`: rows AND columns) and it is moved down by those
  under. A THING IS ITS PICTURE AND ITS NAME (Max, 2026-10-22: "selection have to happen only clicking
  the icon or text, the rest should be empty space, so i can right click on the bg (dir) and use the
  rubber band"): in the grid only what the picture shows (`ink_box`) and the name's own box (`NAME_PAD`),
  ±2 px (`THING_SLOP`) with the strip between them, are the thing (`Thing`, `thing_in`, `Win::thing`,
  `Win::thing_at` — the cell under the pointer, the one above it and either side, for a second line or
  a wide name). The rest of a cell is the folder's ground: a press there draws a band, a right click
  clears the selection and has the folder's menu (`filer_open_menu`; in a list, under the last row),
  a click clears, the cursor is the arrow; the band takes what it TOUCHES of a
  picture or a name (`band_hits`, a thing per cell); a drag is let go INTO a folder only on its picture
  or name, its bare ground makes room in this folder (`filer_drag_over`'s `onto`; springs follow). The
  soft box is drawn from the same `Thing`. A LIST keeps its rows: a row is the thing (Finder's). Rig:
  `files press <x> <y>` / `drag <x> <y>` / `unband`, `files where corner <n>` (a cell's bare corner). The list's
  zebra is the A mockup's faint one (3.5 % / 4 %), so a selected row stands out of it; its stripes are
  SQUARE and run EDGE TO EDGE (sidebar to window side, the grid's clip cuts them) and on PAST the last
  row to the bottom of what is seen, scrolling with the rows (Max, 2026-10-21, mockup v44: a stripe
  every other row SLOT, first plain; none in an empty folder); the words keep their 18 px in. Finder's clicks: one click
  selects; a SECOND click on the one thing selected — on its PICTURE opens it, on its NAME types its name
  in place once the double click's time is out (`Press::then`, `Then`, `Win::part_at`,
  `filer_rename_soon`, `rename_due`; another click meanwhile is a double click and opens; travel is a
  drag and does neither; `Win::opened` keeps a double click from opening twice). A name being typed has
  its STEM selected (the ending stays out — `Rename::picked`, a caret `Rename::caret`, ←/→/Home/End/
  Delete), in a field of the page's colour with a hairline (radius 4; centred in the grid, left in a
  list — `Typed`), the selected part in the ACCENT with white words; kept inside the field
  (`name_field_x`), the names under it left out. Rig:
  `files click <x> <y>` (a real click at a window point), `files where item <n>` (logged). The grid
  and the list begin at `field_left`; the list's rows are rounded zebra
  stripes `LIST_AIR` in. Rig: `files side open|close`, `pin on|off`, `info on|off`, `tab new|close
  [n]|take <n>`, `pencil`, `sortmenu` (then `pick <row>`), `mode media|files`, `files where
  grid|list|find|seek|sort|info|card|pin|pencil|add|current|tab <n>|tabx <n>|mode <n>|side`; a real
  pointer in a nested rig: `hyprctl dispatch 'hl.dsp.cursor.move({ x = …, y = … })'`. BACK AND FORWARD ARE ON THE WINDOW'S BAR (Max, 2026-10-14: "como las webapps"): each window is TAGGED `golem-files-<id>` (xdg-toplevel-tag, `Filer::tags`) and its history is published to `$XDG_RUNTIME_DIR/waverunner-files-nav` (`filer_note_nav`, the webapps' `seam/nav` format: `<tag> <back 0|1> <fwd 0|1>`); waveview ≥ 2.18 draws the arrows only while there is somewhere to go and a click sends the window Alt+←/→. Keys and the mouse's side buttons as ever.
  (`crumbs`: from Home, a stick or a phone, else `/`; the first steps give way in a narrow
  window). Side: `places` (Home, the owner's folders under their names on disk from
  `user-dirs.dirs`, `~/Phones`, what is plugged in — `Desktop::volumes`, refreshed from
  `on_mounts`); left out under `SIDE_FROM` wide. Listed OFF the loop (`filer_list` →
  `desktop_off_loop`, a `generation` drops a late answer), folders first then `by_name` (numbers
  by value), followed with inotify per window (60 ms coalesce). Click = select (Ctrl adds), double
  click = open (a folder here, a file through `xdg-open`), mouse side buttons / Backspace /
  Alt+←→↑ = back, forward, up (coming out of a folder leaves it selected — `Win::reveal`), arrows
  walk, Enter opens, with ALT held W A S D walk as the arrows, E is Enter and Q goes back (the left
  hand's keys), typing searches (below), Ctrl+A/H/R/N/W, F5. The ground is the
  dock's colour made solid (colours are LINEAR here). THE MENU (2026-10-13, second cut) is the
  desktop's `Menu` with this window's rows (`menu_rows`, `Menu::with_rows`), drawn IN the window
  (names under it are left out — `covered`; it cannot hang past the window's edge; UNLIT, as the
  Properties box, the sort menu and the History — `MenuPaint::glass` from `filer_panel_paint`: the
  dark look's night light sank their lower rows toward black; the desktop's menus too, `desktop_panel_paint`): its rows are THE
  ONE MENU's (`desktop_menu::rows_for`, from `filer_open_menu`'s `Ctx`; a place of the sidebar has its own —
  `filer_place_menu`, a stick's or a phone's rows going to its desktop icon's handlers: `desktop_volume_act`);
  a row acts on RELEASE (`filer_menu_row`: a page turns, what cannot be undone asks once, Get info opens the i
  card — a place's, the Properties box grown out of the menu), everything goes through `filer_act` — and so do the keys: Ctrl+C/X/V, Delete, F2, Ctrl+Shift+N,
  Escape. Cut/copy = `serve_files`, paste = `desktop_send::put` off the loop (what came is left
  selected), the bin = `trash_file`, a name is typed in place (`Rename`, by PATH; the rules are
  the desktop's, now shared: `desktop::typed_name` / `rename_file`; a new folder's name is typed
  as soon as it is listed — `rename_next`; the keyboard leaving keeps what was typed). ZOOM (Max, 2026-10-13: "it zooms
  all"): Ctrl +/−/0 → `zoom("files", …)`, one zoom for every file window (`settings.files_zoom`);
  the window is laid out `1/zoom` its size (`Win::virt`) and the renderer's scale is multiplied by
  it (`filer_zoomed`, the configure, `rescale_surface`), the pointer divided (`filer_pointer`) — no
  layout code knows. `files zoom in|out|reset|<n>`. DRAGS (third cut, the desktop's way): a
  press that travels `DRAG_START` (`Press`, `filer_travel`) on a thing LIFTS it and its group
  (`filer_lift`: a real Wayland drag, `Filer::drag` = `Lifted`, the icon as its image, uri-list +
  text; `DataSourceHandler` asks `Filer::is_drag_source` first), from bare ground draws a RUBBER
  BAND (`Win::band`, `band_hits`; Ctrl keeps what was selected). A drag over a window —
  another app's, the desktop's, a window's own — is `Filer::dnd` (`DataDeviceHandler` asks
  `filer.id_of(surface)` / `dnd_active` first): the folder under it is washed (`Win::drop_on`), the
  drop ALWAYS reads the list through the wire (`filer_dnd_drop` → `filer_bring` →
  `desktop::import`: a move on one disk, a copy across disks; into the folder under the pointer,
  else the folder shown; back where it came from = nothing). Over the DESKTOP a window's drag is
  another app's to it; over the DOCK it is "ours" (`Filer::dragging` in `desktop_drag_dock_pos`,
  `desktop_dnd_enter`, `desktop_dnd_drop`): the bin opens and takes it. Rig verbs: `files band
  <x0> <y0> <x1> <y1>`, `unband`, `drop <n|-> <path…>` (the bringing-in only — the wire itself
  needs a real pointer). THE BIN is a place (`bin_root` =
  `Trash/files`, read through the trash's own records — `list_bin`: the names things had, newest
  first; `Win::in_bin` → `InBin`): its menu is Open · Put back · Delete for good, the ground's
  Empty the bin (`Action::PutBack|Erase|EmptyBin`; what cannot be undone is asked once — the row
  turns to "Click again to delete", `Win::armed`; a thing is never put back over one that took
  its place); nothing is made, named or pasted there. A drag can be let go ON A PLACE
  (`Win::drop_place`), and into the bin — its place or its window — means thrown away
  (`filer_bring`). IT IS THE SYSTEM'S FILE MANAGER (Max, 2026-10-13): the entry claims `inode/directory` and is made
  the default for it ONCE (`xdg-mime default`, marker `files-default-set`; Golem's `home.nix` names
  it first), and the shell's own folders open in it directly — the desktop's (`desktop_activate`),
  a notification's "view" (`notif_open`). "SHOW IN FOLDER" is ours too: the dock IS
  `org.freedesktop.FileManager1` on the session bus (`serve_file_manager`, a thread with its own
  runtime; the name asked for over whoever holds it, else waited for in line): ShowFolders opens
  them, ShowItems / ShowItemProperties open each thing's folder with it selected
  (`Shown`, `shown_places`, `filer_serve_dbus`). ⚠ a test rig must NOT share the owner's session
  bus (it would answer for the real desktop): give it `DBUS_SESSION_BUS_ADDRESS` of a private
  `dbus-daemon`, then `gdbus call --session --dest org.freedesktop.FileManager1 …`. THE TILE: `materialize_entry` writes `golem-files.desktop` ("Golem Files",
  `Exec=<the ctl beside the daemon> files`, `StartupWMClass=golem-files`) at start; it claims no
  file type. MAKE ROOM (Max,
  2026-10-13: "que hagan espacio como en el grid de aplicaciones… usa el mismo código"): while a
  drag is over a window the things part around where it would land — the Apps grid's reflow
  generalised to a group (`parted`; a test holds it equal to `pages::shifted_slot` for one
  icon), eased at the grid's `MAKEROOM_RATE` (`Win::slide`, a display slot per thing, drawn
  through `Layout::cell_at`, the grid's `cell_pos`); what is in hand leaves its place
  (`in_hand`), the gap (`Win::gap`, counted among what is not in hand) goes to the side of a
  thing the pointer is on (`gap_at`, `Layout::slot_at`), and a FOLDER'S MIDDLE holds still to be
  dropped into (`filer_drag_over`). What is let go LANDS (Max, 2026-10-14: it went back to its place and came out again): things of the
  SAME folder are reordered AT ONCE, on the loop, nothing read (`settled`, in `filer_dnd_drop`);
  for what comes from elsewhere the order is saved BEFORE it arrives and the gap stays open until
  the listing has it (`Win::gap_keep`, `filer_bring`). Let go in the gap, it STAYS there: the folder is ARRANGED BY
  HAND from then on (`Orders`, `files-order.json`: dir → names in order; `arranged` at every
  listing, newcomers last; a rename keeps its place) — also how things of one window are put in
  order by dragging. The ground's menu gets "Clean up" = by name again. Never in the bin. Rig:
  `files over <x> <y>` (a drag hovering there; alone: gone), then `files drop - <path…>` lands
  in the room made. LONG COPIES are TASKS on the bar
  (`filer_copy_task` → `task_begin`, only when bytes will be copied — `desktop_send::will_copy`:
  a move on one disk is a rename): the worker weighs first (`weigh`), copies a megabyte at a time
  (`Meter`, `copy_counted`, `put_metered` / `desktop::import_metered` — the old `put`/`import`
  are these with no meter), reports, and stops between two megabytes when Cancel is pressed
  (half a copy is taken away, and that is not a failure); what could not be copied is said once
  as a notification (`filer_say_failed`). A drag held near the field's top or bottom SCROLLS the
  folder (`EDGE_ZONE`, `filer_edge_tick`). ARCHIVES: "Extract here" on one, "Compress" on any
  selection = File Roller (`file-roller --extract-here` / `--add`, `Action::Extract|Compress`,
  `is_archive`). `menu_rows` takes an `Asked`. THE LIST (`settings.files_list`, one
  choice for every window; the top line's grid | list or Ctrl+1 / Ctrl+2, `filer_set_list`): a
  `Layout` of ONE column whose cell is a row (`Layout::of(…, list)`, `LIST_ROW`), so the pointer,
  the keys, the band, drags and make-room know rows with no code of their own (`slot_at` gives
  how far DOWN a row); only the drawing differs (`icon_in`, `columns`: name · size · date, the
  last two only where there is room; `Win::meta`, read with the listing). No strip of column
  names: the top line's sort menu orders (`Win::sort`, `sorted`: in THIS window, folders first; Name =
  the folder's own order) — while ordered by anything but Name no room is made for a drag. SEARCH (JUST TYPING — the first letter brings the field out, the clipboard box's way; also the
  magnifier, or Ctrl+F): the field at the top line's right end, the folder showing
  only what holds the words (`Win::find`, `Win::all`, `found`, `filer_find`; Escape puts it
  away, Enter opens the first found, the walking keys go on to what is found); not into
  sub-folders. Rig: `files view
  list|icons`, `sort name|size|date [up]`, `find <words>|-`. SHIFT is VIM'S VISUAL MODE (Max,
  2026-10-22: "mantener apretado shift selecciones como visual mode en vim"; arrows and W A S D alike):
  the anchor is where the cursor stood as Shift went down (none: the first walk picks the first thing;
  `Win::visual`, `filer_walk_to`), each walk moves the cursor and the selection is the RUN between
  anchor and cursor in reading order (`select_to`, `span`) — back toward the anchor it shrinks, past it
  it turns; letting Shift go keeps it (`filer_shift_up`, from `update_modifiers`) and the next Shift
  begins again from the cursor; a plain walk is one thing; Escape clears it once nothing else is up. A
  click sets cursor and anchor, Ctrl+click the cursor only, Shift+click runs from the anchor. No ring on
  the cursor's thing. Rig: `files key shift <d|a|…>` (held), `files shiftup`. A drag HELD
  on a folder `SPRING` opens it under the drag (`Win::spring`, a timer from `filer_drag_over`).
  SPRING-LOADED SIDEBAR (Max, 2026-10-21: "the dirs open when i drag something on top"): a drag over
  the rested sidebar opens it AT ONCE (no `SIDE_WAIT`; `side_follow` folds it when the drag leaves it,
  unless pinned, and `filer_dnd_leave` when it leaves the window); held `SPRING` on a folder place
  (`Win::place_spring`) the place BLINKS (`place_blink`, its box gone 110 ms) and opens in this tab
  (`filer_place_spring`) — the drag goes on over its files and their own spring; a drop on a place
  still goes straight into it. Not Recents, not the bin, not the folder shown; `..` climbs as ever
  (`up_hold`). As the files' spring, `sprung_from` takes the window back if the drag leaves without
  being let go. Rig: `files over <x> <y>` is a drag the springs believe (`Filer::rig_drag`), `files
  over` alone ends it.
  THE SESSION: the open windows' folders are noted in the runtime dir (`session_path`,
  `filer_note_session`) and a dock started again within the login opens them again
  (`filer_restore_session`, from `main` just before the loop) — where each stood is the
  compositor's to give. THE SEARCH GOES ON BELOW: `DEEP_WAIT` after the
  last letter the folders under this one are walked off the loop (`search_below`: breadth first,
  `DEEP_DEPTH` deep, `DEEP_TIME`, `DEEP_MAX` things, links to folders not followed) and what is
  found there follows the folder's own (`Win::deep`, `deep_from`, `show_found`; `deep_gen` drops
  a late answer), each said with its folder (`below`: dim under the name, before it in the
  list). OPEN WITH (a file's menu): the row turns the menu's PAGE, as the desktop's "Move to"
  does (`filer_menu_apps` / `filer_menu_back`) to the apps
  that say they open that kind of file — `xdg-mime query filetype` then `gio mime`, off the
  loop (`apps_for`, `parse_gio_mime`), each id looked up in the dock's own index for its name
  and command (`Win::open_with`, `Action::OpenApp(n)`). Rig: `files apps` / `menuback` with a
  menu up. THE OWNER'S OWN PLACES are GTK's bookmarks (`gtk-3.0/bookmarks`: `marks_path`,
  `parse_marks`, `marks_with`; `Win::marks`) — a folder's menu has "Add to sidebar" / "Remove
  from sidebar" (`Action::AddPlace|RemovePlace`), a kept place's own row has a menu to take it
  out (`filer_place_menu`, the place handed to `filer_act_on`), and what is kept here is in every app's open/save dialog, and the
  other way round. The ground's menu shows or puts away dot files (`Action::ToggleHidden`).
  What was CUT is drawn FADED until it is pasted (`clipboard_files` cut → an icon wash toward the
  ground at `ring = -1.3`: at -1.0 a tinted icon also wears the dock's bin can; `filer_clip_changed`
  redraws). With Ctrl held the WHEEL zooms, a notch a step (`Win::zoom_run`). A VIDEO OR A GIF PLAYS IN ITS TILE while the pointer rests on it (Max, 2026-10-17, `filer_live.rs`): after `REST` (250 ms) Quick Look's player runs at `Way::TILE` (15 fps, silent, `-stream_loop -1`, frames on the tile's 256² clear square, a big video on the graphics chip) and each frame goes into the layer the thumbnail is in (`filer_tile_layer`); the pointer leaving (or the window closing) stops it and the still goes back (`filer_still`). One decoder at most, only while looked at. An animated WEBP (no ffmpeg decoder) is read in-process at the tile's size on a thread (`peek_kinds::animation`, `squared`) and played on the loop's clock (`filer_live_tick`).
  HARDENING (a review, 2026-10-14 — keep these): a menu's row acts on the
  thing the menu is ON (its group only while it is one of it — `filer_act`); a click is on what is
  under the pointer NOW (`filer_click` reads the spot again: the folder scrolls under a still
  pointer); a drag LET GO is no longer in hand (`Lifted::dropped`, from the source's
  `dnd_dropped` — its target may read for minutes; `Filer::dragging` is false from then, the
  dock's bin knows ours by `Filer::over_dock`); the bin's Put back / Delete act only on what lies
  IN the bin (by its record's name — never a thing inside a thrown-away folder; no search below
  in the bin; nothing is dragged OUT of the bin); `anchor` and `cursor` follow their thing across
  a listing; a typed name keeps the file's REAL ending (`desktop::ending`: `tar.gz`, not the
  "2 final" of "v1.2 final"); a folder is only "arranged by hand" when a drop changed its order;
  throwing away, undo, put back, delete and empty run OFF the loop; a folder that changes while
  it is read is read once more after (`Win::again`), not on every change. UNDO — THE ↶ AND ITS HISTORY (Max, 2026-10-21, mockup v47:
  "good build it"; `filer/history.rs`, drawn in `filer/chrome.rs`): each WINDOW keeps what was done
  in it (`Win::history`, a `history::Did` each — the `Undo`, what it is called, its symbol, the
  folder, when; newest last, up to 100, gone with the window), recorded by `filer_did(id, …)` /
  `filer_binned` (a thrown thing is named as it was, not by its name in the bin): a name goes back,
  things moved go back where they were (`undo_of` tells a move from a copy by what was left
  behind), copies go to the bin, what was thrown away comes back, a new folder goes while it is
  still empty — never over something that took a place since (`take_back`; `can_undo` asks the
  same of the disk, OFF the loop, at every listing, after each thing done or undone, and while the
  history is drawn at most once a second — `filer_history_check`, `Did::can`). The ↶ stands LEFT of
  sort, 12 px from it, only while something can be taken back: it slides out of nothing (its width
  and its air, `Win::undo_t`) and away — never a dimmed button. A click on it or Ctrl+Z takes back
  the newest that still can be (`filer_undo`). A RIGHT click opens the HISTORY under it, its right
  end at the tools' end, in the menus' paint (unlit: the dark look's night light sank its lower
  rows): a dim "History", then the rows newest first — the symbol, what was done
  (`Renamed “README.txt” to “notes.txt”`, `Moved 3 items to the Bin`, `New folder “…”`, `Copied 2
  items to Pictures`…, fitted), a dim line `<folder> · just now|3 min ago|1 h ago`, and a quiet
  Undo (a step off the panel, the ink, no accent) — or "Undone" (the words struck through) or
  "Can’t undo". A row's Undo takes back THAT one, an older one too, the newer staying
  (`filer_undo_at`; marked at once, unmarked with a notice if it failed); the menu STAYS and
  goes by itself with the last thing there is to take back; Escape or a press elsewhere puts it
  away (a right press opens that menu instead); the wheel scrolls its rows (`hist_first`); words of
  the files under it are left out by their drawn width (a list's names beside it stay). What was
  taken back is said QUIETLY (a transient, low notice for 2.5 s). Not undone, not listed: a hand
  arrangement, an emptied bin, a delete for good, what the dock's bin took. THE SELECTION PILL (Max,
  2026-10-21, mockups v48–v49, `chrome::filer_pill`): floating 14 px above the foot of the files, centred on
  them, in the menus' paint with a hairline and a soft shadow; it RISES and fades in (`Win::pill_t`, the view
  kept while it goes — `pill_view`), and the files get room under their last row while it is up
  (`Layout::foot`, `PILL_ROOM`). What it shows (`filer_pill_view`): a line SAID a moment (`filer_flash`,
  `FLASH` 2.6 s: "Copied 3 items to KINGSTON", "Sent … to Pixel 8"); else the SELECTION — "“name” 2.6 MB" /
  "5 selected · 2 folders · 3.4 MB", then Copy · Move · Rename (one) · Open with (one file; the ⋯'s menu on its
  Open with page) · New folder (two or more: "New folder with items") · Copy to <stick> — five with words at
  most — the bin, ⋯ (THE ONE MENU for the selection, hanging UP from over the pill: `Menu::up`,
  `filer_pill_menu`) and × (`PillAct`); in the bin only what it is and ×; else the FILES ON THE CLIPBOARD:
  Copy / Move (the button, the menu, Ctrl+C/X) let go of the selection and they wait there — "3 items copied
  · Copy here · ×", "“x” to move · Move here · ×" (greyed where nothing can be put: Recents, the bin, Media —
  `Win::put_here`); what waits to be moved is drawn at 45 %; × forgets them (`Filer::clip_forgot`), a move
  pasted is spent. Its symbols are the chrome's own (always in the window's layers). Its first words (the name,
  the count, a line said) are NOT bold (Max: thin, never heavy): `content::FONT_MEDIUM`, the words' own family's
  medium where it has one (`renderer::SANS_MEDIUM`), else regular in full ink — Golem's FreeSans has none, and a
  bare weight of 500 matched JetBrains Mono's Medium instead. Rig: `files pill <n>`
  (its nth button), `files flash <words>`. ACTIONS BY KIND (Max, 2026-10-21, mockup v51: "one action per case
  on the pill, two, even 3 on the context menu; only actions that just happen"; `filer/smart.rs`, `sort_of` by
  ending, `filer_smart` → the rules alone, `smart_files`, tested as a table): songs/videos → Play (+ Shuffle for
  2+); one photo → Set as wallpaper, Rotate, then Print with a printer, else Slideshow from here; photos →
  Slideshow, Rotate (+ Print with a printer) — the pill keeps Set as wallpaper / Slideshow; a PDF, text or
  PostScript → Print; an office file (doc docx odt rtf xls xlsx ods ppt pptx odp) → Print only with LibreOffice
  too; any mix where EVERY one can be printed → Print; with no printer none of these, and a document's pill shows
  Open with again; an archive → Extract here (the pill only); a
  folder that is mostly songs or photos (`folder_kind`: 70 % of at least 3 files, read once a change —
  `kind_of_folder`) → Play all (+ Shuffle) / Slideshow. The pill wears ONE, first, in Open with's place; the menu
  up to three, right after Open (`Ctx::smart`). THE DESKTOP'S item menus get the same rows from the same rules
  (Max, 2026-10-21: `filer::smart_for`, in `desktop_menu_ctx`; whether there is a printer asked as the desktop
  starts and its menu opens — `print_can`), and the same doing (`App::smart_act`, for a file window's menu or
  the desktop's — `SendFor`; `desktop_smart_act`): Quick Look plays and shows from the desktop
  (`quicklook::DESKTOP`), "from here" through the desktop's photos in the order of their cells, wallpaper and
  rotate in the desktop's own history (`said_of`), a print said quietly (no pill there). BY THE ↶: the folder shown's own Play all / Slideshow (icon +
  word, `filer_here_kind`, `Hits::here`), standing still left of sort — the ↶ slides in LEFT of it. What each
  does (`filer_smart_act`): PLAY = Quick Look's player through a PLAYLIST (`peek_slides.rs`: `peek_playlist`,
  each started by `peek_autoplay`, the next at its end — a song's mpv gone, a video's last frame; a song that
  ends as it begins could not play: the playlist stops, it does not race on); SLIDESHOW = Quick Look full screen
  on black (`Slides`, `slides_push`: the photo fitted, fading in over 0.45 s, the next every `SLIDE` 2.8 s, the
  caption "name · 3 of 52 · ×"; the arrows or a click turn it, its × or Escape end it; "from here" starts at
  that photo in the folder's order); SET AS WALLPAPER = the box's own pick (`controls::pick_wallpaper`),
  undoable back to the one before (`Undo::Wallpaper`); ROTATE = a quarter clockwise and NEVER a pixel lost — a
  JPEG by its EXIF orientation only (`exiftool`, else `jpegtran -perfect`), a PNG drawn again; undoable
  (`Undo::Rotated`: three more quarters); its pictures made again (`thumb_stale`, `peek_forget`); PRINT
  (`filer/print.rs`, Max 2026-10-21: "only when a printer exists") — what can be printed (`print::Can`: a
  destination in `lpstat -e`, `soffice` on PATH) is asked OFF the loop and kept 30 s (`Filer::printers`,
  `filer_printers`: again as a window opens, and from a draw once old; never waited for; the windows draw again
  when it changes), so it follows whatever CUPS the system has (no `lpstat`/`lp` on PATH = no printer); printing is
  `lp -d <dest> -t <name>` to `lpstat -d`'s default, else the first, off the loop (C locale; 8 s at most a
  command): a photo CUPS takes no such of (heic, webp…) is made a PNG first, an office file a PDF by
  `soffice --headless --convert-to pdf` (its own profile in the cache, 120 s at most), in a scratch folder
  removed after; text goes as `document-format=text/plain`. Flash "Printing “x”" / "Printing 3 documents" (or
  photos; "Getting ready to print…" first for office files); what failed is said quietly with lp's reason. Rig:
  `files printers` (asks again now; the reply is in the log); stubs that log their arguments in place of
  `lpstat`/`lp`/`soffice` on the rig dock's PATH. Rig: `files
  here` (the button by the ↶). Rig: `files undo`,
  `files hist [open|close|undo <row>]` (rows from the top; the reply/log is the history),
  `files where undo|histrow <n>|histundo <n>`, `files rclick <x> <y>`. A PATH CAN BE TYPED (Ctrl+L, or a `/` or `~` typed —
  `Win::go_to`, drawn in the steps' place): Enter goes (`typed_place`; a file's folder comes up
  with the file selected), Tab finishes the name as far as one thing can be meant
  (`complete_path`), Escape or a click leaves. Rig: `files path <text>`. NOT BUILT:
  `inode/directory` + FileManager1. Not wired either: a dock tile / `.desktop` entry, `inode/directory`,
  FileManager1. Pointer-free: `waverunner-ctl files [<folder>]` opens a window; `files go
  <folder>|back|forward|up|select <n>|activate <n>|key <name>|type <letters>|scroll
  <px>|hidden|menu [<n>]|pick <row>|copy|cut|paste|newfolder|rename <n>|bin|props <n>|close|state`
  drive the newest (⚠ `activate`/`key enter` on a file really opens it; `bin`, `paste`, `pick` are REAL).
- `app_actions.rs` + `web_actions.rs` — THE LONE APP (Max, 2026-10-22; look "3a", canvas
  https://claude.ai/artifact/9WByNs3AHU4wZNYCR9tUgi): a search that leaves ONE app in Apps lays its
  row out round it — the app in the middle, selected (`SectionLayout::anchor`); to its right its
  desktop file's actions, Golem's own for apps it knows (`KNOWN`: VLC, mpv, GIMP, OBS), A WEBAPP's
  known pages (`web_actions::SITES`, ~45 of the world's most used sites: YouTube's Subscriptions,
  Instagram's Messages, Amazon's orders… opened in its window by `seam -golem-app <slug> <url>`) and
  Uninstall last (asked twice); to its left, while it has windows, Show all (waveview's `spread_app`)
  and Close all; under it "Recent in <app>" (`AppsPart` room, `RECENT_ROOM`): its files (the system's
  `recently-used.xbel`, VLC's list; the program names the app only when no other app shares it) or,
  for EVERY webapp (never the files: its program is Seam's) and a BROWSER, its pages — a webapp's
  from Seam's history, its site's kinds of page when `SITES` knows it, else any page of its own host
  but its start, a sign-in or one titled only with its name (`webapp_pages`; Keep's are all
  "Google Keep": none); Seam's own without the installed webapps' sites — read OFF THE LOOP from
  the browser's own history (Seam/Firefox/LibreWolf `places.sqlite`, Chrome/Chromium/Brave/Edge/
  Vivaldi `History`; each reading its OWN copy, removed when it is done — `Copied`: two readings at
  once shared one and each copied over the other's; kept `FRESH` 60 s by app; an app's FILES are read
  off the loop the same way, `Source::Files` — the record read whole and each file looked for must not
  hold the box), pictured
  with no network: a YouTube video by its own picture from SEAM'S DISK CACHE (`cache2`, an index of
  `i.ytimg.com/vi/<id>/` entries, cropped square), else the page's favicon on a light tile
  (`tile_in`). A page opens in its app's window, which is brought forward (`web_opened`: Seam cannot
  raise one on Wayland). An action is its app's tile at half light with a white symbol
  (`SYMBOLS`; `act_cells` in `content.rs`). A SITE'S SEARCH: "amazon zapatillas" (`Site::words`,
  then the words — never when the query begins an app's name: "google maps") is the first cell,
  alone in its row and selected, "Search Amazon" / "“zapatillas”" spread over three cells
  (`WIDE_LABEL`), opened in the webapp when it is installed (on its own country: amazon.com.mx),
  else in Seam. THE EXACT NAME (Max, 2026-10-22: "'googl' muestra la grilla, agrego la e queda solo
  Google, agrego un espacio y aparece la grilla sin Google"; `narrow`): a query that IS an app's name
  leaves that app alone (Golem's own also by their name without "Golem"; the most used of several
  of one name), and a SPACE after it the apps whose names go on past it, without it ("youtube " →
  YouTube Music). SHIFT ON AN APP (Max, 2026-10-22: "press shift at any time on an icon in the box
  to take it to this"; `box_shift`): Shift TAPPED alone (pressed and let go with no other key between —
  `press_key` / `release_key`, so a capital letter never does it) takes the app under the pointer, or
  the one the keys are on when they moved last (`SearchState::keyed`), to its row, whatever was typed
  or with nothing typed (`SearchState::focus` = the app and the query then; `grid_resting` is false
  meanwhile); Shift again, Escape, typing or the box going away go back. Apps of the grid only (not a
  file, a package, a box, an action, a recent). Shift WRITES THE APP'S NAME in the search — with a space after
  it when it can search, the words come next (`SearchState::shifted`: what is typed after that name searches in
  it, even what begins another app's name) — (Max, 2026-10-27:
  "am, Shift on Amazon, space, pixel 8 = browse for pixel 8"; Shift again / Escape put back what was typed):
  a query that begins with an installed app's NAME then a space and words SEARCHES IN IT (`search_asked`,
  the longest name: "YouTube Music lofi" is YouTube Music's) — a webapp whose site has a search (in that
  webapp), or a BROWSER (`browser_search`: the Firefox family `--search`, Chromium's their engine's
  address); else a site by one of its words ("yt gatos"). NAMES TOO LONG FOR A LINE (Max: "dos líneas cuando sea necesario"; they were
  cut at a word by the estimate, so "YouTube Music" read "YouTube"): measured once a cell's room
  (`App::fitted_names`, `name_fit`), TWO lines broken between words where the space under the cell
  is free (no cell below, a last row with no page dots, the parted row), else ONE with "…" — the
  rows are a line apart (`content::NameFit`, `SECOND_LINE`); files keep their middle cut
  (`tile_label`). THE RECENTS' ORDER (Max, 2026-10-22: "los primeros tres ítems sí sean recientes
  puros… y después el ranking"; `web_actions::rank`): the `NEWEST_FIRST` (3) last opened by time —
  to take up where one left off —, then the rest by use: a page's visits (Firefox
  `moz_historyvisits`, Chromium `visits`) or a file's count in the record, each forgetting as the
  dock's launches do (`usage::decayed`, two-day half-life), plus the owner's PICKS from the box
  (`recents-use.json`, `SearchState::picks`, worth three visits and as new as the pick). Up to
  `RECENT_MAX` (24) in PAGES of a line (`RECENT_PAGES` 4): dots under the line, → past its last /
  ← before its first turn them, the wheel over them too (`recents_wheel`, the grid's pager). WHAT
  SEAM COOKED (Max: "make Seam leave the files 'cooked' and pick them up with the shell from a
  dir" — the dock NEVER goes on the network; Golem's `seam/golem-chrome.js`, the recents' kitchen):
  `$XDG_STATE_HOME/golem/seam/recents/recents.json` + `pics/` — a page's title as Seam saw it last
  (`retitled`), its preview picture, and what it PLAYED (`played`: a music site's songs as "song •
  artist", opened where they played when that is a page of the site's own, else as a search of the
  site for them — Spotify plays from a search page; with their covers); `with_plays` makes a song and
  its page one. Pictures: what played > the page's preview > YouTube's from Seam's cache > the
  favicon, each kept WHOLE in its own shape (`fitted`; Max: "forma libre" — a video's a rectangle, a
  cover square; only what YouTube padded it with cut — a 4:3 picture's black bands (looked for a JPEG block away from the picture: its edge rings), and on a video's page or a list's (`list_id`: its picture is its first video's) the bars of one colour round a song's cover, `unbanded`, its whole cut kept for Quick Look, `big_of`; on a video's page the bigger of what played and the page's own, `heard_or_page`; Seam fetches the covers and names of songs and lists heard before the kitchen, COVERS FROM BEFORE) and drawn so (`content::RecentsDraw`,
  `preview_rect`: its bottom on the icons' line, `PREVIEW_H` an icon high at most, a cell wide), the
  recents' pages SLIDING as the box's do (a `Pager`, `recents_turn` / `recents_slide`: the page that
  went is kept as `Leaving` and slides out the other way; every picture a page had a hand in decoded within bounds —
  `decode`: 4096 a side, 64 MB —; the picture caches trimmed to `PICTURES_KEPT`). Read as data a page had a hand in (`Kitchen`: 4 MB,
  http(s) only, pictures only `<16 hex>.<jpg|png|webp>` plain files in its `pics/`). On a
  short screen the card GROWS for the recents (a negative trim,
  `apps_trim_target`). Keys: ←→ walk the row, ↓ the recent under, ↑ back (`app_actions_key`).
  Real data: `cargo test -- --ignored real_recents --nocapture`; THE AUDIT of every installed webapp's row
  (`web_actions/audit.rs`, `XDG_CACHE_HOME=<scratch> cargo test -- --ignored real_every_webapp --nocapture`:
  one line a finding, none the pass). 2026-10-28 (Max: "check all the apps… use all the bugs we found as clues
  for a deep debug, we need no errors"): ONE PAGE ONCE (`page_key`: a video, a list, on a known site the thing
  after its kind — `ID_MARKS`: a Reddit post's comment or picture open, an X post's photo —, else the address
  without a "#lightbox" or a GitHub "?tab="); named by ITS OWN title (`once_per_page`: the newest one that is
  not one the app's own pages wore — `chrome_titles`: its start, known pages, search, sign-in; `chrome_word`:
  "Home", "Inbox", "Web Player", "<q> - Search" — nor denied by its address's words, `fits_address`), else
  its address's words (`address_title`: "What to work on outside of work"), else not shown; a site's known
  page is its row's action, not a recent (`is_link`); a sign-in's steps (`passing_path`: GitHub's "/sessions/",
  "client_id="…) and a chat not kept yet (`placeholder`: ChatGPT's "/c/local-…") no place; titles without the
  marks that show nothing nor runs of spaces (`INVISIBLE`), a site's last word stripped too (" : r/*"); a
  music site's play with no artist is an advertisement; a page with no favicon wears a sheet (`SHEET`: Quick
  Look shows it by it); Chromium's favicons fall back to the site's. NOTHING OF A PAGE WIPED KEPT: a reading
  (`Reading`) says which of the owner's picks and put away the history has no more (`history_with`, `gone` —
  the loop forgets them, `recents_tidy`) and when Seam's history was cleared whole (the kitchen's `cleared`:
  every web key and the pictures go, once — `Forgot::seam_cleared`); the dock's copies of Seam's pictures
  only while Seam keeps what they were made of (`sweep_unkept`). 2026-10-29: a song's page wears its
  play's name when that says who sings it (`with_plays`: "Mentirosa" → "Mentirosa • Ráfaga"); Seam
  asks YouTube for the rest (Golem `rkWhole`, `noArtist`). Site WORDS are never a word said every
  day, a letter or a name ("so", "x", "g", "ali" asked a search: gone), and an app named by one
  letter (X) searches only Shift-written. Google Keep is a site (links: keep.new, #reminders,
  #archive, #trash; search `#search/text%253D{q}`; no recents: every page is "Google Keep").
  A FILE CARRIED OUT OF THE BOX (`filer.rs` `box_file_carried_out`): a File entry dragged out of
  the card (not over the dock) becomes a Wayland drag of ours — `filer::Lifted` with
  `win: quicklook::BOX`, so every file target of the Files window's drag works (another app, the
  desktop, a Files window, the bin) — the box collapses and hands the keyboard back (an
  exclusive layer pins Hyprland's pointer), and the dock goes as a closed box's at the drop
  (`filer_dock_back` → `dismiss`). Picture: `thumbs::made`, else the type icon
  (`notif_icons::resolve_now`). Rig-checked into a Files window (moved), foot (path pasted),
  the bar (let go nowhere). A RECENT of the lone app's row (`box_recent_lift`, from the press
  motion past 14 px) goes out at once — a file as itself, a page as its LINK (`Lifted::links`:
  uri-list + text); the desktop, a Files window and the bin refuse links (`carries_links`),
  the desktop is for files. APPS NEVER LEAVE the dock or box (Max): their drags stay internal.
  PICTURES OF ONE PAGE (2026-10-29, Max: "give [Wikipedia] thumbnails… use that issue as a clue"):
  a visit wears the kitchen's picture of its own address before the grouping (`kept_pictures`:
  a page several visits are shows the one any has — the dock looked only at the address it
  shows); the kitchen's logo check counts one page's addresses as one (`page_key` in
  `kitchen_in`: a post and its comments). Wikipedia: a "#/media/" picture view is its article,
  `WIKI_OWN` pages none; Seam fetches pictures for the articles from before (Golem
  `rkWikiBackfill`). The audit prints "previews: N of M" per app. 2026-10-27 (Max: "do 1 2 3 and
  5"): PUT AWAY — Delete on a recent (the pointer's, or the keys' when they moved last:
  `box_delete`) hides it until it is SEEN AGAIN (`web_actions::Forgot`, `recents-forgot.json`: a
  key → when; one visited after comes back, as in a history) and forgets its picks; the Launcher
  page's Recents switch (`launcher_recents_off`: none shown, NONE READ) and Clear recents
  (`recents_clear`: everything seen until now put away, picks and `web-tiles`/`web-pictures`
  gone). Every reading takes a `Wanted` (picks, forgot, words, max) and filters BEFORE ranking;
  the row filters again by `Recent::last` (a reading that was in flight). RECENTS IN A SEARCH
  ("youtube daft", `add_search_cell` → `add_recents(.., Some(words))`): under the search cell,
  the app's recents that say every word (`web_actions::says`: title, or the address for words of
  3+), in place of the other apps found; read off the loop for the words (`found_recents`, the
  whole history, one reading at a time per app; meanwhile those read already that say them).
  SPACE on the SELECTED recent (the keys' or the pointer's — the box has one selection,
  `pointer_takes_selection`; typing puts it back on the app, so "youtube linux" still types)
  = QUICK LOOK (`box_peek`, `quicklook::BOX`): a file as any;
  a PAGE as the page (`peek_page.rs`, Max: "the quick look is small and tells nothing"): its picture
  as big as it was found (`web_actions::big_picture`: the kitchen's file, or a video's out of Seam's
  cache, `Recent::big`) at most `SHARE` (70 %) of the screen's width and `GROW` (1.75×) its own pixels
  (Max: "es muy grande, los thumbnails se pixelan", then "un poco más grande" thrice), under it the
  WHOLE title (3 lines), "Watched / Played / Visited <when> · N times" (`seen_line`,
  `Recent::times`/`played`) and the address; a favicon-only page is a card, the tile beside the
  words; the head is the app's name, its host, and THE CARD'S BUTTONS (Max: "use the buttons we use
  on the card instead of the pills" — the quiet head: a Nerd icon alone at 72 % ink, a round wash
  under the pointer; `peek_page::head`/`page_head_push`): open · link · bin · ×, evenly (Max: "change
  the order … and align those 4 buttons"), each icon sized and placed so its DRAWING is ~12 px and in
  the middle of its button (`peek_page::icon`, measured on the rig with `measure-head.py`-style ink
  boxes), a check on the link a moment after a copy; rested on `TIP_DELAY` (0.5 s) a button says
  what it does in Quick Look's dark pill under it (`page_tip_follow`/`page_tip_push`, a grid drawn
  last: over the picture), and once one has, the others AT ONCE while the pointer stays on the head
  (`Up::tips_warm`, the dock's names' way). A PRESS Quick Look took keeps its RELEASE
  (`SearchState::peek_press`): the × closed Quick Look and the release, now the box's, read as a
  click off its card and closed the box too. The bin or Delete puts the recent away and closes it (`box_peek_bin`);
  Ctrl+C copies. ⚠ rig: Nerd icons are tofu unless the rig dock gets a fonts.conf that includes the
  HOST's conf.d (its store path; the host fonts.conf includes `/etc/fonts/conf.d` = the toolbox's). ⚠ the box holds the
  keyboard EXCLUSIVELY, so Hyprland pins the POINTER to the dock's layer: while Quick Look is up from
  the box the dock hands it its pointer events (`box_point_on_screen`, moved by `box_to_peek_dy` —
  Quick Look's surface begins under the bar, the dock's at the screen's top); the
  arrows walk the recents with it following, Enter / Open opens the recent in its app
  (`box_peek_open` → `run_recent`), Space / Escape put it back, the box going closes it. OPEN
  COPIED LINK: the clipboard's newest clip, a link copied within `COPIED_FOR` (1 h), first beside
  a webapp when it is on its site's hosts (`web_actions::on_hosts`), beside a browser whatever it
  is (Seam's: not an installed webapp's) — `copied_link_exec`.
- `file_search.rs` (+ `files.rs::file_results`, `app_actions.rs::add_file_row`) — THE BOX'S FILE SEARCH
  (Max, 2026-10-27: "maybe improve file search?" … "do 1 to 7, also quick view on files"). The home walk
  (`apps::scan_home_files`, off the loop at each rescan: hidden, links, `target`/`node_modules`/
  `__pycache__`, any folder with a `CACHEDIR.TAG` — Cargo's `target-*` flooded results — and Golem's own
  `~/Golem` and `~/Golem-local-edits` (`apps::GOLEM_OWN`: on the lab laptops "golem", "home", "system"
  brought two hundred of the checkout's files) left out)
  keeps each file's FOLDER below home folded (`FileEntry::dir`) and its MTIME. `Ranker::rank`: each
  word of the query is a SUBSTRING of the name (nucleo `AtomKind::Substring` — scattered letters
  brought "notification" for "notas") or begins a word of its folders' path (`word_start`: "playa
  2024" → `Pictures/Playa 2024/IMG.jpg`, "factura junio" → `Documents/Facturas/junio.pdf`; one word
  alone of 3+ letters brings a folder's things below what it names); a name saying every word ×1.5;
  KIND WORDS (`KIND_WORDS`, es+en: pdf, fotos/photos, videos, música/music, documentos/docs,
  carpetas/folders, comprimidos/zips) narrow to a kind and alone list it newest first; then THE
  OWNER'S USE — opened lately (`recently-used.xbel`, `opened_from_record`, read with the walk;
  `App::file_opened`) and changed lately (mtime), each `usage::decayed`. WATCHED: the tops of
  Desktop/Documents/Downloads/Music/Pictures(+Screenshots)/Videos (`watched_dirs`, inotify →
  `files_fresh_soon`, 300 ms, `list_top` off the loop, `merge_tops`): a download is found at once.
  What the box opens is NOTED in the record as opened by the app that opens its kind
  (`file_opened_from_box` → `quicklook::default_app`, else the first of `filer::apps_for` →
  `filer::recent::note_as`), so Files' Recents and that app's "Recent in" have it. SPACE on a found
  file the arrows or the pointer CHOSE (`SearchState::chosen`: never the best match typing landed on,
  so "factura junio" types its space) = QUICK LOOK (`box_peek_file`, the arrows follow,
  Enter/Open = `activate`). SHIFT on a found file (or one of the home row) = ITS ROW
  (`SearchState::focus_file`, `add_file_row`): left Copy · Show in Files, the file, right Open with
  <app> (`file_openers`, off the loop) · Quick Look · next openers · Copy path (`Does::QuickLook|
  ShowInFiles|CopyFile|CopyPath`; `filer_show_item`), under it "In <folder>" — its folder's other
  things, a folder's own contents (`Source::Folder`, `folder_recents`; never switched off or put away
  as recents are; the file itself left out as they are read, `Source::Folder::except`); Escape /
  Shift again / typing / the box folding (any way: `sync_surface_state`) go back. Open with runs the
  APP's own command, terminal and graphics card (`Does::OpenWith`) and notes it as opened by it;
  Space anywhere on the row shows the file; Delete there puts nothing away (not recents). A KIND
  WORD is read both ways (`Query::all`): of that kind with the other words, or naming the file —
  "Documentos" still finds ~/Documentos first. A record entry opened by another app gets that app
  added (`noted_by`). A watched-folder change re-ranks only while the owner is not walking results
  (`chosen`) or in Quick Look; one during a reading is read again after (`file_fresh_again`); the
  tops leave out what the walk does (`apps::walk_skips`). A SEARCH THAT LEAVES NO APP (Max,
  2026-10-27: "show the apps empty, install (1 line) and two lines of files";
  `Layout::apps_none`, `content::files_take_apps_row`, from `layout_stretched`): Apps is its
  title over a short "No results" line (`NO_APPS_H`), Install keeps its line, and Files take the
  Apps' row as a SECOND line when they fill more than one (12 a page at six across) — taken out
  of the Apps' room, so what is under Files stays put; `apps_trim_target` aims the card at exactly
  that and says whether the line is wanted, and `App::files_second` eases it open and shut with
  the trim (Install and Files glide, never jump a row). Not under a box open in the grid
  (`box_in_grid`: it keeps its row's room); a package lifted out of Install brings the grid back
  with at least a row to let it go on (the held trim, never under a row). Real home: `cargo test -- --ignored
  real_home_search --nocapture` (QUERIES=a,b,…). Rig: `HOME=<fake home>` for the rig dock, an
  `xdg-open` stub on its PATH, and the host's `xdg-mime`/`gio` (the toolbox has neither).
- More of THE BOX'S FILE SEARCH (Max, 2026-10-27, after a study of Windows' new search, Spotlight,
  KRunner, Raycast, Alfred and Everything: "build all the features for a simple fast search on
  regular search"): WORDS THAT SAY WHEN AND HOW BIG (`file_search::parse` → `Query::when`/`size`;
  "hoy/today", "ayer/yesterday", "esta semana/this week", "semana pasada/last week", "este mes",
  "este año"; ">10mb", "<500kb", "grandes/big" = 100 MB up — a file changed OR opened then; alone
  they list it, newest first); A TYPO FORGIVEN when nothing has every word (`rank_forgiving`: a
  word of 4+ letters one letter off a name's word — two from 8 letters, Damerau `near` —, or off
  the start of a longer one, or its letters in order; names folded once at the walk,
  `FileEntry::folded`, 5–6 ms a keystroke on 17.6k files); "Show all in Files" as the Files'
  last cell (`deep_search::show_all_cell`, `SHOW_ALL_ID`: Golem Files on home searching the same
  words — `filer_find`, which goes on below); Ctrl+Enter on a found file shows it in Files
  (`box_show_in_files`); Move to Bin in a file's row, furthest left (cut on a narrow box: then
  Ctrl+Delete — `box_bin`: out of the index at once, the box stays).
- `deep_search.rs` + `file_inside.rs` — THE DEEP FILE SEARCH ("/" typed into an empty search; Max:
  "the FILE: will be /… a deep file search"): the box is files and nothing else. A "Files" CHIP
  in the search pill (`DeepDraw::chip`; "Files › Facturas" kept to a folder); the THREE SECTIONS
  ARE SHELVES, retitled (`Deep::shelves`, `DeepDraw::titles`): before a word Recent (the record
  + what the box opened) / New files (the watched tops, newest; "New" alone is a new palette's word) / Places (the home's folders); with
  words a shelf A KIND, the best kind first, "PDF · 4" (KRunner's categories), and "Inside
  files" — what SAYS the words; a shelf with nothing FOLDS away, its room the first's, which
  shows more rows (`content::fold_shelves`, `Layout::shelf_room`; the layout stacks the sections
  from the Apps' trimmed room even past nothing, so what is under them stays where the card's
  bottom holds it; `apps_trim_target`'s deep branch aims at the rows the first's page needs).
  Under each name when it was used and, from a MB, how big ("2 h · 8.4 MB", `ago`/`big`; the
  page dots a line lower). THE TABS (Max, 2026-10-27: "no pills… letters as we use on the boxes… under
  the searchbox… 9, then two, three pages more… the ones the user uses start being closer… if i search
  '.html' the tag should be there"): WORDS under the search field (in the boxes' word style — the text font, the lit one(s) underlined — the field moves up into the band
  the System row has — `deep_band`, `controls_layer` —, the tabs `DEEP_LIFT` (14 px) over the field's own place, the field and the tabs' words with EQUAL AIR from the last shelf's dots to the field, the field to the words, the words to their own dots (`deep_dots_bottom`, `deep_tab_h`, `tabs_text_y`, `tabs_dots_y`; the words clipped only at the sides), then the field `DEEP_FIELD_DOWN` (6 px) lower, all of it `DEEP_DOWN` lower and the tabs `DEEP_TABS_DOWN` lower again (4 px each); the field `DEEP_PILL_FAT` (4 px) taller than a bar pill (`search_pill_h`): `Layout::tabs_row`,
  their rects `Layout::controls`; `TAB_FONT_PX` 16.5, one size on every page — smaller only when a box is
  too narrow for its widest page —; the pages SLIDE as the box's do, `Deep::slide` eased toward
  `slide_to` at the pager's rate, round the end the nearer way, `Layout::tabs_at`/`tabs_slide`; dots
  under them lit as the slide passes), the lit one(s) in the full ink, the others quieter (`DeepDraw::tabs`/`lit`). A `Tag`:
  All, a kind, a TYPE by its ending (".html"), a PLACE ("Downloads/" — keeps the search to it);
  NINE a page (`TABS_PAGE`), the first as `first_tabs` (the kinds, Downloads/, .html; then Desktop/,
  Archives, .txt .md .docx … , the other places), then ORDERED BY USE (`by_use`,
  `SearchState::tab_uses` = `deep-tabs.json`, fast launch's forgetting; a use = a click, or a file
  opened while it is lit — `deep_used`; All first; made as "/" opens, never under the pointer). A
  click (again: off), Tab / Shift+Tab (`deep_tab_walk`: one alone, its page shown), the wheel over
  them (`deep_tabs_wheel`), or typing: a kind word or an ENDING (`file_search::ext_of`, `Query::ext`,
  `Narrow::ext`) lights its tab and turns to its page once; an ending some file has and no tab has
  gets one (`deep_tabs`), and kept by use it is a tab from then on. Tab on a CHOSEN FOLDER keeps the search to it (`Narrow::scope`);
  Backspace in the empty field takes the folder off, then the kind, then the deep search; Escape
  lets go of what is picked, then leaves. Ctrl+↑/↓ jump shelves (`deep_jump`). Ctrl+Space or
  Ctrl+click PICK files (`deep_mark`, a check at the picture's corner); Shift then opens the row
  for all of them (`FocusFile::more`: Copy all · Show in Files · N files · Open all · Copy paths
  · Move to Bin). Space shows the chosen one big, Ctrl+Enter in Files, "Show all in Files" ends
  the first shelf. The file helpers take any shelf (`found_file`, `chosen_file`). INSIDE FILES
  (`file_inside.rs`): text files read where they are by `rg` in the watched folders (or the
  scope), PDFs and office files read ONCE into plain text in `~/.cache/waverunner/inside`
  (`refresh`: `pdftotext` 40 pages, `bsdtar` the document's XML, `index.tsv` key/mtime/path; off
  the loop, the thread at nice 19, again after 30 min) and `rg` reads them there; accents and
  case ignored (`pattern`), every word in the file (the longest first); asked 280 ms after the
  last letter, one reading at a time (`deep_inside_soon`), shown when the words are still those
  and the owner is not walking the results. Golem's home layer brings `rg`, `pdftotext`,
  `bsdtar` (ripgrep, poppler-utils, libarchive). Rig: link them into the rig's PATH (the toolbox
  has none); a fake home with real documents.
- `*_icon.rs` (whatsapp, youtube, ytmusic, discord, spotify, google, chrome, files, compass, gears, apps, bin) — the dock's MOVING ICONS, each directed by Max in the App Motion Lab. **`docs/icon-motion.md` is the spec**: parts and pivots, hover = held turn + one gesture, click = the event with a beat or counter-spin, the numbers, the vocabulary of moves, how to build and wire one, and how to generate the rest; **`docs/icon-list.md`** is the catalogue of 200 to animate, most used first, with dock ids and mark sources. Read both before touching or adding any.
- Engine (separate crate): `options-engine/src/{collectors,mind}` — the headless "Brain".
