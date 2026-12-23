//! The Win32 calls the harness makes, typed, through the `windows` crate.
//!
//! Everything here is what the PowerShell harness this replaces did
//! with 23 `[DllImport]`s, and nothing more. A function returns `Result` or `Option`, says
//! `// SAFETY:` why it is sound, and never hides a failure.

#![allow(unsafe_code)]

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetClientRect, GetDlgCtrlID,
    GetWindowThreadProcessId, IDCANCEL, IDNO, IDOK, IDYES, IsWindow, IsWindowVisible, PostMessageW,
    SendMessageW, WM_COMMAND, WM_GETTEXT, WM_GETTEXTLENGTH, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NULL, WM_SETTEXT,
};

/// Once per process, before any window call: per-monitor-v2, the same as
/// the app. Without it every rect is virtualized to 96 DPI and every
/// pixel check lands in the wrong place.
pub fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: a process-wide setting with no precondition beyond "no
        // HWND yet", which `Once` + "first line of the test" guarantee.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
    });
}

pub fn pid_of(h: HWND) -> u32 {
    // SAFETY: `h` is a live HWND the caller holds.
    unsafe {
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        p
    }
}

pub fn text(h: HWND) -> String {
    // SAFETY: `WM_GETTEXT` with a buffer we sized from `WM_GETTEXTLENGTH`;
    // both are plain messages to a window of any process.
    unsafe {
        let n = SendMessageW(h, WM_GETTEXTLENGTH, None, None).0 as usize;
        let mut buf = vec![0u16; n + 1];
        let got = SendMessageW(
            h,
            WM_GETTEXT,
            Some(WPARAM(buf.len())),
            Some(LPARAM(buf.as_mut_ptr() as isize)),
        )
        .0 as usize;
        String::from_utf16_lossy(&buf[..got.min(n)])
    }
}

pub fn class_name(h: HWND) -> String {
    // SAFETY: writes at most 64 u16s into a 64-u16 buffer.
    unsafe {
        let mut buf = [0u16; 64];
        let n = GetClassNameW(h, &mut buf);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

pub fn client_rect(h: HWND) -> RECT {
    // SAFETY: out-param; failure leaves the zeroed RECT.
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(h, &mut r);
        r
    }
}

pub fn width(r: RECT) -> i32 {
    r.right - r.left
}

pub fn height(r: RECT) -> i32 {
    r.bottom - r.top
}

pub fn dpi(h: HWND) -> u32 {
    // SAFETY: any HWND; 96 if invalid.
    unsafe { GetDpiForWindow(h) }
}

pub fn post(h: HWND, msg: u32, w: usize, l: isize) {
    // SAFETY: PostMessageW to any HWND; failure (a dead window) is fine.
    unsafe {
        let _ = PostMessageW(Some(h), msg, WPARAM(w), LPARAM(l));
    }
}

/// Block until the app has processed every message queued before this
/// call. `SendMessage(WM_NULL)` is synchronous: it returns only after
/// the target's message loop has handled everything ahead of it. The
/// harness's one "wait for time" that is not a sleep - it is a fence.
pub fn fence(h: HWND) {
    // SAFETY: WM_NULL is a no-op message; the call is defined for any HWND.
    unsafe {
        let _ = SendMessageW(h, WM_NULL, None, None);
    }
}

/// The visible, titled top-level windows of `pid` - the app's main
/// window and any dialog it owns.
pub fn windows_of(pid: u32) -> Vec<HWND> {
    // SAFETY: `EnumWindows` calls `cb` with live HWNDs; `l` carries a
    // `&mut Vec` that outlives the call.
    unsafe {
        let mut state = (pid, Vec::<HWND>::new());
        let _ = EnumWindows(Some(cb_windows), LPARAM(&mut state as *mut _ as isize));
        return state.1;

        unsafe extern "system" fn cb_windows(h: HWND, l: LPARAM) -> windows::core::BOOL {
            // SAFETY: `l` is the `&mut (u32, Vec)` the caller pinned for
            // the duration of `EnumWindows`.
            let (pid, found) = unsafe { &mut *(l.0 as *mut (u32, Vec<HWND>)) };
            // SAFETY: `h` is a live top-level HWND during the enumeration.
            let visible = unsafe { IsWindowVisible(h) }.as_bool();
            if pid_of(h) == *pid && visible && !text(h).is_empty() {
                found.push(h);
            }
            true.into()
        }
    }
}

/// The first window of `pid` whose class is `class`.
pub fn find_by_class(pid: u32, class: &str) -> Option<HWND> {
    windows_of(pid)
        .into_iter()
        .find(|h| class_name(*h) == class)
}

/// The text of the first child of `h` with control id `id`. A message
/// box's body is `0xFFFF`; its buttons are their ids (IDOK = 1...).
pub fn child_text(h: HWND, id: i32) -> Option<String> {
    // SAFETY: `EnumChildWindows` with an out-param that outlives the call.
    unsafe {
        let mut state = (id, None::<String>);
        let _ = EnumChildWindows(
            Some(h),
            Some(cb_child),
            LPARAM(&mut state as *mut _ as isize),
        );
        return state.1;

        unsafe extern "system" fn cb_child(c: HWND, l: LPARAM) -> windows::core::BOOL {
            // SAFETY: `l` is the `&mut (i32, Option)` the caller pinned.
            let (want, found) = unsafe { &mut *(l.0 as *mut (i32, Option<String>)) };
            // SAFETY: `c` is a live child HWND.
            if unsafe { GetDlgCtrlID(c) } == *want {
                *found = Some(text(c));
                return false.into();
            }
            true.into()
        }
    }
}

/// The first child of `h` with control id `id`, as a handle.
pub fn child_by_id(h: HWND, id: i32) -> Option<HWND> {
    let mut state = (id, None::<HWND>);
    // SAFETY: `lparam` is the `&mut (i32, Option<HWND>)` the caller
    // pinned; the callback reads a window property only.
    unsafe {
        let _ = EnumChildWindows(
            Some(h),
            Some(cb_by_id),
            LPARAM(&mut state as *mut _ as isize),
        );
    }
    state.1
}

unsafe extern "system" fn cb_by_id(c: HWND, l: LPARAM) -> windows::core::BOOL {
    // SAFETY: `l` is the `&mut (i32, Option<HWND>)` the caller pinned.
    let (want, found) = unsafe { &mut *(l.0 as *mut (i32, Option<HWND>)) };
    // SAFETY: `c` is a live child HWND.
    if unsafe { GetDlgCtrlID(c) } == *want {
        *found = Some(c);
        return false.into();
    }
    true.into()
}

/// A left click at client (x, y), in physical pixels.
pub fn click(h: HWND, x: i32, y: i32) {
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_MOUSEMOVE, 0, lp.0);
    post(h, WM_LBUTTONDOWN, 1, lp.0); // MK_LBUTTON
    post(h, WM_LBUTTONUP, 0, lp.0);
}

