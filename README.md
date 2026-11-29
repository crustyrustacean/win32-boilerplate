# win32-boilerplate

A minimal, honest, heavily-commented **native Win32 app in Rust** — no framework,
no wrapper crate, just the Microsoft [`windows`](https://crates.io/crates/windows)
bindings and the real API underneath. This is the smallest complete program that
opens a window, paints it, takes input, and shuts down cleanly — with a comment
at every line that bit us while writing it.

It exists as a **starter and a learning vehicle**: read `src/main.rs` top to
bottom and you've had the real tour of what Win32 development in Rust is,
including the parts nobody puts in tutorials.

```
cargo run --release     # opens a window; click it; close it
```

---

## Why this exists

Rust GUI discussions almost immediately become framework discussions (winit,
egui, iced, Tauri). This project deliberately goes *underneath* all of them:

- **To see the floor.** Every Rust GUI framework on Windows is, somewhere at
  the bottom, the exact code in `src/main.rs`: a window class, a `WndProc`
  callback, a message loop. Understanding the floor means never being confused
  by a framework again.
- **Because it's genuinely viable.** Clean release build: **~6 s**. Binary:
  **~134 KB**, statically linked against system DLLs, no redistributables, no
  runtime. 341 lines of code including all commentary. For a solo developer
  making tools for themselves, that trade is excellent.
- **To locate the real difficulty.** The hard part of Win32 is not the API's
  size. It's one specific structural problem, documented below.

## The numbers

| Metric | Value |
|---|---|
| Clean release build | ~6 s |
| Incremental rebuild | ~0.3 s |
| Binary size | ~134 KB |
| Total dependencies | `windows` + its small support crates |
| Lines of code (incl. comments) | 341 |
| `unsafe` density | essentially 100% of the Win32 contact surface |

---

## The philosophy: Win32 is the floor

The organizing idea of this project — and of the Notepad app that builds on it — is:

> **Win32 is the floor. All contact with the floor goes through `unsafe`
> blocks. Everything above the floor is safe Rust.**

This is not a stylistic preference; it's how `std` itself is built.
`File::open` is safe because someone drew a line: *below* this line, libc and
kernel calls happen; *above* it, Rust's guarantees hold. The `unsafe` keyword
is not a warning sign — it is **the boundary marker of an architecture**.

Concretely, the architecture has three layers:

1. **The floor** — `windows::Win32::*`. Raw, `unsafe`, C rules.
   In the flagship project, only one module is allowed to name it.
2. **The wrappers** — thin owning types (RAII handles, wide-string helpers)
   that *uphold invariants* the floor violates: handles get released exactly
   once, GDI objects can't leak, UTF-16 conversion can't be forgotten.
   The test for each wrapper: can safe code above it, used however naively,
   cause undefined behavior? If no, the wrapper is sound.
3. **The app** — ordinary safe Rust. Marked `#![forbid(unsafe_code)]`, which
   turns "the app logic never touches win32 directly" from a convention into
   a **compiler-certified theorem**.

### The airlock (the one place the floor reaches up)

Everywhere else, you push `unsafe` *down*. But `WndProc` is the floor calling
**you** — the OS invokes your callback directly, without passing through any
API you control. You cannot wrap a callback the way you wrap
`CreateSolidBrush`. That junction gets its own structure — an *airlock*:

```rust
// The ONE place unsafe comes up to meet you.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let state = (*ptr).state.clone();   // Rc<RefCell<AppState>>
    let state = state.borrow();         // reentrant borrow → LOUD PANIC, never aliasing &mut
    dispatch(msg, wp, lp, &state)       // safe code from here down
}
```

`RefCell` at the airlock converts the hazard described in PAIN #3 from
*silent undefined behavior* into *a panic in debug builds you can actually
debug*. "Safe" ends up meaning: **UB impossible, panics possible, remaining
invariants documented.** That is exactly the standard `std` holds itself to.

### Why WndProc is called the origin of evil (in the comments)

The full story is at PAIN #3 in `src/main.rs`. Short version:

- **Tedium layer:** `wparam`/`lparam` arrive as packed `isize`s with a
  different bit-layout convention per message. You hand-decode them.
- **Danger layer:** `WndProc` is a *reentrant callback into untracked mutable
  state*. Several Win32 calls (`UpdateWindow`, `MessageBox`, menu tracking,
  window dragging) pump messages **synchronously** — re-entering your
  `WndProc` down the same call stack. If you're holding `&mut AppState` at
  that moment, you get two aliasing `&mut` to the same state: UB by Rust's
  rules, invisible to the compiler. The house rule in this boilerplate:
  **never hold the state reference across a call that might pump messages** —
  prefer queue-deferring APIs (`InvalidateRect`, not `UpdateWindow`;
  `PostMessage`, not `SendMessage`).

---

## The pain points (the honest list)

Each `[PAIN]` marker in `src/main.rs` marks one of these at the exact line:

| # | Pain | Status in this repo |
|---|---|---|
| 1 | Feature-gating: "unresolved import" errors don't name the feature to add | documented workaround (grep the registry source) |
| 2 | `WndProc` has no `self` — state must be smuggled via `GWLP_USERDATA` | pattern implemented |
| 3 | Reentrancy → aliasing `&mut` → UB | house rule + planned airlock (see philosophy) |
| 4 | Raw-pointer choreography (park, recover, free — by hand) | pattern implemented |
| 5 | `COLORREF` is BGR byte order, not RGB | documented |
| 6 | UTF-16 everywhere; `w!` covers literals only | documented |
| 7 | GDI objects leak unless you manage them | **fixed** — `AutoBrush` RAII wrapper (~20 lines) |
| 8 | `GetModuleHandleW(None)` = "my own exe" | documented |
| 9 | Resource IDs masquerading as strings (`IDC_ARROW`) | documented |
| 10 | Message-loop / `WM_QUIT` / `PostQuitMessage` ritual triangle | documented |
| 11 | `GetMessageW` returns **-1 on error**, not just 0 on quit — `.as_bool()` patterns spin hot forever | fixed — `<= 0` termination test |

Absorbed from the [rusty-notepad](https://github.com/crustyrustacean/rusty-notepad)
project (the flagship app this starter seeds): Result-returning handlers with a
visible error path, the `state()` recovery helper, the `-1` message-loop fix,
RAII for GDI objects, and a `WM_SIZE` handler demonstrating the second `lparam`
packing convention. Lessons flow app → starter → next app.

The pattern across the list: the `windows` crate removes the *declaration*
burden of Win32 completely; what remains is the API's *inherent* complexity —
the same complexity a C++ developer faces. Rust changes what wraps it, not
what it is.

## ⚠ Version drift

The `windows` crate reshapes signatures between **minor** releases. Building
this repo's first draft from memory against 0.62 hit five of them at once:

- `FillRect` takes `HBRUSH` **by value** (was `&HBRUSH`)
- `WNDCLASSEXW::hCursor` is `HCURSOR`, no longer `Option<HCURSOR>`
- `WNDCLASSEXW::hbrBackground` is `HBRUSH`, no longer `Option<HBRUSH>`
- `GetClientRect` moved to `Win32::UI::WindowsAndMessaging` (not `Graphics::Gdi`)
- `ShowWindow` takes `HWND` by value

**Rule: trust the generated source over your memory of the C API.** It's on
disk, greppable:

```
~/.cargo/registry/src/*/windows-0.62.2/src/Windows/Win32/...
```

Also Rust-edition relevant: `static mut` reference patterns are now **hard
errors** (`static_mut_refs`), and `unsafe fn` bodies no longer imply an
`unsafe` block (`unsafe_op_in_unsafe_fn`) — every Win32 call in `main.rs`
carries its own tight `unsafe { }`, which is exactly the visibility you want.

---

## Starting your own app from this

```bash
cargo new my-app
cd my-app
cargo add windows --features Win32_Foundation,Win32_Graphics_Gdi,Win32_System_LibraryLoader,Win32_UI_WindowsAndMessaging
# copy src/main.rs; rename the window class; start deleting
```

The four features above are the minimal set for a windowed app. Each feature
group adds compile time — add more only when an import demands it.

## Where to jump off

**Next steps for a real app, in the order you'll feel the need:**

1. **DPI awareness manifest** — without it your window renders at 96-DPI size
   and *blurs* on any scaled display. `embed-resource`/`winres` in `build.rs`,
   plus `SetProcessDpiAwarenessContext` at startup. Do this first.
2. **Extend RAII beyond `AutoBrush`** — the same Drop pattern for HDCs, fonts,
   region objects, and (hardest, most valuable) a safe window handle wrapper.
3. **The airlock** — `RefCell` state + dispatch function (see philosophy).
   Converts reentrancy UB into panics.
4. **Direct2D / DirectWrite** (`Win32_Graphics_Direct2D`, `_DirectWrite`
   features) — GDI is fine for utility UI; D2D is where rendering gets good.
5. **Controls & resources** — menus, `CreateWindowExW` child controls (EDIT,
   BUTTON), `.rc` files for icons/accelerators. This is the classic Win32
   "everything is a window" model earning its keep.

**If you'd rather not touch the floor at all** (all legitimate, all built on
the code in this repo): [`native-windows-gui`](https://crates.io/crates/native-windows-gui)
(thin Win32 controls wrapper), [`winit`](https://crates.io/crates/winit)
(windowing for games), [`egui`](https://crates.io/crates/egui) /
[`iced`](https://crates.io/crates/iced) (immediate/retained-mode GUI).

**References:**
[microsoft/windows-rs](https://github.com/microsoft/windows-rs) (crate + examples),
[win32 API docs](https://learn.microsoft.com/en-us/windows/win32/),
[Raymond Chen, The Old New Thing](https://devblogs.microsoft.com/oldnewthing/) —
required reading for the message-loop worldview.

---

## Roadmap

[rusty-notepad](https://github.com/crustyrustacean/rusty-notepad) is the
**flagship learning vehicle**: a real application aligned with this starter's
skeleton (the two repos share patterns, [PAIN] numbering, and commentary —
when one learns, the other is updated). Notepad's roadmap there:

- RAII wrappers extended beyond brushes (handles, wide strings),
- the `RefCell` airlock `WndProc` with a safe `dispatch`,
- menus, an edit control, file open/save — the actual Notepad feature set,
- every new pain point added to the honest list, at the line that caused it.

This repo stays a minimal starter: periodically revisited, updated with
lessons from flagship projects, never allowed to grow into a framework.

## Provenance

Built as a proof-of-concept to answer one question — *how feasible is native
Win32 development in Rust, really?* — then promoted to a starter. The answer:
**viable, small-footprint, and unusually educational.** The floor is closer
than you'd think, and standing on it is fine.
