# win32-boilerplate

A **native Win32 app in Rust**, complete enough to build on: no framework,
no wrapper crate, only the Microsoft [`windows`](https://crates.io/crates/windows)
bindings over the real API. In about six thousand lines it has a menu bar,
a document, Open and Save with an unsaved-changes prompt, an error system,
a status bar, light/dark/High Contrast theming, per-monitor DPI, a launch
path with single-instance handoff, and a worker bridge for network work.
The body is a **canvas**: pointer, wheel and key input arrive in `app.rs`
as plain data in DIPs, and a draggable marker shows the whole path.
Pixels are **Direct2D**, text is **DirectWrite**, and nothing else.

It is both a **starter** (copy it, rename the window class, start deleting)
and a **tour**: every line that bit while writing it has a short comment,
and every Win32 surprise has a number ([PAIN] #1-#56).
[CHANGELOG.md](CHANGELOG.md) has the release notes.

![The window: the header strip, the document, the draggable marker on the canvas, the status bar](docs/window.png)

```
cargo run --release                 # opens the window; try the File menu
cargo test                          # app logic and text layout, no window needed
powershell -File tools/gate.ps1     # the gate: fmt, clippy, test, build, e2e
                                    # (the pre-push hook runs this; -SkipE2E for the fast path)
```

The architecture is one rule: **the app decides; the floor acts.** `app.rs`
is `forbid(unsafe_code)` and tested with no window; `win/` is the only code
that names Win32, and it only ever translates the app's decisions. Nine
sub-systems have landed on it without bending it. (See [Layout](#layout) and
[Where new code goes](#where-new-code-goes).)

---

## Win32 in one page

Win32 is the native windowing API of Windows. A program that uses it directly
has four parts:

1. **A window class**: a template holding a callback and a cursor. Registered
   once per process.
2. **A window**, created from the class. Everything on screen is a window:
   buttons, text boxes, menus.
3. **The message loop**: the program pulls *messages* (key pressed, mouse
   moved, window resized, repaint needed) from a queue and dispatches each to
   the window's callback. The loop ends at `WM_QUIT`.
4. **`WndProc`**: the callback. One function receives every message for a
   window, as a message number and two packed integers that mean something
   different for each message. The OS never calls your code except from here.

Three consequences follow, and they are what make Win32 unusual:

- **There is no `self`.** `WndProc` is a C callback with no captured state.
  The usual answer is to box the state, pass the pointer when the window is
  created, and store it in the window (`GWLP_USERDATA`) for recovery later.
- **Nothing is retained.** You do not put pixels on screen and leave them.
  The OS sends `WM_PAINT` when the window needs drawing, and you draw
  everything, every time, from your own state.
- **The callback can re-enter.** Calls like `MessageBox`, menu tracking and
  window dragging pump messages while they run, so `WndProc` can be called
  again from inside itself.

### The `windows` crate

The crate is generated from Microsoft's metadata. It is typed (`HWND`,
`COLORREF`, `Result` for `HRESULT`), and it is **feature-gated by namespace**:
you enable `Win32_UI_WindowsAndMessaging` and so on for the modules you use.
Almost every function is `unsafe`, because it is a C API with C's rules.

Its signatures change between minor releases (nullability, ownership, which
module a function sits in). When one looks wrong, check the
[Rust API reference](https://microsoft.github.io/windows-docs-rs/) or the
crate's generated source under the cargo registry, and trust what you find
over memory of the C API.

**Finding a feature:** type an API name into the
[feature search](https://microsoft.github.io/windows-rs/features) and it
names the Cargo feature to enable. An "unresolved import" never does.

---

## The rendering floor

Painting is two systems, and the split is the whole idea:

- **Direct2D** puts pixels on screen: fill rectangles, clear, draw text.
- **DirectWrite** shapes and measures text: what a string looks like, how
  wide it is, where character N sits, which character is under a pixel.

The windowing model does not change: messages, `WM_PAINT`, update regions.
An HWND app is never "pure D2D" — the windowing floor is GDI-shaped, and its
contracts (update regions!) still bind you. See [PAIN] #12.

Three facts drive the renderer in `win/d2d.rs`:

**Two resource lifetimes.** *Device-independent* resources — the D2D and
DWrite factories, the text format, every `IDWriteTextLayout` — live for the
process. *Device-dependent* resources — the render target and its brushes —
die when the GPU device is lost: a fullscreen mode switch, a driver reset, a
remote session change. The renderer holds the target in an `Option`;
`EndDraw` returns `D2DERR_RECREATE_TARGET`, everything device-dependent is
dropped, and the next frame rebuilds. Brushes are created once and reused:
the per-paint brush was a GDI habit (former [PAIN] #7), and it is wrong here.

**Coordinates are DIPs.** Direct2D measures in 1/96-inch units, `f32`. The
window reports pixels (`WM_SIZE`, client rects); the renderer converts once,
through the target's DPI, and everything downstream is DIPs. This is why the
click marker lands where you clicked on a scaled display.

**The layout is the hook.** `layout()` builds an `IDWriteTextLayout` for the
frame's text and keeps it. Queries against that object are how a real app is
built: `GetMetrics` (scrollbar math), `HitTestPoint` (click → character),
`HitTestTextPosition` (caret position), `HitTestTextRange` (selection
rectangles). The repo's tests demonstrate one, headless — no window needed.
[`rusty-notepad`](https://github.com/crustyrustacean/rusty-notepad) grew its
caret, selection and scroll from exactly this surface.

---

## Theming

The palette is the app's decision; the OS only reports preference. The
split, exactly like everything else in this crate:

- `app.rs` owns **what the colors mean**: `Rgba` (u8 RGBA, `Eq`, so
  palettes compare in tests), the `LIGHT` / `DARK` / `HIGH_CONTRAST`
  palettes, and `theme_for` — where High Contrast beats dark beats light.
- `win/theme.rs` owns **what the user wants**: reads the registry boolean
  ([PAIN] #14) and `SPI_GETHIGHCONTRAST`, and returns a plain
  `ThemeChoice`. It also sets the dark title bar via
  `DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)`, best-effort.
- `win/airlock.rs` owns **the notification**: `WM_SETTINGCHANGE`'s lParam
  is a masquerading pointer to UTF-16 ([PAIN] #15); `"ImmersiveColorSet"`
  means a theme flip. The arm re-probes, calls
  `app::handle_settings_changed`, and repaints only if the palette
  actually changed — settings broadcasts echo, and an echo must not
  repaint the world.

The flow: `run` seeds the state's theme before the window is shown (no
flash of the wrong theme), `Frame` carries the resolved `Theme` to the
renderer as owned data, and `draw` recolors its four long-lived brushes
per frame (`SetColor`) — the brushes are reused, their colors are not.

In High Contrast the palette is no longer ours: `theme::read` maps the
user's own system colors (`GetSysColor`: window, window text, button
face, button text, highlight) onto the app's five roles, and the app
uses them. `HIGH_CONTRAST` is only the fallback for an HC mode whose
colors could not be read. The High Contrast toggle is now followed live,
too - it arrives as `WM_SETTINGCHANGE` with `"Accessibility"` or
`"HighContrast"`, not the palette's `"ImmersiveColorSet"`.

Deferred, deliberately: `UISettings::GetColorValue` for the accent
palette (needs a COM apartment), a menu toggle to override "follow
system", and reading the real system High Contrast colors (`GetSysColor`).

---

## The menu bar: information in, and About

Every app needs a way to get information in. The File menu is that
contract; Help > About is the Windows convention for saying what the app
is. Both are stated once as **data** in `app.rs`:

```rust
pub const MENUS: &[Menu] = &[
    Menu { name: "File", items: &[
        MenuItem { label: "New",     shortcut: Some(Shortcut::ctrl('N')), command: Command::New },
        MenuItem { label: "Open...", shortcut: Some(Shortcut::ctrl('O')), command: Command::Open },
        // Save, Fetch example, Exit follow; see app.rs.
    ]},
    Menu { name: "Help", items: &[
        MenuItem { label: "About...", shortcut: None, command: Command::About },
    ]},
];
```

The rule: **the menu is data; the floor only translates.** `win/menu.rs`
builds both the `HMENU` and the accelerator table from `MENUS`, so labels,
ids and shortcuts cannot drift — ids are the *flattened* item index plus
one (across every menu, one counter), the same numbering `command()`
inverts. The floor never names a label, an id or a key. To add an item:
one line in `MENUS`, one arm in `handle_command`. To add a whole menu: one
more `Menu` in the tree, and the floor loops.

**About** is the error sub-system wearing its `Info` severity: the app
words it (`app::about()`), the version read from `Cargo.toml` at compile
time with `env!("CARGO_PKG_VERSION")` so it cannot drift, and the floor's
`execute` shows it like any other message. And a pure command like About
needs no floor edit at all — the `WM_COMMAND` arm hands any command that is
not platform work straight to `handle_command`.

Three Win32 facts make it work, each a [PAIN] in `menu.rs`:

- **Ctrl combinations never arrive as `WM_CHAR`** ([PAIN] #16). Only an
  accelerator table makes Ctrl+S mean "save" rather than "'s'. The pump
  calls `TranslateAcceleratorW` *before* `TranslateMessage`, or the key
  leaks through as a character.
- **`AppendMenuW`'s arguments are positional** ([PAIN] #17): the first is
  *which list*, the flags say *what kind*. rusty-notepad built a "File"
  item under Exit by getting this wrong.
- **With `MF_POPUP`, the type system lies** ([PAIN] #18): the popup's
  `HMENU` rides in the `usize` slot, the last argument is the label.

Commands whose whole meaning is platform work — `Open`, `Save`, `Exit` —
are intercepted by the floor's `WM_COMMAND` arm and never reach the app's
pure handler as work: `Exit` calls `DestroyWindow`; `Open` and `Save` are
the file I/O sub-system's, below. `New` is the model: a pure rule with a
test.

---

## File I/O

Three small modules, and the same law:

- **`win/file.rs`** — the only code that touches the disk. `read` and
  `write`, via `std::fs`: no unsafe, honest blocking at this scale. A file
  a human just chose is fast; the worker-thread bridge (arriving with
  networking) exists for when that stops being true.
- **`win/dialog.rs`** — "which file?" The common Open/Save dialogs,
  returning a `PathBuf` as plain data, or `None` on cancel.
- **`app.rs`** — the meaning. `handle_load(text, path)` replaces the
  document and marks it clean; `handle_save_done` clears the dirty mark.
  Both pure, both tested. The header shows the document's name and a `*`
  when it has unsaved changes.

The flow, for Open: copy the current path out of the state (owned, so no
borrow is alive), show the dialog, read the file, hand `text` and `path`
to `handle_load`, execute the effect. Save is the same shape, and asks
for a name only when the document has none — which makes it "Save As" by
another name.

Two Win32 facts, each a [PAIN]:

- **The filter is one string with embedded nulls** ([PAIN] #19):
  `"Text files\0*.txt\0All files\0*.*\0\0"`. `w!` cannot express it, so
  the buffer is built by hand — and `lStructSize` must be exact, or the
  dialog fails with no visible symptom.
- **The dialog is modal and pumps messages** ([PAIN] #20) — the most
  concrete case of the reentrancy rule. `WndProc` re-enters while it is
  up, so nothing may borrow the state across `choose`.

### The text policy

In memory, a document is **UTF-8, LF, no BOM**. The floor translates at
the edges (`win/file.rs`: `decode` / `encode`, both pure and tested):

- **read** strips a UTF-8 BOM and turns CRLF (and a lone CR) into LF -
  and *remembers* how the file was laid out.
- **write** restores what was remembered: CRLF for a file that had CRLF,
  LF stays LF, a BOM if there was one. A new file gets the Windows
  convention: CRLF, no BOM. So opening a Notepad file and saving it does
  not silently change a byte - verified, 13 in and 13 out.

The layout memory (`Layout`: line endings + BOM) lives in the floor, in
`WindowBundle::file_layout`, not in `AppState`: it is a fact about bytes,
not about meaning, and the app has no use for it.

Not UTF-8 is an **error**, not a page of nulls: a UTF-16 file (Notepad's
old default) decodes as `"h\0i\0"`, which is *valid* UTF-8 - a NUL is a
legal code point - so `decode` rejects NULs explicitly. A real encoding
probe (UTF-16 BOMs, the system code page) is the Notepad-grade follow-up.

Deferred, deliberately: the encoding probe, and the COM
`IFileOpenDialog` with its nicer boxes. The unsaved-changes prompt is
done - see the error sub-system below.

---

## Errors

Two jobs, kept apart:

- **Reporting** — "something failed; tell the human." The floor hits the
  error; the app words the message. An error message is user-facing text,
  and user-facing text is the app's, exactly like the menu labels.
- **Policy** — "given that it failed, what next?" Keep the document
  dirty; do not pretend the save happened. The handlers already do this
  by *not running*: `handle_save_done` is only called after a successful
  write.

The shape is the one you'd use for an API's error type in Axum or Actix:
**the failure becomes data at the edge, and a pure function turns data
into the message.**

```
floor: file::read fails  (io::ErrorKind, classified AT THE SOURCE)
  → app::describe(&Incident::OpenFailed { path, kind })     pure, tested
  → Notice { title: "Open", message: "Could not open notes.txt: access is denied.", .. }
  → Effect::Report(notice)  →  execute  →  MessageBoxW
```

- `Incident` is the app's vocabulary for *what went wrong* — no
  `std::io::Error` crosses; `win/file.rs` reduces it to an `ErrorKind`
  where it happens, because by the airlock it would be a
  `windows_core::Error` with the kind lost.
- `describe` is where the words live, so it is where the tests read. The
  same kind words differently for a write: `NotFound` on save means the
  *folder* is gone.
- `Effect::Report(Notice)` rides the effects engine like any other
  effect. `win/message.rs` is one function: the box, icon by severity.
  `Notice` is the type deliberately: a message the app words, as data,
  and [`Severity`](#questions-are-notices-too) says which kind it is.
  An error report, the unsaved-changes question and the About box are
  all three a `Notice` - the name claims nothing about which.

**`MessageBoxW` pumps messages** ([PAIN] #21) — it is the case [PAIN] #3
was written about. The design is safe by construction: the effect is
owned data, the handler's borrow ended before `execute` ran, and
`message.rs` never touches the bundle. A future Yes/No prompt returns its
answer as owned data too — never a callback into the state — which is
exactly how the unsaved-changes prompt landed.

### Questions are `Notice`s too

The unsaved-changes prompt is the error sub-system with one more
severity. A question is still a message the app words, so it is the same
owned `Notice` - `Severity::Question`, with a `Question` shape
(`YesNo`, `YesNoCancel`) so the *buttons* are app data like the wording.
The floor's `ask` returns which button (X and Escape are Cancel); the
app decides what it means. So is the About box, at `Severity::Info`:
`app::about()` returns a `Notice`, shown by the same `show` as any error.
The type used to be called `AppError`, which was true of its first job
and a lie about its second and third; `Notice` is the honest name, and
`Severity` carries the distinction the name used to pretend to make.

The choreography, for New / Open / close alike, is one function in the
airlock (`may_discard`) asking one pure function in the app:

```
discard_verdict(&mut state, Pending::New) -> Proceed | Refused | Ask(question)
   Proceed: nothing stands in the way; the caller just does it
   Refused: a question is ALREADY pending - ignore this request
   Ask:     show the box ("Save changes to X?" / Yes No Cancel), then
            handle_consent(state, SaveAndProceed | DiscardAndProceed | Cancel)
```

Yes means *save first*: the floor runs the same path as File > Save (an
unnamed document gets a Save As dialog), and only goes ahead once the
write succeeded. Backing out of that Save As backs out of the whole
request - the way Windows' own apps behave. The app does not mark the
document clean on a Yes; only `handle_save_done` does, after the disk
says so.

`Pending` lives on the state, not in the floor: the answer is matched
against the app's own memory, and - because the verdict records the
intent *before* the box appears - a second request arriving through the
pumped message loop is refused. That is [PAIN] #27, and it is a test,
not a promise.

---

## The document is on screen

Between the menu and file I/O the app gained a `Doc` - but for three
subsystems the window only ever drew the header strip, so the document
was a data structure without a pixel. Opening a file *looked* right only
because the header shows its name; the text was invisible, and so was a
fetched body. The renderer now has a document area: the text laid out
below the header in its own `IDWriteTextFormat`, clipped to the body so
a long document cannot paint over the header or past the edge.

### The status bar

The window has three regions: the header strip (the app's name), the
body (the document), and a status bar along the bottom. The status bar
is where transient facts live - "fetching...", "2 lines, 577
characters", "dark" - each a pane from `status_text`, a pure function
in `app.rs` with a test. The first pane is the busy state and is simply
absent when idle: a status bar that always says "Ready" is a status bar
nobody reads.

The title and the status bar split the work: the title (`title_text`)
is what the document *is* - its name, whether it is dirty, whether work
is in flight - because that is what the taskbar and Alt+Tab show; the
status bar is what is happening *now*. Both are pure, both are tested,
and the floor only draws them.

### One app, one window: the launch path and single instance

"Open with" in Explorer, a shortcut, a second double-click: each is a
new process with a path on its command line. The convention is that the
SECOND process does not make a window - it finds the first one and hands
it the path. `win/instance.rs` is that handoff, on two Win32 facts:

- **A named mutex** is the "is one already running" probe:
  `CreateMutexW` returns `ERROR_ALREADY_EXISTS` in every process after
  the first. The kernel closes it when the process exits, so a crash
  leaves no stale "running" flag - which is why a lock file is the wrong
  tool here.
- **`WM_COPYDATA`** is THE sanctioned way to send bytes to another
  process's window: Windows copies the buffer across for the duration of
  the call, so - for once in this codebase - the pointer in `lParam` is
  genuinely valid where it lands ([PAIN] #31 is where its struct lives).
  It is a *Send*, not a Post: the sender waits for the receiver to finish
  reading.

The window is found by CLASS name, not title - the title is the document,
the class is the app. And the receiving arm does nothing new: a handed-off
path is an Open with a known path, so it goes through the same
`may_discard` question and the same `open_path` as the menu item.

`main.rs` reads the argument (`args_os().nth(1)`), and `run()` opens it
after the window exists - so a bad path gets the normal error box rather
than a silent exit.

### DPI

The window is per-monitor DPI aware, which is two facts and a message:

1. **Declared before any window exists**: `SetProcessDpiAwarenessContext
   (PER_MONITOR_AWARE_V2)` at the top of `run()` ([PAIN] #29). Without it
   the process is unaware and Windows stretches a 96-DPI bitmap - which
   looks fine until you look closely, and `GetDpi` reports 96 because that
   is all an unaware process may see.
2. **The requested size is in DIPs, and is scaled to pixels at creation**
   (`GetDpiForWindow`), or the aware window is just a small one on a
   scaled monitor.
3. **`WM_DPICHANGED`** when the window moves to a monitor with a different
   scale ([PAIN] #30): the app records the DPI (`handle_dpi_changed`; the
   status bar shows it as a percentage), the renderer drops its target so
   it is rebuilt at the new DPI, and the floor resizes the window to
   Windows' suggestion - which arrives as a pointer in `lParam`.

Everything in between is already in DIPs: the layout, the brushes, the
hit-testing. That is the payoff of D2D's coordinate system - the DPI
work is at the edges, and the middle never learns about pixels.

The lesson is in the where-code-goes table above: **the window shows only
what is in `Frame`.** Every new piece of state needs the last step - a
`Frame` field and a draw call - or it does not exist as far as the user
is concerned.

## Networking: the worker bridge

The README's direction #6, made real. The message loop is single-threaded,
`WndProc` blocks the whole window, and there is no async runtime: anything
with guaranteed latency leaves the thread and posts its result home as a
message. Networking is file I/O where the latency is *guaranteed* rather
than occasional, so it is where the bridge had to be built first.

```
app.rs      Effect::Fetch(url)          the app decides WHAT
   |
airlock     execute(Fetch) -> bridge::spawn(hwnd, move || http::get(&url))
   |
bridge.rs   std::thread ---- the worker runs the job -----------------+
                          (the UI thread keeps pumping messages)     |
   |                                                                   |
   |   PostMessageW(hwnd, WM_APP+1, 0, Box::into_raw(result))  <------+
   v
airlock     MSG_DONE arm -> bridge::take(lparam)   reclaims and frees the box
   |         -> app::handle_fetch_done / handle_fetch_failed   pure
   v
            execute(effect)                                   Repaint or Report
```

The same law, one thread over: **the app decides; the floor acts.** The
fetch has a lifecycle the app owns (`fetching`, `handle_fetch_started` /
`done` / `failed`), the one-at-a-time rule is a tested pure function
(`handle_fetch`), and the floor's whole job is to run a closure somewhere
else and hand the result back as owned data.

Three facts make it work, each a [PAIN]:

- **The result crosses a C boundary as a raw pointer** ([PAIN] #22) - the
  `WM_NCCREATE` parking dance again. The worker boxes the result, posts
  the pointer, and the arm *must* `take` it, even when there is no state
  to deliver to (a message can arrive after `WM_NCDESTROY`). The one
  leak, a failed post to a destroyed window at shutdown, is bounded to
  one box per in-flight job and documented rather than hidden behind a
  handshake.
- **`HWND` is not `Send`** ([PAIN] #26): it is a raw pointer in a
  newtype, so the thread closure cannot capture it. It is carried as the
  `isize` it always was and rebuilt on the worker.
- **WinHTTP is a handle chain with an asymmetric crate surface**
  ([PAIN] #23) - `AutoHttp` closes every link; the body arrives in
  chunks ([PAIN] #24); the status code is a wide string ([PAIN] #25).

The bridge is deliberately generic: a job is any `FnOnce() ->
Result<String> + Send + 'static`. File I/O can adopt it when a large file
makes the blocking read stop being fine; the fetch is just its first
customer.

`cargo test` runs none of this: a test that depends on example.com is a
flaky test. The network path is a hand-run smoke test instead:

```
cargo test --test smoke -- --ignored --nocapture
```

### Two kinds of test

The e2e harness looks at *pixels* where it must: the capture self-test
prints the window with `PrintWindow(PW_RENDERFULLCONTENT)` - not a screen
capture, which once caught the terminal sitting on top of the app - crops to
the client area, and measures the marker's bounding box against the click.
Sampling a single pixel would have been right for the wrong reason: at
125% the 60-DIP bug shifts by 75 px and the window frame is ~72 px tall.
The screen capture is kept beside it as rule 12's cross-check, for the
day `PrintWindow` lies - and the day came: it is how [PAIN] #52 was
confirmed to be the app and not the harness.

`cargo test` is the windowless layer: every rule in `app.rs`, the URL
splitter, the DWrite layout geometry - fast, deterministic, no desktop.
It is why the sub-systems land without the app breaking, and it has a
blind spot: two bugs escaped it in one week (a document that was never
drawn; a Cancel that discarded, because a match guard's `false` fell
through to the next arm - [PAIN] #28). Both were only visible on the
real window.

So there is a second layer, `tests/e2e.rs` - fourteen scenarios that drive
the actual window: launch it, post menu commands *by the id the app's own
`MENUS` gives them*, find and answer dialogs, save files and read the
bytes back, and assert what the user would see - the window *title* (the
app publishes document / dirty / busy there, `app::title_text`), dialog
boxes by title and by the buttons they actually carry, the menu read
back row by row against `app::MENUS`, the palette and the chrome
attribute on a theme flip, the status strip's colour, and the canvas -
the marker placed under a press, dragged out of the client area and back,
released, cleared by `Delete`; and the wheel's position arriving in
client coordinates at a window that is not at the origin. Every wait is
for a condition; the only sleeps are the
ones whose claim is about time (idle CPU, and negatives that say why).
`tests/support/` is the plumbing - one `App` per scenario, killed on
drop - and `E2E_REPEAT=N` runs each scenario N times for a timing claim.

```
cargo build --release && cargo test --test e2e -- --ignored --nocapture
```

It drives the release build (`target/release/`, which is what ships, and
what the gate builds), so build that first. It needs an unlocked desktop
- a locked one composites nothing, and every pixel check reads black -
so it is `#[ignore]`d and not part of `cargo test`, which is exactly why
it is a separate command and not an afterthought. Three scenarios depend
on example.com (the marker is view state, not document state - no key or
click dirties the document, so a fetch is the only way to reach "unsaved");
the harness splits "never started" from
"never finished" so a dead network reads as itself.

### The gate, and the hook that runs it

`tools/gate.ps1` is the five checks every release commit records, as one
command: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo
test`, `cargo build --release`, then the e2e harness. Nothing leaves
the machine until it passes: `.githooks/pre-push` runs it on every push
and refuses the push when it fails. `git push --no-verify` is git's own
override, for the day the desktop is in a state the harness cannot
drive; the script says so when it refuses, so the escape stays visible.

The hook is a three-line shim; the script is the gate. Run it by hand
before a commit if you like (`-SkipE2E` for steps 1-4). Both paths are
the same file, so there is no "what did the hook do" question.

The gate is one step of the loop a change goes around - do it, gate
it, see it, polish it, release it - and [`AGENTS.md`](AGENTS.md) is
where that order lives, with the rules a change is most likely to trip
over.

Enable it once per clone - git does not version hook configuration:

```
git config core.hooksPath .githooks
```

---

## Layout

```
src/
├── bin/main.rs    the entry point, nothing else
├── app.rs         what the program is; unsafe is forbidden here
├── lib.rs         the module map
└── win/           the floor: the only directory that names Win32
    ├── mod.rs       register the class, create the window, message loop
    ├── airlock.rs   WndProc, and where effects become Win32 calls
    ├── bridge.rs    the worker bridge: a thread, and its result posted back
    ├── dialog.rs    the Open / Save file dialogs
    ├── file.rs      the only code that touches the disk
    ├── http.rs      a blocking GET over WinHTTP, for the worker
    ├── instance.rs  one app, one window: the named mutex and the handoff
    ├── menu.rs      the File menu, built from the app's data
    ├── message.rs   the message box: shows a Notice the app worded
    ├── paint.rs     the WM_PAINT contract: frame, layout, draw
    ├── theme.rs     the theme probes: registry + SPI, as plain data
    └── d2d.rs       the rendering floor: Direct2D + DirectWrite
```

**Win32 is the floor. All contact with it is `unsafe`; everything above it is
safe Rust.** Three layers:

| Layer | Where | Rule |
|---|---|---|
| Windowing floor | `src/win/` | Raw Win32. Each `unsafe` block has a one-line `SAFETY:` note. |
| Rendering floor | `src/win/d2d.rs` | Direct2D/DirectWrite. Declared: the lowest this repo goes to put pixels on screen. |
| App | `src/app.rs` | `#![forbid(unsafe_code)]`. Plain Rust, unit-tested with no window. |

Below the rendering floor sits D3D and DirectComposition; above it sit the
framework crates. Both are deliberately out of scope — it takes a [PAIN] to
visit either.

Two rules connect them:

- **The app decides; the floor acts.** Handlers return `Effects` - a list
  of descriptions (`Repaint`, `Fetch`, `Capture`), in the order the app
  wants them done, possibly empty. The airlock's `execute` is the only
  place an effect becomes a Win32 call, and it is one call per effect:
  a handler that does not say `Repaint` is not repainted.
- **Owned data crosses every boundary.** Each `WndProc` arm copies what it
  needs out of the state (the paint arm builds a `Frame`) and ends the borrow
  before anything that could re-enter runs. No reference into the state is
  alive across a call, which is the reentrancy hazard reduced to a shape the
  borrow checker can see.

Read in this order: `bin/main.rs`, `app.rs`, `win/mod.rs`, `win/airlock.rs`,
`win/paint.rs`, `win/d2d.rs`.

## Where new code goes

| Adding | Goes in |
|---|---|
| State, or a rule about behaviour | `app.rs`, with a test |
| A response to a window message | an arm in `airlock.rs`'s `dispatch`, the body in an `on_*` helper beside the others; the helper decodes the message and calls a pure handler in `app.rs`, never the reverse |
| Something drawn | a field on `Frame` in `d2d.rs` (copied out of the state in `Frame::new`), drawn in `draw` - inside the body's clip pair if it is canvas content, outside if it is chrome |
| Placing the marker from code, not a press | `handle_click(&mut state, point)` - the placement half of a press, public so a command (centre-on-selection, jump-to), a test or a non-mouse gesture can call it. It counts, remembers and asks for the repaint; it does NOT take capture, so a caller that wants a drag after it says `Capture(true)` itself |
| Pointer, wheel or key input | a `PointerEvent` / `KeyEvent` in `app.rs` and an arm in `handle_pointer` / `handle_key` (no wildcard: a new input is a compile error until it is placed). The floor's half is `on_pointer` / `on_wheel` / `on_key` in `airlock.rs`, which only decode - coordinates to `Point` in DIPs, a VK to a `Key` - and a `key` in the e2e harness that proves it on the window |
| A drag | `Capture(true)` in the press's `Effects`, `Capture(false)` on release, `Escape` and `CaptureLost` - the app asks, the floor's `SetCapture` / `ReleaseCapture` obey. The capture claim cannot be made by a posted message (`PostMessage` bypasses capture); it is a unit test plus a try-by-hand |
| A file dialog's filters | one `FileFilter` in `app.rs`'s `FILE_FILTERS`; `dialog.rs`'s `encode_filters` turns the list into the double-NUL the API wants. Never a string literal in `win/` |
| Text you must query (caret, selection, scroll) | a query on the retained `IDWriteTextLayout` in `d2d.rs` |
| A color | `app.rs` palettes and `theme_for`; never a literal in `d2d.rs` |
| A menu item | one line in `app.rs`'s `MENUS`, one arm in `handle_command`; the floor builds the rest |
| A whole menu | one more `Menu` in `MENUS`; ids keep counting across it, so nothing else moves |
| A file on the command line, a second launch | `main.rs` reads the argument; `win/instance.rs` decides first-or-second and hands off; the first opens it through the same path as File > Open |
| App identity / version | `APP_NAME` and `about()` in `app.rs`, both `env!`-read from `Cargo.toml` at compile time |
| The app's icon | two SVGs in `assets/` (one for 16-32px, one for 48+), then `tools/render-icon.sh`; `win/icon.rs` loads the result and nothing else touches it. The one that ships is a **placeholder** - a dashed frame and a pencil - so the first thing a copied app wants is its own drawing |
| A shortcut | the `shortcut` field on the same `MenuItem` - it becomes both the menu hint and the accelerator |
| A response to a system setting | an arm in `airlock.rs`'s `WM_SETTINGCHANGE`, a rule in `handle_settings_changed` |
| A file operation | the bytes in `win/file.rs`; the meaning in `app.rs` (`handle_load` / `handle_save_done`) |
| An error message | an `Incident` variant (what went wrong, as data) and a `describe` arm in `app.rs` — never a string in `win/` |
| Anything slow | `Effect::Fetch`-style: the app decides, `bridge::spawn` runs it off-thread, the result arrives as a message, a pure handler decides what it means |
| A new kind of background work | a job for `bridge::spawn` (a closure returning `Result<String>`); the bridge neither knows nor cares what it does |
| Anything the user should see | a field on `Frame` (copied out of the state) and a draw call in `win/d2d.rs`. The window shows *only* what is in `Frame` - a handler that sets state but never reaches `Frame` is invisible, however correct it looks |
| Transient state ("fetching", a size, a mode) | a pane from `status_text` in `app.rs` - the status bar at the bottom of the window. The title is for the document (`title_text`); the status bar is for now |

---

## Pain points

Each `[PAIN]` marker in the source sits at the line it describes.

| # | Pain | Where | Status |
|---|---|---|---|
| 1 | A missing crate feature gives an "unresolved import" that does not name it | `win/mod.rs` | documented: use the [feature search](#reference) |
| 2 | `WndProc` has no `self`; state is smuggled through `GWLP_USERDATA` | `win/airlock.rs` | implemented |
| 3 | `WndProc` re-enters itself; a held `&mut` becomes undefined behavior | `win/airlock.rs` | **fixed by rule** (owned data) |
| 4 | Raw-pointer choreography: park, recover, free, by hand | `win/airlock.rs` | implemented, each dereference justified |
| 5 | `COLORREF` is BGR byte order, not RGB | — | **retired with GDI**; D2D colors are RGBA floats, still undocumented in the type (see `d2d.rs`) |
| 6 | UTF-16 everywhere; `w!` covers literals only | `win/d2d.rs` | documented (`CreateTextLayout` takes `&[u16]`) |
| 7 | GDI objects leak unless `DeleteObject` is called | — | **retired with GDI**; COM references own D2D/DWrite objects, and brushes are created once, not per paint |
| 8 | `GetModuleHandleW(None)` is "my own exe" | `win/mod.rs` | documented |
| 9 | Resource IDs masquerade as strings (`IDC_ARROW`) | `win/mod.rs` | documented |
| 10 | Message loop, `WM_QUIT`, `PostQuitMessage`: nothing checks they agree | `win/mod.rs` | documented |
| 11 | `GetMessageW` returns **-1 on error**, not just 0 on quit | `win/mod.rs` | **fixed** (`<= 0`) |
| 12 | D2D's `BeginDraw`/`EndDraw` do not validate the update region; GDI's `BeginPaint`/`EndPaint` did it for you | `win/d2d.rs` | **fixed** (`ValidateRect` after the frame, before `EndDraw`) |
| 13 | D2D names `DrawText`, GDI named `DrawTextW`; module membership moves between crate versions | `win/d2d.rs` | documented: check the generated source, not memory |
| 14 | The light/dark choice lives in the registry (`AppsUseLightTheme`), not in any exported Win32 call; the WinRT alternative needs a COM apartment | `win/theme.rs` | documented (`RegGetValueW` + `RRF_RT_REG_DWORD`) |
| 15 | `WM_SETTINGCHANGE`'s lParam masquerades as a pointer to UTF-16 naming the setting (`"ImmersiveColorSet"`) | `win/airlock.rs` | **handled** (bounded decode; `None` = not ours) |
| 16 | Ctrl combinations never arrive as `WM_CHAR`; only an accelerator table makes Ctrl+S mean "save" and not "type s" | `win/menu.rs`, `win/mod.rs` | **fixed** (`TranslateAcceleratorW` before `TranslateMessage`) |
| 17 | `AppendMenuW`'s first argument is *which list*; the flags say *what kind of item* | `win/menu.rs` | documented; the floor only translates `MENUS` |
| 18 | With `MF_POPUP`, the popup's `HMENU` rides in the `usize` slot and the last argument is the label — the signature says otherwise | `win/menu.rs` | **handled** (commented at the call) |
| 19 | The common dialog's filter is ONE string with embedded nulls and a *double* null terminator; `lStructSize` must be exact or it fails silently | `win/dialog.rs` | **handled** (buffer built by hand; size from `size_of`) |
| 20 | The file dialog is modal and pumps messages, so `WndProc` re-enters while it is up | `win/dialog.rs`, `win/airlock.rs` | **fixed by rule** (owned snapshot before the dialog; no borrow live across it) |
| 21 | `MessageBoxW` is *the* message pump: `WndProc` re-enters while the box is up | `win/message.rs` | **fixed by construction** (`Effect::Report` carries an owned `Notice`; no borrow live in `execute`) |
| 22 | Ownership crosses a C boundary as a raw pointer in an `LPARAM`: a boxed result posted from a worker, reclaimed by the arm | `win/bridge.rs` | **fixed by rule** (`take` frees the box even when the result is refused; a late arrival after `WM_NCDESTROY` is safe, a failed post at shutdown leaks one box - bounded, and said out loud) |
| 23 | WinHTTP's handle chain is asymmetric in the crate: `Open`/`Connect`/`OpenRequest` return a raw pointer, null on failure; `Send`/`Receive`/`Read`/`Close` return `Result` | `win/http.rs` | **fixed** (`AutoHttp` RAII closes every link; `checked` turns null into an `Err`) |
| 24 | The body arrives in chunks: `QueryDataAvailable` then `ReadData`, until zero. Read once and the body is silently truncated | `win/http.rs` | **fixed** (the loop) |
| 25 | The status code comes back from `WinHttpQueryHeaders` as a WIDE STRING in bytes - and the crate ships only the string flag, not `_NUMBER`. A `u32` buffer is `ERROR_INSUFFICIENT_BUFFER` | `win/http.rs` | **fixed** (size query, fill, parse - found by the hand-run smoke test) |
| 26 | `HWND` is a raw pointer in a newtype, so it is not `Send`: a thread closure cannot capture it | `win/bridge.rs` | **fixed** (carried as the `isize` it is, rebuilt on the worker) |
| 27 | A message box is modal, but it is not *blocking* for the window: it pumps messages, so the menu works while the "save changes?" box is up. A second New/Open/close arriving then would show a second box, and two answers land on one document | `app.rs`, `win/airlock.rs` | **fixed by rule** (`discard_verdict` refuses any request while one is pending - the FIRST question wins; `pending` is app state, so the rule is a windowless test) |
| 28 | A Rust match GUARD that returns false falls through to the next arm. `Some(Command::New) if may_discard(..)` meant "if the user cancels, treat it as not-New" - and the next arm ran New anyway, discarding the document on every Cancel | `win/airlock.rs` | **fixed** (an explicit `if` inside the arm). Shipped in 0.8.1, caught by the smoke harness the next day - the hand-run screenshot was taken before the repaint |
| 29 | Nothing declares DPI awareness, so the process is DPI-unaware: Windows bitmap-stretches the window on a scaled monitor (blurry), and `GetDpi` reports 96 because that is all an unaware process may see. Every screenshot looked fine on a 125% session and was a stretched 96-DPI bitmap | `win/mod.rs` | **fixed** (`SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` before any window; the other half is scaling the requested DIP size to pixels at creation, or the aware window is just a small one) |
| 30 | `WM_DPICHANGED`: `wParam`'s HIWORD is the new DPI and `lParam` is a POINTER to a RECT - Windows' suggested size at the new scale. Ignoring it leaves the window the wrong size for its content; a null pointer (a message posted from outside the process) must not be dereferenced | `win/airlock.rs` | **fixed** (resizes to the suggestion; the renderer drops its target so it is rebuilt at the new DPI - the device-loss recovery, for the same reason) |
| 31 | `WM_COPYDATA` lives in `UI::WindowsAndMessaging`, but its `COPYDATASTRUCT` lives in `System::DataExchange` - its own Cargo feature. And `CreateMutexW` is gated on `Win32_Security` *as well as* `Win32_System_Threading`, because its first parameter is a `SECURITY_ATTRIBUTES` pointer - even when you pass `None`. A function's feature gate covers every type in its signature | `win/instance.rs` | **documented**; the compiler finds both, memory finds neither |
| 32 | A `Copy` pointer to state parked in a window, held in a local across a modal call. The MessageBox pumps; the user closes the window under it; `WM_NCDESTROY` frees the state and nulls the slot; the outer frame's *copy* is still non-null, so its null check passes and the next use is a use-after-free | `win/airlock.rs` | **fixed**: `BundlePtr` is not `Copy`, every access is a fresh `bundle(hwnd)` at the point of use, and nothing passes one across a call that pumps. Found by audit (#1) |
| 33 | A `SAFETY:` comment asserting "the bundle is parked" beside a raw `&*bundle.0` - four times - with nothing enforcing it. A message arriving before `WM_NCCREATE` or after `WM_NCDESTROY` would have made each one undefined behaviour | `win/airlock.rs` | **fixed**: the raw pointer is private to `BundlePtr`; every access goes through a checked `with_bundle`/`with`/`read`, so the null check cannot be skipped. `clippy::undocumented_unsafe_blocks` is now `deny`. Found by audit (#2) |
| 34 | `WM_COPYDATA` is deliverable by **any process on the desktop**, and every field is the sender's word: the struct pointer, `dwData`, `cbData`, `lpData`. Windows marshals the payload, so the pointer is *readable* for the call - but `from_raw_parts` on a null `lpData` is undefined behaviour even at length 0, a `cbData` of 2 GB is a 2 GB read, and a `dwData` nobody checks means any sender's bytes are your path. The sender had `dwData: 0 // our one and only message type` and the receiver never looked | `win/airlock.rs` | **fixed**: `copydata_path` checks in order - lParam non-null, `dwData` == our tag, `0 < cbData <= 32 KiB`, `lpData` non-null - before the slice; the bytes half is a pure, tested decoder. Verified with hostile messages from outside the process. Found by audit (#3) |
| 35 | `draw()` documented "nothing from here to EndDraw may return early" and then had two `?` between `BeginDraw` and `EndDraw` - one of them `CreateSolidColorBrush` *inside* a `PushAxisAlignedClip`/`Pop` pair. A failed brush creation would skip `ValidateRect` (infinite `WM_PAINT`, [PAIN] #12 again) AND leave D2D's clip stack unbalanced. Plus a brush allocated per frame, against the module's own rule | `win/d2d.rs` | **fixed** structurally: every fallible call - `GetMetrics` for the status panes included - runs *before* `BeginDraw` into owned data; the document's brush is a long-lived `Target` member recolored per frame. The draw section is now a straight line with nothing left to `?`. Found by audit (#4) |
| 36 | `WM_LBUTTONDOWN`'s coordinates are **client** coordinates - origin at the client area's top-left, which is exactly D2D's origin - and the marker added `HEADER_HEIGHT` to y as if they were window-relative. Every click drew its marker 60 DIPs below the click. Lived since the D2D swap; invisible to every title-based test | `win/d2d.rs` | **fixed**: the term is gone. The smoke harness now scans a column for the marker and asserts its centre is the click - verified by restoring the bug and watching the harness fail (centre at y=224.5 for a click at y=150). Found by audit (#9) |
| 37 | The no-bundle `WM_PAINT` fallback called `InvalidateRect` where its own comment (and [PAIN] #12) said `ValidateRect` - the exact opposite. A `WM_PAINT` on that path would have stormed at 90/s. **Latent**: the branch only runs before `WM_NCCREATE` parks the bundle or after `WM_NCDESTROY` frees it, and no paint arrives in either window today - so it was a loaded trap on an unreached path, from the D2D swap until the audit. The harness's idle-CPU check (2 s of an idle window under 60 ms) would catch any storm that *does* get reached | `win/airlock.rs` | **fixed**. Also made honest: the `Err` path in `wndproc` used to `InvalidateRect` before `DefWindowProcW`, which then validated it away - a re-request that did nothing; the comment now says so. Found by audit (#5) |
| 38 | The `WM_SETTINGCHANGE` arm read the app's chrome policy and did `if dark == Some(true) { set_dark_mode(hwnd, true) }`. The `false` case was never sent: dark chrome was turned on and never off, so a dark → light flip repainted the client and left the title bar dark. The mechanism (`set_dark_mode(bool`) was fine; the caller only ever passed `true` | `win/airlock.rs` | **fixed**: both values are sent. Not driveable from outside - a cross-process `WM_SETTINGCHANGE` cannot carry the `"ImmersiveColorSet"` pointer, only the system's own broadcast can - so the flip itself is a try-by-hand (Settings → Colors). Found by audit (#6) |
| 39 | `dpi()` returned `(96, 96)` while there was no render target - and there is none for the **first** `layout()`, because `layout` runs *before* `draw` creates the target. On a 125% display the first frame was laid out as if the window were 982 DIPs wide (it is 785.6) with 96-DPI text, then overwritten within milliseconds by the second paint. A one-frame flicker on every scaled monitor, invisible to any screenshot taken after the second paint | `win/d2d.rs` | **fixed**: with no target, `dpi()` asks the window (`GetDpiForWindow`), and 0 - what that returns for a null hwnd, *not* 96 - falls back to 96 rather than dividing by zero. Verified by instrumenting the single first layout: `w=785.6` at 120 with the fix, `w=982` at 96 without. Found by audit (#8) |
| 40 | `file_layout` (the remembered line endings and BOM) was set when a file was opened and **nowhere else**. New or Fetch left the previous file's layout in force - so "open a BOM file, New, Save As" wrote the new file with a BOM it never had. **Measured**: an empty new document saved as 3 bytes - a BOM and nothing else. Nothing showed it until the bytes were compared | `win/airlock.rs` | **fixed**: one door, `install_document`, through which text becomes the document - open, New and fetch-done all use it, and the caller states the layout (`Layout::NEW` for anything that did not come from a file). In the smoke harness. Found by audit (#10) |
| 41 | `save_file` in the floor poked `s.doc.path = Some(path)` directly into `AppState` before calling the app's handler. Every other mutation went through an app function; this one didn't, and the rule was only a convention | `src/app.rs` | **fixed**: `handle_save_done(s, path)` - the app remembers the path, the floor hands it over. The rule is now true by inspection: no `s.doc.` assignment outside `app.rs`. Found by audit (#13, part 3) |
| 42 | `http::get` failed as a `windows::core::Error` built from a message string, and the airlock put `e.to_string()` into the dialog - and that `Display` **appends the HRESULT**: "Could not fetch …: connection failed (0x80004005)." The floor's plumbing, showing through the app's words. And `MSG_DONE` hard-coded `EXAMPLE_URL` for the failure message, so a second kind of fetch would have been reported under the wrong name | `win/http.rs`, `win/bridge.rs`, `win/airlock.rs` | **fixed**: a typed `HttpError` (`BadUrl`, `WinHttp`, `Os(code)`, `Status`, `BadStatus`, `NotUtf8`) whose `Display` is the sentence - the OS supplies its own words for a Win32 code when it has them (`FormatMessageW`), the number otherwise; and the worker's `Outcome` carries the URL back **with** the answer. Verified on the real window: a fetch to an unresolvable host shows "…the connection failed (error 12007)." and no HRESULT. Found by audit (#13) |
| 43 | The status bar said "high contrast" only if `theme == HIGH_CONTRAST` - the last-resort **constant**. With the user's own system colours in force (which is the whole point of real High Contrast), the palette is never that constant, so the bar said "dark" or "light" while the screen was in High Contrast. The label was derived from colours instead of from the fact the app was told | `src/app.rs` | **fixed**: `AppState.high_contrast` records the fact when the settings are read, and the label reads it. A test with a non-constant system palette pins it. Found by audit (#11) |
| 44 | Six small things in startup and single-instance, all "true by accident". `handoff` returned a bool for a fallback that `run` discarded - a second launch that found no window exited silently with the user's file unopened. `Claim::First` carried a bare `HANDLE` with `#[allow(dead_code)]`, so "held for the process's life" held because nothing dropped it on purpose; `Claim::Second` leaked its handle. `RegisterClassExW`'s result was unchecked. `Box::into_raw(bundle)` leaked if `CreateWindowExW` failed before `WM_NCCREATE`. The class name was spelled in two files. And two more raw bundle derefs in `mod.rs` | `win/mod.rs`, `win/instance.rs` | **fixed**: `handoff` falls through to running as the app; a `MutexGuard` closes on drop (and does not close the null fallback); `RegisterClassExW` is checked (`Error::from_thread`); the bundle is taken back on creation failure; `instance::CLASS` is the one spelling; the derefs go through the checked door. Found by audit (#14) |
| 45 | WinHTTP's defaults are a minute to resolve and, in practice, **never** on receive - a server that accepts the connection and then says nothing hung the worker forever, and the status bar said "fetching..." forever. And the read loop had no cap: a hostile or mistaken URL was an unbounded allocation on the worker | `win/http.rs` | **fixed**: `WinHttpSetTimeouts` at 10 s per phase; an 8 MB body cap with a `TooLarge` variant in the user's words. Verified: a fetch to a black-hole address fails in 12 s instead of hanging. Found by audit (#14) |
| 46 | The smoke harness made two assumptions about the DESKTOP, and the desktop did not hold them. `FileBox-Cancel` (rusty-notepad) posted Cancel and returned without waiting for the common dialog to close, so the next `WM_CLOSE` queued behind a still-modal Save As and four checks failed three steps later. And the theme check measured the title bar's *luma* from a pixel, assuming a title bar is white or black - with "show accent colour on title bars" on, the frame is the accent, and a dark accent read as "dark" in both modes. Both passed on the machine they were written on, at the settings it had | `tools/smoke.ps1` | **fixed by rule**: a harness check asserts what the app *controls*, read back from the API it controls it through (`DwmGetWindowAttribute`, not a pixel), and every "do X, then Y" waits for X to have happened (`Wait-Gone`). A check that encodes a desktop setting it never reads tests the desktop. Both found by the gate's first run, in rusty-notepad |
| 47 | `LoadImageW`'s `name` is a `PCWSTR`, but a resource made from an integer ID is `MAKEINTRESOURCE(i)` - the integer **as the pointer's value**, not a string at that address. There is no helper in the `windows` crate, and nothing stops a `PCWSTR::from_raw("1")`, which compiles and finds nothing | `win/icon.rs` (notepad) | **fixed**: `PCWSTR(id as usize as *const u16)` is the idiom, written once in `icon::load`, with the comment at the line. The smoke check reads the class icons back through `GetClassLongPtrW` and would catch a miss |
| 48 | `WM_GETICON` reports only **window**-level icons (`WM_SETICON`) and returns 0 for a class icon - by design. A check that asks the window "do you have an icon?" gets a truthful `no` for every app that sets `hIcon` on the class, which is every app | `tools/smoke.ps1` (notepad) | **fixed**: the check reads `GCLP_HICON` / `GCLP_HICONSM` from the class instead. Documented in `icon.rs`'s header so the next test does not rediscover it |
| 49 | SVG: a **gradient stroke on a zero-height `<line>`** is degenerate and paints nothing - Chrome and Inkscape agree, and neither warns. The icon's writing lines vanished twice before the cause was found | `assets/icon.svg` (notepad) | **fixed**: the lines are `<rect>`s with a height, which a gradient can cross. Noted where the next drawing will be edited |
| 50 | `embed-resource` resolves `.rc` paths **relative to the `.rc` file's directory**, not the crate root, so `"assets/icon.ico"` from a `res/app.rc` is `res/assets/icon.ico` - and `rc.exe` fails with `Cannot open filename` that names neither directory | `res/app.rc`, `build.rs` (notepad) | **fixed**: `"../assets/icon.ico"`, and the `.rc`'s comment says which directory is meant |
| 51 | `Process.MainWindowHandle` is non-zero the moment `CreateWindowExW` returns - **before** the first `WM_SIZE` and the first paint. A harness that returns from "wait for the window" on that, then sleeps a fixed 700 ms and captures, is racing the window's own sizing: the crop came back 782x453 one second and 982x553 the next, and a pixel check at "client height - 8" read paper where the status strip would be. Passed 1 run in 3 on one OS build, 3 in 3 the day before - the sleep was enough yesterday and a race today | `tools/smoke.ps1`, when it was the harness | **fixed**: `Wait-Ready` polled `GetClientRect` until it was non-empty and unchanged across two reads, and `Start-App` returned only then. Red-first: with the call stubbed out, the original failure reproduces (1 in 3); with it, 3 in 3 green, both repos. Found by the gate, on a refactor that changed nothing the harness could see. The Rust harness keeps the second half as `App::wait_ready` (`tests/support/app.rs`) - and measured, honestly, that this harness never runs the race: its first wait requires a visible, TITLED window, which is already past the first `WM_SIZE` |
| 52 | A Direct2D `FillRectangle` whose right edge is `f32::MAX` is **culled whole** on some drivers - not clipped to the window, drawn NOTHING. Five rects here used it for "as wide as the window": the header strip, the body, the document background, the status strip and its rule. The window rendered paper, text and the click marker, and nothing else - and no test looked at those strips for two releases (`smoke.ps1` checked paper and marker; the capture self-test, the same). The e2e `status_bar` scenario found it on its first run: zero chrome-coloured pixels in any row, confirmed by the screen capture as well as `PrintWindow`. The fix is what the rect MEANT: `right: frame_width` | `win/d2d.rs` (one comment, five rects) | **fixed**: all five rects end at `frame_width`. Red-first by the hypothesis test itself: one rect changed, the header rendered (`982/982` chrome pixels per row) while the other four stayed invisible; all five changed, 11/11 scenarios green |
| 53 | `PrintWindow` lives in `windows::Win32::Storage::Xps` in the `windows` crate. A user32 call *about windows*, filed by the SDK's header grouping (`printwindow.h` ships with XPS) rather than by what it does - and the feature flag is `Win32_Storage_Xps`, so a harness that only asks for `UI` never finds it | `Cargo.toml`, `tests/support/win.rs` (the harness port) | **documented at the use**: the import says why it is where it is, so the next reader does not go looking under `UI::WindowsAndMessaging` |
| 54 | The file-name Edit of an open file dialog has id `0x480` ("edt1") per the docs, and that is what the old-style dialog uses - but the Explorer-style dialog Windows has shown since 7 gives it `0x3E9` (1001), the ComboBox's inner Edit. A harness that sets the file name by the documented id silently types into nothing, and the "Save" presses OK on an empty name | `tests/support/win.rs` (the harness port) | **fixed by enumeration**: `file_name_edit` walks the dialog's children for the Edit (`id=0x03e9 class=Edit, first in the walk`); `dump_children` is kept as the debugging aid that found it, for the day another id is wrong |
| 55 | `WM_MOUSEWHEEL`'s LPARAM is the pointer's **screen** position - every other mouse message's is client. The delta is the signed `i16` in WPARAM's high word, not the low. A handler that treats it like `WM_MOUSEMOVE` scrolls as if the pointer were somewhere else entirely, and on a window at the origin it is *correct by accident*, so the bug ships and is found on the first multi-monitor move | `win/airlock.rs` (`on_wheel`) | **fixed**: `ScreenToClient` before `px_to_dip`, at the line. Owned by the e2e `wheel_position_is_client` scenario, which posts a wheel at a window **not** at the origin (precondition asserted) and reads where the marker landed; the M2 harness had no wheel scenario at all, and removing the call left 12/12 green |
| 56 | Direct2D **centres a stroke on the rectangle's edge**: half inside, half outside. A `DrawRectangle` on the same rect as the fill it outlines eats 0.75 DIP of fill on every side - the capture self-test read the marker 2 px small at 125% - and a stroke inset by the full width inside eats the whole width. The stroke is also drawn with its own width, so "1.5 DIP outline, inside" needs a rect grown by half the stroke, not moved | `win/d2d.rs` (the marker) | **fixed**: the outline's rect is the fill grown by the stroke's full width, so its inner edge lands on the fill's edge and the gold never shrinks. Seen at 400% on a saved capture: gold square, ink rim, nothing else |

`wparam` and `lparam` deserve a note of their own. They are two integers
whose layout differs per message: mouse coordinates are *signed* 16-bit
halves, a resize reports *unsigned* halves, and a keystroke puts the key in
one and flags in the other. Every handler decodes its own.

## Traps

Found the hard way in projects built on this starter. All are fixed here.

- **A console window beside the app.** Rust links every binary as a console
  program unless told otherwise. Fixed by
  `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` in
  `bin/main.rs`; debug builds keep the console so errors still print.
- **The window closes and the process hangs.** Only the app posts `WM_QUIT`.
  `DefWindowProcW` never does, so `WM_DESTROY` must call `PostQuitMessage`.
- **Use after free during teardown.** `WM_DESTROY` is not the last message;
  `WM_NCDESTROY` is, and messages can arrive in between. The state is freed
  there and the slot set to null.
- **Endless repaint.** An early return between `BeginPaint` and `EndPaint`
  skips `EndPaint`, which validates the dirty region, so `WM_PAINT` repeats
  forever. Everything that can fail runs before `BeginPaint`.
- **The endless repaint, D2D edition.** Swapping GDI for Direct2D brings the
  trap back silently: `BeginDraw`/`EndDraw` do **not** validate the update
  region — only GDI's `BeginPaint`/`EndPaint` did, as a side effect. The app
  painted correctly and then repainted about ninety times a second, forever;
  dialogs starved and the close button felt dead. Fixed with an explicit
  `ValidateRect` after the frame ([PAIN] #12). An HWND app is never "pure
  D2D": the windowing floor's contracts still bind you.
- **The catch-all that looked like a constant.** A `WM_…` name used in a
  `match` arm but never imported becomes a *binding*: the arm matches every
  message and swallows the rest. Rust only warns "unreachable pattern".
  Never silence that warning.

---

## Directions

What a 1.0 does NOT have, and where it goes next. Two honest splits:
what an **app** built on this needs (and the starter deliberately leaves
to the app), and what the **starter itself** is missing.

### Deliberately not here: the editor

The document is read-only on screen. A caret, selection, keyboard input,
scrolling, undo, clipboard, the Edit menu, IME - every one of them exists
to move a cursor through text, and a boilerplate that is not an editor
has no use for any of it. The keystroke path is already there (`WM_CHAR`
is decoded, surrogate pairs included, and arrives as a `char` in
`handle_char`, which does nothing with it yet); what is not here is what
an editor does with it. The hook is in place: the retained
`IDWriteTextLayout` (`win/d2d.rs`) answers the three questions an editor
asks (`HitTestPoint`, `HitTestTextPosition`, `HitTestTextRange`, `GetMetrics`).
[`rusty-notepad`](https://github.com/crustyrustacean/rusty-notepad) is the
worked example, in this layout, grown from this hook.

(One thing that looks like editing but is not: a **text box** for a URL
or a search string is a standard control, not the editor subsystem.)

### The starter is still missing

1. **An encoding probe.** UTF-16 and the system code page read as errors
   today, honestly. Sniffing the UTF-16 BOMs is a small follow-up; the
   code page is a bigger one.
2. **`WM_DPICHANGED` on a real monitor move.** The arm is written and the
   DPI awareness is verified (`GetDpiForWindow` = 120 on a 125% session);
   the resize-to-suggestion path could not be driven from outside the
   process, because its `lParam` is a pointer. One to try by hand with two
   differently-scaled monitors.
3. **The COM `IFileOpenDialog`**, with its nicer boxes and places bar.
4. **`UISettings::GetColorValue`** for the accent palette, and a menu
   toggle to override "follow system". Both need a COM apartment.
5. **A real retry policy** for the network path. `Incident` makes it
   possible; nothing needs it yet.

### Where the renderer goes next


This starter renders with **Direct2D** (pixels) and **DirectWrite** (text):
GPU-accelerated, DPI-aware, real font shaping, and *layout you can query* —
which character is under this pixel, where does character N sit. That query
surface is what an editor's caret and selection are built on.

It uses the simple target: `ID2D1HwndRenderTarget`, which draws and presents
straight to the window. Two rungs further down sit `ID2D1DeviceContext` on a
DXGI swapchain (partial presents, DirectComposition), and beyond that the
glyph-atlas approach — DirectWrite shapes, a D3D pipeline composites, which
is how Windows Terminal renders. Same DirectWrite at every rung; it is the
font system of Windows, and even Chromium takes its font data from it. You
replace the paintbrush long before you replace the ruler, and only a [PAIN]
justifies descending.

| | This repo (`ID2D1HwndRenderTarget`) | Device context + swapchain |
|---|---|---|
| Presentation | `EndDraw` blits the frame | DXGI swapchain, partial presents |
| Damage tracking | whole-window `InvalidateRect` | redraw only what changed |
| Complexity | one object, one lifetime rule | swapchain buffers, composition |

The windowing model does not change: messages, `WM_PAINT`, update regions
are the same. An HWND app is never "pure D2D"; it straddles both.
[`rusty-notepad`](https://github.com/crustyrustacean/rusty-notepad) is the
worked example, in this same layout, with the caret and selection grown from
this repo's retained layout.

### If you would rather not write the floor yourself

Closest first:

- [`windows-window`](https://crates.io/crates/windows-window), from the same
  Microsoft project as the `windows` crate, creates a window and runs its
  message loop for you and hands you the `HWND`. It is this starter's
  `win/mod.rs` and `airlock.rs` as a library; you still paint and handle
  messages yourself. The project's README suggests preferring these focused
  crates when they cover the need.
- [`native-windows-gui`](https://crates.io/crates/native-windows-gui): a thin
  wrapper over the Win32 controls (buttons, text boxes, list views).
- [`winit`](https://crates.io/crates/winit): windowing and input, portable,
  for games and custom renderers.
- [`egui`](https://crates.io/crates/egui) and [`iced`](https://crates.io/crates/iced):
  immediate-mode and retained-mode GUI, portable, drawn by the GPU.

---

## Starting your own app

```bash
cargo new my-app
cd my-app
# copy Cargo.toml's [dependencies] and features block VERBATIM (see below)
#   and its [build-dependencies] (embed-resource, for the icon)
# copy src/, plus the [[bin]] and [profile.release] blocks
# copy build.rs, res/ and assets/ (the icon pipeline)
# copy tests/ whole - e2e.rs and support/ are the window harness - and
#   Cargo.toml's [dev-dependencies] with them
# copy tools/gate.ps1, tools/render-icon.sh, tools/icopack, and .githooks/pre-push
# git config core.hooksPath .githooks
# delete .git-blame-ignore-revs (it names this repo's fmt commit)
```

Then the checklist. Everything below is a place the old name is spelled;
`grep -rn "win32-boilerplate\|win32_boilerplate\|RustWin32Boilerplate"`
finds all of them, and should find **nothing** when you are done:

| What | Where | Notes |
|---|---|---|
| The crate name | `Cargo.toml` (`name`, and `[[bin]]` if present) | `cargo new` already set the `[package]` one; the `[[bin]]` block may still say the old name |
| The crate name, with underscores | `src/bin/main.rs`; `tests/smoke.rs`; `tests/e2e.rs`, `tests/support/app.rs` and `tests/support/win.rs` (`win32_boilerplate::`) | Rust's spelling of the same name in every `use`; nothing derives it for you |
| The window class | `CLASS` in `src/win/instance.rs` | Must be unique on the machine: the single-instance handoff finds the window by it |
| The mutex | `MUTEX` in `src/win/instance.rs` | Must be unique too: two apps sharing it refuse to run at the same time |
| The harness's class | `CLASS` in `tests/support/app.rs` | Must equal `CLASS` in `instance.rs`; the harness finds the window the same way the handoff does. `instance::CLASS` is `pub(super)`, so the harness cannot import it and spells it once |

Everything else is **already the crate's**: the title bar, the About box,
the user-agent and the header all read `APP_NAME` (`env!("CARGO_PKG_NAME")`),
and the harness and the gate derive the exe's name from `Cargo.toml`.
A test in `app.rs` asserts the header *through* `APP_NAME`, so it is
true for any name - do not spell the name in a test.

**Then delete the examples, keep the patterns.** Two features in the tree
are worked examples, not features: the click-counter document (the
simplest possible "state, a handler, a `Frame`") and `File > Fetch
example` (`win/http.rs`, the simplest possible "slow work off-thread":
`Effect::Fetch` → `bridge::spawn` → a message → a pure handler). Read
them once for the shape, then delete them - the next app has its own
document and its own slow work, and the airlock, the bridge and the
`Frame` are what it keeps.

The `windows` feature list is long and every entry earned its place - a
sub-system that needs `Win32_System_Threading` will not compile without
it, and some functions are gated on TWO features because a parameter's
type lives in another module ([PAIN] #31). Copy the block rather than
re-deriving it; add more only when an import demands it, since each costs
compile time. `windows-numerics` supplies `Vector2` for `DrawTextLayout`'s
origin and is versioned with the `windows` crate. The release profile
optimises for size (`opt-level = "s"`, LTO, one codegen unit): a GUI
app's time goes to the OS and the GPU, so nothing measurable is lost. Do
**not** add `panic = "abort"`: the wrappers and the teardown rely on
destructors running.

And one drawing: the icon in `assets/` is a placeholder, on purpose -
replace `icon.svg` (48px and up) and `icon-small.svg` (16-32px) with your
own, run `bash tools/render-icon.sh` (headless Chrome does the
rasterising), and rebuild. The committed `icon.ico` is a build product of
those two files; `build.rs` embeds it through `res/app.rc`, and
`win/icon.rs` loads it at the sizes the window class asks for.

## References

### The model, in Microsoft's own tutorial

The [Get Started with Win32 and C++](https://learn.microsoft.com/en-us/windows/win32/learnwin32/learn-to-program-for-windows)
series is the best short explanation of what this repo does. It is in C++,
but the API calls are the same. Read it in this order, next to the code:

| Read | For | Next to |
|---|---|---|
| [Window Messages](https://learn.microsoft.com/en-us/windows/win32/learnwin32/window-messages) | the message loop, and why it blocks | `win/mod.rs` |
| [Writing the Window Procedure](https://learn.microsoft.com/en-us/windows/win32/learnwin32/writing-the-window-procedure) | `wParam`/`lParam`, and why `WM_SIZE` needs bit shifts | `win/airlock.rs` |
| [Painting the Window](https://learn.microsoft.com/en-us/windows/win32/learnwin32/painting-the-window) | `WM_PAINT`, the update region, `BeginPaint`/`EndPaint` | `win/paint.rs` |

For going deeper on one topic: [About Messages and Message Queues](https://learn.microsoft.com/en-us/windows/win32/winmsg/about-messages-and-message-queues)
(which is also where Microsoft documents that `GetMessage` returns -1 on
error) and [About Window Procedures](https://learn.microsoft.com/en-us/windows/win32/winmsg/about-window-procedures).

### Reference

- [Win32 API reference](https://learn.microsoft.com/en-us/windows/win32/api/): every function, by header.
- [Window Notifications](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-notifications): every `WM_` message and what its parameters mean.
- [Rust API reference for the `windows` crate](https://microsoft.github.io/windows-docs-rs/): the same API, with the Rust signatures.
- [Feature search](https://microsoft.github.io/windows-rs/features): API name in, Cargo feature out.
- [windows-rs](https://github.com/microsoft/windows-rs): the crate's repo, with [samples](https://github.com/microsoft/windows-rs/tree/master/crates/samples/windows) including `windows-direct2d` and `windows-file-dialogs`.
- [Rust for Windows](https://learn.microsoft.com/en-us/windows/dev-environment/rust/rust-for-windows): Microsoft's own introduction to using the crate.

### For the rendering floor, and the directions below

- **Direct2D:** [Create a simple Direct2D application](https://learn.microsoft.com/en-us/windows/win32/direct2d/direct2d-quickstart), and [Text Rendering with Direct2D and DirectWrite](https://learn.microsoft.com/en-us/windows/win32/direct2d/direct2d-and-directwrite) (why the pair, and the layers between them).
- **DirectWrite:** [Getting Started with DirectWrite](https://learn.microsoft.com/en-us/windows/win32/directwrite/getting-started-with-directwrite), then [Hit Testing on a Text Layout](https://learn.microsoft.com/en-us/windows/win32/directwrite/how-to-perform-hit-testing-on-a-text-layout) (what a caret and a selection are built on).
- **Device loss:** [D2DERR_RECREATE_TARGET](https://learn.microsoft.com/en-us/windows/win32/direct2d/direct2d-error-handling) — what survives it (layouts) and what does not (targets, brushes).
- **DPI:** [High DPI Desktop Application Development on Windows](https://learn.microsoft.com/en-us/windows/win32/hidpi/high-dpi-desktop-application-development-on-windows), and [Setting the default DPI awareness for a process](https://learn.microsoft.com/en-us/windows/win32/hidpi/setting-the-default-dpi-awareness-for-a-process) for the manifest itself.

### Books and long-form

- Charles Petzold, [*Programming Windows*, 5th edition](https://www.charlespetzold.com/pw5/) (1998). **The** book on the raw Win32 API, and still accurate for the windowing model: messages, painting, keyboard, mouse, timers, controls. The edition to get is the 5th; the 6th is about Windows Store apps.
- [theForger's Win32 API Tutorial](https://winprog.org/tutorial/): shorter than Petzold, and the only popular walkthrough of resources, menus, dialogs and common controls that is free online. Old, but so is the API it describes.
- Raymond Chen, [The Old New Thing](https://devblogs.microsoft.com/oldnewthing/): why Windows works the way it does, from someone who was there. Search it when a behaviour makes no sense.
