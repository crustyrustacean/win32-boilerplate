// src/win/d2d.rs
//
// Sub-system: the rendering floor. Direct2D draws the pixels, DirectWrite
// shapes and measures the text. Declared: the lowest this crate goes to put
// pixels on screen; below it sits D3D/DirectComposition, and only a [PAIN]
// justifies descending.
//
// Public API, in full - and the order it is called in (the pipeline lives
// in win/paint.rs):
//
//   new()                    once, before the window exists
//   layout(frame, w, h)      before draw(); device-independent
//   draw(hwnd, frame)        from WM_PAINT only
//   resize(D2D_SIZE_U)       from WM_SIZE, pixels
//   dpi()                    any time after new()
//   recreate(hwnd)           after device loss; paint::draw retries once
//
// Two resource lifetimes, and every field below belongs to one of them.
// (`Frame` is also defined here, because the renderer defines what a
// renderer can draw; win/paint.rs builds it from AppState.)
//
// Two resource lifetimes, and the module is organised around them:
//
// - Device-independent (the factories, the text format, every text layout):
//   created once, live for the process. A layout survives device loss —
//   which is why the object retained by `layout()` is the upgrade hook:
//   caret placement, selection rectangles, hit-testing and scroll math are
//   all queries against it (HitTestPoint, HitTestTextPosition,
//   HitTestTextRange, GetMetrics). See the tests at the bottom.
//
// - Device-dependent (the render target, its brushes): destroyed when the
//   GPU device is lost — a fullscreen mode switch, a driver reset, a remote
//   session change. Held in an Option and rebuilt on demand. Unlike GDI,
//   brushes are created once and reused across frames; the per-paint brush
//   was the GDI habit (former [PAIN] #7, `AutoBrush`), and it is wrong here.
//
// Coordinates are DIPs (1/96 inch), f32. The window hands us pixels
// (WM_SIZE, client rects); this module converts once, through the render
// target's DPI, and everything downstream is DIPs.

use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_METRICS, DWriteCreateFactory, IDWriteFactory,
    IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Result, w};
use windows_numerics::Vector2;

use crate::app::{self, Rgba, Theme};

const MARGIN: f32 = 16.0;
const HEADER_HEIGHT: f32 = 60.0;
const HEADER_TOP: f32 = 14.0;
const HEADER_FONT_SIZE: f32 = 18.0;
const DOC_FONT_SIZE: f32 = 14.0;
/// The status strip at the bottom of the window, in DIPs.
const STATUS_HEIGHT: f32 = 24.0;
const STATUS_FONT_SIZE: f32 = 11.5;

// Colors used to be constants here (former [PAIN] #5). They are now the
// app's decision: `Frame` carries the resolved `Theme`, and the brushes
// are recolored per frame in `draw`. The conversion at the boundary keeps
// the app layer free of D2D types.

/// u8 RGBA, the app's currency, to f32 RGBA, D2D's.
fn color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.0 as f32 / 255.0,
        g: c.1 as f32 / 255.0,
        b: c.2 as f32 / 255.0,
        a: c.3 as f32 / 255.0,
    }
}

/// What one frame draws, copied out of the app state. Painting uses only
/// this, so it holds no reference into the state (the reentrancy rule).
pub(super) struct Frame {
    /// Wide string: DirectWrite layouts take UTF-16.
    header_text: Vec<u16>,
    /// The click marker's centre, in client-area DIPs - the app's own
    /// coordinate space, already converted at the airlock.
    last_click: Option<app::Point>,
    /// The document's text, laid out below the header.
    doc_text: Vec<u16>,
    /// The status bar's panes, left to right; each is its own layout.
    status: Vec<Vec<u16>>,
    /// The resolved palette for this frame - the app's color decision,
    /// carried across the boundary as owned data, never a reference.
    theme: Theme,
}

/// Snapshots the state. Called inside a short borrow; borrows nothing.
pub(super) fn frame(state: &app::AppState) -> Frame {
    Frame {
        header_text: app::header_text(state).encode_utf16().collect(),
        last_click: state.last_click,
        doc_text: state.doc.text.encode_utf16().collect(),
        status: app::status_text(state)
            .iter()
            .map(|p| p.encode_utf16().collect())
            .collect(),
        theme: state.theme,
    }
}

