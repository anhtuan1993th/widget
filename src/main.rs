// Never spawn a console/terminal window on Windows.
#![windows_subsystem = "windows"]

mod autostart;
mod lunar;
mod metrics;
mod render;
mod settings;

use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, ReleaseCapture, SetCapture, TrackMouseEvent, UnregisterHotKey, MOD_ALT,
    MOD_NOREPEAT, MOD_SHIFT, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DispatchMessageW, EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetWindow, GetWindowLongPtrW, GetWindowLongW,
    IsWindowVisible, KillTimer, LoadCursorW, LoadIconW, LoadImageW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowLongW, SetWindowPos, ShowWindow, TrackPopupMenu,
    TranslateMessage, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, EVENT_SYSTEM_FOREGROUND,
    GWLP_USERDATA, GWL_EXSTYLE, GW_HWNDNEXT, GW_HWNDPREV, HICON, HWND_BOTTOM, HWND_NOTOPMOST,
    HWND_TOP, HWND_TOPMOST, IDC_ARROW, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED,
    MA_NOACTIVATE, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SET_WINDOW_POS_FLAGS,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOWPOS, WINEVENT_OUTOFCONTEXT, WM_ACTIVATE,
    WM_APP, WM_CAPTURECHANGED, WM_CREATE, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_NCCREATE, WM_NULL, WM_RBUTTONUP, WM_TIMER, WM_WINDOWPOSCHANGING, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

use lunar::get_local_date_info;
use metrics::{start_sampler, SystemStats};
use render::{Renderer, UiState, CARD_W, PAD_X, WIN_W};
use settings::{LayerMode, Settings};

const CLASS_NAME: PCWSTR = w!("AeroPulseWidgetWindowClass");
const WINDOW_TITLE: PCWSTR = w!("AeroPulse Widget");

const WM_APP_STATS: u32 = WM_APP + 1;
const WM_APP_TRAY: u32 = WM_APP + 2;
const WM_APP_SHOW: u32 = WM_APP + 3;
const WM_APP_FG_CHANGED: u32 = WM_APP + 4;

const TIMER_ANIM: usize = 1;
const TIMER_CALENDAR: usize = 2;

const HOTKEY_PEEK_ID: i32 = 1;

const CMD_PEEK: usize = 1000;
const CMD_TOGGLE_VISIBLE: usize = 1001;
const CMD_TOGGLE_EXPAND: usize = 1002;
const CMD_LAYER_DESKTOP: usize = 1003;
const CMD_LAYER_NORMAL: usize = 1004;
const CMD_LAYER_TOPMOST: usize = 1005;
const CMD_AUTOSTART: usize = 1006;
const CMD_RESET_POS: usize = 1007;
const CMD_EXIT: usize = 1008;

const EDGE_MARGIN_DIP: i32 = 16;

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

fn window_class_name(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

fn is_desktop_window(hwnd: HWND) -> bool {
    let cls = window_class_name(hwnd);
    cls == "Progman" || cls == "WorkerW"
}

unsafe extern "system" fn enum_workerw_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if window_class_name(hwnd) == "WorkerW"
        && FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None).is_ok()
    {
        let out = &mut *(lparam.0 as *mut Option<HWND>);
        *out = Some(hwnd);
        return BOOL(0);
    }
    BOOL(1)
}

