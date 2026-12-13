# win32-boilerplate

A minimal, honest, heavily-commented **native Win32 app in Rust**: no
framework, no wrapper crate, just the Microsoft [`windows`](https://crates.io/crates/windows)
bindings over the real API. It opens a window, paints it, takes input, and
shuts down cleanly, with a comment at every line that bit while writing it.

It is a **starter and a learning vehicle**. Read `src/` top to bottom (order
below) and you have had the real tour, including the parts tutorials leave
out. Copy it, rename the window class, and start deleting.

```
cargo run --release     # opens a window; click it; close it
```

---

## Read it in this order

| File | What it is |
|---|---|
| [`src/bin/main.rs`](src/bin/main.rs) | The entry point. Make state, make the window, pump. Nothing else. |
| [`src/app.rs`](src/app.rs) | What the program *is*. Safe Rust; the compiler forbids `unsafe` here. |
| [`src/lib.rs`](src/lib.rs) | The module map. |
| [`src/win/mod.rs`](src/win/mod.rs) | Registers the class, creates the window, runs the message loop. |
| [`src/win/airlock.rs`](src/win/airlock.rs) | The window procedure: where the OS calls back into the app. |
| [`src/win/paint.rs`](src/win/paint.rs) | `WM_PAINT`: draws one frame from a snapshot of the state. |
| [`src/win/wrappers.rs`](src/win/wrappers.rs) | `AutoBrush`: the first RAII wrapper. |

```
src/
├── bin/main.rs    the bootstrap
├── app.rs         the app layer, #![forbid(unsafe_code)]
├── lib.rs         module map
└── win/           the floor: the only directory that names windows::Win32
    ├── mod.rs       run(): register class, create window, message loop
    ├── airlock.rs   the WndProc boundary + Effect execution
    ├── paint.rs     WM_PAINT
    └── wrappers.rs  AutoBrush
```

---

## Why this exists

Rust GUI discussions quickly become framework discussions (winit, egui,
iced, Tauri). This project goes *underneath* all of them:

- **To see the floor.** Every Rust GUI framework on Windows is, at the
  bottom, the code in `src/win/`: a window class, a `WndProc` callback, a
  message loop. Knowing the floor means never being confused by a framework.
- **Because it is viable.** Clean release build: a few seconds. Binary:
  about **120 KB**, linking only system DLLs. No redistributables, no runtime.
- **To locate the real difficulty.** The hard part of Win32 is not the size
  of the API. It is one structural problem, described under *The airlock*.

## The numbers

| Metric | Value |
|---|---|
| Binary size | ~120 KB |
| Dependencies | `windows` and its small support crates |
| Tests | 4, in `app.rs`, no window needed |
| Where `unsafe` is allowed | `src/win/` only |

---

## The philosophy: Win32 is the floor

> **Win32 is the floor. All contact with the floor goes through `unsafe`
> blocks. Everything above the floor is safe Rust.**

This is how `std` is built. `File::open` is safe because someone drew a
line: below it, libc and kernel calls happen; above it, Rust's guarantees
hold. `unsafe` is not a warning sign here, it is **the boundary marker of an
architecture**. Three layers:

1. **The floor**, `src/win/`. Raw, `unsafe`, C rules. The only directory
   allowed to name `windows::Win32`.
2. **The wrappers**, `src/win/wrappers.rs`. Small owning types that uphold
   an invariant the floor violates: a handle is released exactly once. The
   test for each: could safe code above it, used however naively, leak or
   cause undefined behavior? If not, it is sound.
3. **The app**, `src/app.rs`. Ordinary safe Rust, marked
   `#![forbid(unsafe_code)]`, which turns "app logic never touches Win32"
   from a convention into a **compiler-enforced fact**.

### The app decides; the floor acts

Handlers in `app.rs` take `&mut AppState` and return an `Effect`: a
description of what should happen (`Repaint`, `Nothing`), not the action.
The airlock's `execute` is the only place an effect becomes a Win32 call.
Nothing in `app.rs` can reach the OS, so all of it runs in `cargo test`.

### The airlock

`WndProc` is the one place the floor reaches *up*: the OS calls your
callback directly, with no API of yours in between, so it cannot be wrapped
the way `CreateSolidBrush` can. Two rules make it safe to live with:

**1. Owned data crosses every boundary.** `WndProc` is a *reentrant*
callback: some Win32 calls (MessageBox, menu tracking, window dragging)
pump messages synchronously and re-enter it on the same call stack. A
`&mut AppState` held across such a call would be aliased by the inner call:
undefined behavior the compiler cannot see. So each arm copies what it needs
out of the state (the paint arm builds a `Frame`), the borrow ends, and only
then does anything run that could reenter. The rule has a shape the borrow
checker can check, and it never panics.

**2. Post-style APIs only.** `InvalidateRect` (paint later, via the queue),
never `UpdateWindow` (paint now, re-entrantly). `PostMessage`, not
`SendMessage`.

### State discipline

The window is a *pure function of* `AppState`. Handlers mutate the state
and return effects; `WM_PAINT` draws from a snapshot of the state and from
nothing else; no handler draws in response to input.

The state is boxed, the pointer is passed to `CreateWindowExW`, and
`WM_NCCREATE` parks it in the window's `GWLP_USERDATA` slot. It is freed at
`WM_NCDESTROY`, the true last message, and the slot is set to null right
after, so a late message finds null instead of freed memory.

---

## The pain points (the honest list)

Each `[PAIN]` marker in the source marks one of these at the exact line:

| # | Pain | Where | Status |
|---|---|---|---|
| 1 | Feature-gating: "unresolved import" errors do not name the feature to add | `win/mod.rs` | documented: grep the crate's generated source |
| 2 | `WndProc` has no `self`: state must be smuggled through `GWLP_USERDATA` | `win/airlock.rs` | pattern implemented |
| 3 | Reentrancy: aliasing `&mut` is undefined behavior | `win/airlock.rs` | **fixed by rule**: owned data across every boundary |
| 4 | Raw-pointer choreography (park, recover, free, by hand) | `win/airlock.rs` | pattern implemented, every dereference justified |
| 5 | `COLORREF` is BGR byte order, not RGB | `win/paint.rs` | documented |
| 6 | UTF-16 everywhere; `w!` covers literals only | `win/paint.rs` | documented |
| 7 | GDI objects leak unless you manage them | `win/wrappers.rs` | **fixed**: `AutoBrush` |
| 8 | `GetModuleHandleW(None)` is "my own exe" | `win/mod.rs` | documented |
| 9 | Resource IDs masquerading as strings (`IDC_ARROW`) | `win/mod.rs` | documented |
| 10 | Message loop, `WM_QUIT`, `PostQuitMessage`: three rituals nothing checks | `win/mod.rs`, `win/airlock.rs` | documented |
| 11 | `GetMessageW` returns **-1 on error**, not just 0 on quit | `win/mod.rs` | **fixed**: the `<= 0` test |

The pattern: the `windows` crate removes the *declaration* burden of Win32
completely. What remains is the API's inherent complexity, the same a C++
developer faces. Rust changes what wraps it, not what it is.

## Bugs found (and what they taught)

These were found the hard way in projects built on this starter. Each is
fixed here; the reasons are kept because they will be met again.

- **No console window in release builds.** Rust links every binary as a
  *console* program unless told otherwise, so a terminal opened beside the
  window. Fixed with
  `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` in
  `bin/main.rs`. Release only: debug builds keep the console so errors from
  `cargo run` still print.
- **The quit that never was.** State was freed in `WM_DESTROY` and the
  `PostQuitMessage` call was moved out with it, on the belief that
  `DefWindowProcW` quits. **It never does; only the app posts `WM_QUIT`.**
  The window closed and the process hung. *Lesson:* `WM_DESTROY` is not
  teardown by default.
- **State freed too early.** `WM_DESTROY` is not the last message;
  `WM_NCDESTROY` is, and messages can arrive between them. The state is now
  freed at `WM_NCDESTROY` and the slot nulled. *Lesson:* pair the lifetime
  to the true last message, and leave a null behind for stragglers.
- **The endless repaint.** Handler code used `?` between `BeginPaint` and
  `EndPaint`. An early return skipped `EndPaint`, the dirty region was never
  validated, and Windows resent `WM_PAINT` forever. Everything fallible now
  happens before `BeginPaint`. *Lesson:* a bracket that validates on exit
  must not be escapable.
- **The catch-all that looked like a constant.** A `WM_...` name used in a
  `match` arm without being imported becomes a *binding*: the arm matches
  every message and silently swallows the rest. Rust's only hint is an
  "unreachable pattern" warning. *Lesson:* never `#[allow]` that warning
  away.

---

## Starting your own app from this

```bash
cargo new my-app
cd my-app
cargo add windows --features Win32_Foundation,Win32_Graphics_Gdi,Win32_System_LibraryLoader,Win32_UI_WindowsAndMessaging
# copy src/ and the [[bin]] + [profile.release] blocks from Cargo.toml
# rename the window class in src/win/mod.rs
```

The four features are the minimum for a windowed app. Each feature adds
compile time; add more only when an import demands it.

**Where to put new code:**

| You are adding... | It goes in |
|---|---|
| State, or a rule about behavior | `app.rs`, with a test |
| A response to a new window message | an arm in `airlock.rs`'s `dispatch` |
| Something drawn | `paint.rs`, fed by a new field on `Frame` |
| An owned Win32 resource | a wrapper in `wrappers.rs` |

## Where to jump off

In the order the need is usually felt:

1. **DPI awareness**: a per-monitor DPI manifest, or the window blurs on
   scaled displays.
2. **More wrappers**: the `AutoBrush` pattern for fonts, DCs, regions.
3. **Menus and accelerators**: a declarative menu that builds both the
   `HMENU` and the accelerator table.
4. **Direct2D / DirectWrite** for real text: layout, hit-testing, a caret.
   GDI is fine for utility UI and painful beyond it.

[`rusty-notepad`](https://github.com/crustyrustacean/rusty-notepad) is the
flagship built on this starter. Each of the above is implemented there,
with the same layout and the same `[PAIN]` numbering, and the lessons flow
back: the bug list above is its contribution to this file.

**If you would rather not touch the floor at all** (all built on the code
in this repo): [`native-windows-gui`](https://crates.io/crates/native-windows-gui)
(thin Win32 controls wrapper), [`winit`](https://crates.io/crates/winit)
(windowing for games), [`egui`](https://crates.io/crates/egui) /
[`iced`](https://crates.io/crates/iced) (immediate/retained-mode GUI).

**References:**
[microsoft/windows-rs](https://github.com/microsoft/windows-rs) (the crate and its examples),
[Win32 API docs](https://learn.microsoft.com/en-us/windows/win32/api/),
[Raymond Chen, The Old New Thing](https://devblogs.microsoft.com/oldnewthing/):
required reading for the message-loop worldview.

---

## Version drift

The `windows` crate reshapes signatures between **minor** releases: nullability,
ownership, which module a function lives in. This starter is on **0.101**, the
same version as `rusty-notepad`. Building its first draft from memory against
an earlier release hit five of these at once, and all five still hold on
0.101:

- `FillRect` takes `HBRUSH` **by value** (was `&HBRUSH`)
- `WNDCLASSEXW::hCursor` is `HCURSOR`, no longer `Option<HCURSOR>`
- `WNDCLASSEXW::hbrBackground` is `HBRUSH`, no longer `Option<HBRUSH>`
- `GetClientRect` lives in `UI::WindowsAndMessaging`, not `Graphics::Gdi`
- `ShowWindow` takes `HWND` by value

**Rule: trust the generated source over your memory of the C API.** It is on
disk and greppable, under the cargo registry's `src/*/windows-<version>/`
directory. The same rule for *where a function lives*: `InvalidateRect` is
in `Graphics::Gdi` in this version.

Also edition 2024: referencing `static mut` is a hard error
(`static_mut_refs`), and an `unsafe fn` body no longer implies an `unsafe`
block (`unsafe_op_in_unsafe_fn`). Every Win32 call here carries its own
tight `unsafe { }` with a `SAFETY:` note, which is the visibility you want.