/// The rendering floor: what the window is drawn with.
///
/// Create once in `new()`, keep for the window's life.
pub(super) struct D2dRenderer {
    // Device-independent: these live forever.
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    text_format: IDWriteTextFormat,
    doc_format: IDWriteTextFormat,
    status_format: IDWriteTextFormat,
    // Device-dependent: dies with the GPU device, rebuilt on demand.
    target: Option<Target>,
    /// The laid-out text of the last frame. Device-independent, so it
    /// survives target recreation. The upgrade surface for an app: queries
    /// against this object are how a caret or a selection gets built.
    layout: Option<IDWriteTextLayout>,
    /// The document's layout, below the header. Same hook, bigger text.
    doc_layout: Option<IDWriteTextLayout>,
    /// The status bar's panes, one layout each, in draw order.
    status_layouts: Vec<IDWriteTextLayout>,
}

// Brushes are created from the target and die with it.
struct Target {
    rt: ID2D1HwndRenderTarget,
    header: ID2D1SolidColorBrush,
    body: ID2D1SolidColorBrush,
    marker: ID2D1SolidColorBrush,
    ink: ID2D1SolidColorBrush,
    /// The document's text. A brush of its own rather than a recolored
    /// `ink`, so nothing between BeginDraw and EndDraw has to CREATE
    /// anything ([PAIN] #35) - and so the document and the chrome can
    /// differ in colour under one theme.
    doc_ink: ID2D1SolidColorBrush,
}