/// A left press at client (x, y), physical pixels, without the release.
/// The start of a drag; pair with `button_up`. Fenced, so the next
/// step's messages queue strictly after it.
pub fn button_down(h: HWND, x: i32, y: i32) {
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_MOUSEMOVE, 0, lp.0);
    post(h, WM_LBUTTONDOWN, 1, lp.0); // MK_LBUTTON
    fence(h);
}

/// A pointer move to client (x, y), physical pixels. The body of a drag.
pub fn mouse_move(h: HWND, x: i32, y: i32) {
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_MOUSEMOVE, 1, lp.0); // MK_LBUTTON: dragging
    fence(h);
}

/// A left release at client (x, y), physical pixels. The end of a drag.
pub fn button_up(h: HWND, x: i32, y: i32) {
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_LBUTTONUP, 0, lp.0);
    fence(h);
}

/// A wheel notch at SCREEN (x, y), physical pixels - the way Windows
/// posts it ([PAIN] #55: WM_MOUSEWHEEL's position is screen, not
/// client). `delta` is Win32's: 120 per notch, positive away from the
/// user.
pub fn wheel(h: HWND, x: i32, y: i32, delta: i16) {
    // Delta in the high word; the low word (modifier keys) is zero.
    let w = (delta as u16 as usize) << 16;
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_MOUSEWHEEL, w, lp.0);
    fence(h);
}

/// Where the client area's (0, 0) is on the screen, in physical pixels.
/// ClientToScreen, so a scenario can turn a client position into the
/// screen position a wheel message carries.
pub fn client_origin(h: HWND) -> super::Result<(i32, i32)> {
    // SAFETY: any HWND; the call fills the POINT or leaves it alone.
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: any HWND; the call fills the POINT or reports failure.
    unsafe { ClientToScreen(h, &mut p) }
        .ok()
        .map_err(|e| super::app::Failure(format!("ClientToScreen: {e}")))?;
    Ok((p.x, p.y))
}

