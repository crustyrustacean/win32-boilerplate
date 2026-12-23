# AGENTS.md

How work gets done here, for an agent - human or otherwise - picking the
starter up cold. This file is the one thing the README does not state:
**the order things happen in.**

The README is the picture: what the starter is, how each sub-system
works, where new code goes, the `[PAIN]` table, and how to start your
own app. Read it first - especially *The app decides; the floor acts*
and *Where new code goes*. This file assumes it and adds the loop.

It is short because the alternative was learned the hard way. Two bugs
shipped in one week past a green `cargo test` - a document that was
never drawn, and a Cancel that discarded (`[PAIN]` #28) - and both were
only ever seen on the real window. Then the audit came: fifteen
findings, and every High was the same shape, a rule that lived in prose
instead of in the compiler. The rules below are those two lessons.

## The loop

```
      +------------------------------------------------------------+
      |                                                            |
      v                                                            |
   do it  ->  gate it  ->  see it  ->  polish it  --+--> release it
                                                   |
      (polish changed code: around again, so what  |
       you saw is what ships)  <-------------------+
```

Every change goes around the loop, however small. "It is only a
comment" is how a stale comment ships.

### 1. Do it

- **Go slow. Small edits, small iterations.** One edit, then one check
  - never a batch of patches. When an edit does not apply, **look at
  the file** (`git ls-files --eol`, a `repr` of the line) instead of
  guessing at the text again. A miss is information, not noise.
- **App first, floor second.** A decision is a pure function in
  `app.rs` (`#![forbid(unsafe_code)]`, tested with no window): state
  in, `Effect` out. `win/` only translates an `Effect` into a call, in
  the airlock's `execute`. If the app layer cannot *state* the
  behaviour as a pure function with a unit test, the design is not
  finished. The short form: `app` never names a window, `win` never
  words a message. Words are `describe()`'s - an `Incident` goes in,
  an `AppError` comes out, and the test reads the sentence.
- **Before any user-visible feature, review the e2e harness** -
  `tests/e2e.rs` - and add a scenario **before** writing the feature.
  Ask: which existing scenario is closest, and what would a user *see*
  that proves this feature? A feature with no scenario is a feature
  nobody has seen. **The window shows only what is in `Frame`** - a
  handler that sets state and never reaches the frame is invisible,
  however correct it looks and however green the tests are.
- **Test first, and prove the test red.** A test that has never failed
  is a hope. Write it, watch it fail **by name**, then make it pass.
  Anything pure gets a unit test; anything a user can see gets a
  scenario. Run the narrow test after each edit, the whole suite
  before each commit.
- **Prove the green, too.** Sabotage the implementation - route the
  command to the wrong handler, skip the `InvalidateRect`, return
  `Effects::none()` where the effect belongs - and confirm the test that owns
  that claim fails by name. A test that passes under sabotage is
  measuring nothing. Put the sabotages you ran in the commit message.
- **The conventions are lints.** `undocumented_unsafe_blocks` and
  `panic_in_result_fn` are errors; `unwrap_used` and `expect_used` are
  warnings the gate makes fatal. Every `unsafe` block says why it is
  sound, **at the block** - a comment that points elsewhere ("see
  `bundle`") is the audit's finding, `[PAIN]` #33, wearing a hat. A new
  `[PAIN] n` takes the next number and is written at the exact line
  that hurt.
- **Bundle access goes through the door.** `BundlePtr` and its checked
  `with`/`read` are the only way to the state; a raw dereference lives
  only inside the type and the `WM_NCDESTROY` free (`[PAIN]` #33).
  Re-fetch after any call that can pump messages - never hold one
  across a dialog or a `MessageBox`.
- **Commit as you go.** One commit per item, a message that says what
  was wrong and how you know it is fixed (the sabotage, the real-window
  check). `Fixes #n` closes a GitHub issue on push.

### 2. Gate it

```
powershell -File tools/gate.ps1              # fmt, clippy -D warnings, test, release build, e2e
powershell -File tools/gate.ps1 -SkipE2E     # the fast path, mid-change
```

The gate is the **only** definition of "sound": not `cargo build`, not
"the tests passed earlier". Its steps are ordered to fail fast, and
step 4 builds the `target/release` binary that step 5 drives - so a
green gate always leaves a current exe in its wake. If the desktop is
locked the e2e step cannot run; say so rather than quietly shipping
on `-SkipE2E`.

This repo works on `main`, and the pre-push hook runs the gate on every
push. The hook is a shim; the script is the gate - both paths are one
file, so there is no "what did the hook do" question.

### 3. See it

The harness posts a menu command's id directly. It never opens the
File menu, never reads the row you just added, never presses the
shortcut. So the gate says the tree is *sound*; only a person using
the starter can say it is *right*. That is this step, and it is not
optional for anything a user can see:

```
cargo build --release
target\release\win32-boilerplate.exe
```

then use what changed the way a user would - the menu row is where it
reads, the shortcut fires on a real keypress, the theme flips when
Windows does. **Say what you did not test**: the honest report ends
with the list of claims a posted message could not make. The harness
cannot press a key; a real keypress is a try-by-hand, and the README's
*Directions* already names the other two (a real two-monitor DPI move;
the file dialogs' own buttons).

### 4. Polish it

Before a release, everything on the "worth your attention" list is
either **fixed here** or **deferred with a reason, in writing**.
Nothing ships and is mentioned afterwards. The questions to ask:

- Does it *read* the way its neighbours do? A new menu item goes where
  `MENUS` puts it (Exit last); a new `Incident` beside its kind; a new
  `[PAIN]` in the table's sequence.
- Is anything **spelled twice** that could be **imported once**? The
  version is `CARGO_PKG_VERSION`, the class name is `instance::CLASS`,
  the palette is `app::LIGHT`. A hand-mirrored constant is a drift
  waiting to happen.
- Do the comments still tell the truth? A doc comment that describes
  the thing *above* it is worse than none - the audit found five.
- README, CHANGELOG, the scenario count, *Directions*. A reader who
  trusts a doc and finds it stale trusts nothing after.

Polish changes code, so it **goes around the loop again**: gate, then
see the polished build, not the pre-polish one.

### 5. Release it

Only from a tree that passed the gate and was seen by a person.

```
# 1. Bump Cargo.toml (minor for a sub-system or a user-visible change, patch for a fix).
#    cargo updates Cargo.lock on the next build; commit both.
# 2. CHANGELOG.md: turn the work into "## [x.y.z] - YYYY-MM-DD", one line on
#    what the release IS, then the sections. Name commits; every [PAIN] cited
#    must be in the README's table.
# 3. Gate. Commit ("Release x.y.z - <what>"), tag, push (the hook re-gates; let it).
git commit -am "Release x.y.z - <what>"
git tag -a vx.y.z -m "win32-boilerplate x.y.z - <what>"
git push origin main vx.y.z
# 4. The Release page: the changelog section as the body, a header line
#    linking the full notes and the diff to the previous tag.
gh release create vx.y.z --verify-tag --title "win32-boilerplate x.y.z" --notes-file <notes.md>
```

No binary is attached: this is a starter, consumed by copying the
source. The auto-generated "Source code (zip)" is the artifact. The
commit message records the gate's numbers: windowless tests, e2e
scenarios, release size in KiB.

## What is where

| Path | What it is |
|---|---|
| `src/app.rs` | The OS-blind state machine. `#![forbid(unsafe_code)]`. Pure functions: state in, `Effect` out. The menu is data here (`MENUS`); so are the words (`describe`). |
| `src/win/` | The floor. The only tree that names `windows::Win32`. `airlock.rs` is the WndProc seam and `execute` is where an `Effect` becomes a call; `d2d.rs` is the two-lifetime renderer; `bridge.rs` takes slow work off the UI thread. |
| `tests/smoke.rs` | **The network test** - `#[ignore]`d, hand-run. NOT the window harness, despite the name. |
| `tests/e2e.rs`, `tests/support/` | **The window harness** - fourteen `#[ignore]`d scenarios that drive `target/release`: title, dialogs, single instance, idle, the menu read back, the theme flip, the strips' pixels, the canvas (drag, wheel). `support/` is one `App` per scenario, killed on drop. Run: `cargo test --test e2e -- --ignored --nocapture`. |
| `tools/gate.ps1`, `.githooks/pre-push` | Sound, defined. One script, run by hand and by the hook. |
| `tools/icopack/`, `tools/render-icon.sh` | The icon pipeline: a placeholder `.ico`, rebuilt from `res/`. |
| `build.rs` | Stamps the icon into the exe (`res/app.rc` via `embed-resource`). There is NO VERSIONINFO: the exe has no `ProductVersion`, and `CARGO_PKG_VERSION` reaches the About box, not the file. |
| `README.md` | The picture. The `[PAIN]` table is the development material that lives here; it is the tour. |
| `CHANGELOG.md` | Keep a Changelog. Versions follow the tag. |
| `.plans/` | Session plans, untracked (`.gitignore`) - so nothing in the tracked docs may be the only pointer to them. |

## Harness, in one screen

The rules a change is most likely to trip over. Written for the
PowerShell harness, carried whole into the Rust one (`tests/support/`);
the names below are the Rust ones.

- **A desktop is required.** The harness needs a visible, **unlocked**
  desktop - a locked one composites nothing, and every pixel check
  reads black. If a capture looks wrong, look at the desktop before
  the code.
- **Wait for a condition, never for time.** `wait_for(what, timeout,
  pred)` takes a name and reports it, so a failure reads as its own
  diagnosis. A sleep is only allowed where the claim is *about* time
  (the idle check, a negative - "no dialog appeared" needs time, and
  the sleep says why it is there).
- **A fence proves "the handler ran", not "nothing followed".** A
  `MessageBox` pumps messages, so a check posted right after one
  returns can see the world mid-change.
- **Nothing outlives the scenario.** `App`, `Second` and `Scratch` kill
  or delete on drop, pass or fail; a stray exe holds the single-instance
  mutex and fails every scenario after it.
- **Run against the current binary.** The harness drives
  `target/release`; a restored `src/` beside a stale exe is a sabotage
  still running. Gate it, or `cargo build --release`, first. **And a
  restore can be a stale exe in disguise**: copying a file back from a
  backup keeps the backup's OLD mtime, cargo's fingerprint sees nothing
  newer than the sabotaged build, and skips the compile - the tree reads
  clean and the binary is still the sabotage. Touch the file and require
  a visible `Compiling` line before you believe a restore.
- **Timing-shaped claims are N of N, written down.** "It passed a few
  times" is not a claim.

## What is next

The README's *Directions* is the long version; this is the working
one, in the order the need will be felt:


- **The encoding probe** (beyond BOM/CRLF), a real two-monitor DPI
  move, the COM file dialogs, the accent palette - the README's "the
  starter is still missing" list, in that order.
- **What proves useful in an app goes back in.** The scrollbar was
  deliberately left to the editor; if a non-editor app ever needs one,
  it lifts back as a widget with a pure policy core. That is the
  direction of travel: projects evolve *from* the starter, and the
  starter takes back what more than one of them wanted.

## For an AI agent, specifically

- **Do not push without being asked.** The pre-push hook runs the
  gate, which is slow and takes the desktop; pushing is the human's
  call. Commit locally and say so. `--no-verify` is not yours to use.
- **Do not release.** Steps up to and including *polish it* are
  yours; the call to release, the tag, and `gh release` are the
  human's, unless they say otherwise in as many words.
- **CRLF.** The repo is checked out with `core.autocrlf=true`; the
  working tree is CRLF and git stores LF. Edit through tools that
  preserve this (`cargo fmt` does). A "LF will be replaced by CRLF"
  warning on a file you just wrote is git saying it will normalise it
  - harmless, but check `git diff --stat` shows only the lines you
  meant.
- **Windows paths in scripts.** A heredoc is not a place for a path -
  `\t` in `"C:\target"` is a tab, and a long heredoc through the
  shell tool can be cut off mid-file. Write long files with a tool
  that cannot truncate, then read the file back before you trust it.
- **Say what you did not test.** The honest report ends with the list
  of claims a posted message could not make.
