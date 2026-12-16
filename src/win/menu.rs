// src/win/menu.rs
//
// Sub-system: the menu. The floor's half of the menu bar: turn the app's
// data (`app::MENUS`, a tree of menus and items) into a Win32 menu bar
// and an accelerator table.
//
// Public API, in system order:
//
//   Menu::build()    - (menu bar, accelerator table) from app::MENUS
//   Menu::attach     - put the bar on a window
//   Menu::accel      - the HACCEL for TranslateAcceleratorW
//
// Drop is the teardown: DestroyMenu frees the whole tree, and the
// accelerator table, exactly once each.
//
// The standard: labels, ids and shortcut text come from ONE source, so
// they cannot drift. rusty-notepad's "File item under Exit" bug - an item
// built into the wrong list - is the lesson: the floor here never names a
// label, an id or a key; it only translates.
//
// [PAIN] #16: Ctrl combinations never arrive as WM_CHAR. They arrive as
// WM_KEYDOWN (if at all), and the only way to make Ctrl+S mean "save"
// rather than "type s" is an accelerator table, translated BEFORE
// TranslateMessage in the message pump (win/mod.rs).
//
// [PAIN] #17: AppendMenuW's first argument is WHICH LIST the item goes in;
// the flags say WHAT KIND of item it is (MF_STRING / MF_SEPARATOR /
// MF_POPUP). Getting either wrong builds a menu that looks right and
// behaves wrong.
//
// [PAIN] #18: with MF_POPUP the popup's HMENU goes in the `uidnewitem`
// slot (typed usize), and the last argument is the LABEL. The signature
// says the last argument is "the new item"; the API says otherwise when
// the flag says so.
//
// Ids: the flattened item index plus one, the same numbering
// `app::command` inverts. Zero is never an item.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    ACCEL, AppendMenuW, CreateAcceleratorTableW, CreateMenu, CreatePopupMenu,
    DestroyAcceleratorTable, DestroyMenu, FCONTROL, FSHIFT, FVIRTKEY, HACCEL, HMENU, MF_POPUP,
    MF_STRING, SetMenu,
};
use windows::core::{HSTRING, Result};

use crate::app::{self, Shortcut};

/// A built menu bar and its accelerator table, from [`app::MENUS`].
pub(super) struct Menu {
    bar: AutoMenu,
    accel: AutoAccel,
}

/// An owned HMENU. DestroyMenu frees the whole tree on drop, once.
struct AutoMenu(HMENU);

/// An owned HACCEL. DestroyAcceleratorTable runs on drop, once.
struct AutoAccel(HACCEL);

impl Drop for AutoMenu {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateMenu / CreatePopupMenu in `build`.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

impl Drop for AutoAccel {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateAcceleratorTableW in `build`.
        let _ = unsafe { DestroyAcceleratorTable(self.0) };
    }
}

impl Menu {
    /// Builds the menu bar and the accelerator table from [`app::MENUS`].
    pub(super) fn build() -> Result<Self> {
        // SAFETY: every call is a plain Win32 call; every handle is either
        // stored in an owner below or destroyed on the error path by `?`.
        unsafe {
            let bar = AutoMenu(CreateMenu()?);
            // Ids count across every menu, flattened in order - the same
            // numbering `app::command` inverts and the accelerator table
            // uses below. One counter, so a second menu cannot restart it.
            let mut next_id = 1usize;
            for menu in app::MENUS {
                let popup = AutoMenu(CreatePopupMenu()?);
                for item in menu.items {
                    let label = match item.shortcut {
                        // The floor owns the FORMAT of the hint; the app
                        // owns the words.
                        Some(s) => format!("{}\t{}", item.label, shortcut_text(s)),
                        None => item.label.to_owned(),
                    };
                    AppendMenuW(popup.0, MF_STRING, next_id, &HSTRING::from(label))?;
                    next_id += 1;
                }
                // The bar holds the popup. [PAIN] #18: the handle rides in
                // the usize slot; the label is the last argument.
                AppendMenuW(
                    bar.0,
                    MF_POPUP,
                    popup.0.0 as usize,
                    &HSTRING::from(menu.name),
                )?;
                // Ownership transferred: the bar now owns the popup. Forget
                // the local owner or Drop would destroy the bar's subtree.
                std::mem::forget(popup);
            }

            // The accelerator table: one entry per shortcut, same numbering.
            let entries: Vec<ACCEL> = app::menu_items()
                .enumerate()
                .filter_map(|(i, item)| {
                    item.shortcut.map(|s| ACCEL {
                        fVirt: FVIRTKEY
                            | if s.ctrl { FCONTROL } else { Default::default() }
                            | if s.shift { FSHIFT } else { Default::default() },
                        key: (s.key.to_ascii_uppercase() as u32) as u16,
                        cmd: (i + 1) as u16,
                    })
                })
                .collect();
            let accel = AutoAccel(CreateAcceleratorTableW(&entries)?);
            Ok(Self { bar, accel })
        }
    }

    /// Puts the bar on the window. The window does not own the HMENU:
    /// `Menu` does, and outlives the window (it lives in the bundle).
    pub(super) fn attach(&self, hwnd: HWND) -> Result<()> {
        // SAFETY: plain Win32 call; the bar handle is live.
        unsafe { SetMenu(hwnd, Some(self.bar.0)) }
    }

    /// The table for `TranslateAcceleratorW` in the message pump.
    pub(super) fn accel(&self) -> HACCEL {
        self.accel.0
    }
}

/// The shortcut as menu text: "Ctrl+S". Shift shows as "Ctrl+Shift+X".
fn shortcut_text(s: Shortcut) -> String {
    let mut text = String::new();
    if s.ctrl {
        text.push_str("Ctrl+");
    }
    if s.shift {
        text.push_str("Shift+");
    }
    text.push(s.key.to_ascii_uppercase());
    text
}