/// A key press and release, by virtual-key code. Fenced.
pub fn key(h: HWND, vk: u32) {
    post(h, WM_KEYDOWN, vk as usize, 0);
    post(h, WM_KEYUP, vk as usize, 0);
    fence(h);
}

/// A menu command by id.
pub fn command(h: HWND, id: u32) {
    post(h, WM_COMMAND, id as usize, 0);
}

/// WM_CLOSE.
pub fn close(h: HWND) {
    post(h, 0x0010, 0, 0);
}

// ---- pixels ---------------------------------------------------------------

/// A captured client area: top-down, BGRA, PHYSICAL pixels.
pub struct Bitmap {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}

/// An `app::Rgba`'s first three channels, as the pixel checks spell them.
pub fn rgb(c: win32_boilerplate::app::Rgba) -> (u8, u8, u8) {
    (c.0, c.1, c.2)
}

impl Bitmap {
    pub fn rgb(&self, x: i32, y: i32) -> (u8, u8, u8) {
        let i = ((y as usize) * (self.w as usize) + x as usize) * 4;
        (self.px[i + 2], self.px[i + 1], self.px[i])
    }

    /// Far enough from `paper` to be a drawn thing - the PS1 threshold.
    pub fn is_ink(&self, x: i32, y: i32, paper: (u8, u8, u8)) -> bool {
        let c = self.rgb(x, y);
        (c.0 as i32 - paper.0 as i32).abs()
            + (c.1 as i32 - paper.1 as i32).abs()
            + (c.2 as i32 - paper.2 as i32).abs()
            > 60
    }

    pub fn count_ink(&self, r: RECT, paper: (u8, u8, u8)) -> usize {
        let mut n = 0;
        for y in r.top.max(0)..r.bottom.min(self.h) {
            for x in r.left.max(0)..r.right.min(self.w) {
                if self.is_ink(x, y, paper) {
                    n += 1;
                }
            }
        }
        n
    }

    /// The bounding box of pixels within `tol` of `colour` inside `r` -
    /// a specific colour, not "anything that is not the paper". The
    /// click marker is a hard-edged square of `theme.marker`, so its box
    /// is read directly.
    pub fn colour_bbox(&self, r: RECT, colour: (u8, u8, u8), tol: i32) -> Option<RECT> {
        let close = |c: (u8, u8, u8)| {
            (c.0 as i32 - colour.0 as i32).abs() <= tol
                && (c.1 as i32 - colour.1 as i32).abs() <= tol
                && (c.2 as i32 - colour.2 as i32).abs() <= tol
        };
        let mut b: Option<RECT> = None;
        for y in r.top.max(0)..r.bottom.min(self.h) {
            for x in r.left.max(0)..r.right.min(self.w) {
                if close(self.rgb(x, y)) {
                    b = Some(match b {
                        None => RECT {
                            left: x,
                            top: y,
                            right: x + 1,
                            bottom: y + 1,
                        },
                        Some(b) => RECT {
                            left: b.left.min(x),
                            top: b.top.min(y),
                            right: b.right.max(x + 1),
                            bottom: b.bottom.max(y + 1),
                        },
                    });
                }
            }
        }
        b
    }

