# Changelog

Notable changes to win32-boilerplate. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
the tag on GitHub. The full story of each change is in the commit it
names, and every Win32 surprise has a number in the README's [PAIN] table.

## [1.3.0] - 2026-12-23

The canvas floor. The body of the window is now a 2D surface with a
real input path - pointer, capture, wheel, keys, UTF-16 - and every
step was proven on the window. Four `[PAIN]`s on the way (#53-#56,
the README's table). **For a copied app: `Effect::Nothing` is gone.**
A handler that returned it returns `Effects::none()`; one that
returned a single `Effect` returns `Effects` (see `handle_fetch` for
the shape). Everything else is additive.

### Added

- **Pointer positions are DIPs at the airlock** (`c48aa71`). `app::Point`
  is the app's coordinate space; `px_to_dip` in `airlock.rs` is the one
  place a pixel becomes one. `Frame::last_click` is in DIPs and the
  renderer rescales nothing. Proven at 125%: a press at DIP (200,150)
  reads back as a 30 px square centred on exactly (250,187).
- **An `Effects` collection** (`f9490fd`). A handler answers with a list
  of descriptions - `Repaint`, `Fetch`, `Capture(bool)` - not one;
  `Effect::Nothing` is gone, and so is a hidden `InvalidateRect` the floor
  used to do on every fetch. One `InvalidateRect`, under `Repaint`,
  because the app asked.
- **The input floor** (`0728a89`, `6a8f024`). `PointerEvent` (down, up,
  move, double-click, wheel, capture-lost), `Key`, `Modifiers`,
  `KeyEvent` as data in `app.rs`; `handle_pointer` / `handle_key` /
  `handle_char` with exhaustive matches and no wildcard. The floor's
  half: pure decoders in `airlock.rs` (signed LPARAM words, the wheel's
  `i16` delta, VK to `Key`, `WM_CHAR` with surrogate pairing) and the
  `on_*` helpers that call them. `CS_DBLCLKS` on the class.
- **Data-driven file filters** (`3c270f0`). `FILE_FILTERS` and
  `DEFAULT_EXT` live in `app.rs` beside `MENUS`; `dialog.rs`'s
  `encode_filters` builds the double-NUL list, and a NUL in a label is
  a compile-time-reachable `Incident`, never a truncated dialog.
- **The canvas floor** (`1ea6828`). The marker is placed by a press,
  dragged (with capture), moved by the wheel, cleared by `Delete` /
  `Backspace`, a drag cancelled by `Escape`. `MARKER_RADIUS` is the one
  definition, read by the renderer, the hit test and the harness. The
  body is one clip pair - a drag into the header no longer paints over
  chrome. Two e2e scenarios: `canvas_drag_and_clear` and
  `wheel_position_is_client`, the latter owning [PAIN] #55.

### Changed

- **Three helpers where a shape was spelled repeatedly** (`e8d9eaf`,
  `20cbf63`, `f45dd26`). `airlock::decide` is the ask-then-act body of
  seven message arms, once, with the no-bundle rule in its doc;
  `dpi_at` is the renderer-DPI copy-out. `d2d::band` is the four
  full-width rects, and the body is one `let` for its fill and its clip.
  The harness's `win::Canvas` derives what both canvas scenarios
  derived separately - and the wheel scenario's wait is now the claim
  (centre at the client position), where it was any-gold-then-check.

### Fixed

- **The marker's outline ate the fill** ([PAIN] #56, `1ea6828`). D2D
  centres a stroke on the rect's edge; the outline is now drawn outside
  the fill, on a rect grown by the stroke width.
- **A harness flake, 1 in 3 under load** (`1ea6828`). `bbox_of_marker`
  waited for *any* gold, which the marker's previous position satisfied;
  `marker_at` waits for the centre to be where the pointer is, which is
  the claim. 5/5 full runs after.

### Known gaps, in writing

- **Capture cannot be proven by a posted message.** `PostMessage`
  bypasses it, so the out-and-back drag passes with `Capture(true)`
  removed. The unit test owns the claim; and it WAS seen by hand
  before this release, with a real pointer (`GetGUIThreadInfo`: no
  capture before the press, the window's after, held while the
  pointer was outside the window, released after) - but a hand is not
  a harness, and the next change to the press arm has only the unit
  test to catch it.
- **`CaptureLost` mid-drag, a typed surrogate pair, a real
  double-click**: decoded and wired, owned by unit tests, not seen on
  the window. `DoubleClick` is wired and inert by design.

## [1.2.1] - 2026-12-22

Internal maintainability pass on the airlock's message router, driven by
`debtmap` analysis. No behaviour change.

### Changed

- **`airlock::dispatch` split into per-message helpers** (`4d3ae42`).
  Extracted `on_paint`, `on_size`, `on_copydata`, `on_dpi_changed`,
  `on_lbutton_down`, `on_setting_change`, `on_command`, `on_worker_done`,
  and `new_document`, and folded the redundant `Command::Fetch` arm into
  the pure-command arm. `dispatch()` dropped from `debtmap` score 133
  [CRITICAL] (cyclomatic 37, cognitive 81, nesting 4) to 22.1 [LOW]
  (cyclomatic 13, cognitive 16, nesting 1), and total repo debt dropped
  from 252 to 141 (35.4 to 19.7 per 1K LOC).

## [1.2.0] - 2026-12-21

The Rust e2e harness release, backported from rusty-notepad. The gate's
step 5 is `cargo test --test e2e` and `tools/smoke.ps1` is gone; and the
harness found a bug on its first day that no test had ever looked for -
the window has its chrome back.

### Fixed

- **The header and status strips were never drawn** (`b987776`,
  [PAIN] #52). Five `FillRectangle` calls used `right: f32::MAX` for
  "as wide as the window"; on some drivers a rect with an infinite edge
  is culled whole. For two releases the window rendered paper, text
  and the click marker, and nothing else. The fix is what the rect
  meant: `frame_width`.

### Changed

- **The window harness is Rust** (`a1620a9` .. `60d9ebe`). Twelve
  scenarios in `tests/e2e.rs` drive the release exe: title, class
  icons, the fetch end to end, the unsaved triad and the reentrancy
  rule, About, single instance and the dirty-gated handoff, the BOM
  leak, Save As to a new path, the menu read back row by row against
  `app::MENUS`, idle CPU, clean close, the theme flip (palette, chrome
  attribute, strip - all three), and the status strip's pixels.
  `tests/support/` is one `App` per scenario, killed on drop. Every
  wait is a condition with a name. `E2E_REPEAT=N` for a timing claim:
  120/120 quiet (109 s), 120/120 under a 20-core busy loop (716 s).
- **`tools/smoke.ps1` deleted**, in the commit that made the gate's
  step 5 the Rust harness, so no tree ever had both. `-SkipSmoke` is
  `-SkipE2E`.
- **Harness findings along the way.** An `MB_OK` MessageBox's single
  button carries `IDCANCEL`, not `IDOK`, on current Windows - a posted
  `WM_COMMAND(IDOK)` leaves the box up forever; the harness now reads
  the buttons a dialog has instead of assuming their ids. The menu
  scenario's sabotage (`next_id` restarted per menu) is the
  "second menu restarted the counter" bug, caught as `Help > About:
  window id 1, declared 6`.
- **AGENTS.md** carries the mtime trap under *Run against the current
  binary*: a file copied back from a backup keeps its old mtime, cargo
  skips the rebuild, and the tree reads clean while the binary is
  still the sabotage.

### Added

- `[dev-dependencies]`: the `windows` features the harness needs
  (`Xps` for `PrintWindow`, `Com`, `Memory`, `Ole`). The shipped
  binary pays for none of it.
## [1.1.1] - 2026-12-17

A readiness release, before the next project is copied from this
one: "Starting your own app" now tells the truth.

### Changed

- **Four names derive from `APP_NAME`** (`43067f3`). The user-agent
  (`http.rs` spelled the crate name in a `w!()`; it is wording a
  server log shows, so it is the app's), `run()`'s bootstrap caption
  (the `title` parameter is gone - the airlock replaces it with
  `title_text` before the first paint anyway), and the header test
  (asserts through `APP_NAME`, so it is true for any crate).
- **The harness has one name to change.** The exe derives from
  `Cargo.toml` as `gate.ps1` does; the window class is `$Class` at
  the top of `smoke.ps1` - it was a string literal inside a C#
  lambda on line 55.
- **"Starting your own app" is a checklist** (`43067f3`), with the
  grep that finds every spelling and a table of the five that cannot
  derive (crate name, its underscore form, `CLASS`, `MUTEX`,
  `$Class`), each with why. Two stale claims fixed: the class lives
  in `instance.rs` only (1.0.3 moved it), and the test count at the
  top of the README is now a description, not a number that drifts.
- **"Delete the examples, keep the patterns."** A paragraph the README
  was missing: the click counter and `File > Fetch example` are worked
  examples of the state/handler/`Frame` and `Effect`/bridge shapes.
  Read once, then delete - the next app has its own document and its
  own slow work.

## [1.1.0] - 2026-12-17

The icon release, backported from rusty-notepad 0.8.0. The icon ships
as a **placeholder** on purpose; the release is really the pipeline,
so that a copied app's first change is a drawing and not a spelunk
through `rc.exe`.

### Added

- **An application icon - a placeholder** (`2babc31`). A dashed "put
  it here" frame and a pencil, on the slate tile the notepad's icon
  uses, so the two repos read as siblings. Two SVGs in `assets/` (a
  bold one for 16-32 px, where the title bar shows it most), packed
  into a six-size `.ico` with a drawing per size so nothing is scaled.
  To replace it: swap the two SVGs, `bash tools/render-icon.sh`,
  rebuild. `README`'s "Starting your own app" says so, and "Where new
  code goes" has the row.
- **`win/icon.rs`**, the sub-system that loads it. Public API in full:
  `IDI_APP`, `load`. `build.rs` + `res/app.rc` embed the `.ico` through
  `embed-resource` ([PAIN] #50: `.rc` paths resolve from the `.rc`'s
  directory). [PAIN] #47 (`MAKEINTRESOURCE` is the integer as the
  pointer's value) lives inside `icon::load` and nowhere else.
- **Two smoke checks on the class icons**, red first: with the loads
  stubbed to default, both fail "GCLP_HICON is null". They read the
  class, not `WM_GETICON` ([PAIN] #48: which reports window icons only,
  and truthfully says "none" for a class icon).
- **`[PAIN]` #47-#50** in the table, written from the notepad's work.

### Changed

- **The smoke harness drives the release build** (`target/release/`,
  was `debug`). It is what ships, and it is what the gate builds - the
  one thing the 1.0.3 gate left misaligned. The README's smoke command
  says so.

## [1.0.3] - 2026-12-16

A tooling release. No `src/` behaviour change: the gate, the first
rustfmt-clean tree, and a [PAIN] entry for two harness bugs that were
the same bug.

### Added

- **The gate, and the hook that runs it.** `tools/gate.ps1` is the five
  checks every release commit records - fmt, clippy with `-D warnings`,
  test, release build, the smoke harness - as one command, reading the
  crate name from `Cargo.toml` so the same file serves every repo that
  carries it. `.githooks/pre-push` runs it on every push and refuses the
  push when it fails; `git push --no-verify` is the override, and the
  script names it when it refuses. Enable per clone with `git config
  core.hooksPath .githooks`.

### Changed

- **The tree is rustfmt-clean**, for the first time: 111 hunks across 14
  files, back to before 1.0.0. Its own commit, listed in
  `.git-blame-ignore-revs`, so nobody has to read it.
- **[PAIN] #46**: the smoke harness asserted things the desktop decides
  (a dialog's teardown time, a title bar's colour) rather than things the
  app controls. Found in rusty-notepad, written up here, where the
  harness is copied from.

## [1.0.2] - 2026-12-16

A tidy-up release: no new sub-systems, no behaviour change. One name
that was a lie, made honest - here and in rusty-notepad at the same
time.

### Changed

- **`AppError` is `Notice`.** The type was never only errors: the
  unsaved-changes question and the About box already rode it, under
  `Severity::Question` and `Severity::Info`; the name claimed otherwise.
  A `Notice` is "a message the app words, as data", and `Severity` says
  which kind. `Notice::info` joins `Notice::error` as the two
  acknowledge-only constructors, and `about()` goes through it. The
  README's "Questions are `Notice`s too" section says why.

## [1.0.1] - 2026-12-16

A hardening release: no new sub-systems. An independent audit of 1.0.0
filed fifteen findings (five high, six medium, four low); all are fixed
and closed, and the pattern behind them is fixed too - the conventions
this repo documents were living in prose, not in the compiler.

### Fixed - High

- **`WindowBundle` has one door.** Access goes through checked helpers
  only; raw dereferences live inside the type ([PAIN] #33). A bundle
  pointer is re-read after any call that can pump messages - it is
  re-fetched, never held across a dialog ([PAIN] #34). The lint
  `undocumented_unsafe_blocks = "deny"` makes a missing SAFETY note a
  compile error.
- **`WM_COPYDATA` is treated as input.** Null `lParam`, the `dwData` tag,
  a null `lpData`, and a length cap are all checked before a byte of the
  launch path is trusted ([PAIN] #35).
- **Nothing between `BeginDraw` and `EndDraw` can fail.** Every fallible
  call - `GetMetrics`, brush creation - was hoisted above `BeginDraw`;
  the document brush is long-lived and recolored per frame ([PAIN] #36).
- **The `WM_PAINT` fallback validates the region**, as its comment always
  said it did. Without it a paint that cannot draw becomes a repaint
  storm at the message loop's natural rate.
- **The click marker lands on the click.** A `HEADER_HEIGHT` term in the
  hit was measured from the wrong origin; the harness now checks the
  marker's pixels, not just that the window is alive ([PAIN] #37).

### Fixed - Medium

- The dark-chrome hint is sent in both directions; a dark-to-light theme
  change used to leave the title bar dark ([PAIN] #38).
- The first frame is laid out at the window's real DPI via
  `GetDpiForWindow`, not assumed 96 ([PAIN] #39).
- One door for the document: every mutation of app state goes through
  an app handler, including the reset of the document layout on New and
  Fetch ([PAIN] #40).
- A typed `HttpError`, and the URL comes back with the answer;
  `handle_save_done` is told which path it saved.
- The status bar reports High Contrast as a fact, not a guess from
  colors ([PAIN] #43).

### Fixed - Low

- Six "true by accident"s in startup, single-instance and WinHTTP made
  true: the handoff fallback, an owned `MutexGuard`, a checked
  `RegisterClassExW`, the bundle taken back if creation fails, one
  spelling of the class name ([PAIN] #44). WinHTTP gets 10 s timeouts
  and an 8 MB body cap ([PAIN] #45).
- The About dialog's run of literal spaces; five doc comments attached
  to the wrong item; a stale reference.
- `shot.png` is `docs/window.png`, and the README shows the window.

[1.0.1]: https://github.com/crustyrustacean/win32-boilerplate/compare/v1.0.0...v1.0.1
[1.1.0]: https://github.com/crustyrustacean/win32-boilerplate/compare/v1.0.1...v1.1.0
[1.1.1]: https://github.com/crustyrustacean/win32-boilerplate/compare/v1.1.0...v1.1.1
[1.2.0]: https://github.com/crustyrustacean/win32-boilerplate/compare/v1.1.1...v1.2.0
[1.2.1]: https://github.com/crustyrustacean/win32-boilerplate/compare/v1.2.0...v1.2.1
[1.3.0]: https://github.com/crustyrustacean/win32-boilerplate/compare/v1.2.1...v1.3.0