impl D2dRenderer {
    /// Creates the device-independent half. No window involved.
    pub(super) fn new() -> Result<Self> {
        // SAFETY: plain COM factory calls; the generic picks the type.
        let d2d =
            unsafe { D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        // SAFETY: plain COM factory call; the generic picks the type.
        let dwrite = unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED)? };
        let text_format = make_text_format(&dwrite, HEADER_FONT_SIZE)?;
        let doc_format = make_text_format(&dwrite, DOC_FONT_SIZE)?;
        let status_format = make_text_format(&dwrite, STATUS_FONT_SIZE)?;
        Ok(Self {
            d2d,
            dwrite,
            text_format,
            doc_format,
            status_format,
            target: None,
            layout: None,
            doc_layout: None,
            status_layouts: Vec::new(),
        })
    }

    /// DIPs per inch. With a target, the target's. Without one - which
    /// is the case on the FIRST frame, because `layout` runs before `draw`
    /// creates the target - the WINDOW's, from `GetDpiForWindow`.
    ///
    /// [PAIN] #39: this used to return (96, 96) when there was no target,
    /// i.e. "the system default" - which on a scaled monitor is wrong by
    /// the scale factor. The first frame laid out at 96 DPI and drew at
    /// 120, so text was wrong-sized for one paint and snapped on the
    /// next. Invisible in a screenshot taken after the second paint; very
    /// visible as a flicker on a 150% or 200% display.
    pub(super) fn dpi(&self, hwnd: HWND) -> (f32, f32) {
        match &self.target {
            Some(t) => {
                let (mut x, mut y) = (0.0f32, 0.0f32);
                // SAFETY: out-pointers to initialized locals.
                unsafe { t.rt.GetDpi(&mut x, &mut y) };
                (x, y)
            }
            None => {
                // SAFETY: plain Win32 call. Returns 0 for a null or
                // invalid hwnd - NOT 96 - and 0 would be a division by
                // zero downstream, so 0 falls back to 96.
                let dpi = unsafe { GetDpiForWindow(hwnd) };
                let dpi = if dpi == 0 { 96 } else { dpi };
                (dpi as f32, dpi as f32)
            }
        }
    }

    /// (Re)creates the device-dependent half for `hwnd` at `pixels` size.
    fn create_target(&mut self, hwnd: HWND, pixels: D2D_SIZE_U) -> Result<()> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE, // the window is opaque
            },
            // 0.0 adopts the system DPI; the target owns DIP<->pixel after.
            dpiX: 0.0,
            dpiY: 0.0,
            usage: Default::default(),
            minLevel: Default::default(),
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: pixels,
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        // SAFETY: plain D2D call; hwnd live, props initialized.
        let rt = unsafe { self.d2d.CreateHwndRenderTarget(&props, &hwnd_props)? };
        let brush = |c: D2D1_COLOR_F| -> Result<ID2D1SolidColorBrush> {
            // SAFETY: rt is live; None properties means defaults.
            unsafe { rt.CreateSolidColorBrush(&c, None) }
        };
        // Neutral seed colors; draw() recolors from the frame's theme
        // before anything is drawn, so what is set here is never seen.
        let neutral = D2D1_COLOR_F {
            r: 0.5,
            g: 0.5,
            b: 0.5,
            a: 1.0,
        };
        self.target = Some(Target {
            header: brush(neutral)?,
            body: brush(neutral)?,
            marker: brush(neutral)?,
            ink: brush(neutral)?,
            doc_ink: brush(neutral)?,
            rt,
        });
        Ok(())
    }

    /// The window's DPI changed (WM_DPICHANGED). The target was created
    /// at the old DPI and D2D does not re-read it for an HWND target, so
    /// it is dropped here and rebuilt at the new one on the next paint -
    /// the same recovery as device loss, for the same reason: everything
    /// device-dependent is derived from a fact that just changed.
    pub(super) fn dpi_changed(&mut self) {
        self.target = None;
    }

    /// Sizes the render target in pixels. Called from WM_SIZE.
    pub(super) fn resize(&mut self, pixels: D2D_SIZE_U) -> Result<()> {
        if let Some(t) = &self.target {
            // SAFETY: plain D2D call on a live target.
            unsafe { t.rt.Resize(&pixels)? };
        }
        Ok(())
    }

    /// Lays out the frame's text. Device-independent: runs before any
    /// target exists and survives its loss. Retained until the next call;
    /// queries against it are the upgrade surface (see the tests).
    pub(super) fn layout(&mut self, frame: &Frame, width_dip: f32, height_dip: f32) -> Result<()> {
        let text_w = (width_dip - 2.0 * MARGIN).max(0.0);
        let text_h = (height_dip - 2.0 * MARGIN).max(0.0);
        // SAFETY: plain DWrite calls; factories and formats are live.
        unsafe {
            self.layout = Some(self.dwrite.CreateTextLayout(
                &frame.header_text,
                &self.text_format,
                text_w,
                text_h,
            )?);
            // The document: below the header, in the body's width. The
            // height is the body's; a longer document is clipped (and is
            // scrolling's problem, not layout's).
            let body_top = HEADER_HEIGHT + MARGIN;
            let body_bottom = height_dip - STATUS_HEIGHT;
            let doc_h = (body_bottom - body_top - MARGIN).max(0.0);
            self.doc_layout = Some(self.dwrite.CreateTextLayout(
                &frame.doc_text,
                &self.doc_format,
                text_w,
                doc_h,
            )?);
            // The status panes: one layout each, no wrapping, the strip's
            // height. (They are short by construction - app::status_text.)
            self.status_layouts = frame
                .status
                .iter()
                .map(|pane| {
                    self.dwrite.CreateTextLayout(
                        pane,
                        &self.status_format,
                        width_dip.max(0.0),
                        STATUS_HEIGHT,
                    )
                })
                .collect::<Result<Vec<_>>>()?;
        }
        Ok(())
    }

    /// Presents one frame. Call only from WM_PAINT.
    ///
    /// Every fallible call runs before BeginDraw: once drawing starts, the
    /// frame must reach ValidateRect and EndDraw — an early return between
    /// them leaves the update region unvalidated and WM_PAINT repeats
    /// forever. ([PAIN] #12, the D2D edition of the GDI trap: GDI's
    /// BeginPaint/EndPaint validated for you; Draw does not.)
    ///
    /// On `D2DERR_RECREATE_TARGET` the device-dependent half is dropped and
    /// the error returned; the caller (win/paint.rs) rebuilds via
    /// [`Self::recreate`] and retries once. The retained layout
    /// ([`Self::layout`]) is device-independent and survives all of this.
    pub(super) fn draw(&mut self, hwnd: HWND, frame: &Frame) -> Result<()> {
        let Some(pixels) = client_px(hwnd)? else {
            return Ok(());
        };
        if self.target.is_none() {
            self.create_target(hwnd, pixels)?;
        }
        // Both are established above or by layout(): if either is
        // somehow missing, the honest answer is "nothing drawn", not a
        // panic on the UI thread. (The lint does not allow unwrap here,
        // and it is right: a panic in WndProc takes the process down.)
        let Some(layout) = self.layout.as_ref() else {
            return Ok(());
        };
        let Some(target) = self.target.as_ref() else {
            return Ok(());
        };

        // The client size in DIPs: everything below is in DIPs, and the
        // body and the status strip meet at this line.
        let scale = 96.0 / self.dpi(hwnd).0;
        let frame_height = pixels.height as f32 * scale;
        let frame_width = pixels.width as f32 * scale;

        // Every fallible call happens BEFORE BeginDraw, so that the draw
        // section below is a straight line with nothing left to fail.
        // The status panes' widths are the one thing not known yet:
        // GetMetrics can return an error, so it runs here, into owned
        // data ([PAIN] #35 - it used to `?` from inside the draw).
        let mut pane_sizes = Vec::with_capacity(self.status_layouts.len());
        for pane in &self.status_layouts {
            let mut m = DWRITE_TEXT_METRICS::default();
            // SAFETY: out-pointer to an initialized local; pane is live.
            unsafe { pane.GetMetrics(&mut m) }?;
            pane_sizes.push((m.widthIncludingTrailingWhitespace, m.height));
        }
        // Nothing from here to EndDraw may return early. ([PAIN] #12.)
        // SAFETY: target, brushes and layout are live.
        unsafe {
            // Recolor from this frame's theme: the brushes are reused
            // across frames, their colors are not. (The alternative -
            // a brush per color per frame - was the GDI habit, retired.)
            target.header.SetColor(&color(frame.theme.header));
            target.body.SetColor(&color(frame.theme.paper));
            target.marker.SetColor(&color(frame.theme.marker));
            target.ink.SetColor(&color(frame.theme.header_text));
            target.doc_ink.SetColor(&color(frame.theme.ink));
            target.rt.BeginDraw();
            target.rt.Clear(Some(&color(frame.theme.paper)));
            // Every rect below ends at frame_width, never at f32::MAX.
            // [PAIN] #52: a FillRectangle with an infinite edge is CULLED
            // whole on some drivers - the header, the body, the status
            // strip and its rule all drew NOTHING, and no test looked at
            // those strips for two releases. "As wide as the window" is
            // frame_width, which is what the rect means.
            target.rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: frame_width,
                    bottom: HEADER_HEIGHT,
                },
                &target.header,
            );
            target.rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: HEADER_HEIGHT,
                    right: frame_width,
                    bottom: frame_height - STATUS_HEIGHT,
                },
                &target.body,
            );
            target.rt.DrawTextLayout(
                Vector2 {
                    x: MARGIN,
                    y: HEADER_TOP,
                },
                layout,
                &target.ink,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );

            // The canvas: everything between the two strips - the
            // document, and the marker. CLIP: without it a long document
            // paints over the header, and a marker dragged to the edge
            // paints over a strip. Chrome is drawn outside this pair, so
            // nothing in the canvas can ever land on it.
            //
            // The brushes are Target's own, recolored above with the rest
            // - creating one HERE was a `?` inside the clip pair, and an
            // early return between Push and Pop leaves D2D's clip stack
            // unbalanced on top of skipping ValidateRect ([PAIN] #35).
            let body = D2D_RECT_F {
                left: 0.0,
                top: HEADER_HEIGHT,
                right: frame_width,
                bottom: frame_height - STATUS_HEIGHT,
            };
            target
                .rt
                .PushAxisAlignedClip(&body, D2D1_ANTIALIAS_MODE_ALIASED);
            if let Some(doc_layout) = self.doc_layout.as_ref() {
                target.rt.DrawTextLayout(
                    Vector2 {
                        x: MARGIN,
                        y: HEADER_HEIGHT + MARGIN,
                    },
                    doc_layout,
                    &target.doc_ink,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            // The marker, in DIPs: the position is already converted (the
            // airlock did it, from client pixels - [PAIN] #36 was a `+
            // HEADER_HEIGHT` here that drew it 60 DIPs low). The gold fill
            // is EXACTLY the hit-test square, 2r wide, centred on the
            // position; the ink outline is drawn OUTSIDE it, so the gold
            // never shrinks. [PAIN] #56: D2D centres a stroke on the
            // rect's edge, so a stroke drawn on the fill's own rect eats
            // 0.75 DIP of gold on every side and the captured bounding
            // box reads 2 px small at 125% - and a stroke drawn INSIDE
            // eats the whole width. The outline's rect is the fill grown
            // by the full stroke width, so its inner edge lands on the
            // fill's edge.
            if let Some(pos) = frame.last_click {
                let r = app::MARKER_RADIUS;
                let (x, y) = (pos.x, pos.y);
                target.rt.FillRectangle(
                    &D2D_RECT_F {
                        left: x - r,
                        top: y - r,
                        right: x + r,
                        bottom: y + r,
                    },
                    &target.marker,
                );
                const STROKE: f32 = 1.5;
                let o = STROKE / 2.0;
                target.rt.DrawRectangle(
                    &D2D_RECT_F {
                        left: x - r - o,
                        top: y - r - o,
                        right: x + r + o,
                        bottom: y + r + o,
                    },
                    &target.doc_ink,
                    STROKE,
                    None,
                );
            }
            target.rt.PopAxisAlignedClip();

            // The status strip: a rule on top, the header's background
            // (it is chrome, like the header), and the panes laid out
            // left to right with a gap. A pane that would run past the
            // edge is simply not drawn - a status bar never wraps.
            let strip_top = frame_height - STATUS_HEIGHT;
            target.rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: strip_top,
                    right: frame_width,
                    bottom: frame_height,
                },
                &target.header,
            );
            // The rule: a one-DIP line in the header's text colour, faded
            // by drawing it with the ink brush at the theme's header_text
            // - the same edge the header has against the body.
            target.rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: strip_top,
                    right: frame_width,
                    bottom: strip_top + 1.0,
                },
                &target.ink,
            );
            let mut x = MARGIN;
            for (pane, (pane_w, pane_h)) in self.status_layouts.iter().zip(&pane_sizes) {
                if x + pane_w > frame_width - MARGIN {
                    break;
                }
                target.rt.DrawTextLayout(
                    Vector2 {
                        x,
                        y: strip_top + (STATUS_HEIGHT - pane_h) / 2.0,
                    },
                    pane,
                    &target.ink,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                x += pane_w + MARGIN;
            }

            // Unlike GDI's BeginPaint/EndPaint, BeginDraw/EndDraw do NOT
            // validate the update region. [PAIN] #12: without this, the
            // window repaints forever, about ninety times a second.
            let _ = ValidateRect(Some(hwnd), None);

            // EndDraw flushes the frame and reports device loss.
            if let Err(e) = target.rt.EndDraw(None, None) {
                if e.code() == D2DERR_RECREATE_TARGET {
                    // The device is gone: everything device-dependent is
                    // garbage. Drop it and report; the airlock invalidates
                    // and the next frame rebuilds (see wndproc, WM_PAINT).
                    self.target = None;
                }
                return Err(e);
            }
        }
        Ok(())
    }

    /// Rebuilds the device-dependent half after device loss.
    pub(super) fn recreate(&mut self, hwnd: HWND) -> Result<()> {
        let Some(pixels) = client_px(hwnd)? else {
            return Ok(());
        };
        self.target = None;
        self.create_target(hwnd, pixels)
    }
}