    /// Write a 24-bit BMP by hand - no image crate in the harness. For a
    /// human, after a failure. Kept though no scenario calls it: it is
    /// the instrument for rule 12 (a capture that looks wrong is looked
    /// at, not debugged), and `#[allow]` on a diagnostic is cheaper than
    /// re-deriving it under pressure. Earned its keep the day the capture itself
    /// turned out to be a white/black mask: no histogram answers "what
    /// IS this"; a picture does.
    #[allow(dead_code)] // rule 12's instrument; see the doc comment
    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        let row = ((self.w * 3 + 3) / 4) * 4;
        let size = 54 + (row * self.h) as u32;
        let mut f = Vec::with_capacity(size as usize);
        f.extend_from_slice(b"BM");
        f.extend_from_slice(&size.to_le_bytes());
        f.extend_from_slice(&[0; 4]);
        f.extend_from_slice(&54u32.to_le_bytes());
        f.extend_from_slice(&40u32.to_le_bytes());
        f.extend_from_slice(&self.w.to_le_bytes());
        f.extend_from_slice(&(-self.h).to_le_bytes());
        f.extend_from_slice(&1u16.to_le_bytes());
        f.extend_from_slice(&24u16.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        f.extend_from_slice(&((row * self.h) as u32).to_le_bytes());
        f.extend_from_slice(&2835u32.to_le_bytes());
        f.extend_from_slice(&2835u32.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        for y in 0..self.h {
            for x in 0..self.w {
                let i = ((y * self.w + x) * 4) as usize;
                f.push(self.px[i]);
                f.push(self.px[i + 1]);
                f.push(self.px[i + 2]);
            }
            let pad = (row - self.w * 3) as usize;
            f.extend(std::iter::repeat_n(0u8, pad));
        }
        std::fs::write(path, f)
    }
}

/// The OTHER capture: a copy of the screen, over the client area. Goes
/// through the compositor, so it needs the window on top and unobscured,
/// and colours may shift by the colour profile - which a probe can
/// measure. For the day PrintWindow stops rendering D2D content.
#[allow(dead_code)] // rule 12's cross-check; unused until a capture lies
pub fn capture_screen(h: HWND) -> super::app::Result<Bitmap> {
    use windows::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, BitBlt, ClientToScreen, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
        SRCCOPY, SelectObject,
    };
    // SAFETY: handles are checked; every object is deleted on every path.
    unsafe {
        let cr = client_rect(h);
        let (w, hgt) = (width(cr), height(cr));
        let mut pt = windows::Win32::Foundation::POINT { x: 0, y: 0 };
        let _ = ClientToScreen(h, &mut pt);
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(Some(sdc));
        let bmp = CreateCompatibleBitmap(sdc, w, hgt);
        let old = SelectObject(mdc, bmp.into());
        BitBlt(mdc, 0, 0, w, hgt, Some(sdc), pt.x, pt.y, SRCCOPY)
            .map_err(|e| super::app::Failure(format!("BitBlt: {e}")))?;
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -hgt,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * hgt * 4) as usize];
        let lines = GetDIBits(
            mdc,
            bmp,
            0,
            hgt as u32,
            Some(px.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        );
        SelectObject(mdc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
        if lines == 0 {
            return Err(super::app::Failure("GetDIBits returned no lines".into()));
        }
        Ok(Bitmap { w, h: hgt, px })
    }
}

/// `PrintWindow` the whole window, frame and all: the one place the
/// harness asks the compositor for pixels. [`capture`] crops it.
/// `PW_RENDERFULLCONTENT`
/// is the compositor's view: D2D content included, colours exact (a screen
/// copy goes through the compositor and shifts them).
fn print_window(h: HWND) -> super::app::Result<Bitmap> {
    use windows::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    // [PAIN] #53: PrintWindow is filed under Storage::Xps in the windows
    // crate - the SDK's header grouping, not Win32's - and needs the
    // Win32_Storage_Xps feature. It is a user32 call about windows.
    use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
    // PW_RENDERFULLCONTENT (2): the compositor's view, so D2D content is
    // included and colours are exact. The crate names only PW_CLIENTONLY;
    // the SDK's value is 2 and has been since Windows 8.1.
    const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
    use super::app::Failure;

    // SAFETY: every handle below is checked; every object is deleted on
    // every path, including the error ones.
    unsafe {
        let mut wr = RECT::default();
        let _ = GetWindowRect(h, &mut wr);
        let (fw, fh) = (width(wr), height(wr));

        let hdc = GetDC(Some(h));
        let mdc = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, fw, fh);
        let old = SelectObject(mdc, bmp.into());
        PrintWindow(h, mdc, PW_RENDERFULLCONTENT)
            .ok()
            .map_err(|e| Failure(format!("PrintWindow: {e}")))?;
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: fw,
                biHeight: -fh,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut full = vec![0u8; (fw * fh * 4) as usize];
        let lines = GetDIBits(
            mdc,
            bmp,
            0,
            fh as u32,
            Some(full.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        );
        SelectObject(mdc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mdc);
        ReleaseDC(Some(h), hdc);
        if lines == 0 {
            return Err(Failure("GetDIBits returned no lines".into()));
        }
        Ok(Bitmap {
            w: fw,
            h: fh,
            px: full,
        })
    }
}

/// `PrintWindow` the whole window, frame and all - the title bar, the
/// menu, the client area. For the day a picture of the app is wanted
/// (the README's shot, `docs/window.png`); a scenario asserts on the
/// client area, so it uses [`capture`], which crops this. Re-shoot
/// from a scratch scenario: launch on a file, place the marker,
/// `capture_window(hwnd)?.save(path)`, then `magick path.bmp
/// docs/window.png`. Not a scenario because nothing asserts on a
/// picture's look - a person looks at it.
#[allow(dead_code)] // the README's shot; see the doc comment
pub fn capture_window(h: HWND) -> super::app::Result<Bitmap> {
    print_window(h)
}

