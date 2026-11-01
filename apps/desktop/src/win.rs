//! The render window's native surface (ADR 0004, child-window decision): a Rust-owned child
//! window over the centre lane. Its window procedure queues input for the render thread; no
//! JavaScript is involved. Also screen capture for the self-test.

use std::sync::Mutex;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, ScreenToClient, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
    DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetWindowRect, LoadCursorW, PostMessageW, RegisterClassW,
    SetWindowPos, ShowWindow, CS_DBLCLKS, HWND_TOP, IDC_ARROW, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SW_HIDE, WINDOW_EX_STYLE, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS,
    WS_VISIBLE,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Input {
    /// Position and whether Ctrl was held (additive selection).
    Down(f32, f32, bool),
    Up(f32, f32, bool),
    Move(f32, f32),
    DoubleClick(f32, f32),
    /// Position (client px) and notches (positive = away from the user).
    Wheel(f32, f32, f32),
    /// Right-click (released) at a position: the context menu.
    Context(f32, f32),
    Key(u32),
}

/// Input queued by the child's window procedure, drained by the render thread.
pub static INPUT: Mutex<Vec<Input>> = Mutex::new(Vec::new());

/// `MK_CONTROL` in mouse-message `wParam`.
const MK_CONTROL_BIT: usize = 0x0008;
/// `MK_LBUTTON | MK_CONTROL`, for posting a Ctrl-click (self-test).
pub const WP_CTRL_DOWN: usize = 0x0009;
pub const WP_CTRL_UP: usize = 0x0008;

fn xy(lp: LPARAM) -> (f32, f32) {
    (
        (lp.0 & 0xffff) as i16 as f32,
        ((lp.0 >> 16) & 0xffff) as i16 as f32,
    )
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let push = |i: Input| INPUT.lock().unwrap().push(i);
    match msg {
        WM_LBUTTONDOWN => {
            unsafe {
                let _ = SetFocus(Some(hwnd));
                SetCapture(hwnd);
            }
            let (x, y) = xy(lp);
            push(Input::Down(x, y, wp.0 & MK_CONTROL_BIT != 0));
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            unsafe {
                let _ = ReleaseCapture();
            }
            let (x, y) = xy(lp);
            push(Input::Up(x, y, wp.0 & MK_CONTROL_BIT != 0));
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            push(Input::Move(x, y));
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = xy(lp);
            push(Input::Context(x, y));
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = xy(lp);
            push(Input::DoubleClick(x, y));
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
            let (sx, sy) = xy(lp);
            let mut p = POINT {
                x: sx as i32,
                y: sy as i32,
            };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut p);
            }
            push(Input::Wheel(p.x as f32, p.y as f32, delta));
            LRESULT(0)
        }
        WM_KEYDOWN => {
            push(Input::Key(wp.0 as u32));
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut core::ffi::c_void)
}

pub fn create_child(parent: isize) -> Result<isize, String> {
    unsafe {
        let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("PatchWorkRenderSurface"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&class);
        let child = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("PatchWorkRenderSurface"),
            w!(""),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
            0,
            0,
            1,
            1,
            Some(hwnd(parent)),
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| e.to_string())?;
        Ok(child.0 as isize)
    }
}

/// Place the child over the render lane (parent client px), or hide it when the lane is not
/// visible (other tabs), since nothing HTML can draw over it.
pub fn place(child: isize, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        if w <= 0 || h <= 0 {
            let _ = ShowWindow(hwnd(child), SW_HIDE);
        } else {
            let _ = SetWindowPos(
                hwnd(child),
                Some(HWND_TOP),
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

/// Cut `rects` (client px: x, y, w, h) out of the child window's visible region, so the page
/// beneath shows through there (a context menu or the Warnings panel over the render window);
/// none restores the whole window.
pub fn holes(child: isize, rects: &[[i32; 4]]) {
    use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, SetWindowRgn, RGN_DIFF};
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    unsafe {
        if rects.is_empty() {
            SetWindowRgn(hwnd(child), None, true);
            return;
        }
        let mut r = RECT::default();
        if GetClientRect(hwnd(child), &mut r).is_err() {
            return;
        }
        let all = CreateRectRgn(0, 0, r.right, r.bottom);
        for [x, y, w, h] in rects {
            let cut = CreateRectRgn(*x, *y, x + w, y + h);
            let _ = CombineRgn(Some(all), Some(all), Some(cut), RGN_DIFF);
            let _ = DeleteObject(cut.into());
        }
        // The window owns the region from here on.
        SetWindowRgn(hwnd(child), Some(all), true);
    }
}

/// Send input through the child's real window procedure (self-test).
pub fn post(child: isize, msg: u32, wp: usize, x: i32, y: i32) {
    let lp = (((y & 0xffff) << 16) | (x & 0xffff)) as isize;
    unsafe {
        let _ = PostMessageW(Some(hwnd(child)), msg, WPARAM(wp), LPARAM(lp));
    }
}

pub const MSG_DOWN: u32 = WM_LBUTTONDOWN;
pub const MSG_UP: u32 = WM_LBUTTONUP;
pub const MSG_DBLCLK: u32 = WM_LBUTTONDBLCLK;
pub const MSG_KEY: u32 = WM_KEYDOWN;

/// Capture what is on screen inside the window's rectangle (DWM-composited) to a BMP file.
pub fn capture(window: isize, path: &std::path::Path) -> Result<(i32, i32), String> {
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(hwnd(window), &mut r).map_err(|e| e.to_string())?;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        BitBlt(
            mem,
            0,
            0,
            w,
            h,
            Some(screen),
            r.left,
            r.top,
            SRCCOPY | CAPTUREBLT,
        )
        .map_err(|e| e.to_string())?;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        GetDIBits(
            mem,
            bmp,
            0,
            h as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);

        let mut file = Vec::with_capacity(54 + pixels.len());
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&(54 + pixels.len() as u32).to_le_bytes());
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&54u32.to_le_bytes());
        file.extend_from_slice(&40u32.to_le_bytes());
        file.extend_from_slice(&w.to_le_bytes());
        file.extend_from_slice(&(-h).to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&32u16.to_le_bytes());
        file.extend_from_slice(&[0; 24]);
        file.extend_from_slice(&pixels);
        std::fs::write(path, file).map_err(|e| e.to_string())?;
        Ok((w, h))
    }
}

/// The pointer in physical screen pixels and the top-level window under it (0: none).
pub fn cursor_root() -> ((i32, i32), isize) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetCursorPos, WindowFromPoint, GA_ROOT,
    };
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return ((0, 0), 0);
        }
        let under = WindowFromPoint(pt);
        let root = if under.0.is_null() {
            HWND::default()
        } else {
            GetAncestor(under, GA_ROOT)
        };
        ((pt.x, pt.y), root.0 as isize)
    }
}

/// Whether `hwnd` is still a window (a published PatchWork window may have closed).
pub fn alive(hwnd: isize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::IsWindow;
    hwnd != 0 && unsafe { IsWindow(Some(HWND(hwnd as *mut core::ffi::c_void))).as_bool() }
}
