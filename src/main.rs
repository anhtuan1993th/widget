// Never spawn a console/terminal window on Windows.
#![windows_subsystem = "windows"]

mod autostart;
mod lunar;
mod metrics;
mod render;

use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, GetWindowLongPtrW,
    IsWindowVisible, KillTimer, LoadCursorW, LoadIconW, LoadImageW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage,
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HICON, HWND_NOTOPMOST, HWND_TOPMOST,
    IDC_ARROW, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE,
    SW_SHOWNOACTIVATE, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CAPTURECHANGED,
    WM_CREATE, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use lunar::get_local_date_info;
use metrics::{start_sampler, SystemStats};
use render::{Renderer, UiState, CARD_W, PAD_X, WIN_W};

const CLASS_NAME: PCWSTR = w!("AeroPulseWidgetWindowClass");
const WINDOW_TITLE: PCWSTR = w!("AeroPulse Widget");

const WM_APP_STATS: u32 = WM_APP + 1;
const WM_APP_TRAY: u32 = WM_APP + 2;
const WM_APP_SHOW: u32 = WM_APP + 3;

const TIMER_ANIM: usize = 1;
const TIMER_CALENDAR: usize = 2;

const CMD_TOGGLE_VISIBLE: usize = 1001;
const CMD_TOGGLE_EXPAND: usize = 1002;
const CMD_ALWAYS_ON_TOP: usize = 1003;
const CMD_AUTOSTART: usize = 1004;
const CMD_RESET_POS: usize = 1005;
const CMD_EXIT: usize = 1006;

const EDGE_MARGIN_DIP: i32 = 16;

struct AppController {
    hwnd: HWND,
    scale: f32,
    win_x: i32,
    win_y: i32,
    always_on_top: bool,
    visible: bool,
    ui: UiState,
    stats: SystemStats,
    shared_stats: Arc<Mutex<SystemStats>>,
    renderer: Renderer,
    tray_icon: HICON,
    taskbar_created_msg: u32,
    anim_running: bool,
    tracking_mouse: bool,
    drag_active: bool,
    down_kind: HitKind,
    down_screen: POINT,
    down_win_x: i32,
    down_win_y: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HitKind {
    None,
    Pill,
    CardHeader,
    CollapseBtn,
}

impl AppController {
    fn sync_window_size_and_clamp(&mut self) {
        let px_w = (WIN_W * self.scale).ceil() as i32;
        let px_h = (self.ui.total_logical_height(self.stats.disks.len()) * self.scale).ceil() as i32;

        // Clamp inside the current monitor's working area.
        let hmon = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
            let wa = mi.rcWork;
            let max_x = (wa.right - px_w).max(wa.left);
            let max_y = (wa.bottom - px_h).max(wa.top);
            self.win_x = self.win_x.clamp(wa.left, max_x);
            self.win_y = self.win_y.clamp(wa.top, max_y);
        }

        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                self.win_x,
                self.win_y,
                px_w,
                px_h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn move_to_top_right(&mut self) {
        let hmon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
            let wa = mi.rcWork;
            let margin = (EDGE_MARGIN_DIP as f32 * self.scale).round() as i32;
            let card_px = ((CARD_W + PAD_X) * self.scale).round() as i32;
            self.win_x = wa.right - card_px - margin;
            self.win_y = wa.top + margin - (render::PAD_TOP * self.scale).round() as i32;
        }
        self.sync_window_size_and_clamp();
        self.render_now();
    }

    fn render_now(&mut self) {
        let date = get_local_date_info();
        self.renderer.render(
            self.hwnd,
            self.win_x,
            self.win_y,
            self.scale,
            &mut self.ui,
            &self.stats,
            &date,
        );
    }