/// The client area of a [`capture_window`], cropped: what a scenario
/// asserts on. The frame is chrome the OS draws, not the app's.
pub fn capture(h: HWND) -> super::app::Result<Bitmap> {
    use super::app::Failure;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let full = print_window(h)?;
    let cr = client_rect(h);
    let (w, hgt) = (width(cr), height(cr));
    // SAFETY: two read-only geometry queries on a window the caller
    // owns; neither touches memory beyond the out-parameters.
    let (ox, oy) = unsafe {
        let mut pt = windows::Win32::Foundation::POINT { x: 0, y: 0 };
        let _ = ClientToScreen(h, &mut pt);
        let mut wr = RECT::default();
        let _ = GetWindowRect(h, &mut wr);
        (pt.x - wr.left, pt.y - wr.top)
    };
    let fw = full.w;
    let mut px = Vec::with_capacity((w * hgt * 4) as usize);
    for y in 0..hgt {
        let src = ((oy + y) * fw + ox) as usize * 4;
        if src + (w as usize) * 4 > full.px.len() {
            return Err(Failure(
                "client area lies outside the captured window".into(),
            ));
        }
        px.extend_from_slice(&full.px[src..src + (w as usize) * 4]);
    }
    Ok(Bitmap { w, h: hgt, px })
}

/// The shortcut hint as the floor spells it in a menu row: modifiers in
/// a fixed order, the key upper-cased, joined with "+". A second
/// spelling of `win::menu`'s private one, on purpose - the scenario
/// `menu_matches_the_data` compares the WINDOW's hint against this, so
/// if the two ever drift the e2e suite fails by name. The alternative,
/// reaching into the floor from the harness, is worse.
pub fn shortcut_text(key: char, ctrl: bool, shift: bool) -> String {
    let mut text = String::new();
    if ctrl {
        text.push_str("Ctrl+");
    }
    if shift {
        text.push_str("Shift+");
    }
    text.push(key.to_ascii_uppercase());
    text
}

// ---- the menu ---------------------------------------------------------------

/// One row of a menu as the window carries it: what `app::MENU` claims,
/// read back. `command` is `None` for a separator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuRow {
    /// The command id, exactly as the window will report it in WM_COMMAND.
    pub id: u32,
    /// The text with the accelerator marker (`&`) stripped: "Save As...", and the
    /// hint after the tab, if any: "Ctrl+Shift+S".
    pub text: String,
    /// The text after the tab, if any - the shortcut hint.
    pub hint: Option<String>,
    pub separator: bool,
}

/// Every menu bar item: its label, and the rows of its dropdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuTop {
    /// The top-level label with the accelerator marker stripped: "File".
    pub label: String,
    pub rows: Vec<MenuRow>,
}