fn find_desktop_shell() -> Option<HWND> {
    unsafe {
        if let Ok(progman) = FindWindowW(w!("Progman"), None) {
            if !progman.0.is_null()
                && FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None).is_ok()
            {
                return Some(progman);
            }
            let mut worker: Option<HWND> = None;
            let _ = EnumWindows(
                Some(enum_workerw_proc),
                LPARAM(&mut worker as *mut Option<HWND> as isize),
            );
            if worker.is_some() {
                return worker;
            }
            if !progman.0.is_null() {
                return Some(progman);
            }
        } else {
            let mut worker: Option<HWND> = None;
            let _ = EnumWindows(
                Some(enum_workerw_proc),
                LPARAM(&mut worker as *mut Option<HWND> as isize),
            );
            if worker.is_some() {
                return worker;
            }
        }
    }
    None
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    let main_raw = MAIN_HWND.load(Ordering::Relaxed);
    if main_raw != 0 && hwnd.0 as isize != main_raw {
        let _ = PostMessageW(
            Some(HWND(main_raw as *mut std::ffi::c_void)),
            WM_APP_FG_CHANGED,
            WPARAM(hwnd.0 as usize),
            LPARAM(0),
        );
    }
}

struct AppController {
    hwnd: HWND,
    scale: f32,
    win_x: i32,
    win_y: i32,
    layer_mode: LayerMode,
    peeking: bool,
    in_menu: bool,
    desktop_is_fg: bool,
    adjusting_z: bool,
    has_custom_pos: bool,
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
    fn save_settings(&self) {
        settings::save(&Settings {
            layer_mode: self.layer_mode,
            expanded: self.ui.expanded,
            pos: if self.has_custom_pos {
                Some((self.win_x, self.win_y))
            } else {
                None
            },
        });
    }

    /// Returns the HWND to insert after so the widget sits strictly beneath all open apps
    /// yet right above the Desktop wallpaper/icons, or `None` if already in that exact slot.
    fn desktop_insert_after(&self) -> Option<HWND> {
        if let Some(desk) = find_desktop_shell() {
            if let Ok(next) = unsafe { GetWindow(self.hwnd, GW_HWNDNEXT) } {
                if next == desk {
                    return None;
                }
            }
            if let Ok(above) = unsafe { GetWindow(desk, GW_HWNDPREV) } {
                if !above.0.is_null() && above != self.hwnd {
                    return Some(above);
                }
            }
        }
        Some(HWND_BOTTOM)
    }

    fn set_z_order_guarded(&mut self, insert_after: HWND) {
        self.adjusting_z = true;
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        self.adjusting_z = false;
    }

    fn apply_layer_mode(&mut self) {
        match self.layer_mode {
            LayerMode::TopMost => {
                self.set_z_order_guarded(HWND_TOPMOST);
            }
            LayerMode::Normal => {
                self.set_z_order_guarded(HWND_NOTOPMOST);
            }
            LayerMode::Desktop => {
                self.set_z_order_guarded(HWND_NOTOPMOST);
                let fg = unsafe { GetForegroundWindow() };
                self.desktop_is_fg = is_desktop_window(fg);
                if self.desktop_is_fg {
                    self.set_z_order_guarded(HWND_TOP);
                } else if let Some(after) = self.desktop_insert_after() {
                    self.set_z_order_guarded(after);
                }
            }
        }
    }