    fn start_anim_timer(&mut self) {
        if !self.anim_running {
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_ANIM, 16, None);
            }
            self.anim_running = true;
        }
    }

    fn stop_anim_timer(&mut self) {
        if self.anim_running {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_ANIM);
            }
            self.anim_running = false;
        }
    }

    fn toggle_expanded(&mut self) {
        self.ui.expanded = !self.ui.expanded;
        self.start_anim_timer();
    }

    fn set_visible(&mut self, show: bool) {
        self.visible = show;
        unsafe {
            let _ = ShowWindow(self.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
        if show {
            self.sync_window_size_and_clamp();
            self.render_now();
        }
    }

    fn toggle_always_on_top(&mut self) {
        self.always_on_top = !self.always_on_top;
        let z = if self.always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(z),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn hit_test_dip(&self, x_px: i32, y_px: i32) -> HitKind {
        let x = x_px as f32 / self.scale;
        let y = y_px as f32 / self.scale;
        if self.ui.expanded && self.ui.collapse_btn_rect.contains(x, y) {
            HitKind::CollapseBtn
        } else if self.ui.pill_rect.contains(x, y) {
            HitKind::Pill
        } else if self.ui.expanded && self.ui.card_header_rect.contains(x, y) {
            HitKind::CardHeader
        } else {
            HitKind::None
        }
    }

    fn add_tray_icon(&self) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: self.tray_icon,
            ..Default::default()
        };
        let tip: Vec<u16> = "AeroPulse Widget".encode_utf16().collect();
        let copy_len = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    fn remove_tray_icon(&self) {
        let nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    fn show_context_menu(&mut self) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };

            let vis_label = if IsWindowVisible(self.hwnd).as_bool() {
                w!("Ẩn widget")
            } else {
                w!("Hiện widget")
            };
            let exp_label = if self.ui.expanded {
                w!("Thu gọn (Mini Pill)")
            } else {
                w!("Mở rộng bảng điều khiển")
            };

            let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_VISIBLE, vis_label);
            let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_EXPAND, exp_label);
            let _ = AppendMenuW(
                menu,
                MF_STRING | if self.always_on_top { MF_CHECKED } else { MF_UNCHECKED },
                CMD_ALWAYS_ON_TOP,
                w!("Luôn ở trên cùng"),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING
                    | if autostart::is_enabled() {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    },
                CMD_AUTOSTART,
                w!("Khởi động cùng Windows"),
            );
            let _ = AppendMenuW(menu, MF_STRING, CMD_RESET_POS, w!("Đưa về góc trên bên phải"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, w!("Thoát"));

            // Required by Win32 so clicking outside dismisses the popup menu reliably.
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                None,
                self.hwnd,
                None,
            );
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);

            match cmd.0 as usize {
                CMD_TOGGLE_VISIBLE => {
                    let is_vis = IsWindowVisible(self.hwnd).as_bool();
                    self.set_visible(!is_vis);
                }
                CMD_TOGGLE_EXPAND => {
                    if !IsWindowVisible(self.hwnd).as_bool() {
                        self.set_visible(true);
                    }
                    self.toggle_expanded();
                }
                CMD_ALWAYS_ON_TOP => self.toggle_always_on_top(),
                CMD_AUTOSTART => {
                    let want = !autostart::is_enabled();
                    autostart::set_enabled(want);
                }
                CMD_RESET_POS => {
                    self.set_visible(true);
                    self.move_to_top_right();
                }
                CMD_EXIT => {
                    self.remove_tray_icon();
                    PostQuitMessage(0);
                }
                _ => {}
            }
        }
    }
}