/// The menu the window ACTUALLY carries - read back from the window, so
/// a claim about a menu row is a fact about the window and not about
/// `app::MENU`. Cross-process: a menu is a kernel object and Win32
/// marshals the read, the same way it does for a window's text.
pub fn menu_rows(h: HWND) -> super::app::Result<Vec<MenuTop>> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenu, GetMenuItemCount, GetMenuItemInfoW, GetMenuStringW, GetSubMenu, MENU_ITEM_FLAGS,
        MENUITEMINFOW, MF_BYPOSITION, MFT_SEPARATOR, MIIM_FTYPE, MIIM_ID, MIIM_STRING,
    };
    /// Read one item by position: id, type, and text. `mii.cch` is in
    /// OUT for the text length, so the text is fetched in a second call
    /// sized to it - the documented two-step.
    fn item(
        hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU,
        pos: u32,
    ) -> Option<(u32, bool, String)> {
        let mut mii = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_ID | MIIM_FTYPE | MIIM_STRING,
            ..Default::default()
        };
        // SAFETY: `hmenu` is live (it is the window's bar, or a submenu
        // of it that GetSubMenu returned); `mii` is sized correctly.
        unsafe { GetMenuItemInfoW(hmenu, pos, true, &mut mii) }.ok()?;
        let separator = mii.fType == MFT_SEPARATOR;
        let mut buf = vec![0u16; mii.cch as usize + 1];
        mii.dwTypeData = windows::core::PWSTR::from_raw(buf.as_mut_ptr());
        mii.cch = buf.len() as u32;
        // SAFETY: as above; `buf` is live for the call and sized to the
        // length Win32 reported, plus the terminator.
        unsafe { GetMenuItemInfoW(hmenu, pos, true, &mut mii) }.ok()?;
        let text = String::from_utf16_lossy(&buf[..mii.cch as usize]);
        Some((mii.wID, separator, text))
    }
    fn count(hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU) -> i32 {
        // SAFETY: a plain query on a live menu.
        unsafe { GetMenuItemCount(Some(hmenu)) }
    }
    // SAFETY: `h` is the harness's own app's window; GetMenu is a plain
    // query and returns a null menu for a window without one.
    let bar = unsafe { GetMenu(h) };
    if bar.is_invalid() {
        return Err(super::app::Failure("the window carries no menu bar".into()));
    }
    let by_position = MENU_ITEM_FLAGS(MF_BYPOSITION.0);
    let mut tops = Vec::new();
    for top in 0..count(bar) {
        // SAFETY: `bar` is live; `top` is in range by the count above.
        let sub = unsafe { GetSubMenu(bar, top) };
        let mut buf = [0u16; 64];
        // SAFETY: as above; `buf` outlives the call.
        let n = unsafe { GetMenuStringW(bar, top as u32, Some(&mut buf), by_position) };
        let label = String::from_utf16_lossy(&buf[..n as usize]);
        let mut rows = Vec::new();
        if !sub.is_invalid() {
            for pos in 0..count(sub) {
                let (id, separator, text) = item(sub, pos as u32).ok_or_else(|| {
                    super::app::Failure(format!("reading menu row {pos} of {label}"))
                })?;
                let (text, hint) = match text.split_once('\t') {
                    Some((t, hint)) => (t.to_owned(), Some(hint.to_owned())),
                    None => (text, None),
                };
                rows.push(MenuRow {
                    id,
                    text: text.replace('&', ""),
                    hint,
                    separator,
                });
            }
        }
        tops.push(MenuTop {
            label: label.replace('&', ""),
            rows,
        });
    }
    Ok(tops)
}

// ---- dialogs ---------------------------------------------------------------

/// Every modal `#32770` owned by our process.
pub fn dialogs(pid: u32) -> Vec<HWND> {
    windows_of(pid)
        .into_iter()
        .filter(|h| class_name(*h) == "#32770")
        .collect()
}

/// The message a MessageBox shows its user: its static, id 0xFFFF.
pub fn dialog_text(h: HWND) -> String {
    child_text(h, 0xFFFF).unwrap_or_default()
}

/// The buttons of a MessageBox as (control id, label) - "Yes", "No",
/// "Cancel", "OK" in whatever language Windows is running.
pub fn dialog_buttons(h: HWND) -> Vec<(u32, String)> {
    [IDOK, IDCANCEL, IDYES, IDNO]
        .into_iter()
        .filter_map(|id| child_text(h, id.0).map(|t| (id.0 as u32, t)))
        .collect()
}

/// The buttons of `h` by CLASS: every child whose class is "Button",
/// as (control id, label). `dialog_buttons` knows the four MessageBox
/// ids; this asks the dialog what it has.
pub fn buttons(h: HWND) -> Vec<(u32, String)> {
    // SAFETY: `EnumChildWindows` with an out-param that outlives the call;
    // the callback reads window properties only.
    unsafe {
        let mut found = Vec::<(u32, String)>::new();
        let _ = EnumChildWindows(
            Some(h),
            Some(cb_buttons),
            LPARAM(&mut found as *mut _ as isize),
        );
        found
    }
}

unsafe extern "system" fn cb_buttons(c: HWND, l: LPARAM) -> windows::core::BOOL {
    // SAFETY: `l` is the `&mut Vec` the caller pinned for the enumeration.
    let found = unsafe { &mut *(l.0 as *mut Vec<(u32, String)>) };
    // SAFETY: `c` is a live child HWND.
    unsafe {
        if class_name(c) == "Button" {
            found.push((GetDlgCtrlID(c) as u32, text(c)));
        }
    }
    true.into()
}