fn make_text_format(dwrite: &IDWriteFactory, size: f32) -> Result<IDWriteTextFormat> {
    // SAFETY: plain DWrite call; None = the system font collection.
    unsafe {
        dwrite.CreateTextFormat(
            w!("Segoe UI"),
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )
    }
}

/// The client area in pixels, or None when there is nothing to draw
/// (the window is minimized).
fn client_px(hwnd: HWND) -> Result<Option<D2D_SIZE_U>> {
    let mut rect = RECT::default();
    // SAFETY: out-pointer to an initialized local.
    unsafe { GetClientRect(hwnd, &mut rect)? };
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    if w <= 0 || h <= 0 {
        return Ok(None);
    }
    Ok(Some(D2D_SIZE_U {
        width: w as u32,
        height: h as u32,
    }))
}

#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    // These run headless: the factories and text layouts need no window.
    // Only the render target does, and it is never created in tests.

    use super::*;
    use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS;

    #[test]
    fn the_renderer_starts_without_a_target_or_layout() {
        let r = D2dRenderer::new().expect("D2D and DWrite factories");
        assert!(r.target.is_none());
        assert!(r.layout.is_none());
        // No target and no window: GetDpiForWindow(null) returns 0, which
        // must fall back to 96 rather than become a division by zero.
        assert_eq!(r.dpi(HWND(std::ptr::null_mut())), (96.0, 96.0));
    }

    #[test]
    fn a_layout_is_built_without_a_target() {
        let mut r = D2dRenderer::new().expect("factories");
        let f = Frame {
            header_text: "hello".encode_utf16().collect(),
            last_click: None,
            doc_text: Vec::new(),
            status: Vec::new(),
            theme: app::LIGHT,
        };
        r.layout(&f, 300.0, 300.0).expect("layout");
        assert!(r.layout.is_some());
    }

    /// The upgrade hook, demonstrated: geometry off the retained layout,
    /// no window in sight. This is how a caret or a scrollbar gets built.
    #[test]
    fn the_retained_layout_reports_its_geometry() {
        let mut r = D2dRenderer::new().expect("factories");
        let f = Frame {
            header_text: "the quick brown fox".encode_utf16().collect(),
            last_click: None,
            doc_text: Vec::new(),
            status: Vec::new(),
            theme: app::LIGHT,
        };
        r.layout(&f, 120.0, 300.0).expect("layout"); // narrow enough to wrap
        let layout = r.layout.as_ref().unwrap();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: out-pointer to an initialized local.
        let _ = unsafe { layout.GetMetrics(&mut metrics) };
        assert!(metrics.width > 0.0);
        assert!(
            metrics.height > HEADER_FONT_SIZE,
            "wrapped to more than one line"
        );
    }
}