fn load_app_icon() -> HICON {
    unsafe {
        if let Ok(hmod) = GetModuleHandleW(None) {
            if let Ok(handle) = LoadImageW(
                Some(hmod.into()),
                PCWSTR(1usize as *const u16),
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTSIZE | LR_SHARED,
            ) {
                return HICON(handle.0);
            }
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

#[inline]
fn lparam_xy(lparam: LPARAM) -> (i32, i32) {
    let raw = lparam.0 as u32;
    let x = (raw & 0xFFFF) as i16 as i32;
    let y = ((raw >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppController;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let app = &mut *ptr;

    if msg == app.taskbar_created_msg && app.taskbar_created_msg != 0 {
        app.add_tray_icon();
        return LRESULT(0);
    }

    match msg {
        WM_CREATE => LRESULT(0),

        WM_APP_SHOW => {
            app.set_visible(true);
            LRESULT(0)
        }

        WM_APP_STATS => {
            if let Ok(guard) = app.shared_stats.lock() {
                app.stats = guard.clone();
            }
            if app.ui.step_animation(&app.stats) {
                app.start_anim_timer();
            }
            app.sync_window_size_and_clamp();
            app.render_now();
            LRESULT(0)
        }

        WM_TIMER => {
            if wparam.0 == TIMER_ANIM {
                let more = app.ui.step_animation(&app.stats);
                app.sync_window_size_and_clamp();
                app.render_now();
                if !more {
                    app.stop_anim_timer();
                }
            } else if wparam.0 == TIMER_CALENDAR {
                app.render_now();
            }
            LRESULT(0)
        }

        WM_MOUSEMOVE => {
            let (x_px, y_px) = lparam_xy(lparam);
            if !app.tracking_mouse {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                app.tracking_mouse = true;
            }

            if app.down_kind == HitKind::Pill || app.down_kind == HitKind::CardHeader {
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    let dx = pt.x - app.down_screen.x;
                    let dy = pt.y - app.down_screen.y;
                    if !app.drag_active && (dx.abs() + dy.abs() > 4) {
                        app.drag_active = true;
                    }
                    if app.drag_active {
                        app.win_x = app.down_win_x + dx;
                        app.win_y = app.down_win_y + dy;
                        app.sync_window_size_and_clamp();
                        app.render_now();
                    }
                }
                return LRESULT(0);
            }

            let hit = app.hit_test_dip(x_px, y_px);
            let hp = hit == HitKind::Pill;
            let hc = hit == HitKind::CollapseBtn;
            if hp != app.ui.hover_pill || hc != app.ui.hover_collapse {
                app.ui.hover_pill = hp;
                app.ui.hover_collapse = hc;
                app.render_now();
            }
            LRESULT(0)
        }

        WM_MOUSELEAVE => {
            app.tracking_mouse = false;
            if app.ui.hover_pill || app.ui.hover_collapse {
                app.ui.hover_pill = false;
                app.ui.hover_collapse = false;
                app.render_now();
            }
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            let (x_px, y_px) = lparam_xy(lparam);
            let hit = app.hit_test_dip(x_px, y_px);
            app.down_kind = hit;
            app.drag_active = false;
            if hit != HitKind::None {
                let _ = GetCursorPos(&mut app.down_screen);
                app.down_win_x = app.win_x;
                app.down_win_y = app.win_y;
                SetCapture(hwnd);
            }
            LRESULT(0)
        }

        WM_LBUTTONUP => {
            let (x_px, y_px) = lparam_xy(lparam);
            let was_drag = app.drag_active;
            let down_kind = app.down_kind;
            app.drag_active = false;
            app.down_kind = HitKind::None;
            let _ = ReleaseCapture();

            if !was_drag {
                let up_hit = app.hit_test_dip(x_px, y_px);
                match (down_kind, up_hit) {
                    (HitKind::Pill, HitKind::Pill) => app.toggle_expanded(),
                    (HitKind::CollapseBtn, HitKind::CollapseBtn) if app.ui.expanded => {
                        app.toggle_expanded();
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }

        WM_CAPTURECHANGED => {
            app.drag_active = false;
            app.down_kind = HitKind::None;
            LRESULT(0)
        }

        WM_RBUTTONUP => {
            app.show_context_menu();
            LRESULT(0)
        }

        WM_APP_TRAY => {
            let event = (lparam.0 as u32) & 0xFFFF;
            if event == WM_LBUTTONUP {
                let is_vis = IsWindowVisible(hwnd).as_bool();
                app.set_visible(!is_vis);
            } else if event == WM_RBUTTONUP {
                app.show_context_menu();
            }
            LRESULT(0)
        }

        WM_DPICHANGED => {
            let new_dpi = (wparam.0 as u32) & 0xFFFF;
            if new_dpi > 0 {
                app.scale = new_dpi as f32 / 96.0;
                let suggested = &*(lparam.0 as *const RECT);
                app.win_x = suggested.left;
                app.win_y = suggested.top;
                app.sync_window_size_and_clamp();
                app.render_now();
            }
            LRESULT(0)
        }

        WM_DISPLAYCHANGE => {
            app.sync_window_size_and_clamp();
            app.render_now();
            LRESULT(0)
        }

        WM_DESTROY => {
            app.stop_anim_timer();
            let _ = KillTimer(Some(hwnd), TIMER_CALENDAR);
            app.remove_tray_icon();
            PostQuitMessage(0);
            LRESULT(0)
        }

        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // Single-instance mutex guard: bring existing instance forward if already running.
        let _mutex = CreateMutexW(None, false, w!("Local\\AeroPulseWidget_SingleInstance_v2"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(existing) = FindWindowW(CLASS_NAME, WINDOW_TITLE) {
                let _ = PostMessageW(Some(existing), WM_APP_SHOW, WPARAM(0), LPARAM(0));
            }
            return;
        }
    }

    autostart::refresh_path();

    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let tray_icon = load_app_icon();
    let renderer = match Renderer::new() {
        Ok(r) => r,
        Err(_) => return,
    };

    let shared_stats = Arc::new(Mutex::new(SystemStats::default()));
    let initial_stats = shared_stats.lock().unwrap().clone();

    let mut controller = Box::new(AppController {
        hwnd: HWND::default(),
        scale: 1.0,
        win_x: 0,
        win_y: 0,
        always_on_top: true,
        visible: true,
        ui: UiState::new(),
        stats: initial_stats,
        shared_stats: Arc::clone(&shared_stats),
        renderer,
        tray_icon,
        taskbar_created_msg: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        anim_running: false,
        tracking_mouse: false,
        drag_active: false,
        down_kind: HitKind::None,
        down_screen: POINT::default(),
        down_win_x: 0,
        down_win_y: 0,
    });

    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            hIcon: tray_icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let ex_style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        let ctrl_ptr = controller.as_mut() as *mut AppController as *const std::ffi::c_void;
        let Ok(hwnd) = CreateWindowExW(
            ex_style,
            CLASS_NAME,
            WINDOW_TITLE,
            WS_POPUP,
            0,
            0,
            WIN_W as i32,
            600,
            None,
            None,
            Some(hinstance.into()),
            Some(ctrl_ptr),
        ) else {
            return;
        };

        controller.hwnd = hwnd;
        let dpi = GetDpiForWindow(hwnd);
        if dpi > 0 {
            controller.scale = dpi as f32 / 96.0;
        }
        controller.move_to_top_right();
        controller.add_tray_icon();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        SetTimer(Some(hwnd), TIMER_CALENDAR, 30_000, None);
    }

    let stop = Arc::new(AtomicBool::new(false));
    let sampler_handle = start_sampler(
        controller.hwnd.0 as isize,
        WM_APP_STATS,
        Arc::clone(&shared_stats),
        Arc::clone(&stop),
    );

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    stop.store(true, Ordering::Relaxed);
    let _ = sampler_handle.join();
    unsafe {
        let _ = DestroyIcon(tray_icon);
    }
}