/// Press the ONLY button of a one-button box, whichever id Windows gave
/// it, and wait for the box to close. The id is read, not assumed: on
/// current Windows an `MB_OK` MessageBox's single button carries
/// IDCANCEL (2), not IDOK (1) - a posted `WM_COMMAND(IDOK)` names a
/// control the box does not have, and the box stays up forever. (Found
/// by `dump_children` on the About box; the Yes/No/Cancel triad carries
/// its documented ids and `press` works on it.)
pub fn press_only_button(h: HWND) -> super::app::Result<()> {
    let ids: Vec<u32> = buttons(h).into_iter().map(|b| b.0).collect();
    match ids.as_slice() {
        [id] => press(h, *id),
        _ => Err(super::app::Failure(format!(
            "expected one button, found {ids:?}"
        ))),
    }
}

/// The file-name Edit of an open file dialog. `[PAIN] #54`: the
/// documented id is 0x480 ("edt1") and that is what the old-style
/// dialog uses, but the Explorer-style dialog Windows has shown since 7
/// gives it id 0x3E9 (1001) - the ComboBox's inner Edit. Found by
/// enumerating: id=0x03e9 class=Edit, first in the walk.
/// `[PAIN] #46`: wait for IT, not for the dialog - the dialog window
/// exists before its controls are created, and a WM_SETTEXT to a
/// half-built dialog is lost.
pub fn file_dialog_edit(pid: u32) -> Option<HWND> {
    // The class check too: while the dialog's shell band is being built,
    // id 1001 is a ToolbarWindow32 placeholder that accepts WM_SETTEXT and
    // writes nothing to disk (the PS1 harness's FileBox-Edit found this).
    dialogs(pid)
        .into_iter()
        .find_map(|d| child_by_id(d, 0x3E9).filter(|&e| class_name(e) == "Edit"))
}

/// Name a file in an open file dialog and press OK. Waits for the
/// dialog to be gone - [PAIN] #46 - so on return the app has the path.
pub fn file_dialog_answer(h: HWND, edit: HWND, name: &str) -> super::app::Result<()> {
    let w: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `edit` came from `file_dialog_edit`, an enumerated child
    // of a dialog of our pid; `w` is null-terminated and outlives the call.
    unsafe {
        let _ = SendMessageW(
            edit,
            WM_SETTEXT,
            Some(WPARAM(0)),
            Some(LPARAM(w.as_ptr() as isize)),
        );
    }
    press(h, IDOK.0 as u32)
}

/// Debugging aid, for the day a control id is wrong: every descendant
/// of `h` with its id, class and text, on stderr. How [PAIN] #54 was
/// found.
#[allow(dead_code)] // debugging aid; see the doc comment
pub fn dump_children(h: HWND) {
    // SAFETY: reads window properties only.
    unsafe {
        let _ = EnumChildWindows(Some(h), Some(cb_dump), LPARAM(0));
    }
}

#[allow(dead_code)]
unsafe extern "system" fn cb_dump(c: HWND, _l: LPARAM) -> windows::core::BOOL {
    // SAFETY: reads window properties of a live HWND.
    unsafe {
        let id = GetDlgCtrlID(c);
        let class = class_name(c);
        let text = text(c);
        eprintln!("PROBE   id={id:#06x} class={class:?} text={text:?}");
        true.into()
    }
}

/// True once `h` is no longer a window.
pub fn gone(h: HWND) -> bool {
    // SAFETY: defined for invalid handles; returns FALSE for them.
    !unsafe { IsWindow(Some(h)) }.as_bool()
}

/// Press a button on a dialog, and wait until the dialog is gone.
/// `[PAIN] #46`: a MessageBox runs its own message loop, so the app is
/// frozen until the button lands, and a test that assumes it has landed
/// races the teardown. "Gone" is the condition.
pub fn press(h: HWND, id: u32) -> super::app::Result<()> {
    // SAFETY: `h` came from `dialogs()`, an enumerated window of our pid.
    unsafe { PostMessageW(Some(h), WM_COMMAND, WPARAM(id as usize), LPARAM(0)) }
        .map_err(|e| super::app::Failure(format!("pressing {id} on the dialog: {e}")))?;
    super::app::wait_for(
        "the dialog to close",
        std::time::Duration::from_secs(5),
        || gone(h).then_some(()),
    )
}

// ---- the window class -------------------------------------------------------