    fn set_noactivate_ex_style(&self, enable: bool) {
        unsafe {
            let cur = GetWindowLongW(self.hwnd, GWL_EXSTYLE);
            let flag = WS_EX_NOACTIVATE.0 as i32;
            let next = if enable { cur | flag } else { cur & !flag };
            if next != cur {
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, next);
            }
        }
    }

    fn enter_peek(&mut self) {
        if !self.visible {
            self.set_visible(true);
        }
        self.peeking = true;
        self.ui.peeking = true;
        self.set_noactivate_ex_style(false);
        self.set_z_order_guarded(HWND_TOPMOST);
        unsafe {
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.render_now();
    }

    fn exit_peek(&mut self) {
        if !self.peeking {
            return;
        }
        self.peeking = false;
        self.ui.peeking = false;
        self.set_noactivate_ex_style(true);
        self.apply_layer_mode();
        self.render_now();
    }

    fn set_layer_mode(&mut self, mode: LayerMode) {
        if self.peeking {
            self.peeking = false;
            self.ui.peeking = false;
            self.set_noactivate_ex_style(true);
        }
        self.layer_mode = mode;
        self.apply_layer_mode();
        self.save_settings();
        self.render_now();
    }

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
        self.save_settings();
        self.start_anim_timer();
    }

    fn set_visible(&mut self, show: bool) {
        self.visible = show;
        unsafe {
            let _ = ShowWindow(self.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
        if show {
            self.sync_window_size_and_clamp();
            self.apply_layer_mode();
            self.render_now();
        } else if self.peeking {
            self.peeking = false;
            self.ui.peeking = false;
            self.set_noactivate_ex_style(true);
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
        let tip: Vec<u16> = "AeroPulse Widget (Alt+Shift+A: Xem nhanh)".encode_utf16().collect();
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
            let peek_label = if self.peeking {
                w!("Đưa lại xuống dưới (Esc)")
            } else {
                w!("Xem nhanh (Alt+Shift+A)")
            };

            let _ = AppendMenuW(menu, MF_STRING, CMD_PEEK, peek_label);
            let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_VISIBLE, vis_label);
            let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_EXPAND, exp_label);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(
                menu,
                MF_STRING
                    | if self.layer_mode == LayerMode::Desktop {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    },
                CMD_LAYER_DESKTOP,
                w!("Ghim trên Desktop (Dưới các app)"),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING
                    | if self.layer_mode == LayerMode::Normal {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    },
                CMD_LAYER_NORMAL,
                w!("Cửa sổ bình thường"),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING
                    | if self.layer_mode == LayerMode::TopMost {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    },
                CMD_LAYER_TOPMOST,
                w!("Luôn ở trên cùng (Nổi trên app)"),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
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

            // Guard WM_ACTIVATE so opening the context menu doesn't exit Peek prematurely.
            self.in_menu = true;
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
            self.in_menu = false;

            let chosen = cmd.0 as usize;
            match chosen {
                CMD_PEEK => {
                    if self.peeking {
                        self.exit_peek();
                    } else {
                        self.enter_peek();
                    }
                }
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
                CMD_LAYER_DESKTOP => self.set_layer_mode(LayerMode::Desktop),
                CMD_LAYER_NORMAL => self.set_layer_mode(LayerMode::Normal),
                CMD_LAYER_TOPMOST => self.set_layer_mode(LayerMode::TopMost),
                CMD_AUTOSTART => {
                    let want = !autostart::is_enabled();
                    autostart::set_enabled(want);
                }
                CMD_RESET_POS => {
                    self.has_custom_pos = false;
                    self.set_visible(true);
                    self.move_to_top_right();
                    self.save_settings();
                }
                CMD_EXIT => {
                    self.remove_tray_icon();
                    PostQuitMessage(0);
                }
                _ => {}
            }

            // Re-tuck underneath apps if SetForegroundWindow above raised the widget in Desktop mode.
            if self.layer_mode == LayerMode::Desktop && !self.peeking && self.visible && chosen != CMD_EXIT {
                self.apply_layer_mode();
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

        WM_MOUSEACTIVATE => {
            if !app.peeking && app.layer_mode == LayerMode::Desktop {
                return LRESULT(MA_NOACTIVATE as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        WM_WINDOWPOSCHANGING => {
            if app.layer_mode == LayerMode::Desktop
                && !app.peeking
                && !app.adjusting_z
                && !app.desktop_is_fg
            {
                let wp = &mut *(lparam.0 as *mut WINDOWPOS);
                if let Some(after) = app.desktop_insert_after() {
                    wp.hwndInsertAfter = after;
                    wp.flags = SET_WINDOW_POS_FLAGS(wp.flags.0 & !SWP_NOZORDER.0);
                } else {
                    wp.flags = SET_WINDOW_POS_FLAGS(wp.flags.0 | SWP_NOZORDER.0);
                }
            }
            LRESULT(0)
        }

        WM_APP_FG_CHANGED => {
            let fg = HWND(wparam.0 as *mut std::ffi::c_void);
            if app.layer_mode == LayerMode::Desktop && !app.peeking && app.visible {
                let is_desk = is_desktop_window(fg);
                app.desktop_is_fg = is_desk;
                if is_desk {
                    app.set_z_order_guarded(HWND_TOP);
                } else if let Some(after) = app.desktop_insert_after() {
                    app.set_z_order_guarded(after);
                }
            }
            LRESULT(0)
        }

        WM_ACTIVATE => {
            let state = (wparam.0 as u32) & 0xFFFF;
            if state == 0 && app.peeking && !app.in_menu {
                app.exit_peek();
            }
            LRESULT(0)
        }

        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE.0 as usize && app.peeking {
                app.exit_peek();
            }
            LRESULT(0)
        }

        WM_HOTKEY => {
            if wparam.0 as i32 == HOTKEY_PEEK_ID {
                if !app.visible {
                    app.set_visible(true);
                    app.enter_peek();
                } else if app.peeking {
                    app.exit_peek();
                } else if app.layer_mode == LayerMode::TopMost {
                    app.set_visible(false);
                } else {
                    app.enter_peek();
                }
            }
            LRESULT(0)
        }

        WM_APP_SHOW => {
            app.set_visible(true);
            if app.layer_mode == LayerMode::Desktop {
                app.enter_peek();
            }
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

            if was_drag {
                app.has_custom_pos = true;
                app.save_settings();
            } else {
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
                if !is_vis {
                    app.set_visible(true);
                    if app.layer_mode == LayerMode::Desktop {
                        app.enter_peek();
                    }
                } else if app.layer_mode == LayerMode::Desktop {
                    if app.peeking {
                        app.exit_peek();
                    } else {
                        app.enter_peek();
                    }
                } else {
                    app.set_visible(false);
                }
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
            let _ = UnregisterHotKey(Some(hwnd), HOTKEY_PEEK_ID);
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
    let saved = settings::load();

    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let tray_icon = load_app_icon();
    let renderer = match Renderer::new() {
        Ok(r) => r,
        Err(_) => return,
    };

    let shared_stats = Arc::new(Mutex::new(SystemStats::default()));
    let initial_stats = shared_stats.lock().unwrap().clone();

    let mut ui = UiState::new();
    ui.expanded = saved.expanded;
    ui.expand_t = if saved.expanded { 1.0 } else { 0.0 };

    let mut controller = Box::new(AppController {
        hwnd: HWND::default(),
        scale: 1.0,
        win_x: 0,
        win_y: 0,
        layer_mode: saved.layer_mode,
        peeking: false,
        in_menu: false,
        desktop_is_fg: false,
        adjusting_z: false,
        has_custom_pos: saved.pos.is_some(),
        visible: true,
        ui,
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

    let hook: HWINEVENTHOOK;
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

        // Created WITHOUT WS_EX_TOPMOST so default Desktop mode never covers other apps.
        let ex_style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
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
        MAIN_HWND.store(hwnd.0 as isize, Ordering::SeqCst);

        let dpi = GetDpiForWindow(hwnd);
        if dpi > 0 {
            controller.scale = dpi as f32 / 96.0;
        }

        if let Some((px, py)) = saved.pos {
            controller.win_x = px;
            controller.win_y = py;
            controller.sync_window_size_and_clamp();
        } else {
            controller.move_to_top_right();
        }

        controller.apply_layer_mode();
        controller.render_now();
        controller.add_tray_icon();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );

        let _ = RegisterHotKey(
            Some(hwnd),
            HOTKEY_PEEK_ID,
            MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
            b'A' as u32,
        );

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

    MAIN_HWND.store(0, Ordering::SeqCst);
    unsafe {
        if !hook.is_invalid() {
            let _ = UnhookWinEvent(hook);
        }
    }
    stop.store(true, Ordering::Relaxed);
    let _ = sampler_handle.join();
    unsafe {
        let _ = DestroyIcon(tray_icon);
    }
}
