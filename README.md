# win32-boilerplate

A minimal **native Win32 app in Rust**: no framework, no wrapper crate, only
the Microsoft [`windows`](https://crates.io/crates/windows) bindings over the
real API. It opens a window, paints it, takes input, and shuts down cleanly.

It is both a **starter** (copy it, rename the window class, start deleting)
and a **tour**: every line that bit while writing it has a short comment.

```
cargo run --release     # opens a window; click it; close it
cargo test              # the app logic, with no window
```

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

## Layout

```
src/
├── bin/main.rs    the entry point, nothing else
├── app.rs         what the program is; unsafe is forbidden here
├── lib.rs         the module map
└── win/           the floor: the only directory that names Win32
    ├── mod.rs       register the class, create the window, message loop
    ├── airlock.rs   WndProc, and where effects become Win32 calls
    ├── paint.rs     WM_PAINT
    └── wrappers.rs  AutoBrush
```

**Win32 is the floor. All contact with it is `unsafe`; everything above it is
safe Rust.** Three layers:

| Layer | Where | Rule |
|---|---|---|
| Floor | `src/win/` | Raw Win32. Each `unsafe` block has a one-line `SAFETY:` note. |
| Wrappers | `src/win/wrappers.rs` | Owning types that release a handle exactly once (`AutoBrush`). |
| App | `src/app.rs` | `#![forbid(unsafe_code)]`. Plain Rust, unit-tested with no window. |

Two rules connect them:

- **The app decides; the floor acts.** Handlers return an `Effect` (a
  description: `Repaint`, `Nothing`). The airlock's `execute` is the only
  place an effect becomes a Win32 call.
- **Owned data crosses every boundary.** Each `WndProc` arm copies what it
  needs out of the state (the paint arm builds a `Frame`) and ends the borrow
  before anything that could re-enter runs. No reference into the state is
  alive across a call, which is the reentrancy hazard reduced to a shape the
  borrow checker can see.

Read in this order: `bin/main.rs`, `app.rs`, `win/mod.rs`, `win/airlock.rs`,
`win/paint.rs`, `win/wrappers.rs`.

## Where new code goes

| Adding | Goes in |
|---|---|
| State, or a rule about behaviour | `app.rs`, with a test |
| A response to a window message | an arm in `airlock.rs`'s `dispatch` |
| Something drawn | `paint.rs`, fed by a new field on `Frame` |
| An owned Win32 resource | a wrapper in `wrappers.rs` |

---

## Pain points

Each `[PAIN]` marker in the source sits at the line it describes.

| # | Pain | Where | Status |
|---|---|---|---|
| 1 | A missing crate feature gives an "unresolved import" that does not name it | `win/mod.rs` | documented: use the [feature search](#reference) |
| 2 | `WndProc` has no `self`; state is smuggled through `GWLP_USERDATA` | `win/airlock.rs` | implemented |
| 3 | `WndProc` re-enters itself; a held `&mut` becomes undefined behavior | `win/airlock.rs` | **fixed by rule** (owned data) |
| 4 | Raw-pointer choreography: park, recover, free, by hand | `win/airlock.rs` | implemented, each dereference justified |
| 5 | `COLORREF` is BGR byte order, not RGB | `win/paint.rs` | documented |
| 6 | UTF-16 everywhere; `w!` covers literals only | `win/paint.rs` | documented |
| 7 | GDI objects leak unless `DeleteObject` is called | `win/wrappers.rs` | **fixed** (`AutoBrush`) |
| 8 | `GetModuleHandleW(None)` is "my own exe" | `win/mod.rs` | documented |
| 9 | Resource IDs masquerade as strings (`IDC_ARROW`) | `win/mod.rs` | documented |
| 10 | Message loop, `WM_QUIT`, `PostQuitMessage`: nothing checks they agree | `win/mod.rs` | documented |
| 11 | `GetMessageW` returns **-1 on error**, not just 0 on quit | `win/mod.rs` | **fixed** (`<= 0`) |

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
- **The catch-all that looked like a constant.** A `WM_…` name used in a
  `match` arm but never imported becomes a *binding*: the arm matches every
  message and swallows the rest. Rust only warns "unreachable pattern".
  Never silence that warning.

---

## Directions

None of this is in the starter. It is the map of where a real app goes
next; `rusty-notepad` has built items 3 and 5 in this layout.

### GDI or Direct2D / DirectWrite

This starter paints with **GDI** (1985): device contexts, brushes,
`FillRect`, `DrawTextW`. It is simple, it is everywhere, and it is enough for
utility UI. It is also unaccelerated, has weak text layout, and scales badly
on high-DPI displays.

**Direct2D** (drawing) and **DirectWrite** (text) are the modern pair:
GPU-accelerated, DPI-aware, with real font shaping and, crucially, *layout
you can query* (which character is under this pixel, where is character N).
That is what an editor's caret and selection are built on.

What changes when you move:

| | GDI | Direct2D / DirectWrite |
|---|---|---|
| Resources | Create and delete per use | COM objects held for the window's life; the device can be *lost* and rebuilt |
| Paint validation | `BeginPaint`/`EndPaint` do it | You call `ValidateRect` yourself, or `WM_PAINT` repeats forever |
| Coordinates | pixels | DIPs (1/96 inch), `f32` |
| Text | a string in a rectangle | a layout object with hit-testing and metrics |

The windowing model does not change: messages, `WM_PAINT`, update regions
are the same. An HWND app is never "pure D2D"; it straddles both.
[`rusty-notepad`](https://github.com/crustyrustacean/rusty-notepad) is the
worked example, in this same layout.

### Other directions, in the order the need is usually felt

1. **DPI awareness.** Add a per-monitor DPI manifest, or the window renders
   at 96-DPI size and blurs on scaled displays.
2. **More wrappers.** The `AutoBrush` pattern for fonts, DCs, regions.
3. **Menus and accelerators.** Declare the menu as data and build both the
   `HMENU` and the accelerator table from it. Note that Ctrl combinations do
   not arrive as `WM_CHAR`; they need an accelerator table.
4. **Standard controls.** Buttons and edit boxes are themselves windows,
   created with `CreateWindowExW` and talked to by message.
5. **Direct2D / DirectWrite**, above.
6. **Threading.** Anything slow (network, disk on a large file) leaves the UI
   thread: `WndProc` blocks the whole window. A worker thread that posts a
   message with its result is the simplest bridge; there is no async runtime
   in the message loop.
7. **HTTP.** `WinHTTP` through the `windows` crate keeps the dependency
   count at one; `reqwest` is more ergonomic and brings a large dependency
   tree. Either way, off the UI thread.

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
cargo add windows --features Win32_Foundation,Win32_Graphics_Gdi,Win32_System_LibraryLoader,Win32_UI_WindowsAndMessaging
# copy src/, plus the [[bin]] and [profile.release] blocks from Cargo.toml
# rename the window class in src/win/mod.rs, and the crate name in bin/main.rs
```

Those four features are the minimum for a windowed app. Add more only when an
import demands it; each costs compile time.

The release profile optimises for size (`opt-level = "s"`, LTO, one codegen
unit): a GUI app's time goes to the OS and the GPU, so nothing measurable is
lost. Do **not** add `panic = "abort"`: the wrappers and the teardown rely on
destructors running.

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

### For the directions below

- **Direct2D:** [Create a simple Direct2D application](https://learn.microsoft.com/en-us/windows/win32/direct2d/direct2d-quickstart).
- **DirectWrite:** [Getting Started with DirectWrite](https://learn.microsoft.com/en-us/windows/win32/directwrite/getting-started-with-directwrite), then [Hit Testing on a Text Layout](https://learn.microsoft.com/en-us/windows/win32/directwrite/how-to-perform-hit-testing-on-a-text-layout) (what a caret and a selection are built on).
- **DPI:** [High DPI Desktop Application Development on Windows](https://learn.microsoft.com/en-us/windows/win32/hidpi/high-dpi-desktop-application-development-on-windows), and [Setting the default DPI awareness for a process](https://learn.microsoft.com/en-us/windows/win32/hidpi/setting-the-default-dpi-awareness-for-a-process) for the manifest itself.

### Books and long-form

- Charles Petzold, [*Programming Windows*, 5th edition](https://www.charlespetzold.com/pw5/) (1998). **The** book on the raw Win32 API, and still accurate for the windowing model: messages, painting, keyboard, mouse, timers, controls. The edition to get is the 5th; the 6th is about Windows Store apps.
- [theForger's Win32 API Tutorial](https://winprog.org/tutorial/): shorter than Petzold, and the only popular walkthrough of resources, menus, dialogs and common controls that is free online. Old, but so is the API it describes.
- Raymond Chen, [The Old New Thing](https://devblogs.microsoft.com/oldnewthing/): why Windows works the way it does, from someone who was there. Search it when a behaviour makes no sense.