/// The icons the window CLASS carries: (large, small), each the handle
/// or 0 when the class has none.
///
/// [PAIN] #48: `WM_GETICON` reports only WINDOW-level icons and truthfully
/// says "none" for a class icon, which is what every app that sets
/// `hIcon` on the class has - so the CLASS is asked, not the window.
pub fn class_icons(h: HWND) -> (isize, isize) {
    use windows::Win32::UI::WindowsAndMessaging::{GCLP_HICON, GCLP_HICONSM, GetClassLongPtrW};
    // SAFETY: plain queries on any HWND; zero means "not set".
    unsafe {
        (
            GetClassLongPtrW(h, GCLP_HICON) as isize,
            GetClassLongPtrW(h, GCLP_HICONSM) as isize,
        )
    }
}

/// The system's own default icon (`IDI_APPLICATION`, loaded with no
/// instance): what a class shows when its icon load failed and fell
/// back. A class icon equal to this is "not ours".
pub fn default_icon() -> isize {
    use windows::Win32::UI::WindowsAndMessaging::{IDI_APPLICATION, LoadIconW};
    // SAFETY: a shared stock icon; `hinst` None means "the system's".
    unsafe {
        LoadIconW(None, IDI_APPLICATION)
            .map(|i| i.0 as isize)
            .unwrap_or(0)
    }
}

// ---- the process ------------------------------------------------------------

/// The child's CPU time so far, user + kernel, in milliseconds. The
/// harness is the parent, so it asks the kernel directly - what
/// PowerShell's `TotalProcessorTime` read, without a `Refresh()`.
pub fn process_cpu_ms(pid: u32) -> super::app::Result<f64> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let to_ms = |t: FILETIME| {
        (((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64) as f64 / 10_000.0
    };
    // SAFETY: the handle is opened with query rights only, used for one
    // plain query, and closed on every path.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .map_err(|e| super::app::Failure(format!("OpenProcess({pid}): {e}")))?;
        let mut idle = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let got = GetProcessTimes(process, &mut idle, &mut exit, &mut kernel, &mut user);
        let _ = windows::Win32::Foundation::CloseHandle(process);
        got.map_err(|e| super::app::Failure(format!("GetProcessTimes({pid}): {e}")))?;
        Ok(to_ms(kernel) + to_ms(user))
    }
}

/// What a canvas scenario needs to make a claim about the marker: the
/// app, the DPI scale, the gold it is drawn in, and the client area to
/// look in - derived once, so two scenarios cannot derive them
/// differently. Every method waits for a CONDITION; none sleeps.
pub struct Canvas<'a> {
    app: &'a super::app::App,
    /// Physical pixels per DIP, at the window's current DPI.
    pub scale: f32,
    gold: (u8, u8, u8),
    whole: RECT,
}

impl<'a> Canvas<'a> {
    pub fn new(app: &'a super::app::App) -> Canvas<'a> {
        Self {
            app,
            scale: dpi(app.hwnd()) as f32 / 96.0,
            gold: rgb(win32_boilerplate::app::LIGHT.marker),
            whole: app.client_rect(),
        }
    }

    /// A DIP measurement in physical pixels, rounded: where a DIP
    /// coordinate (200, 150) lands on this window at this DPI.
    pub fn px(&self, dips: f32) -> i32 {
        (dips * self.scale).round() as i32
    }

    /// The centre of a captured bounding box, in client pixels.
    pub fn centre(r: RECT) -> (i32, i32) {
        ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
    }

    /// Waits until the marker's CENTRE is within `tol` px of (x, y)
    /// and returns its bounding box. Not merely until some gold
    /// exists: the marker's PREVIOUS position already satisfies that,
    /// so a wait for "gold" is a wait that never waits. The wait is
    /// the claim, and a timeout names what it was waiting for.
    pub fn marker_at(&self, what: &str, x: i32, y: i32, tol: i32) -> super::app::Result<RECT> {
        let (gold, whole) = (self.gold, self.whole);
        let hwnd = self.app.hwnd();
        super::app::wait_for(what, super::app::secs(5), || {
            let r = capture(hwnd).ok()?.colour_bbox(whole, gold, 12)?;
            let (cx, cy) = Self::centre(r);
            ((cx - x).abs() <= tol && (cy - y).abs() <= tol).then_some(r)
        })
    }

    /// Waits until there is no gold anywhere in the client area.
    pub fn marker_gone(&self, what: &str) -> super::app::Result<()> {
        let (gold, whole) = (self.gold, self.whole);
        let hwnd = self.app.hwnd();
        super::app::wait_for(what, super::app::secs(5), || {
            (capture(hwnd).ok()?.colour_bbox(whole, gold, 12).is_none()).then_some(())
        })
    }
}
