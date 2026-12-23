//! Host another application's own window inside the workbench window.
//!
//! Desktop apps such as DeepSeek Harness desktop and Cursor draw through their
//! own Chromium surfaces behind private URL schemes, so a webview cannot show
//! them. We host their native windows over the page slots.
//!
//! * `find` locates the window by image name (visible top-level windows only).
//! * `attach` saves the original styles and placement, then places the hosted
//!   window in a slot. 360ChromeX uses an owned top-level window for input.
//! * `relayout` follows the slot while the page resizes; `show` toggles it.
//! * `detach` — and `detach_all`, run on exit — hands the window back untouched.
//!
//! Windows destroys both child and owned windows with the host. The exit paths
//! detach first so `release` can restore the original frame, owner and position.

/// One embeddable desktop window, as reported to the frontend.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopWindowInfo {
    /// The image name we matched on (echo of the request).
    pub process_name: String,
    pub pid: u32,
    pub title: String,
    /// Win32 class of the adopted window — what the page shows on hover, so a
    /// wrong pick (splash, helper window) is visible instead of silent.
    pub class: String,
    /// True when the window is currently parented into the workbench.
    pub attached: bool,
    /// Diagnostic code for an adopted window that will not show anything
    /// (`""` = fine): `gone` | `not-child` | `minimized` | `invisible` | `size`.
    /// Empty is the normal case; the page turns the code into a warning chip,
    /// because a blank area with "embedded" next to it is a lie.
    pub warning: String,
}

/// Outcome of a relayout: whether the window is still ours.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopRelayoutResult {
    /// `ok` (moved) | `reparented` (the app un-parented itself, taken back) |
    /// `replaced` (the frame was destroyed, a fresh one was adopted) | `lost`.
    pub state: String,
    pub title: String,
    pub class: String,
    /// Same diagnostic code as `DesktopWindowInfo::warning`.
    pub warning: String,
}

/// One top-level window seen for a process, for troubleshooting. Every window
/// matching the image-name needle is reported, hidden and owned ones included,
/// so "nothing was adopted" can be read off the page instead of guessed at.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopWindowCandidate {
    pub process_name: String,
    pub pid: u32,
    /// Window handle as hex (`0x00010123`) — passed back to adopt that window.
    pub hwnd: String,
    pub class: String,
    pub title: String,
    pub visible: bool,
    pub owned: bool,
    pub area: i64,
    /// Window size in physical px, so the picker can show "W × H" instead of an
    /// opaque area figure.
    pub width: i64,
    pub height: i64,
    /// This handle is the window the auto-pick would adopt right now — the
    /// picker badges it as the recommended choice.
    pub recommended: bool,
    /// This handle is the window embedded right now.
    pub current: bool,
}

/// One desktop app that is running right now and could be hosted here.
///
/// Deliberately one row per *process*, not per window: the app library offers
/// "everything that is running", and a multi-window Electron app must not fill
/// that list with its helper frames.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopRunningApp {
    /// Image name without `.exe` — the key every other command matches on.
    pub process_name: String,
    pub pid: u32,
    /// Representative window handle as hex, for the "open it now" path.
    pub hwnd: String,
    pub title: String,
    pub class: String,
    /// Absolute executable path, so "add from running" keeps a launch target.
    pub exe_path: Option<String>,
    pub visible: bool,
}

#[cfg(windows)]
mod imp {
    use super::{
        DesktopRelayoutResult, DesktopRunningApp, DesktopWindowCandidate, DesktopWindowInfo,
    };
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;
    use tauri::{Emitter, Manager};
    use windows::core::{BOOL, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, SetLastError, ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT, RECT,
        WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        ClientToScreen, RedrawWindow, RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_UPDATENOW,
    };
    use windows::Win32::System::Threading::{
        AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
        PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        keybd_event, GetAsyncKeyState, GetFocus, SetActiveWindow, SetFocus, KEYEVENTF_KEYUP,
        VK_LBUTTON, VK_MENU,
    };
    use windows::Win32::UI::Shell::{
        DefSubclassProc, GetWindowSubclass, RemoveWindowSubclass, SetWindowSubclass,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetClientRect, GetCursorPos, GetForegroundWindow,
        GetGUIThreadInfo, GetParent, GetWindow, GetWindowLongPtrW, GetWindowPlacement,
        GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsChild, IsHungAppWindow,
        IsIconic, IsWindow, IsWindowVisible, IsZoomed, KillTimer, SetForegroundWindow, SetParent,
        SetTimer, SetWindowLongPtrW, SetWindowPlacement, SetWindowPos, ShowWindow, WindowFromPoint,
        GUITHREADINFO, GWLP_HWNDPARENT, GWL_EXSTYLE, GWL_STYLE, GW_OWNER, HWND_TOP,
        SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSENDCHANGING, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE,
        SW_SHOWMAXIMIZED, SW_SHOWNA, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, WA_INACTIVE,
        WINDOWPLACEMENT, WINDOW_LONG_PTR_INDEX, WM_ACTIVATE, WM_LBUTTONDOWN, WM_NCDESTROY,
        WM_PARENTNOTIFY, WM_TIMER, WPF_RESTORETOMAXIMIZED, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN,
        WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_MAXIMIZE, WS_MAXIMIZEBOX, WS_MINIMIZE,
        WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
    };

    /// Below this (physical px²) a window is a helper, not an application frame.
    const MIN_FRAME_AREA: i64 = 30_000;

    /// Raw handles are `*mut c_void`, which is not `Send`, so the registry keeps
    /// them as `isize` and converts at the call site.
    fn as_hwnd(raw: isize) -> HWND {
        HWND(raw as *mut _)
    }

    /// True when the handle is still the live window of the recorded pid.
    ///
    /// `IsWindow` alone lies in one nasty way: after a process dies, Windows
    /// recycles handle values, so a stale map entry can pass the existence
    /// check while pointing at an innocent NEW window — in practice our own
    /// WebView child. Re-parenting or resizing that would lay waste to the
    /// whole workbench, so every consumer pins the check to the recorded pid.
    fn entry_live(hwnd: isize, pid: u32) -> bool {
        let window = as_hwnd(hwnd);
        if !unsafe { IsWindow(Some(window)) }.as_bool() {
            return false;
        }
        let mut live = 0u32;
        unsafe { GetWindowThreadProcessId(window, Some(&mut live)) };
        live == pid
    }

    /// A window we adopted, with everything needed to hand it back as found.
    struct Embedded {
        hwnd: isize,
        pid: u32,
        title: String,
        class: String,
        /// The host window it was parented to (compared on every relayout).
        parent: isize,
        /// Frame/owner state captured at attach time.
        style: isize,
        exstyle: isize,
        owner: isize,
        /// Last visibility WE decided for the window (1 = shown). The picker
        /// dialog uses set_visible(false) while itself on screen; place()
        /// keeps the window hidden until it is flipped back.
        shown: isize,
        /// Input-queue thread of the hosted window, attached to the host
        /// thread's queue at take_over time (0 = same thread / not attached).
        /// release() must detach the pair or the two threads keep sharing
        /// focus state after the window is back on the desktop.
        attached_thread: u32,
        /// The window's original placement, captured before take_over touched
        /// it: a maximized-adopted window must be handed back maximized.
        placement: WINDOWPLACEMENT,
        /// Host left the foreground while this entry was shown. Cleared when
        /// `reactivate` runs after the host returns — HWND focus alone does
        /// not re-activate Chromium's document (see `reactivate`).
        host_was_background: bool,
        /// When this entry was adopted. Startup / launch-embed briefly loses
        /// host FG to the guest; treating that as "was background" would
        /// reactivate (hide) a brand-new embed and race into a black slot.
        attached_at: std::time::Instant,
    }

    /// Append one line to `%TEMP%\ai-workbench-desktop-embed.log` (debug builds
    /// only). The adoption decision is otherwise invisible once the window is
    /// inside the app: this is the only way to see *which* window we took.
    fn debug_log(line: &str) {
        #[cfg(debug_assertions)]
        {
            use std::io::Write;
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(std::env::temp_dir().join("ai-workbench-desktop-embed.log"))
            {
                let _ = writeln!(file, "{line}");
            }
        }
        #[cfg(not(debug_assertions))]
        let _ = line;
    }

    static EMBEDDED: Mutex<Option<HashMap<String, Embedded>>> = Mutex::new(None);
    // A parked frame is independent of the workbench. Keep only its identity
    // and original placement, never resize/focus it from the hosted registry.
    static PARKED: std::sync::LazyLock<Mutex<HashMap<String, Embedded>>> =
        std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

    /// Last `(hwnd, x, y, w, h)` written to the trace, so the 400ms heartbeat
    /// does not flood the log with identical lines. Diagnostic only.
    static LAST_PLACE: Mutex<Option<PlaceKey>> = Mutex::new(None);

    type PlaceKey = (isize, i32, i32, i32, i32);

    /// The last settled rect and whether its nudge has already fired.
    ///
    /// A rapid slot-move run (sidebar toggle animation) can leave Chromium's
    /// compositor anchored to the OLD window position — its content stays
    /// shifted by the move delta (blank strip, clicks land beside the visible
    /// UI) even though the window rect itself converged. The first tick whose
    /// rect repeats (animation settled) gets a 1px out-and-back: two fresh
    /// real WM_WINDOWPOSCHANGED/WM_MOVE pairs on an idle pump re-anchor it.
    ///
    /// The fired flag must survive: clearing the whole state after nudging
    /// re-arms the same rect on the next tick, which made the nudge fire
    /// every other heartbeat forever.
    static NUDGE_STATE: Mutex<Option<(PlaceKey, bool)>> = Mutex::new(None);

    fn nudge_step(state: &mut Option<(PlaceKey, bool)>, key: PlaceKey, show: bool) -> bool {
        match state {
            Some((armed, fired)) if *armed == key => {
                if !show || *fired {
                    return false;
                }
                *fired = true;
                true
            }
            _ => {
                *state = Some((key, false));
                false
            }
        }
    }

    #[cfg(test)]
    mod nudge_tests {
        use super::nudge_step;

        #[test]
        fn settle_nudge_fires_once_per_settled_rect() {
            let mut state = None;
            let first = (1, 10, 20, 30, 40);
            let second = (1, 11, 20, 30, 40);
            let hidden_first = (1, 12, 20, 30, 40);

            assert!(!nudge_step(&mut state, first, true));
            assert!(nudge_step(&mut state, first, true));
            assert!(!nudge_step(&mut state, first, true));

            assert!(!nudge_step(&mut state, second, true));
            assert!(nudge_step(&mut state, second, true));
            assert!(!nudge_step(&mut state, second, true));

            // Hidden windows keep the nudge owed; showing them fires it once.
            assert!(!nudge_step(&mut state, hidden_first, false));
            assert!(nudge_step(&mut state, hidden_first, true));
            assert!(!nudge_step(&mut state, hidden_first, true));
        }
    }

    /// Last `(hwnd, verify-code)` written to the trace, so a persisting warning
    /// is logged once instead of every 400ms heartbeat. Diagnostic only.
    static LAST_WARN: Mutex<Option<(isize, &'static str)>> = Mutex::new(None);

    /// Coalesce reactivation requests from successive relayout ticks.
    static LAST_REACTIVATE_AT: Mutex<Option<HashMap<String, std::time::Instant>>> =
        Mutex::new(None);
    const REACTIVATE_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(400);
    static FOCUS_EPOCH: AtomicU64 = AtomicU64::new(0);

    /// Kept for the existing IPC; the solid Win32 veil was removed after it
    /// could stick on top of the hosted window and leave a permanent black
    /// slot. Slot underlay is CSS `--float-bg` instead.
    pub fn set_veil_bgr(_bgr: u32) {}

    const REACTIVATE_ATTACH_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

    /// Update the sticky "host was background" flag for one heartbeat tick.
    /// Returns whether this tick should kick off `reactivate`.
    ///
    /// Pure so the leave→return path can be unit-tested without Win32.
    fn note_host_foreground(
        host_fg: bool,
        shown: bool,
        owns_focus: bool,
        host_was_background: &mut bool,
    ) -> bool {
        if !shown {
            return false;
        }
        if !host_fg {
            *host_was_background = true;
            return false;
        }
        owns_focus && *host_was_background
    }

    #[cfg(test)]
    mod reactivate_sticky_tests {
        use super::note_host_foreground;

        #[test]
        fn background_then_return_requests_reactivate_once() {
            let mut sticky = false;
            assert!(!note_host_foreground(false, true, false, &mut sticky));
            assert!(sticky);
            assert!(note_host_foreground(true, true, true, &mut sticky));
            // Caller clears sticky after scheduling reactivate; simulate that.
            sticky = false;
            assert!(!note_host_foreground(true, true, true, &mut sticky));
        }

        #[test]
        fn foreground_return_only_reactivates_the_focused_slot() {
            let mut left_background = false;
            let mut right_background = false;
            assert!(!note_host_foreground(
                false,
                true,
                false,
                &mut left_background
            ));
            assert!(!note_host_foreground(
                false,
                true,
                false,
                &mut right_background
            ));

            let right = note_host_foreground(true, true, false, &mut right_background);
            let left = note_host_foreground(true, true, true, &mut left_background);
            assert_eq!((left, right), (true, false));
        }

        #[test]
        fn hidden_entry_never_requests_reactivate() {
            let mut sticky = false;
            assert!(!note_host_foreground(false, false, false, &mut sticky));
            assert!(!sticky);
            sticky = true;
            assert!(!note_host_foreground(true, false, true, &mut sticky));
        }

        #[test]
        fn stay_foreground_without_prior_background_is_quiet() {
            let mut sticky = false;
            assert!(!note_host_foreground(true, true, true, &mut sticky));
            assert!(!sticky);
        }
    }

    /// Last full `EnumWindows` scan per process. relayout's heartbeat asks
    /// every 400ms, but the frame-swap check does not need that rate: a routine
    /// look for a better workspace window every few seconds is enough, while a
    /// broken window (the app hid its splash) is rechecked quickly.
    static FRAME_SCAN_AT: Mutex<Option<HashMap<String, std::time::Instant>>> = Mutex::new(None);

    fn map_key(process: &str) -> String {
        process.trim().to_ascii_lowercase()
    }

    // Keep these frames top-level while following the host slot. 360ChromeX
    // needs native activation; after minimize, Harness (Electron 44) can
    // show only its background if its GPU-backed frame becomes a WS_CHILD.
    fn uses_owned_dock(process_key: &str) -> bool {
        matches!(
            process_key.strip_suffix(".exe").unwrap_or(process_key),
            "360chromex" | "deepseek harness"
        )
    }

    fn dock_owner(hwnd: HWND) -> Option<HWND> {
        unsafe {
            if GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_CHILD.0 as isize != 0 {
                return None;
            }
            GetWindow(hwnd, GW_OWNER).ok()
        }
    }

    fn dock_host_visible(owner: HWND) -> bool {
        unsafe { IsWindowVisible(owner).as_bool() && !IsIconic(owner).as_bool() }
    }

    /// Last "everything running" scan. Shared by the page's status dots and the
    /// app library so a poll burst costs one `EnumWindows`, not one per caller.
    static RUNNING_APPS: Mutex<Option<(std::time::Instant, Vec<DesktopRunningApp>)>> =
        Mutex::new(None);

    fn with_map<R>(f: impl FnOnce(&mut HashMap<String, Embedded>) -> R) -> R {
        let mut guard = EMBEDDED.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(HashMap::new());
        }
        f(guard.as_mut().expect("initialised just above"))
    }

    /// True when a full process window scan is due for `key`. Urgent scans
    /// (blank slot) run at most every 500ms; routine ones every 5s.
    fn frame_scan_due(key: &str, urgent: bool) -> bool {
        let now = std::time::Instant::now();
        let gap = if urgent {
            std::time::Duration::from_millis(500)
        } else {
            std::time::Duration::from_secs(5)
        };
        let mut guard = FRAME_SCAN_AT.lock().unwrap_or_else(|e| e.into_inner());
        let scans = guard.get_or_insert_with(HashMap::new);
        match scans.get(key) {
            Some(last) if now.duration_since(*last) < gap => false,
            _ => {
                scans.insert(key.to_string(), now);
                true
            }
        }
    }

    fn scale_and_hwnd(app: &tauri::AppHandle) -> Result<(HWND, f64), String> {
        let window = app.get_window("main").ok_or("主窗口不存在")?;
        let scale = window.scale_factor().unwrap_or(1.0);
        let raw = window
            .hwnd()
            .map_err(|e| format!("无法获取主窗口句柄: {e}"))?;
        Ok((HWND(raw.0 as *mut _), scale))
    }

    /// Full executable path of a running process, or `None` if it is gone.
    ///
    /// The path (not just the image name) is what the app library needs: an
    /// app added while it is running must still have something to launch next
    /// time, and `matchExe` on the page prefers an explicit path.
    fn image_path(pid: u32) -> Option<String> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        };
        let _ = unsafe { CloseHandle(handle) };
        ok.ok()?;
        if len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }

    /// `D:\apps\Foo Bar\foo.exe` → `foo`. Case-insensitive on the extension:
    /// shortcuts and some installers ship `.EXE`.
    fn stem_of_path(path: &str) -> String {
        let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
        match file
            .strip_suffix(".exe")
            .or_else(|| file.strip_suffix(".EXE"))
        {
            Some(stem) => stem.to_string(),
            None => file.to_string(),
        }
    }

    /// Image name (without extension) of a running process, or `None` if gone.
    fn image_stem(pid: u32) -> Option<String> {
        image_path(pid).map(|path| stem_of_path(&path))
    }

    fn window_area(hwnd: HWND) -> i64 {
        let (w, h) = window_size(hwnd);
        w * h
    }

    fn window_size(hwnd: HWND) -> (i64, i64) {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
            return (0, 0);
        }
        (
            (rect.right - rect.left).max(0) as i64,
            (rect.bottom - rect.top).max(0) as i64,
        )
    }

    fn window_text(hwnd: HWND) -> String {
        let mut buf = [0u16; 512];
        let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..len.clamp(0, buf.len() as i32) as usize])
    }

    fn class_name(hwnd: HWND) -> String {
        let mut buf = [0u16; 256];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..len.clamp(0, buf.len() as i32) as usize])
    }

    /// Our link to the window is gone and nothing took its place.
    fn lost() -> DesktopRelayoutResult {
        DesktopRelayoutResult {
            state: "lost".into(),
            title: String::new(),
            class: String::new(),
            warning: String::new(),
        }
    }

    /// Why the adopted window shows nothing, as a code the page can translate.
    ///
    /// Checked right after adopting (and on every relayout): a window that is
    /// parented but iconic/invisible/zero-sized leaves the slot blank, and the
    /// page would otherwise still claim it is embedded.
    fn verify(hwnd: HWND, parent: HWND) -> &'static str {
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                return "gone";
            }
            if GetParent(hwnd).unwrap_or_default() != parent {
                return "not-child";
            }
            if dock_owner(hwnd) == Some(parent) && !dock_host_visible(parent) {
                return "";
            }
            if IsIconic(hwnd).as_bool() {
                return "minimized";
            }
            if IsZoomed(hwnd).as_bool() {
                return "maximized";
            }
            if !IsWindowVisible(hwnd).as_bool() {
                return "invisible";
            }
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_ok()
                && (rect.right - rect.left < 2 || rect.bottom - rect.top < 2)
            {
                return "size";
            }
        }
        ""
    }

    /// Every top-level window whose owning process image name contains the needle.
    #[derive(Clone)]
    pub(super) struct Candidate {
        hwnd: HWND,
        pid: u32,
        stem: String,
        /// Executable path resolved during the scan, reused when the window is
        /// offered as an "add from running" entry (one `OpenProcess` per pid).
        exe_path: Option<String>,
        class: String,
        title: String,
        visible: bool,
        owned: bool,
        toolwindow: bool,
        /// WS_VISIBLE was observed on a minimized window: `IsWindowVisible`
        /// is true there, which is why the console window slid through the
        /// old main-frame rules.
        iconic: bool,
        /// Raw window style, used to require a real frame border.
        style: isize,
        area: i64,
        /// The window the user is looking at. A multi-window app (VS Code:
        /// welcome + workspace) brings its real frame forward, so the
        /// foreground window is the best guess at "the one worth adopting".
        foreground: bool,
    }

    struct Found {
        hwnd: HWND,
        pid: u32,
        title: String,
        class: String,
        /// The window the user is looking at right now. relayout's
        /// better-workspace swap only follows a frame the app actually raised:
        /// a background helper titled "… — AppName" must never steal the slot.
        foreground: bool,
    }

    struct Ctx {
        /// Lowercased image-name needle. Empty = every process (full scan).
        needle: String,
        out: Vec<Candidate>,
        /// pid → executable path, filled lazily. A full desktop scan walks
        /// dozens of windows per process; `OpenProcess` is not free.
        paths: HashMap<u32, Option<String>>,
    }

    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return BOOL(1);
        }
        let path = ctx
            .paths
            .entry(pid)
            .or_insert_with(|| image_path(pid))
            .clone();
        let Some(path) = path else {
            return BOOL(1);
        };
        let stem = stem_of_path(&path);
        // Substring, not equality: the launcher may be `idea64.exe` while the
        // user (or a shortcut) calls it "idea".
        if !stem.to_ascii_lowercase().contains(&ctx.needle) {
            return BOOL(1);
        }
        let mut buf = [0u16; 256];
        let len = GetClassNameW(hwnd, &mut buf);
        let exstyle = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        ctx.out.push(Candidate {
            hwnd,
            pid,
            stem,
            exe_path: Some(path),
            class: String::from_utf16_lossy(&buf[..len.clamp(0, buf.len() as i32) as usize]),
            title: window_text(hwnd),
            visible: IsWindowVisible(hwnd).as_bool(),
            owned: GetWindow(hwnd, GW_OWNER).is_ok(),
            toolwindow: exstyle & WS_EX_TOOLWINDOW.0 as isize != 0,
            iconic: IsIconic(hwnd).as_bool(),
            style: unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) },
            area: window_area(hwnd),
            foreground: unsafe { GetForegroundWindow() } == hwnd,
        });
        BOOL(1)
    }

    /// A standard Win32 dialog (`#32770`) an Electron/Chromium app throws up
    /// is NEVER its UI frame, and adopting one is actively harmful.
    ///
    /// Electron's real window is always `Chrome_WidgetWin_1`; a `#32770` is a
    /// modal it raised — a certificate/print dialog, or, the one that bit us
    /// here, the "<App> is unavailable / is not responding" error box Windows
    /// (or the shell) shows while the renderer is mid-rebuild. That box has no
    /// Chromium render widget, so it can never take keyboard focus: once it is
    /// embedded, `GetFocus()` on it is always the slot's parent and every
    /// Ctrl+V is dropped (the user's reported symptom), while a right-click
    /// paste on a real frame still worked because that goes through Chromium's
    /// own last-focused element, not the Win32 focus chain. The window-rebuild
    /// churn (`frame gone -> re-adopt`) is exactly when the real frame is
    /// momentarily absent and this decoy is the only thing the scan finds, so
    /// it MUST be rejected or the slot latches onto the error box.
    ///
    /// Scoped to the two dialog classes plus the known crash/unresponsive
    /// titles so an app whose genuine frame happens to be a dialog class is not
    /// swept up by title alone.
    fn is_crash_or_dialog_window(c: &Candidate) -> bool {
        // #32770 = Win32 dialog class, #32768 = menu. Neither renders app UI.
        if matches!(c.class.as_str(), "#32770" | "#32768") {
            return true;
        }
        let title = c.title.to_ascii_lowercase();
        title.contains("is unavailable")
            || title.contains("is not responding")
            || title.contains("no responde")
            || title.contains("未响应")
            || title.contains("无响应")
    }

    /// Helper windows Windows keeps around for every process; never the frame.
    /// A real app frame: visible, unowned, not a tool window, titled, not an
    /// IME/helper class, has a movable frame border, and comfortably larger
    /// than splash- or popup-sized.
    ///
    /// The border requirement is what keeps the adopt churn honest: the
    /// IntelliJ splash (WS_POPUP, no caption), Chromium notification popups
    /// and AWT console windows are all caption-less popups that used to pass
    /// as "main frames" and get re-adopted into the slot in an endless cycle.
    fn looks_like_main_frame(c: &Candidate) -> bool {
        c.visible
            && !c.iconic
            && !c.owned
            && !c.toolwindow
            && !c.title.is_empty()
            && !is_helper_class(&c.class)
            && !is_crash_or_dialog_window(c)
            && c.area >= MIN_FRAME_AREA
            && (c.style & (WS_CAPTION.0 as isize | WS_THICKFRAME.0 as isize)) != 0
    }

    // An iconic window's current rect describes the minimized icon, not its
    // restored frame. Require a normal top-level app frame instead of using
    // its current area. A hidden tray stub or owned dialog must never win.
    fn recoverable_minimized_frame(c: &Candidate) -> bool {
        c.iconic
            && c.visible
            && !c.owned
            && !c.toolwindow
            && !c.title.trim().is_empty()
            && !is_non_ui_window(c)
            && !is_shell_window(c)
            && c.style & WS_CHILD.0 as isize == 0
            && c.style & (WS_CAPTION | WS_THICKFRAME).0 as isize != 0
    }

    /// Same shape as `looks_like_main_frame` but the window is hidden right
    /// now. Only a *workspace-titled* frame qualifies: adopting reveals what we
    /// take, so a hidden splash or bare-name window must never be resurrected
    /// onto the desktop — only the app's real document frame is worth it.
    fn looks_like_main_frame_hidden(c: &Candidate, process: &str) -> bool {
        !c.visible
            && !c.iconic
            && !c.owned
            && !c.toolwindow
            && !is_helper_class(&c.class)
            && !is_crash_or_dialog_window(c)
            && c.area >= MIN_FRAME_AREA
            && (c.style & (WS_CAPTION.0 as isize | WS_THICKFRAME.0 as isize)) != 0
            && (title_is_workspace(&c.title, process)
                // Magpie's main Wails frame keeps the bare app title when hidden.
                // Its tray panel has the same class/title but is a tool window.
                || (c.class == "WailsWebviewWindow" && c.stem.eq_ignore_ascii_case(process)
                    && c.title.trim().eq_ignore_ascii_case(process)
                    && c.style & WS_CHILD.0 as isize == 0
                    && c.style & WS_THICKFRAME.0 as isize != 0))
    }

    fn is_helper_class(class: &str) -> bool {
        matches!(
            class,
            "Default IME"
                | "MSCTFIME UI"
                | "IME"
                | "GDI+ Hook Window Class"
                | "SysShadow"
                | "tooltips_class32"
                | "Windows.UI.Core.CoreWindow"
        ) ||
        // IME candidate/branding windows (e.g. Sogou) never render app content.
        class.contains("Sogou")
            || class.contains("SoPY")
            || class.contains("IME")
            || class.ends_with("HintWnd")
        // tao (Tauri's windowing layer) keeps one event-pump window per thread:
        // `Tao Thread Event Target`, WS_POPUP|WS_VISIBLE, empty title. It is
        // enumerable BEFORE the app's real frame exists, so launch-time picks
        // latched onto it and the real window stayed on the desktop ("did not
        // embed"). It never renders app content, so no rule may adopt it.
        || class == "Tao Thread Event Target"
        || class.starts_with("Tao ")
    }

    /// A window that can never render the app's UI, so it must not be offered
    /// for adoption: Chromium/Electron's background, tray-host and power-message
    /// windows, crash handlers and the DDE server window, plus anything untitled
    /// that the app itself keeps hidden. A real frame is either visible or
    /// titled, so nothing the user could mean is caught here.
    fn is_wails_auxiliary(class: &str, title: &str, stem: &str, toolwindow: bool) -> bool {
        class == "WailsWebviewWindow"
            && (title == "__wails_hidden_mainthread"
                || (toolwindow
                    && stem.eq_ignore_ascii_case("magpie")
                    && title.eq_ignore_ascii_case(stem)))
    }

    fn is_non_ui_window(c: &Candidate) -> bool {
        is_helper_class(&c.class)
            || is_wails_auxiliary(&c.class, &c.title, &c.stem, c.toolwindow)
            || is_crash_or_dialog_window(c)
            || matches!(
                c.class.as_str(),
                "Chrome_WidgetWin_0"
                    | "Electron_NotifyIconHostWindow"
                    | "Base_PowerMessageWindow"
                    | "OleDdeWndClass"
            )
            || c.class.starts_with("crashpad_")
            || (c.title.trim().is_empty() && !c.visible)
    }

    /// A title that names a *document* rather than just the app: VS Code and
    /// other Electron shells title their welcome window with the bare app name
    /// ("Cursor") but a real workspace "‹folder› - Cursor". Preferring the
    /// latter stops the welcome window from being adopted while the workspace
    /// frame — the one the user is actually working in — is left on the desktop.
    fn title_is_workspace(title: &str, process: &str) -> bool {
        let title = title.trim();
        !title.is_empty()
            && !title.eq_ignore_ascii_case(process.trim())
            && (title.contains(" - ") || title.contains(" — ") || title.contains(" – "))
    }

    /// Ranked best-first, for the diagnostics list only: exact image name,
    /// unowned, not a tool window, titled, visible, then largest.
    /// Normalise an executable path for comparison (case and separator only).
    fn normalize_exe_key(path: &str) -> String {
        path.trim().replace('/', "\\").to_ascii_lowercase()
    }

    /// Image name (stem) of the process that actually owns a visible window for
    /// `exe_path`, or `None` when nothing owns one.
    ///
    /// The library derives an app's process name from its `.exe` file name,
    /// which is not always the image name that owns the window: vendor renames,
    /// launchers that hand off to a differently-named binary, and repackaged
    /// Electron builds all break that assumption. Resolving the real owner from
    /// the path the user picked is what lets "start" still find the window.
    pub fn process_for_exe(exe_path: &str) -> Option<String> {
        let target = normalize_exe_key(exe_path);
        if target.is_empty() {
            return None;
        }
        let all = all_candidates();
        let score = |c: &Candidate| (title_is_workspace(&c.title, &c.stem) as u8, c.area);
        let mut best: Option<&Candidate> = None;
        for c in &all {
            let Some(path) = c.exe_path.as_deref() else {
                continue;
            };
            if normalize_exe_key(path) != target {
                continue;
            }
            // Only a frame the user could actually mean: same rules the
            // running-apps list uses, so a helper window cannot win here.
            if !c.visible
                || c.toolwindow
                || c.owned
                || ((c.iconic || c.area <= 0) && !recoverable_minimized_frame(c))
            {
                continue;
            }
            if c.title.trim().is_empty() || is_shell_window(c) || is_non_ui_window(c) {
                continue;
            }
            let better = match best {
                None => true,
                Some(b) => score(c) > score(b),
            };
            if better {
                best = Some(c);
            }
        }
        best.map(|c| c.stem.clone())
    }

    fn candidates(process: &str) -> Vec<Candidate> {
        let needle = process.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let mut ctx = Ctx {
            needle,
            out: Vec::new(),
            paths: HashMap::new(),
        };
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut ctx as *mut Ctx as isize));
        }
        let exact = process.trim().to_string();
        ctx.out.sort_by(|a, b| {
            let rank = |c: &Candidate| {
                (
                    c.stem.eq_ignore_ascii_case(&exact) as u8,
                    (!c.owned) as u8,
                    (!c.toolwindow) as u8,
                    (!c.title.is_empty()) as u8,
                    c.visible as u8,
                    c.area,
                )
            };
            rank(b).cmp(&rank(a))
        });
        ctx.out
    }

    /// Every top-level window on the desktop, unfiltered by process.
    ///
    /// `candidates` deliberately refuses an empty needle (an empty substring
    /// matches everything and the diagnostic list must stay scoped), so the
    /// "what is running" scan builds its own context with `needle = ""`.
    fn all_candidates() -> Vec<Candidate> {
        let mut ctx = Ctx {
            needle: String::new(),
            out: Vec::new(),
            paths: HashMap::new(),
        };
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut ctx as *mut Ctx as isize));
        }
        ctx.out
    }

    /// Shell/OS windows that look like app frames (visible, unowned, big) but
    /// are never something the user means to host.
    fn is_shell_window(c: &Candidate) -> bool {
        matches!(
            c.class.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "ApplicationFrameWindow"
                | "Windows.UI.Core.CoreWindow"
        )
    }

    /// Would this window be worth offering in the "running now" list?
    ///
    /// Slightly looser than `looks_like_main_frame` (an app with an odd frame
    /// style still deserves a row) but strict about the things that only
    /// produce a blank slot: helper classes, crash dialogs, tray hosts, our own
    /// already-parented children and untitled stubs.
    fn is_offerable(c: &Candidate) -> bool {
        if c.iconic {
            return recoverable_minimized_frame(c);
        }
        !is_non_ui_window(c)
            && !is_shell_window(c)
            && !c.title.trim().is_empty()
            // Already one of ours (parented into the workbench) or a control.
            && c.style & (WS_CHILD.0 as isize) == 0
            && (looks_like_main_frame(c)
                || (c.visible
                    && !c.owned
                    && !c.toolwindow
                    // Same untitled-borderless guard as find_window's fallbacks:
                    // a helper popup must not show up as a blank-named app row.
                    && (!c.title.trim().is_empty()
                        || (c.style & (WS_CAPTION.0 as isize | WS_THICKFRAME.0 as isize)) != 0)))
    }

    /// Which of two windows of the same process better represents the app:
    /// a workspace-titled frame beats the bare-name welcome window, the window
    /// the user is looking at beats a background helper, and larger beats
    /// smaller. Mirrors the ranking `find_window` uses.
    fn better_frame(candidate: &Candidate, current: &Candidate) -> bool {
        let key = |c: &Candidate| {
            (
                title_is_workspace(&c.title, &c.stem) as u8,
                c.foreground as u8,
                c.area,
            )
        };
        key(candidate) > key(current)
    }

    /// Every running app that could be hosted here, one row per process.
    ///
    /// Memoised for 1.5s: the page polls it for its status dots and the app
    /// library asks again the moment it opens, so one burst of IPC must not
    /// turn into one `EnumWindows` each.
    pub fn all_running_apps() -> Vec<DesktopRunningApp> {
        const TTL: std::time::Duration = std::time::Duration::from_millis(1500);
        let now = std::time::Instant::now();
        {
            let guard = RUNNING_APPS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((at, cached)) = guard.as_ref() {
                if now.saturating_duration_since(*at) < TTL {
                    return cached.clone();
                }
            }
        }

        let self_pid = std::process::id();
        let mut best: HashMap<String, Candidate> = HashMap::new();
        for c in all_candidates() {
            // Never offer ourselves: the workbench window is not an app to host.
            if c.pid == self_pid || !is_offerable(&c) {
                continue;
            }
            match best.get(&c.stem.to_ascii_lowercase()) {
                Some(current) if !better_frame(&c, current) => {}
                _ => {
                    best.insert(c.stem.to_ascii_lowercase(), c);
                }
            }
        }

        let mut picked: Vec<(bool, DesktopRunningApp)> = best
            .into_values()
            .map(|c| {
                (
                    c.foreground,
                    DesktopRunningApp {
                        process_name: c.stem,
                        pid: c.pid,
                        hwnd: format!("0x{:X}", c.hwnd.0 as usize),
                        title: c.title,
                        class: c.class,
                        exe_path: c.exe_path,
                        visible: c.visible,
                    },
                )
            })
            .collect();
        // Foreground first, then a stable name order: the list is re-read every
        // few seconds and must not reshuffle under the pointer.
        picked.sort_by(|a, b| {
            b.0.cmp(&a.0).then_with(|| {
                a.1.process_name
                    .to_ascii_lowercase()
                    .cmp(&b.1.process_name.to_ascii_lowercase())
            })
        });
        picked.truncate(40);

        let apps: Vec<DesktopRunningApp> = picked.into_iter().map(|(_, app)| app).collect();
        *RUNNING_APPS.lock().unwrap_or_else(|e| e.into_inner()) = Some((now, apps.clone()));
        apps
    }

    /// Why no window could be adopted — spelled out for the page to show.
    fn no_window_message(process: &str) -> String {
        let all = candidates(process);
        if all.is_empty() {
            return format!(
                "[NO_MAIN_WINDOW] 没有找到进程名匹配「{process}」的窗口。确认它已经启动，且进程名与实际窗口一致。"
            );
        }
        let hidden = all.iter().filter(|c| !c.visible).count();
        let sample = all
            .iter()
            .take(3)
            .map(|c| {
                format!(
                    "{}「{}」{}",
                    c.class,
                    c.title,
                    if c.visible { "可见" } else { "隐藏" }
                )
            })
            .collect::<Vec<_>>()
            .join("、");
        format!(
            "[NO_MAIN_WINDOW] 有 {} 个匹配窗口，但没有可接入的主窗口（隐藏 {hidden} 个）：{sample}",
            all.len()
        )
    }

    /// Would a window without the full main-frame shape still be worth
    /// adopting as a fallback? It needs *some* proof of being a real frame: a
    /// title or a border. WS_EX_TOOLWINDOW is the shared fingerprint of helper
    /// windows — tao's event pump AND EchoBird's titled `com.echobird.ai-siw`
    /// window both carry it — so titled or not, a tool window never counts.
    fn stray_frame_ok(c: &Candidate) -> bool {
        !c.toolwindow
            && (!c.title.trim().is_empty()
                || (c.style & (WS_CAPTION.0 as isize | WS_THICKFRAME.0 as isize)) != 0)
    }

    /// The window worth adopting.
    ///
    /// Deliberately conservative, most specific rule first, so the pick is the
    /// app's real frame and not a splash/helper of the same process:
    ///
    /// 1. exact image name + main-frame shape (visible, unowned, not a tool
    ///    window, titled, not an IME helper, big enough)
    /// 2. same shape, any image name
    /// 3. exact image name, visible and unowned
    /// 4. any visible unowned window
    /// 5. any visible window (last resort for odd shells)
    ///
    /// Each rule picks the largest window it allows.
    fn find_window(process: &str) -> Option<Found> {
        let mut all = candidates(process);
        all.retain(|c| !is_non_ui_window(c));
        let exact = process.trim().to_string();
        let is_exact = |c: &Candidate| c.stem.eq_ignore_ascii_case(&exact);
        let pick = |test: &dyn Fn(&Candidate) -> bool| {
            all.iter()
                .filter(|c| test(c))
                // Within a rule prefer the workspace frame over the welcome
                // window, then the window the user is looking at, then size.
                .max_by_key(|c| {
                    (
                        title_is_workspace(&c.title, &exact) as u8,
                        c.foreground as u8,
                        c.area,
                    )
                })
                .cloned()
        };
        // Fallback rules still need *some* proof of a real frame (see
        // `stray_frame_ok`): an untitled borderless popup used to win rule 3
        // while the genuine frame was still initializing.
        let stray_ok = |c: &Candidate| stray_frame_ok(c);
        pick(&|c| is_exact(c) && looks_like_main_frame(c))
            .or_else(|| pick(&|c| is_exact(c) && recoverable_minimized_frame(c)))
            .or_else(|| pick(&|c| looks_like_main_frame(c)))
            .or_else(|| pick(&|c| is_exact(c) && c.visible && !c.owned && !c.iconic && stray_ok(c)))
            .or_else(|| pick(&|c| c.visible && !c.owned && !c.iconic && stray_ok(c)))
            .or_else(|| pick(&|c| c.visible && !c.iconic && stray_ok(c)))
            // Last resort: the app hid its own workspace frame (closed to tray,
            // or the picker hid it). Adopting reveals it again.
            .or_else(|| pick(&|c| is_exact(c) && looks_like_main_frame_hidden(c, &exact)))
            .map(|best| Found {
                hwnd: best.hwnd,
                pid: best.pid,
                title: best.title,
                class: best.class,
                foreground: best.foreground,
            })
    }

    /// Like find_window but only the "main-frame shape" rules. Used when
    /// swapping away a window the app hid itself: it must be replaced by a
    /// genuine frame, never by a last-resort stray.
    fn find_frame(process: &str) -> Option<Found> {
        let mut all = candidates(process);
        all.retain(|c| !is_non_ui_window(c));
        let exact = process.trim().to_string();
        let is_exact = |c: &Candidate| c.stem.eq_ignore_ascii_case(&exact);
        let pick = |test: &dyn Fn(&Candidate) -> bool| {
            all.iter()
                .filter(|c| test(c))
                .max_by_key(|c| {
                    (
                        title_is_workspace(&c.title, &exact) as u8,
                        c.foreground as u8,
                        c.area,
                    )
                })
                .cloned()
        };
        pick(&|c| is_exact(c) && looks_like_main_frame(c))
            .or_else(|| pick(&|c| looks_like_main_frame(c)))
            // A hidden workspace frame counts as a frame too: the app itself hid
            // its main window (tray) and the re-adopt must still find it. relayout
            // only swaps while WE keep the window shown, so this cannot drag the
            // picker's own hidden window back in front of the dialog.
            .or_else(|| pick(&|c| is_exact(c) && looks_like_main_frame_hidden(c, &exact)))
            .map(|best| Found {
                hwnd: best.hwnd,
                pid: best.pid,
                title: best.title,
                class: best.class,
                foreground: best.foreground,
            })
    }

    pub fn describe_candidates(process: &str) -> Vec<DesktopWindowCandidate> {
        let key = map_key(process);
        let current_entry = with_map(|m| {
            m.get(&key)
                .filter(|e| entry_live(e.hwnd, e.pid))
                .map(|e| e.hwnd)
        });
        let current_hwnd = current_entry;
        // What the auto-pick would adopt right now, so the picker can badge it.
        let recommended = find_window(process).map(|f| f.hwnd.0 as isize);
        let mut out: Vec<DesktopWindowCandidate> = candidates(process)
            .into_iter()
            // Helper classes (IME/tooltip/shadow) and non-UI windows (Chromium
            // background, tray host, crash handler…) can never be adopted
            // meaningfully — drop them so the picker stays readable. Same for
            // invisible zero-area stubs: embedding one only yields a blank slot.
            .filter(|c| {
                (current_hwnd == Some(c.hwnd.0 as isize) || !is_non_ui_window(c))
                    && (c.visible || c.area > 0)
            })
            .take(12)
            .map(|c| {
                let (width, height) = window_size(c.hwnd);
                DesktopWindowCandidate {
                    process_name: c.stem,
                    pid: c.pid,
                    hwnd: format!("0x{:X}", c.hwnd.0 as usize),
                    class: c.class,
                    title: c.title,
                    visible: c.visible,
                    owned: c.owned,
                    area: c.area,
                    width,
                    height,
                    recommended: recommended == Some(c.hwnd.0 as isize),
                    current: current_hwnd == Some(c.hwnd.0 as isize),
                }
            })
            .collect();

        // The hosted window is a child of our own window now, so EnumWindows no
        // longer enumerates it — put it back so the picker can mark it as the
        // current window instead of showing only the leftover helper windows.
        if let Some(hwnd) = current_entry {
            let raw = as_hwnd(hwnd);
            let hex = format!("0x{:X}", hwnd as usize);
            if !out.iter().any(|c| c.hwnd == hex) {
                let (width, height) = window_size(raw);
                let mut pid = 0u32;
                unsafe { GetWindowThreadProcessId(raw, Some(&mut pid)) };
                out.insert(
                    0,
                    DesktopWindowCandidate {
                        process_name: process.trim().to_string(),
                        pid,
                        hwnd: hex,
                        class: class_name(raw),
                        title: window_text(raw),
                        visible: unsafe { IsWindowVisible(raw) }.as_bool(),
                        owned: false,
                        area: width * height,
                        width,
                        height,
                        recommended: false,
                        current: true,
                    },
                );
            }
        }
        out
    }

    /// `show` mirrors the entry's last known visibility: the picker dialog
    /// deliberately hides the hosted window (it paints above the webview and
    /// would cover the dialog), and a relayout must not flip it back on.
    fn place(hwnd: HWND, x: f64, y: f64, width: f64, height: f64, scale: f64, show: bool) {
        let mut point = POINT {
            x: (x * scale).round() as i32,
            y: (y * scale).round() as i32,
        };
        let owner = dock_owner(hwnd);
        let (insert_after, z_order) = if let Some(owner) = owner {
            // Top-level windows use screen coordinates. Preserve z-order so
            // a heartbeat cannot raise the workbench over another app.
            if !unsafe { ClientToScreen(owner, &mut point) }.as_bool() {
                return;
            }
            (None, SWP_NOZORDER)
        } else {
            (Some(HWND_TOP), Default::default())
        };
        let (px, py) = (point.x, point.y);
        let pw = ((width * scale).round() as i32).max(1);
        let ph = ((height * scale).round() as i32).max(1);
        let show = show && owner.is_none_or(dock_host_visible);
        let visibility = if show { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
        unsafe {
            // A hung (not-responding) foreign window would stall the whole
            // backend: SetWindowPos synchronously sends it messages that will
            // never be processed while it is busy shutting down. Do not block
            // on it — but do not skip the move either: an app that is still
            // starting is exactly the moment it re-applies its own size, and
            // skipping every tick left the slot half filled until it answered.
            // SWP_ASYNCWINDOWPOS hands the request to the window's own queue.
            if IsHungAppWindow(hwnd).as_bool() {
                let _ = SetWindowPos(
                    hwnd,
                    insert_after,
                    px,
                    py,
                    pw,
                    ph,
                    SWP_NOACTIVATE | z_order | SWP_NOSENDCHANGING | SWP_ASYNCWINDOWPOS | visibility,
                );
                return;
            }
            // Stripping WS_MINIMIZE doesn't clear the window manager's iconic
            // placement. Stage its restore rect while hidden; only a requested
            // reveal may restore it. Never touch a user's visible minimize.
            if IsIconic(hwnd).as_bool()
                && GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_VISIBLE.0 as isize == 0
            {
                let mut wp = WINDOWPLACEMENT {
                    length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                if GetWindowPlacement(hwnd, &mut wp).is_ok() {
                    wp.rcNormalPosition = RECT {
                        left: px,
                        top: py,
                        right: px + pw,
                        bottom: py + ph,
                    };
                    if owner.is_some()
                        && GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize == 0
                    {
                        // Top-level placement uses workspace, not screen coordinates.
                        use windows::Win32::Graphics::Gdi::{
                            GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
                        };
                        let monitor =
                            MonitorFromRect(&wp.rcNormalPosition, MONITOR_DEFAULTTONEAREST);
                        let mut info = MONITORINFO {
                            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        if GetMonitorInfoW(monitor, &mut info).as_bool() {
                            let dx = info.rcMonitor.left - info.rcWork.left;
                            let dy = info.rcMonitor.top - info.rcWork.top;
                            wp.rcNormalPosition.left += dx;
                            wp.rcNormalPosition.right += dx;
                            wp.rcNormalPosition.top += dy;
                            wp.rcNormalPosition.bottom += dy;
                        }
                    }
                    wp.flags = Default::default();
                    wp.showCmd = if show { SW_SHOWNOACTIVATE } else { SW_HIDE }.0 as u32;
                    let _ = SetWindowPlacement(hwnd, &wp);
                }
            }
            let key = (hwnd.0 as isize, px, py, pw, ph);
            // `SWP_NOSENDCHANGING` is what actually keeps a hosted window at the
            // slot size: a Tauri/Electron shell re-asserting its own frame edits
            // WINDOWPOS inside its `WM_WINDOWPOSCHANGING` handler, silently
            // undoing the size we just set. The window stayed parented but
            // visibly too small — the "it is in the page but not really
            // embedded" symptom.
            let flags = SWP_NOACTIVATE | z_order | SWP_NOSENDCHANGING | visibility;
            let _ = SetWindowPos(hwnd, insert_after, px, py, pw, ph, flags);
            // Confirm the write landed: some shells clamp the size once while
            // starting up even with the message suppressed. One retry wins that
            // race; the 400ms heartbeat repairs anything that happens later.
            let mut check = RECT::default();
            if GetWindowRect(hwnd, &mut check).is_ok()
                && ((check.right - check.left - pw).abs() > 2
                    || (check.bottom - check.top - ph).abs() > 2)
            {
                let _ = SetWindowPos(hwnd, insert_after, px, py, pw, ph, flags);
            }
            // A window adopted while maximized (Chromium re-asserts its own
            // maximized placement from inside the WM_WINDOWPOSCHANGING sync of
            // our SetWindowPos above) keeps fighting every subsequent place:
            // the rect we just wrote is replaced by the maximized screen rect
            // on the next sync, so the slot drifts and will not come back even
            // through re-attach. Force the normal placement, re-place, and
            // repaint the invalidated slot. The window is a hidden/child window
            // here, so no restore flash can reach the desktop.
            if IsZoomed(hwnd).as_bool() {
                let mut wp = WINDOWPLACEMENT {
                    length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                if GetWindowPlacement(hwnd, &mut wp).is_ok() {
                    wp.showCmd = SW_SHOWNORMAL.0 as u32;
                    let _ = SetWindowPlacement(hwnd, &wp);
                    let _ = SetWindowPos(
                        hwnd,
                        insert_after,
                        px,
                        py,
                        pw,
                        ph,
                        SWP_NOACTIVATE | z_order | visibility,
                    );
                }
                let _ = RedrawWindow(
                    Some(hwnd),
                    None,
                    None,
                    RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW,
                );
            }
            // Settle nudge (see NUDGE_STATE): arm on every changed rect, fire
            // once on the first unchanged tick while the window is shown.
            let settled = NUDGE_STATE
                .lock()
                .map(|mut g| nudge_step(&mut g, key, show))
                .unwrap_or(false);
            if settled && owner.is_none() {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    px - 1,
                    py,
                    pw,
                    ph,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                let _ = SetWindowPos(hwnd, None, px, py, pw, ph, SWP_NOACTIVATE | SWP_NOZORDER);
                debug_log(&format!("place 0x{:X} settle nudge", key.0));
            }
            // Diagnostic (temp): target vs actual rect, plus the live display
            // state. Throttled on unchanged target so the 400ms heartbeat does
            // not flood the log; a persistent mismatch (drift) re-logs.
            let key = (hwnd.0 as isize, px, py, pw, ph);
            let mut actual = RECT::default();
            let measured = GetWindowRect(hwnd, &mut actual).is_ok();
            let mut origin = POINT::default();
            let host = GetParent(hwnd).unwrap_or_default();
            let in_client = !host.is_invalid() && ClientToScreen(host, &mut origin).as_bool();
            let mut client = RECT::default();
            let client_size = if !host.is_invalid() && GetClientRect(host, &mut client).is_ok() {
                format!("client=({},{})", client.right, client.bottom)
            } else {
                "client=(?,?)".into()
            };
            if owner.is_some() {
                origin = POINT::default();
            }
            let (ax, ay, aw, ah) = (
                actual.left - origin.x,
                actual.top - origin.y,
                actual.right - actual.left,
                actual.bottom - actual.top,
            );
            let drifted = measured && in_client && (ax, ay, aw, ah) != (px, py, pw, ph);
            let changed = LAST_PLACE
                .lock()
                .map(|mut g| {
                    let changed = *g != Some(key);
                    if changed {
                        *g = Some(key);
                    }
                    changed
                })
                .unwrap_or(true);
            if changed || drifted {
                debug_log(&format!(
                    "place 0x{:X} target=({px},{py},{pw},{ph}) dpr={scale:.2} actual=({ax},{ay},{aw},{ah}) {client_size} zoomed={} iconic={} show={show}",
                    key.0,
                    IsZoomed(hwnd).as_bool(),
                    IsIconic(hwnd).as_bool(),
                ));
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ReleaseIntent {
        ReturnToDesktop, // User expects to see and use the same window now.
        Park,            // Leave the route: standalone, minimized without activation.
        Cleanup,         // Restore the placement saved at takeover, including minimized.
        Retire,          // Don't reveal a hidden frame replaced by the app.
    }

    fn release(entry: &Embedded, intent: ReleaseIntent) -> Result<(), String> {
        let hwnd = as_hwnd(entry.hwnd);
        let reveal = intent == ReleaseIntent::ReturnToDesktop;
        if !entry_live(entry.hwnd, entry.pid) {
            return if reveal {
                Err("接入的窗口已经关闭".into())
            } else {
                Ok(())
            };
        }
        let docked = dock_owner(hwnd) == Some(as_hwnd(entry.parent));
        unsafe {
            if intent == ReleaseIntent::Park {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            // Detach the input queues first, while the window is still ours:
            // the two threads must stop sharing focus/activation state before
            // the window is a top-level frame again.
            if entry.attached_thread != 0 {
                let host_thread = GetWindowThreadProcessId(as_hwnd(entry.parent), None);
                if host_thread != 0 && host_thread != entry.attached_thread {
                    let _ = AttachThreadInput(entry.attached_thread, host_thread, false);
                }
            }
            if docked {
                set_style_checked(hwnd, GWLP_HWNDPARENT, entry.owner)?;
            } else if GetParent(hwnd).ok() == Some(as_hwnd(entry.parent)) {
                SetParent(hwnd, None).map_err(|e| e.to_string())?;
            }
            let visible_style = GetWindowLongPtrW(hwnd, GWL_STYLE)
                | if intent == ReleaseIntent::Cleanup {
                    entry.style
                } else {
                    0
                };
            // During a route exit the first visible desktop state must be
            // minimized. Let SetWindowPlacement show it in that state; setting
            // WS_VISIBLE here would briefly reveal a normal standalone frame.
            let visible = reveal
                || (intent != ReleaseIntent::Park && visible_style & WS_VISIBLE.0 as isize != 0);
            // Let SetWindowPlacement perform the actual maximize/minimize
            // transition; pre-setting WS_MAXIMIZE can leave a slot-sized
            // window that Windows already considers maximized.
            let frame = entry.style & !((WS_VISIBLE | WS_MAXIMIZE | WS_MINIMIZE).0 as isize);
            let style = frame | if visible { WS_VISIBLE.0 as isize } else { 0 };
            set_style_checked(hwnd, GWL_STYLE, style)?;
            set_style_checked(hwnd, GWL_EXSTYLE, entry.exstyle)?;
            if !docked && entry.owner != 0 {
                set_style_checked(hwnd, GWLP_HWNDPARENT, entry.owner)?;
            }
            // Restore the ORIGINAL placement, not just style bits: a window
            // adopted maximized had its placement forced to normal for the
            // embed; handing it back with a restored WS_MAXIMIZE style bit but
            // a normal placement is the exact mismatch that used to cause the
            // slot drift.
            let mut placement = entry.placement;
            placement.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            if reveal {
                // GetWindowPlacement returns SHOWMINIMIZED for a taskbar window.
                // Keep its desktop restore bounds, but actually open the frame.
                let maximized = placement.showCmd == SW_SHOWMAXIMIZED.0 as u32
                    || placement.flags.contains(WPF_RESTORETOMAXIMIZED);
                placement.showCmd = if maximized {
                    SW_SHOWMAXIMIZED
                } else {
                    SW_SHOWNORMAL
                }
                .0 as u32;
            } else if intent == ReleaseIntent::Park {
                if placement.showCmd == SW_SHOWMAXIMIZED.0 as u32 {
                    placement.flags |= WPF_RESTORETOMAXIMIZED;
                }
                placement.showCmd =
                    windows::Win32::UI::WindowsAndMessaging::SW_SHOWMINNOACTIVE.0 as u32;
            } else if !visible {
                placement.showCmd = SW_HIDE.0 as u32;
            }
            SetWindowPlacement(hwnd, &placement).map_err(|e| e.to_string())?;
            // Same hang guard as place(): a window that is mid-shutdown can
            // never answer the synchronous messages of SetWindowPos, which
            // would block backend threads until TerminateProcess gets there.
            if !IsHungAppWindow(hwnd).as_bool() {
                // Recalculate decorations only. The slot rect belongs to the
                // host; applying it here would overwrite the desktop placement.
                SetWindowPos(
                    hwnd,
                    if reveal { Some(HWND_TOP) } else { None },
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED
                        | SWP_NOMOVE
                        | SWP_NOSIZE
                        | SWP_NOACTIVATE
                        | if reveal { SWP_SHOWWINDOW } else { SWP_NOZORDER },
                )
                .map_err(|e| e.to_string())?;
                let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
            }
            if reveal {
                if !IsWindowVisible(hwnd).as_bool()
                    || IsIconic(hwnd).as_bool()
                    || GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_CHILD.0 as isize != 0
                    || dock_owner(hwnd) == Some(as_hwnd(entry.parent))
                {
                    return Err("桌面窗口未能显示，请从任务栏或系统托盘打开应用".into());
                }
                // Foreground activation is subject to Windows' focus policy.
                let _ = SetForegroundWindow(hwnd);
            }
        }
        Ok(())
    }

    pub fn find_info(process: &str) -> Option<DesktopWindowInfo> {
        let key = map_key(process);
        let attached = with_map(|m| {
            m.get(&key)
                .map(|e| (e.hwnd, e.pid, e.title.clone(), e.class.clone(), e.parent))
        });
        if let Some((hwnd, pid, title, class, parent)) = attached {
            if entry_live(hwnd, pid) {
                let warning = verify(as_hwnd(hwnd), as_hwnd(parent));
                return Some(DesktopWindowInfo {
                    process_name: process.to_string(),
                    pid,
                    title,
                    class,
                    attached: true,
                    warning: warning.to_string(),
                });
            }
            with_map(|m| {
                m.remove(&key);
            });
        }
        let found = find_window(process)?;
        Some(DesktopWindowInfo {
            process_name: process.to_string(),
            pid: found.pid,
            title: found.title,
            class: found.class,
            attached: false,
            warning: String::new(),
        })
    }

    pub fn list() -> Vec<DesktopWindowInfo> {
        let entries: Vec<(String, isize, u32, String, String, isize)> = with_map(|m| {
            m.iter()
                .map(|(k, e)| {
                    (
                        k.clone(),
                        e.hwnd,
                        e.pid,
                        e.title.clone(),
                        e.class.clone(),
                        e.parent,
                    )
                })
                .collect()
        });
        let mut alive = Vec::new();
        for (key, hwnd, pid, title, class, parent) in entries {
            if entry_live(hwnd, pid) {
                let warning = verify(as_hwnd(hwnd), as_hwnd(parent));
                alive.push(DesktopWindowInfo {
                    process_name: key,
                    pid,
                    title,
                    class,
                    attached: true,
                    warning: warning.to_string(),
                });
            } else {
                with_map(|m| {
                    m.remove(&key);
                });
            }
        }
        alive
    }

    fn contains_focus(hwnd: HWND, focused: HWND) -> bool {
        !focused.is_invalid() && (hwnd == focused || unsafe { IsChild(hwnd, focused).as_bool() })
    }

    fn foreground_focus(parent: HWND) -> Option<HWND> {
        if unsafe { GetForegroundWindow() } != parent {
            return None;
        }
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        unsafe { GetGUIThreadInfo(0, &mut info) }.ok()?;
        Some(info.hwndFocus)
    }

    const PANE_FOCUS_SUBCLASS: usize = 1;

    fn clear_background_focus(parent: HWND) {
        with_map(|entries| {
            for entry in entries
                .values_mut()
                .filter(|entry| entry.parent == parent.0 as isize)
            {
                entry.host_was_background = false;
            }
        });
    }

    struct PaneClickWatch {
        click: Cell<Option<POINT>>,
        app: tauri::AppHandle,
    }

    fn focus_clicked_pane(app: &tauri::AppHandle, parent: HWND, point: POINT) {
        let Some(focused) = foreground_focus(parent) else {
            return;
        };
        clear_background_focus(parent);
        let hit = unsafe { WindowFromPoint(point) };
        let pane = with_map(|entries| {
            entries
                .iter()
                .find(|(_, entry)| {
                    entry.parent == parent.0 as isize
                        && entry.shown != 0
                        && contains_focus(as_hwnd(entry.hwnd), hit)
                })
                .map(|(process, entry)| {
                    (
                        process.clone(),
                        entry.hwnd,
                        entry.pid,
                        entry.attached_thread,
                    )
                })
        });
        let Some((process, raw, pid, child_thread)) = pane else {
            return;
        };
        let _ = app.emit(
            "desktop-embed-focused",
            serde_json::json!({ "processName": process }),
        );
        let hwnd = as_hwnd(raw);
        if contains_focus(hwnd, focused) || !entry_live(raw, pid) || dock_owner(hwnd).is_some() {
            return;
        }
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsHungAppWindow(hwnd).as_bool() {
                return;
            }
            // Keep the original click and the renderer's selected editor
            // intact. A hide/show here can blur the input immediately after
            // the click made it active.
            let _ = ensure_queue_shared(parent, hwnd, child_thread);
            let _ = SetFocus(Some(hwnd));
        }
    }

    unsafe extern "system" fn pane_focus_proc(
        parent: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        subclass: usize,
        data: usize,
    ) -> LRESULT {
        let watch = &*(data as *const PaneClickWatch);
        let click = &watch.click;
        if msg == WM_NCDESTROY {
            let _ = KillTimer(Some(parent), data);
            let _ = RemoveWindowSubclass(parent, Some(pane_focus_proc), subclass);
            drop(Box::from_raw(data as *mut PaneClickWatch));
        } else if msg == WM_ACTIVATE && wparam.0 as u16 as u32 == WA_INACTIVE {
            FOCUS_EPOCH.fetch_add(1, Ordering::Relaxed);
            click.set(None);
            let _ = KillTimer(Some(parent), data);
            // A dock receives its own activation, not WM_PARENTNOTIFY. In
            // split view, select the app the user actually clicked, just as
            // for child panes, without taking keyboard focus back from it.
            let next = as_hwnd(lparam.0);
            if !next.is_invalid() && dock_owner(next) == Some(parent) {
                let process = with_map(|entries| {
                    entries
                        .iter()
                        .find(|(_, e)| {
                            e.parent == parent.0 as isize && e.hwnd == lparam.0 && e.shown != 0
                        })
                        .map(|(name, _)| name.clone())
                });
                if let Some(process) = process {
                    let _ = watch.app.emit(
                        "desktop-embed-focused",
                        serde_json::json!({ "processName": process }),
                    );
                }
            }
        } else if msg == WM_LBUTTONDOWN
            || (msg == WM_PARENTNOTIFY && wparam.0 as u16 as u32 == WM_LBUTTONDOWN)
        {
            // WM_PARENTNOTIFY reaches the native host for clicks the Tauri
            // WebView never sees. Cancel older keyboard-only recovery before
            // the foreign app processes this click.
            FOCUS_EPOCH.fetch_add(1, Ordering::Relaxed);
            if GetForegroundWindow() == parent {
                clear_background_focus(parent);
            }
            let mut point = POINT::default();
            if GetCursorPos(&mut point).is_ok() {
                click.set(Some(point));
                let _ = SetTimer(Some(parent), data, 10, None);
            }
        } else if msg == WM_TIMER && wparam.0 == data {
            if GetAsyncKeyState(i32::from(VK_LBUTTON.0)) >= 0 {
                let _ = KillTimer(Some(parent), data);
                if let Some(point) = click.take() {
                    focus_clicked_pane(&watch.app, parent, point);
                }
            }
            return LRESULT(0);
        }
        DefSubclassProc(parent, msg, wparam, lparam)
    }

    fn watch_pane_clicks(app: &tauri::AppHandle, parent: HWND) {
        unsafe {
            if GetWindowSubclass(parent, Some(pane_focus_proc), PANE_FOCUS_SUBCLASS, None).as_bool()
            {
                return;
            }
            let click = Box::into_raw(Box::new(PaneClickWatch {
                click: Cell::new(None),
                app: app.clone(),
            }));
            if !SetWindowSubclass(
                parent,
                Some(pane_focus_proc),
                PANE_FOCUS_SUBCLASS,
                click as usize,
            )
            .as_bool()
            {
                drop(Box::from_raw(click));
                debug_log("could not watch embedded pane clicks");
            }
        }
    }

    /// Re-send `WM_SETFOCUS` to the hosted window.
    ///
    /// `SetFocus` alone can be a no-op from the app's point of view: the
    /// message only re-registers the app's input when the window cycles
    /// hide → focus → show (an already-visible focused window shown with
    /// `SW_SHOWNOACTIVATE` receives nothing — the same recipe as the show
    /// path in `set_visible`, which is the one that empirically works).
    /// Never sleeps: callers pace retries from background threads.
    /// Returns whether the window ended up holding the (shared) queue focus.
    fn sync_hosted_focus(hwnd: HWND, attached: bool) -> bool {
        unsafe {
            // Never resurrect a window the page hid on purpose (picker dialog,
            // tab switch): the show below would paint it over the webview.
            if !IsWindowVisible(hwnd).as_bool() || IsHungAppWindow(hwnd).as_bool() {
                return false;
            }
            // Already holding focus: the cycle below is pure flicker — hide,
            // show, no state changed. That was the double blink on every tab
            // switch (show → focus cycle → the page's second show → cycle).
            if contains_focus(hwnd, GetFocus()) {
                return true;
            }
            // Flicker-free path: with the input queues shared (the steady
            // state of a hosted window), a direct SetFocus on the visible
            // window delivers WM_SETFOCUS without touching visibility at
            // all. Verify it landed; only fall back to the hide → focus →
            // show cycle when it did not (busy app, attach still failing).
            if attached {
                let _ = SetFocus(Some(hwnd));
                if contains_focus(hwnd, GetFocus()) {
                    return true;
                }
            }
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_HIDEWINDOW,
            );
            let _ = SetFocus(Some(hwnd));
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            contains_focus(hwnd, GetFocus())
        }
    }

    /// Idempotent queue attach (see take_over): safe to call every refocus
    /// round — an already-attached pair just succeeds again. A busy launch
    /// window refuses `AttachThreadInput` for a while ("unread input"), which
    /// is exactly when the app is launched and adopted; retrying here until
    /// it lands is what keeps switching between embedded apps typeable.
    /// Returns whether the hosted window's queue is shared with the host's.
    fn ensure_queue_shared(parent: HWND, hwnd: HWND, child_thread: u32) -> bool {
        if child_thread == 0 {
            return true; // same thread as the host
        }
        let host_thread = unsafe { GetWindowThreadProcessId(parent, None) };
        if host_thread == 0 || host_thread == child_thread {
            return true;
        }
        let ok = unsafe { AttachThreadInput(child_thread, host_thread, true) }.as_bool();
        if !ok {
            debug_log(&format!(
                "queue attach retry failed hwnd=0x{:X}",
                hwnd.0 as usize
            ));
        }
        ok
    }

    /// Make the workbench the foreground/active window, working around the
    /// Windows foreground lock that a freshly launched app leaves behind.
    ///
    /// When we adopt a just-launched app, its window held the foreground and
    /// consumed our foreground rights: a plain `SetForegroundWindow` from the
    /// now-background workbench process fails, activation dangles on a window
    /// that is no longer top-level, and no queue can establish focus — the
    /// embedded app is typing-dead until the user happens to re-activate the
    /// workbench (which is why detach → re-embed "fixes" it). Two documented
    /// unlocks, tried in order: attach to the current foreground queue, then
    /// the ALT-key trick when the foreground is dangling (null/stale).
    fn raise_host(parent: HWND) -> bool {
        unsafe {
            if GetForegroundWindow() == parent {
                return true;
            }
            let this_thread = GetCurrentThreadId();
            let fg = GetForegroundWindow();
            if !fg.is_invalid() {
                let fg_thread = GetWindowThreadProcessId(fg, None);
                let mut attached = false;
                if fg_thread != 0 && fg_thread != this_thread {
                    attached = AttachThreadInput(this_thread, fg_thread, true).as_bool();
                }
                let ok = SetForegroundWindow(parent).as_bool();
                if attached {
                    let _ = AttachThreadInput(this_thread, fg_thread, false);
                }
                if ok {
                    let _ = SetActiveWindow(parent);
                    return true;
                }
            }
            // Foreground dangling (null or a stale child pointer): briefly tap
            // ALT so the system accepts a background process's activation.
            keybd_event(VK_MENU.0 as u8, 0, Default::default(), 0);
            let ok = SetForegroundWindow(parent).as_bool();
            keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
            if ok {
                let _ = SetActiveWindow(parent);
            }
            ok
        }
    }

    /// Give the hosted window keyboard focus when the workbench itself is the
    /// active window.
    ///
    /// Cross-process parenting keeps the hosted window in its own input queue
    /// until the queues are attached (see take_over); even attached, focus
    /// never moves on its own — a freshly embedded app sits there unable to
    /// receive typing until the user clicks it. Hand focus over at the moments
    /// the user's intent is obvious: right after adopting, re-parenting or a
    /// frame swap. Runs on the main thread (focus belongs to the calling
    /// thread's attached queue — the hosted window is attached to the
    /// host/main queue), and guarded on the host being foreground so the 400ms
    /// heartbeat can never yank focus out of the workbench's own inputs.
    ///
    /// Guarded on the host being foreground so the 400ms heartbeat can never
    /// yank focus out of the workbench's own inputs; when the host is NOT in
    /// front (a freshly launched app consumed the foreground), `raise_host`
    /// takes it back with one of the documented unlocks instead of silently
    /// giving up — that bail-out was why launch-embed left the app deaf while
    /// detach → re-embed (user click re-activated the host) worked.
    fn focus_hosted(app: &tauri::AppHandle, parent: HWND, hwnd: HWND, child_thread: u32) {
        // Raw HWND is not Send: carry the handles as isize across the closure.
        let parent_raw = parent.0 as isize;
        let hwnd_raw = hwnd.0 as isize;
        let watch_app = app.clone();
        let _ = app.run_on_main_thread(move || unsafe {
            let parent = as_hwnd(parent_raw);
            let hwnd = as_hwnd(hwnd_raw);
            watch_pane_clicks(&watch_app, parent);
            if GetParent(hwnd).ok() != Some(parent) || IsIconic(hwnd).as_bool() {
                return;
            }
            let fg_before = GetForegroundWindow();
            if dock_owner(hwnd) == Some(parent) {
                if GetForegroundWindow() != hwnd && raise_host(parent) {
                    let _ = SetForegroundWindow(hwnd);
                }
                return;
            }
            let raised = raise_host(parent);
            let nudged = contains_focus(hwnd, GetFocus())
                || sync_hosted_focus(hwnd, ensure_queue_shared(parent, hwnd, child_thread));
            debug_log(&format!(
                "focus 0x{:X} fg_before=0x{:X} raised={raised} focused={} nudged={nudged}",
                hwnd.0 as usize,
                fg_before.0 as usize,
                contains_focus(hwnd, GetFocus())
            ));
        });
    }

    /// Follow-up focus campaign for adoptions that land while the app is still
    /// starting (launch-embed): the first `WM_SETFOCUS` can arrive before the
    /// app's input pipeline is ready, the foreground/activation state can
    /// still be dangling from the takeover, and `AttachThreadInput` can keep
    /// failing while the busy app has unread input. Every round re-tries the
    /// queue attach FIRST (even with the host not in front — the user will
    /// come back and click), then re-nudges, paced from a background thread.
    fn refocus(app: &tauri::AppHandle, parent: HWND, hwnd: HWND, child_thread: u32) {
        if dock_owner(hwnd) == Some(parent) {
            return;
        }
        let app = app.clone();
        let parent_raw = parent.0 as isize;
        let hwnd_raw = hwnd.0 as isize;
        let focus_epoch = FOCUS_EPOCH.load(Ordering::Relaxed);
        std::thread::spawn(move || {
            let mut elapsed = 0u64;
            for at in [300u64, 800, 1600] {
                std::thread::sleep(std::time::Duration::from_millis(at - elapsed));
                elapsed = at;
                if FOCUS_EPOCH.load(Ordering::Relaxed) != focus_epoch
                    || unsafe { GetParent(as_hwnd(hwnd_raw)) }.ok() != Some(as_hwnd(parent_raw))
                {
                    return;
                }
                // Queue attach retry runs on this background thread: it does
                // not need the UI thread, and it must happen even while the
                // user is elsewhere (the guards below would skip the round).
                let attached =
                    ensure_queue_shared(as_hwnd(parent_raw), as_hwnd(hwnd_raw), child_thread);
                let _ = app.run_on_main_thread(move || unsafe {
                    let parent = as_hwnd(parent_raw);
                    let hwnd = as_hwnd(hwnd_raw);
                    if FOCUS_EPOCH.load(Ordering::Relaxed) != focus_epoch
                        || GetParent(hwnd).ok() != Some(parent)
                        || IsIconic(hwnd).as_bool()
                        || IsHungAppWindow(hwnd).as_bool()
                        // The page may have hidden the window meanwhile
                        // (picker open): nudging would show it again.
                        || !IsWindowVisible(hwnd).as_bool()
                    {
                        return;
                    }
                    if GetForegroundWindow() != parent {
                        // The user is elsewhere: nothing to fix here, and the
                        // desktop_embed_focus command covers the come-back.
                        return;
                    }
                    let nudged = sync_hosted_focus(hwnd, attached);
                    debug_log(&format!(
                        "refocus 0x{:X} focused={} nudged={nudged}",
                        hwnd.0 as usize,
                        GetFocus() == hwnd
                    ));
                });
            }
        });
    }

    /// Write one style word, treating "returned 0" as the failure it may be.
    ///
    /// `SetWindowLongPtrW` returns the previous value, so a legitimately-zero
    /// old style is indistinguishable from failure without the last-error
    /// round trip. Used on the way into a takeover, where a silent failure
    /// would leave the target window frameless but still top-level.
    fn set_style_checked(
        hwnd: HWND,
        index: WINDOW_LONG_PTR_INDEX,
        value: isize,
    ) -> Result<(), String> {
        unsafe {
            SetLastError(ERROR_SUCCESS);
            // A nonzero previous value means success. LastError is only
            // meaningful on a zero return (notably when clearing a dock owner).
            if SetWindowLongPtrW(hwnd, index, value) == 0 {
                let error = GetLastError();
                if error != ERROR_SUCCESS {
                    return Err(format!("SetWindowLongPtrW({index:?}) 失败: {error:?}"));
                }
            }
        }
        Ok(())
    }

    /// Put a window back exactly as `take_over` found it, after a failed
    /// takeover. Restoring the placement also restores the show state, but
    /// the style was captured after the window was hidden, so explicitly show
    /// it again when it was visible before.
    #[allow(clippy::too_many_arguments)] // 快照字段：失败回滚要把当初抓到的状态原样带回来
    fn restore_taken_state(
        hwnd: HWND,
        host: HWND,
        style: isize,
        exstyle: isize,
        host_style: isize,
        host_style_changed: bool,
        placement: &WINDOWPLACEMENT,
        was_visible: bool,
    ) {
        unsafe {
            let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, style);
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, exstyle);
            if host_style_changed {
                let _ = SetWindowLongPtrW(host, GWL_STYLE, host_style);
            }
            let _ = SetWindowPlacement(hwnd, placement);
            if was_visible {
                let _ = ShowWindow(hwnd, SW_SHOWNA);
            }
        }
    }

    /// Strip the standalone frame off `hwnd` and parent it into `parent`.
    ///
    /// Kept separate from `place` because the app can undo this behind our back:
    /// Chromium re-asserts its own top-level frame on some window events, and
    /// `relayout` puts the window back with this same call.
    ///
    /// Returns the hosted window's input-queue thread id (0 when it matches the
    /// host's). The queue attach is attempted here with a short retry; a busy
    /// launch window can still refuse it, in which case the id is returned
    /// anyway and the refocus campaign keeps retrying (see ensure_queue_shared)
    /// — without a shared queue, clicks and SetFocus cannot reach the app.
    /// `release` must detach the pair.
    ///
    /// Also returns the window's ORIGINAL `WINDOWPLACEMENT`, captured before
    /// anything touches it: `release` must hand a maximized-adopted window
    /// back as maximized — restoring only the WS_MAXIMIZE style bit leaves the
    /// style inconsistent with the (restored-to-normal) placement, the exact
    /// mismatch that caused the slot drift.
    fn take_over(hwnd: HWND, parent: HWND, docked: bool) -> Result<(u32, WINDOWPLACEMENT), String> {
        unsafe {
            // Original placement, captured before anything touches the window.
            let mut original = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            GetWindowPlacement(hwnd, &mut original)
                .map_err(|e| format!("无法记录原窗口位置：{e}"))?;
            let was_visible = IsWindowVisible(hwnd).as_bool();
            // Hide before touching anything: until SetParent runs this is still
            // a visible top-level frame, and every restyle below makes it
            // repaint on the desktop — that is the launch flash. It stays
            // hidden until the caller's place(show=true) reveals it as our
            // child, so nothing is ever painted outside the slot.
            let _ = ShowWindow(hwnd, SW_HIDE);
            // Clear the iconic/zoomed bits in the hidden style below. A
            // SHOW_NORMAL placement here would reveal and activate a desktop
            // window before parenting. place() handles a shell that reasserts
            // its maximized bounds after it has been adopted.
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let exstyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let hosted_style = (style
                & !(WS_CHILD.0 as isize
                    | WS_POPUP.0 as isize
                    | WS_CAPTION.0 as isize
                    | WS_THICKFRAME.0 as isize
                    | WS_SYSMENU.0 as isize
                    | WS_MINIMIZE.0 as isize
                    | WS_MINIMIZEBOX.0 as isize
                    | WS_MAXIMIZEBOX.0 as isize
                    | WS_MAXIMIZE.0 as isize))
                | if docked { WS_POPUP.0 } else { WS_CHILD.0 } as isize;
            let host_style = GetWindowLongPtrW(parent, GWL_STYLE);
            let host_style_changed = !docked && host_style & WS_CLIPCHILDREN.0 as isize == 0;
            // Deliberately no WS_VISIBLE: `place` decides visibility, so the
            // window cannot flash onto the desktop between here and SetParent.
            //
            // Every write is checked and rolled back: a target running at a
            // higher integrity level refuses these calls (UIPI), and stopping
            // half-way would leave the user's app hidden and frameless with no
            // way back except restarting it.
            if let Err(error) = set_style_checked(hwnd, GWL_STYLE, hosted_style) {
                restore_taken_state(
                    hwnd,
                    parent,
                    style,
                    exstyle,
                    host_style,
                    false,
                    &original,
                    was_visible,
                );
                return Err(format!(
                    "无法修改目标窗口样式，它可能以管理员权限运行（{error}）"
                ));
            }
            // WS_EX_LAYERED has to go: a layered window only composites through
            // UpdateLayeredWindow against a layered parent, so as a child of an
            // ordinary window it draws nothing at all (blank slot).
            if let Err(error) = set_style_checked(
                hwnd,
                GWL_EXSTYLE,
                exstyle & !(WS_EX_APPWINDOW.0 as isize | WS_EX_LAYERED.0 as isize),
            ) {
                restore_taken_state(
                    hwnd,
                    parent,
                    style,
                    exstyle,
                    host_style,
                    false,
                    &original,
                    was_visible,
                );
                return Err(format!(
                    "无法修改目标窗口样式，它可能以管理员权限运行（{error}）"
                ));
            }
            // The host must clip children, or Chromium paints over the
            // sibling webview that draws the surrounding page.
            if host_style_changed {
                if let Err(error) =
                    set_style_checked(parent, GWL_STYLE, host_style | WS_CLIPCHILDREN.0 as isize)
                {
                    restore_taken_state(
                        hwnd,
                        parent,
                        style,
                        exstyle,
                        host_style,
                        true,
                        &original,
                        was_visible,
                    );
                    return Err(format!("无法更新工作台窗口样式（{error}）"));
                }
            }
            // Force a non-client recalculation while the window is still hidden:
            // the style write alone does not stop a shell from PAINTING the
            // caption strip it had before. A stale title bar inside the slot
            // pushes the app's own content down by ~30px and clips its bottom.
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED
                    | SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOZORDER
                    | SWP_NOACTIVATE
                    | SWP_HIDEWINDOW,
            );
            if docked {
                if let Err(error) = set_style_checked(hwnd, GWLP_HWNDPARENT, parent.0 as isize) {
                    restore_taken_state(
                        hwnd,
                        parent,
                        style,
                        exstyle,
                        host_style,
                        false,
                        &original,
                        was_visible,
                    );
                    return Err(format!("无法停靠目标窗口：{error}"));
                }
                return Ok((0, original));
            }
            if let Err(error) = SetParent(hwnd, Some(parent)) {
                restore_taken_state(
                    hwnd,
                    parent,
                    style,
                    exstyle,
                    host_style,
                    host_style_changed,
                    &original,
                    was_visible,
                );
                // ERROR_ACCESS_DENIED: an elevated target rejects the
                // reparent from this (lower-integrity) process.
                let denied = (error.code().0 as u32) & 0xFFFF == 5;
                return Err(if denied {
                    "接管被系统拒绝：目标应用可能以管理员权限运行，请以管理员身份重启工作台后再试"
                        .into()
                } else {
                    format!("SetParent: {error}")
                });
            }
            // Share the input queues: the hosted window's thread keeps its own
            // queue, and focus/activation state is per-queue — without the
            // attach, clicks on the hosted app cannot take keyboard focus and
            // every keystroke stays in the webview.
            let host_thread = GetWindowThreadProcessId(parent, None);
            let child_thread = GetWindowThreadProcessId(hwnd, None);
            if host_thread != 0 && child_thread != 0 && host_thread != child_thread {
                // `AttachThreadInput` fails while either queue has unread input
                // (the just-launched app gets input right away), and the
                // return value is easy to miss: one attempt left the queues
                // unshared, and focus then never travelled into the app. Retry
                // briefly here; the refocus campaign keeps retrying after — a
                // busy launch window refuses for far longer than this loop.
                let mut joined = false;
                for attempt in 0..10 {
                    if attempt > 0 {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    if AttachThreadInput(child_thread, host_thread, true).as_bool() {
                        joined = true;
                        break;
                    }
                }
                if !joined {
                    debug_log(&format!(
                        "take_over hwnd=0x{:X} queue attach failed, will retry on refocus",
                        hwnd.0 as usize
                    ));
                }
                // Report the foreign thread id either way: `release`'s detach
                // is a harmless no-op on a never-attached pair, and the focus
                // campaign needs the id to keep retrying the attach.
                return Ok((child_thread, original));
            }
            Ok((0, original))
        }
    }

    /// Adopt one specific window (the page's window picker).
    #[allow(clippy::too_many_arguments)] // 前端选窗时把几何参数一起传进来，收起成结构体只会多一层壳
    pub fn attach_window(
        app: &tauri::AppHandle,
        process: &str,
        hwnd_raw: &str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        dpr: Option<f64>,
        show_now: bool,
    ) -> Result<DesktopWindowInfo, String> {
        let key = map_key(process);
        if key.is_empty() {
            return Err("进程名不能为空".into());
        }
        let text = hwnd_raw.trim();
        let hwnd = as_hwnd(
            usize::from_str_radix(text.trim_start_matches("0x").trim_start_matches("0X"), 16)
                .map_err(|_| format!("无效的窗口句柄: {text}"))? as isize,
        );
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return Err("这个窗口已经不存在了".into());
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 {
            return Err("无法读取这个窗口所属的进程".into());
        }
        if pid == std::process::id() {
            return Err("不能嵌入工作台自己的窗口".into());
        }
        // A handle from another app's candidate list must never be adopted
        // under this app's key: that is how a stale picker used to put A's
        // window into B's slot. Same matching rule as the candidate scan.
        let stem = image_stem(pid).ok_or("目标窗口的进程已经退出")?;
        if !stem.to_ascii_lowercase().contains(&key) {
            return Err(format!("这个窗口属于「{stem}」，不是「{process}」，未接管"));
        }
        let (parent, scale) = scale_and_hwnd(app)?;
        let scale = dpr.filter(|d| *d > 0.0).unwrap_or(scale);

        // Re-picking the window already in the slot is a no-op (and must be
        // checked before the WS_CHILD reject: our own children are WS_CHILD).
        let existing = with_map(|m| {
            m.get(&key)
                .map(|e| (e.hwnd, e.pid, e.title.clone(), e.class.clone(), e.shown))
        });
        if let Some((current, current_pid, title, class, shown)) = existing {
            if current == hwnd.0 as isize && entry_live(current, current_pid) {
                place(as_hwnd(current), x, y, width, height, scale, shown != 0);
                let warning = if shown != 0 {
                    verify(as_hwnd(current), parent)
                } else {
                    ""
                };
                return Ok(DesktopWindowInfo {
                    process_name: process.to_string(),
                    pid: current_pid,
                    title,
                    class,
                    attached: true,
                    warning: warning.to_string(),
                });
            }
        }

        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
        if style & WS_CHILD.0 as isize != 0 {
            return Err("这个窗口已经是子窗口，不能再次嵌入".into());
        }
        let exstyle = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        if is_wails_auxiliary(
            &class_name(hwnd),
            &window_text(hwnd),
            &stem,
            exstyle & WS_EX_TOOLWINDOW.0 as isize != 0,
        ) {
            return Err("请选择应用的主窗口，托盘面板和内部辅助窗口无法接入".into());
        }
        let owner = unsafe { GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) };
        let (attached_thread, placement) = take_over(hwnd, parent, uses_owned_dock(&key))
            .map_err(|e| format!("无法接管 {process} 的窗口（{text}）: {e}"))?;
        place(hwnd, x, y, width, height, scale, show_now);
        if show_now {
            focus_hosted(app, parent, hwnd, attached_thread);
            refocus(app, parent, hwnd, attached_thread);
        }
        let class = class_name(hwnd);
        let title = window_text(hwnd);
        let warning = if show_now { verify(hwnd, parent) } else { "" };
        debug_log(&format!(
            "attach_window {key} hwnd=0x{:X} class={class} title={title} warning={warning:?}",
            hwnd.0 as usize
        ));
        // The previous window for this app steps aside only after the new one
        // is actually ours: a failed takeover must leave that embedding (and
        // the user's window) untouched rather than dropping it on the floor.
        let previous = with_map(|m| {
            m.insert(
                key.clone(),
                Embedded {
                    hwnd: hwnd.0 as isize,
                    pid,
                    title: title.clone(),
                    class: class.clone(),
                    parent: parent.0 as isize,
                    style,
                    exstyle,
                    owner,
                    shown: show_now as isize,
                    attached_thread,
                    placement,
                    host_was_background: false,
                    attached_at: std::time::Instant::now(),
                },
            )
        });
        if let Some(previous) = previous {
            if previous.hwnd != hwnd.0 as isize {
                let _ = release(&previous, ReleaseIntent::Retire);
            }
        }
        Ok(DesktopWindowInfo {
            process_name: process.to_string(),
            pid,
            title,
            class,
            attached: true,
            warning: warning.to_string(),
        })
    }

    /// Why a single adoption attempt did not take.
    enum AttachFail {
        /// No candidate window existed at scan time — safe to retry soon.
        Empty,
        /// A window was found but could not be taken over — propagate.
        Hard(String),
    }

    /// One adoption attempt; no waiting, one scan.
    ///
    /// `strict` restricts the pick to genuine main frames (used by the
    /// relayout self-heal): launching a splash first is fine, but RE-adopting
    /// after a frame death must never drag in a splash / console window,
    /// which then dies in turn and produces an endless adopt cycle.
    #[allow(clippy::too_many_arguments)] // 与 attach / attach_wait 的参数一一对应
    fn attach_once(
        app: &tauri::AppHandle,
        process: &str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        strict: bool,
        dpr: Option<f64>,
        request_id: Option<&str>,
        show_now: bool,
    ) -> Result<DesktopWindowInfo, AttachFail> {
        let cancelled = || request_id.is_some_and(crate::cancellation::is_cancelled);
        if cancelled() {
            return Err(AttachFail::Hard("接入等待已取消".into()));
        }
        let key = map_key(process);
        if key.is_empty() {
            return Err(AttachFail::Hard("进程名不能为空".into()));
        }
        let (parent, scale) = scale_and_hwnd(app).map_err(|e| AttachFail::Hard(e.to_string()))?;
        let scale = dpr.filter(|d| *d > 0.0).unwrap_or(scale);

        // Already adopted: just follow the slot.
        let existing = with_map(|m| {
            m.get(&key)
                .map(|e| (e.hwnd, e.pid, e.title.clone(), e.class.clone(), e.shown))
        });
        if let Some((hwnd, pid, title, class, shown)) = existing {
            if entry_live(hwnd, pid) {
                // A wait result is only a proposal. The frontend validates
                // ownership before placing/revealing an already hosted HWND.
                if request_id.is_none() {
                    if !strict && unsafe { IsIconic(as_hwnd(hwnd)) }.as_bool() {
                        restore(process).map_err(AttachFail::Hard)?;
                    }
                    place(as_hwnd(hwnd), x, y, width, height, scale, shown != 0);
                }
                let warning = if shown == 0 {
                    ""
                } else {
                    verify(as_hwnd(hwnd), parent)
                };
                return Ok(DesktopWindowInfo {
                    process_name: process.to_string(),
                    pid,
                    title,
                    class,
                    attached: true,
                    warning: warning.to_string(),
                });
            }
            with_map(|m| {
                m.remove(&key);
            });
        }

        let found = if strict {
            find_frame(process)
        } else {
            find_window(process)
        }
        .ok_or(AttachFail::Empty)?;
        if cancelled() {
            return Err(AttachFail::Hard("接入等待已取消".into()));
        }
        let style = unsafe { GetWindowLongPtrW(found.hwnd, GWL_STYLE) };
        let exstyle = unsafe { GetWindowLongPtrW(found.hwnd, GWL_EXSTYLE) };
        let owner = unsafe { GetWindowLongPtrW(found.hwnd, GWLP_HWNDPARENT) };
        debug_log(&format!(
            "attach {key} pick hwnd=0x{:X} class={} title={} style=0x{style:X} exstyle=0x{exstyle:X} owner=0x{owner:X} iconic={} zoomed={}",
            found.hwnd.0 as usize,
            found.class,
            found.title,
            unsafe { IsIconic(found.hwnd) }.as_bool(),
            unsafe { IsZoomed(found.hwnd) }.as_bool()
        ));
        let (attached_thread, placement) = take_over(found.hwnd, parent, uses_owned_dock(&key))
            .map_err(|e| {
                debug_log(&format!(
                    "attach {key} hwnd=0x{:X} class={} FAILED {e}",
                    found.hwnd.0 as usize, found.class
                ));
                AttachFail::Hard(format!("无法接管 {process} 的窗口（{}）: {e}", found.class))
            })?;
        // Wait requests adopt hidden until the frontend validates ownership.
        // Frame replacements retain the old entry's visibility so repair
        // cannot reveal a pane behind an open overlay or steal its focus.
        place(found.hwnd, x, y, width, height, scale, show_now);
        if show_now {
            focus_hosted(app, parent, found.hwnd, attached_thread);
            refocus(app, parent, found.hwnd, attached_thread);
        }
        let warning = if show_now {
            verify(found.hwnd, parent)
        } else {
            ""
        };
        debug_log(&format!(
            "attach {key} hwnd=0x{:X} class={} title={} area={} warning={:?}",
            found.hwnd.0 as usize,
            found.class,
            found.title,
            window_area(found.hwnd),
            warning
        ));
        with_map(|m| {
            m.insert(
                key,
                Embedded {
                    hwnd: found.hwnd.0 as isize,
                    pid: found.pid,
                    title: found.title.clone(),
                    class: found.class.clone(),
                    parent: parent.0 as isize,
                    style,
                    exstyle,
                    owner,
                    shown: if show_now { 1 } else { 0 },
                    attached_thread,
                    placement,
                    host_was_background: false,
                    attached_at: std::time::Instant::now(),
                },
            );
        });
        if cancelled() {
            return Err(AttachFail::Hard("接入等待已取消".into()));
        }
        Ok(DesktopWindowInfo {
            process_name: process.to_string(),
            pid: found.pid,
            title: found.title,
            class: found.class,
            attached: true,
            warning: warning.to_string(),
        })
    }

    /// Single attempt, project-shaped error for the existing callers.
    ///
    /// `dpr` is the webview's `devicePixelRatio` (DPI scale × page zoom); when
    /// present it replaces the bare `window.scale_factor()` for the CSS px →
    /// physical px mapping, so a zoomed page or a per-monitor DPI change keeps
    /// the hosted window glued to the slot.
    #[allow(clippy::too_many_arguments)] // 槽位几何 + 严格模式 + dpr，都由前端一次给出
    pub fn attach(
        app: &tauri::AppHandle,
        process: &str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        strict: bool,
        dpr: Option<f64>,
    ) -> Result<DesktopWindowInfo, String> {
        attach_once(app, process, x, y, width, height, strict, dpr, None, true).map_err(|fail| {
            match fail {
                AttachFail::Empty => no_window_message(process),
                AttachFail::Hard(message) => message,
            }
        })
    }

    /// Adoption with the scan kept tight so the app's window is taken over
    /// within milliseconds of appearing. A JS-side poll loop would flash the
    /// window on the desktop for a whole timer tick before it lands in the
    /// slot; scanning in-process right after each failed attempt cuts that to
    /// roughly one frame.
    ///
    /// After the first ~5s the scan relaxes (10ms → 120ms): a cold IDE start
    /// can take a minute, and tight scanning for that long would just burn
    /// CPU while nothing changes.
    #[allow(clippy::too_many_arguments)] // 槽位几何 + 等待时长 + dpr，都由前端一次给出
    pub fn attach_wait(
        app: &tauri::AppHandle,
        process: &str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        wait_ms: u64,
        dpr: Option<f64>,
        request_id: Option<&str>,
    ) -> Result<DesktopWindowInfo, String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
        let tight_until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match attach_once(
                app,
                process,
                x,
                y,
                width,
                height,
                false,
                dpr,
                request_id,
                request_id.is_none(),
            ) {
                Ok(info) => return Ok(info),
                Err(AttachFail::Hard(message)) => return Err(message),
                Err(AttachFail::Empty) => {}
            }
            if std::time::Instant::now() >= deadline {
                return Err(no_window_message(process));
            }
            let gap = if std::time::Instant::now() < tight_until {
                10
            } else {
                120
            };
            std::thread::sleep(std::time::Duration::from_millis(gap));
        }
    }

    /// Move an already-adopted window, and repair it if the app undid our work.
    ///
    /// Electron shells re-assert their own top-level frame on some window
    /// events, which silently slides the window back onto the desktop while the
    /// page still believes it is embedded — so every relayout checks the parent
    /// link, and re-adopts when the frame is gone (IDE splash → main window).
    pub fn relayout(
        app: &tauri::AppHandle,
        process: &str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        dpr: Option<f64>,
    ) -> Result<DesktopRelayoutResult, String> {
        let key = map_key(process);
        let current = with_map(|m| {
            m.get(&key).map(|e| {
                (
                    e.hwnd,
                    e.parent,
                    e.pid,
                    e.title.clone(),
                    e.class.clone(),
                    e.style,
                    e.exstyle,
                    e.owner,
                    e.shown,
                    e.attached_thread,
                    e.placement,
                )
            })
        });
        let Some((
            old_hwnd,
            entry_parent,
            old_pid,
            title,
            class,
            old_style,
            old_exstyle,
            old_owner,
            entry_shown,
            old_attached_thread,
            old_placement,
        )) = current
        else {
            return Ok(lost());
        };
        let window = as_hwnd(old_hwnd);
        let (parent, scale) = scale_and_hwnd(app)?;
        let scale = dpr.filter(|d| *d > 0.0).unwrap_or(scale);

        if !entry_live(old_hwnd, old_pid) {
            // The frame is gone for good (splash → main window, AWT rebuild).
            with_map(|m| {
                m.remove(&key);
            });
            debug_log(&format!("relayout {key} frame gone, re-adopting"));
            return match attach_once(
                app,
                process,
                x,
                y,
                width,
                height,
                true,
                dpr,
                None,
                entry_shown != 0,
            ) {
                Ok(info) => Ok(DesktopRelayoutResult {
                    state: "replaced".into(),
                    title: info.title,
                    class: info.class,
                    warning: info.warning,
                }),
                Err(fail) => {
                    let error = match fail {
                        AttachFail::Empty => no_window_message(process),
                        AttachFail::Hard(message) => message,
                    };
                    debug_log(&format!("relayout {key} re-adopt failed: {error}"));
                    Ok(lost())
                }
            };
        }

        let docked = uses_owned_dock(&key);
        let host_matches = if docked {
            dock_owner(window) == Some(parent)
        } else {
            unsafe { GetParent(window) }.unwrap_or_default() == parent
        };
        if entry_parent != 0 && !host_matches {
            // The app put its frame back: take it over again. The entry keeps
            // its ORIGINAL placement — the re-takeover's snapshot is already
            // of a child window, not the pre-embed state.
            if take_over(window, parent, docked).is_err() {
                debug_log(&format!("relayout {key} re-parent failed"));
                return Ok(lost());
            }
            place(window, x, y, width, height, scale, entry_shown != 0);
            if entry_shown != 0 {
                focus_hosted(app, parent, window, old_attached_thread);
                refocus(app, parent, window, old_attached_thread);
            }
            let warning = if entry_shown != 0 {
                verify(window, parent)
            } else {
                ""
            };
            debug_log(&format!(
                "relayout {key} re-parented (class={class} warning={warning:?})"
            ));
            return Ok(DesktopRelayoutResult {
                state: "reparented".into(),
                title,
                class,
                warning: warning.to_string(),
            });
        }

        // A shell can put its own frame back while staying our child: Tauri
        // re-applies `decorations` on theme/DPI changes, so WS_CAPTION returns
        // and the slot grows a title bar — the app's content is pushed down and
        // its bottom clipped. The parent link still looks healthy, so this is
        // the one repair that has to be checked separately.
        let live_style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) };
        let unexpected_frame = live_style & WS_CAPTION.0 as isize != 0
            || (!docked && live_style & WS_POPUP.0 as isize != 0);
        if unexpected_frame {
            if take_over(window, parent, docked).is_err() {
                debug_log(&format!(
                    "relayout {key} re-takeover (frame returned) failed"
                ));
                return Ok(lost());
            }
            place(window, x, y, width, height, scale, entry_shown != 0);
            if entry_shown != 0 {
                focus_hosted(app, parent, window, old_attached_thread);
                refocus(app, parent, window, old_attached_thread);
            }
            let warning = if entry_shown != 0 {
                verify(window, parent)
            } else {
                ""
            };
            debug_log(&format!(
                "relayout {key} frame returned, re-taken (class={class} warning={warning:?})"
            ));
            return Ok(DesktopRelayoutResult {
                state: "reparented".into(),
                title,
                class,
                warning: warning.to_string(),
            });
        }

        place(window, x, y, width, height, scale, entry_shown != 0);
        let mut warning = if entry_shown != 0 {
            verify(window, parent)
        } else {
            ""
        };
        // A parented window that is visibly smaller than the slot reads as "the
        // app did not embed at all". Say it out loud instead of leaving the user
        // with a window that only fills part of the area.
        if warning.is_empty() && entry_shown != 0 {
            let expected_w = ((width * scale).round() as i32).max(1);
            let expected_h = ((height * scale).round() as i32).max(1);
            let mut rect = RECT::default();
            if unsafe { GetWindowRect(window, &mut rect) }.is_ok() {
                let dw = (rect.right - rect.left - expected_w).abs();
                let dh = (rect.bottom - rect.top - expected_h).abs();
                if dw > 8 || dh > 8 {
                    warning = "size-mismatch";
                    debug_log(&format!(
                        "relayout {key} size mismatch actual=({},{}) expected=({expected_w},{expected_h})",
                        rect.right - rect.left,
                        rect.bottom - rect.top
                    ));
                }
            }
        }
        // Diagnostic (temp): log a verify() conclusion only when it flips, so
        // the 400ms heartbeat stays quiet but any drift into a broken display
        // state (minimized/maximized/invisible/…) hits the trace once.
        let warned = LAST_WARN
            .lock()
            .map(|mut g| {
                let changed = *g != Some((old_hwnd, warning));
                if changed {
                    *g = Some((old_hwnd, warning));
                }
                changed
            })
            .unwrap_or(true);
        if !warning.is_empty() && warned {
            debug_log(&format!(
                "relayout {key} warning={warning:?} target=({x:.0},{y:.0},{width:.0},{height:.0})"
            ));
        }

        // IDE-style startup ( IntelliJ IDEA, some Electron shells ): the
        // window we adopted during launch was the splash, which the app then
        // HIDES while the real frame appears later as a fresh top-level
        // window. The hidden child still exists and is still parented, so
        // neither the gone nor the not-child repair fires. If a genuine main
        // frame of the same process is up now, swap to it. Never fires while
        // we hid the window ourselves (picker dialog): that is not an
        // app-side hide and swapping would drag in some other window.
        if entry_shown != 0
            && (!docked || dock_host_visible(parent))
            && frame_scan_due(&key, warning == "invisible" || warning == "size")
        {
            if let Some(found) = find_frame(process) {
                // Swap when the adopted window is unusable (invisible /
                // zero-sized — the splash the app then hid) or when the app has
                // since raised a *better* frame: its workspace window while we
                // still hold the bare-name welcome window.
                let better_workspace = found.foreground
                    && title_is_workspace(&found.title, process)
                    && !title_is_workspace(&title, process);
                if found.hwnd != window
                    && (warning == "invisible" || warning == "size" || better_workspace)
                {
                    let style = unsafe { GetWindowLongPtrW(found.hwnd, GWL_STYLE) };
                    let exstyle = unsafe { GetWindowLongPtrW(found.hwnd, GWL_EXSTYLE) };
                    let owner = unsafe { GetWindowLongPtrW(found.hwnd, GWLP_HWNDPARENT) };
                    match take_over(found.hwnd, parent, docked) {
                        Ok((attached_thread, placement)) => {
                            debug_log(&format!(
                                "relayout {key} swap {warning} (class={class}) -> hwnd=0x{:X} class={}",
                                found.hwnd.0 as usize,
                                found.class
                            ));
                            place(found.hwnd, x, y, width, height, scale, true);
                            focus_hosted(app, parent, found.hwnd, attached_thread);
                            refocus(app, parent, found.hwnd, attached_thread);
                            let warning = verify(found.hwnd, parent);
                            let _ = release(
                                &Embedded {
                                    hwnd: old_hwnd,
                                    pid: old_pid,
                                    title: title.clone(),
                                    class: class.clone(),
                                    parent: entry_parent,
                                    style: old_style,
                                    exstyle: old_exstyle,
                                    owner: old_owner,
                                    shown: entry_shown,
                                    attached_thread: old_attached_thread,
                                    placement: old_placement,
                                    host_was_background: false,
                                    attached_at: std::time::Instant::now(),
                                },
                                ReleaseIntent::Retire,
                            );
                            with_map(|m| {
                                m.insert(
                                    key,
                                    Embedded {
                                        hwnd: found.hwnd.0 as isize,
                                        pid: found.pid,
                                        title: found.title.clone(),
                                        class: found.class.clone(),
                                        parent: parent.0 as isize,
                                        style,
                                        exstyle,
                                        owner,
                                        shown: 1,
                                        attached_thread,
                                        placement,
                                        host_was_background: false,
                                        attached_at: std::time::Instant::now(),
                                    },
                                );
                            });
                            return Ok(DesktopRelayoutResult {
                                state: "replaced".into(),
                                title: found.title,
                                class: found.class,
                                warning: warning.to_string(),
                            });
                        }
                        Err(error) => {
                            debug_log(&format!(
                                "relayout {key} swap to hwnd=0x{:X} failed: {error}",
                                found.hwnd.0 as usize
                            ));
                        }
                    }
                }
            }
        }

        // On keyboard return from another app, only the pane that already
        // owns keyboard focus may refresh its embedded document.
        let focused = foreground_focus(parent);
        let owns_focus = focused.is_some_and(|focused| contains_focus(window, focused));
        let should_reactivate = !docked
            && with_map(|m| {
                let Some(entry) = m.get_mut(&key) else {
                    return false;
                };
                // Launch-embed steals FG for a moment; do not treat that as a real
                // leave/return or we hide a fresh embed and race into a black slot.
                if entry.attached_at.elapsed() < REACTIVATE_ATTACH_GRACE {
                    entry.host_was_background = false;
                    return false;
                }
                note_host_foreground(
                    focused.is_some(),
                    entry.shown != 0,
                    owns_focus,
                    &mut entry.host_was_background,
                )
            });
        if should_reactivate {
            reactivate(app, process);
        }

        Ok(DesktopRelayoutResult {
            state: "ok".into(),
            title,
            class,
            warning: warning.to_string(),
        })
    }

    pub fn set_visible(process: &str, visible: bool) -> Result<(), String> {
        let key = map_key(process);
        let live = with_map(|m| m.get(&key).map(|e| (e.hwnd, e.pid)));
        let Some((hwnd, pid)) = live else {
            return Ok(());
        };
        if !entry_live(hwnd, pid) {
            with_map(|m| {
                m.remove(&key);
            });
            return Ok(());
        }
        // Remember the decision: place() must not flip the window back on
        // while the picker dialog relies on it staying hidden.
        with_map(|m| {
            if let Some(entry) = m.get_mut(&key) {
                entry.shown = if visible { 1 } else { 0 };
            }
        });
        let visible = visible && dock_owner(as_hwnd(hwnd)).is_none_or(dock_host_visible);
        let flags = SWP_NOACTIVATE
            | SWP_NOMOVE
            | SWP_NOSIZE
            | SWP_NOZORDER
            | if visible {
                SWP_SHOWWINDOW
            } else {
                SWP_HIDEWINDOW
            };
        // Restoring visibility for a second pane must not take keyboard focus.
        unsafe {
            if visible && IsIconic(as_hwnd(hwnd)).as_bool() {
                // place() has already staged the slot as the normal bounds.
                let _ = ShowWindow(as_hwnd(hwnd), SW_SHOWNOACTIVATE);
            }
            let _ = SetWindowPos(as_hwnd(hwnd), None, 0, 0, 0, 0, flags);
        }
        Ok(())
    }

    /// Undo an app-side minimize/maximize on the hosted window.
    ///
    /// relayout cannot repair these: it re-asserts the slot rect, but an iconic
    /// or zoomed child keeps painting wrong. `SW_RESTORE` clears both states;
    /// the next relayout re-places the window into the slot.
    pub fn restore(process: &str) -> Result<(), String> {
        let key = map_key(process);
        let live = with_map(|m| m.get(&key).map(|e| (e.hwnd, e.pid, e.shown)));
        let Some((hwnd, pid, shown)) = live else {
            return Err("窗口已经不存在了".into());
        };
        if !entry_live(hwnd, pid) {
            with_map(|m| {
                m.remove(&key);
            });
            return Err("窗口已经不存在了".into());
        }
        let window = as_hwnd(hwnd);
        unsafe {
            let _ = ShowWindow(window, SW_RESTORE);
            // SW_RESTORE also reveals the window. Keep a deliberately hidden
            // window (picker / confirm dialog) hidden: restore the state, not
            // the visibility.
            let _ = SetWindowPos(
                window,
                None,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE
                    | SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOZORDER
                    | if shown != 0 {
                        SWP_SHOWWINDOW
                    } else {
                        SWP_HIDEWINDOW
                    },
            );
        }
        debug_log(&format!("restore {key} hwnd=0x{:X}", hwnd as usize));
        Ok(())
    }

    fn release_registered(process: &str, intent: ReleaseIntent) -> Result<(), String> {
        let key = map_key(process);
        if let Some(entry) = with_map(|m| m.remove(&key)) {
            if let Err(error) = release(&entry, intent) {
                if entry_live(entry.hwnd, entry.pid)
                    && unsafe { GetParent(as_hwnd(entry.hwnd)) }.ok() == Some(as_hwnd(entry.parent))
                {
                    with_map(|m| {
                        m.entry(key).or_insert(entry);
                    });
                }
                return Err(error);
            }
            if intent == ReleaseIntent::Park && entry_live(entry.hwnd, entry.pid) {
                PARKED
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(key, entry);
            }
        } else if intent == ReleaseIntent::ReturnToDesktop {
            return Err("没有仍由工作台接管的窗口".into());
        }
        Ok(())
    }

    pub fn detach(process: &str, reveal: bool) -> Result<(), String> {
        PARKED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&map_key(process));
        release_registered(
            process,
            if reveal {
                ReleaseIntent::ReturnToDesktop
            } else {
                ReleaseIntent::Cleanup
            },
        )
    }

    pub fn park(process: &str) -> Result<(), String> {
        release_registered(process, ReleaseIntent::Park)
    }

    fn resumable(entry: &Embedded) -> bool {
        let hwnd = as_hwnd(entry.hwnd);
        entry_live(entry.hwnd, entry.pid)
            && unsafe {
                IsIconic(hwnd).as_bool()
                    && GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_CHILD.0 as isize == 0
                    && GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) == entry.owner
            }
    }

    pub fn resume(
        app: &tauri::AppHandle,
        process: &str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        dpr: Option<f64>,
    ) -> Result<Option<DesktopWindowInfo>, String> {
        let key = map_key(process);
        let entry = PARKED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key);
        let Some(entry) = entry.filter(resumable) else {
            return Ok(None);
        };
        let info = attach_window(
            app,
            process,
            &format!("{:x}", entry.hwnd),
            x,
            y,
            width,
            height,
            dpr,
            false,
        )?;
        // A route round-trip is not a new user adoption. Keep the original
        // desktop bounds/show state for explicit return and exit cleanup.
        with_map(|m| {
            if let Some(live) = m
                .get_mut(&key)
                .filter(|live| live.hwnd == entry.hwnd && live.pid == entry.pid)
            {
                live.placement = entry.placement;
                live.style = entry.style;
            }
        });
        Ok(Some(info))
    }

    /// Keyboard focus for the hosted window of `process`, when the workbench
    /// itself is the active window. Used when the page brings a retained
    /// window back (tab re-entry, picker close): show(true) cannot move focus.
    pub fn focus(app: &tauri::AppHandle, process: &str) {
        let key = map_key(process);
        let live = with_map(|m| {
            m.get(&key)
                .map(|e| (e.hwnd, e.parent, e.pid, e.attached_thread))
        });
        let Some((hwnd, parent, pid, child_thread)) = live else {
            return;
        };
        if !entry_live(hwnd, pid) {
            with_map(|m| {
                m.remove(&key);
            });
            return;
        }
        FOCUS_EPOCH.fetch_add(1, Ordering::Relaxed);
        focus_hosted(app, as_hwnd(parent), as_hwnd(hwnd), child_thread);
    }

    /// Force the hosted Chromium/Electron document to re-activate, the way a
    /// tab switch does, WITHOUT the user leaving the page.
    ///
    /// Why `focus` is not enough: `focus_hosted` → `sync_hosted_focus` hands
    /// the window HWND-level keyboard focus (`GetFocus()==hwnd`), but its
    /// hide→show is instantaneous — the two `SetWindowPos` calls land in the
    /// same message-pump iteration, so no `WM_WINDOWPOSCHANGED` with an actual
    /// occlusion change reaches the renderer. Chromium only flips the page's
    /// document-active / page-visibility state (`document.hasFocus()`,
    /// `visibilityState`) when its window really goes hidden and then shown
    /// with a pump turn in between — which is exactly what a tab switch does
    /// (the window sits hidden on another tab for a while). That document
    /// state is the gate the ASYNC clipboard / image-paste path checks, so a
    /// keyboard-focused-but-not-document-active window silently drops an image
    /// Ctrl+V while a plain text paste (lower bar) sometimes slips through.
    ///
    /// Hide completion is waited on a channel before the 48ms occlusion gap:
    /// posting hide and show asynchronously let hide land *after* show and
    /// leave the slot black (hosted HWND stuck hidden while UI says attached).
    /// The brief gap shows CSS `--float-bg` on `.dapps-slot`, not a Win32
    /// veil (a stuck STATIC cover was itself a permanent black screen).
    fn reactivate(app: &tauri::AppHandle, process: &str) {
        let key = map_key(process);
        let live = with_map(|m| {
            m.get(&key).map(|e| {
                (
                    e.hwnd,
                    e.parent,
                    e.pid,
                    e.attached_thread,
                    e.shown,
                    e.attached_at,
                )
            })
        });
        let Some((hwnd, parent, pid, child_thread, shown, attached_at)) = live else {
            return;
        };
        if shown == 0 || !entry_live(hwnd, pid) {
            if !entry_live(hwnd, pid) {
                with_map(|m| {
                    m.remove(&key);
                });
            }
            return;
        }
        if attached_at.elapsed() < REACTIVATE_ATTACH_GRACE {
            with_map(|m| {
                if let Some(entry) = m.get_mut(&key) {
                    entry.host_was_background = false;
                }
            });
            return;
        }
        let focus_epoch = FOCUS_EPOCH.load(Ordering::Relaxed);
        let now = std::time::Instant::now();
        let skip = LAST_REACTIVATE_AT
            .lock()
            .map(|mut entries| {
                let entries = entries.get_or_insert_with(HashMap::new);
                if entries
                    .get(&key)
                    .is_some_and(|last| now.duration_since(*last) < REACTIVATE_DEBOUNCE)
                {
                    return true;
                }
                entries.insert(key.clone(), now);
                false
            })
            .unwrap_or(true);
        with_map(|m| {
            if let Some(entry) = m.get_mut(&key) {
                entry.host_was_background = false;
            }
        });
        if skip {
            return;
        }
        let parent_raw = parent;
        let hwnd_raw = hwnd;
        let app2 = app.clone();
        // Whole cycle on a worker thread so we never recv on the UI thread
        // (that would deadlock if run_on_main_thread only posts).
        std::thread::spawn(move || {
            let (hid_tx, hid_rx) = std::sync::mpsc::channel::<Option<(isize, isize)>>();
            let hide_key = key.clone();
            let posted = app2
                .run_on_main_thread(move || {
                    let hid = unsafe {
                        let hosted = as_hwnd(hwnd_raw);
                        let host = as_hwnd(parent_raw);
                        let focused = GetFocus();
                        let shown = with_map(|m| {
                            m.get(&hide_key)
                                .is_some_and(|entry| entry.hwnd == hwnd_raw && entry.shown != 0)
                        });
                        if FOCUS_EPOCH.load(Ordering::Relaxed) != focus_epoch
                            || GetForegroundWindow() != host
                            || !contains_focus(hosted, focused)
                            || !shown
                            || !entry_live(hwnd_raw, pid)
                            || !IsWindowVisible(hosted).as_bool()
                            || IsHungAppWindow(hosted).as_bool()
                        {
                            None
                        } else {
                            let hidden = SetWindowPos(
                                hosted,
                                None,
                                0,
                                0,
                                0,
                                0,
                                SWP_NOACTIVATE
                                    | SWP_NOMOVE
                                    | SWP_NOSIZE
                                    | SWP_NOZORDER
                                    | SWP_HIDEWINDOW,
                            )
                            .is_ok();
                            hidden.then(|| (focused.0 as isize, GetFocus().0 as isize))
                        }
                    };
                    let _ = hid_tx.send(hid);
                })
                .is_ok();
            let hidden = if posted {
                hid_rx
                    .recv_timeout(std::time::Duration::from_millis(500))
                    .ok()
                    .flatten()
            } else {
                None
            };
            let Some((previous_focus, parked_focus)) = hidden else {
                debug_log(&format!("reactivate {key} hide skipped"));
                // A newer click cancels this recovery, including the retry.
                with_map(|m| {
                    if FOCUS_EPOCH.load(Ordering::Relaxed) == focus_epoch {
                        if let Some(entry) = m.get_mut(&key).filter(|entry| entry.hwnd == hwnd_raw)
                        {
                            entry.host_was_background = true;
                        }
                    }
                });
                if let Ok(mut g) = LAST_REACTIVATE_AT.lock() {
                    if let Some(map) = g.as_mut() {
                        map.remove(&key);
                    }
                }
                return;
            };
            std::thread::sleep(std::time::Duration::from_millis(48));
            let _ = app2.run_on_main_thread(move || unsafe {
                let hosted = as_hwnd(hwnd_raw);
                let host = as_hwnd(parent_raw);
                let shown = with_map(|m| {
                    m.get(&key)
                        .is_some_and(|entry| entry.hwnd == hwnd_raw && entry.shown != 0)
                });
                if !shown || !entry_live(hwnd_raw, pid) {
                    return;
                }
                let still_owns_intent = FOCUS_EPOCH.load(Ordering::Relaxed) == focus_epoch
                    && GetForegroundWindow() == host
                    && GetFocus() == as_hwnd(parked_focus)
                    && !IsHungAppWindow(hosted).as_bool();
                let _ = ShowWindow(hosted, SW_SHOWNA);
                if still_owns_intent {
                    let previous = as_hwnd(previous_focus);
                    let target = if contains_focus(hosted, previous) {
                        previous
                    } else {
                        hosted
                    };
                    if !contains_focus(hosted, GetFocus()) {
                        let _ = ensure_queue_shared(host, hosted, child_thread);
                        let _ = SetFocus(Some(target));
                    }
                }
                debug_log(&format!(
                    "reactivate 0x{hwnd_raw:X} focused={}",
                    contains_focus(hosted, GetFocus())
                ));
            });
        });
    }

    pub fn detach_all() {
        let entries: Vec<Embedded> = with_map(|m| m.drain().map(|(_, e)| e).collect());
        for entry in entries {
            let _ = release(&entry, ReleaseIntent::Cleanup);
        }
    }

    #[cfg(test)]
    mod frame_tests {
        use super::*;
        // Both fixtures create HWNDs in this test executable; process-wide
        // EnumWindows must not see the other test's fixture mid-takeover.
        static FIXTURE_WINDOWS: Mutex<()> = Mutex::new(());

        // Sample intermediate states, not just the final rect. A foreign UI
        // thread can draw between any two window-management calls.
        unsafe extern "system" fn observe_desktop_frame(
            hwnd: HWND,
            msg: u32,
            wp: WPARAM,
            lp: LPARAM,
            _: usize,
            data: usize,
        ) -> LRESULT {
            if GetParent(hwnd).is_err()
                && IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
            {
                (*(data as *const Cell<bool>)).set(true);
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }

        #[test]
        fn minimized_desktop_frame_can_be_found_adopted_and_returned_visible() {
            let _fixture = FIXTURE_WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
            use windows::core::w;
            use windows::Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, SW_SHOWMINNOACTIVE, WINDOW_EX_STYLE,
                WS_OVERLAPPEDWINDOW,
            };
            struct Window(HWND);
            impl Drop for Window {
                fn drop(&mut self) {
                    unsafe {
                        let _ = DestroyWindow(self.0);
                    }
                }
            }
            unsafe {
                let host = Window(
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        w!("STATIC"),
                        w!(""),
                        WS_OVERLAPPEDWINDOW,
                        -30000,
                        -30000,
                        800,
                        600,
                        None,
                        None,
                        None,
                        None,
                    )
                    .unwrap(),
                );
                let frame = Window(
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        w!("STATIC"),
                        w!("Minimized workspace - QA"),
                        WS_OVERLAPPEDWINDOW,
                        100,
                        100,
                        600,
                        400,
                        None,
                        None,
                        None,
                        None,
                    )
                    .unwrap(),
                );
                let name = image_stem(std::process::id()).unwrap();
                let mut desktop_rect = RECT::default();
                GetWindowRect(frame.0, &mut desktop_rect).unwrap();
                for (initial, maximized) in [
                    (SW_HIDE, false),
                    (SW_SHOWMINNOACTIVE, false),
                    (SW_SHOWMINNOACTIVE, true),
                ] {
                    if maximized {
                        let _ = ShowWindow(frame.0, SW_SHOWMAXIMIZED);
                    }
                    let _ = ShowWindow(frame.0, initial);
                    if initial == SW_SHOWMINNOACTIVE {
                        assert!(IsIconic(frame.0).as_bool());
                        assert_eq!(
                            find_window(&name).map(|f| f.hwnd),
                            Some(frame.0),
                            "minimized frame still belongs to the running app"
                        );
                    }
                    let style = GetWindowLongPtrW(frame.0, GWL_STYLE);
                    let exstyle = GetWindowLongPtrW(frame.0, GWL_EXSTYLE);
                    let (attached_thread, placement) = take_over(frame.0, host.0, false).unwrap();
                    place(frame.0, 0.0, 0.0, 650.0, 480.0, 1.0, true);
                    assert_eq!(GetParent(frame.0).unwrap(), host.0);
                    assert!(!IsIconic(frame.0).as_bool());
                    assert_eq!(window_size(frame.0), (650, 480));
                    let _ = ShowWindow(frame.0, SW_HIDE); // The return button hides the slot first.
                    with_map(|m| {
                        m.insert(
                            map_key(&name),
                            Embedded {
                                hwnd: frame.0 .0 as isize,
                                pid: std::process::id(),
                                title: name.clone(),
                                class: "STATIC".into(),
                                parent: host.0 .0 as isize,
                                style,
                                exstyle,
                                owner: 0,
                                shown: 0,
                                attached_thread,
                                placement,
                                host_was_background: false,
                                attached_at: std::time::Instant::now(),
                            },
                        )
                    });
                    detach(&name, true).unwrap();
                    assert_eq!(GetParent(frame.0).ok(), None);
                    assert!(IsWindowVisible(frame.0).as_bool() && !IsIconic(frame.0).as_bool());
                    assert_eq!(IsZoomed(frame.0).as_bool(), maximized);
                    if maximized {
                        let _ = ShowWindow(frame.0, SW_RESTORE);
                    }
                    let mut rect = RECT::default();
                    GetWindowRect(frame.0, &mut rect).unwrap();
                    assert_eq!(
                        rect, desktop_rect,
                        "preserve desktop bounds across repeated handoffs"
                    );
                }
                assert!(
                    detach(&name, true).is_err(),
                    "cannot report a second successful handoff"
                );
                assert!(detach(&name, false).is_ok(), "cleanup stays idempotent");
            }
        }

        #[test]
        fn external_restore_after_route_exit_opens_a_desktop_frame() {
            use windows::core::w;
            use windows::Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
            };
            let _fixture = FIXTURE_WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
            struct Window(HWND);
            impl Drop for Window {
                fn drop(&mut self) {
                    unsafe {
                        let _ = DestroyWindow(self.0);
                    }
                }
            }
            unsafe {
                let host = Window(
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        w!("STATIC"),
                        w!("Host"),
                        WS_OVERLAPPEDWINDOW,
                        -30000,
                        -30000,
                        900,
                        600,
                        None,
                        None,
                        None,
                        None,
                    )
                    .unwrap(),
                );
                let frame = Window(
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        w!("STATIC"),
                        w!("App"),
                        WS_OVERLAPPEDWINDOW,
                        80,
                        100,
                        600,
                        440,
                        None,
                        None,
                        None,
                        None,
                    )
                    .unwrap(),
                );
                let mut original = RECT::default();
                GetWindowRect(frame.0, &mut original).unwrap();
                for docked in [false, true] {
                    let _ = ShowWindow(
                        frame.0,
                        windows::Win32::UI::WindowsAndMessaging::SW_SHOWMINNOACTIVE,
                    );
                    let _ = ShowWindow(host.0, SW_SHOWNA);
                    let exposed = Cell::new(false);
                    assert!(SetWindowSubclass(
                        frame.0,
                        Some(observe_desktop_frame),
                        2,
                        &exposed as *const Cell<bool> as usize
                    )
                    .as_bool());
                    let style = GetWindowLongPtrW(frame.0, GWL_STYLE);
                    let exstyle = GetWindowLongPtrW(frame.0, GWL_EXSTYLE);
                    let (attached_thread, placement) = take_over(frame.0, host.0, docked).unwrap();
                    let flashed_on_resume = exposed.replace(false);
                    place(frame.0, 0., 0., 600., 400., 1., false);
                    with_map(|m| {
                        m.insert(
                            "route-test".into(),
                            Embedded {
                                hwnd: frame.0 .0 as isize,
                                pid: std::process::id(),
                                title: String::new(),
                                class: "STATIC".into(),
                                style,
                                exstyle,
                                parent: host.0 .0 as isize,
                                owner: 0,
                                shown: 0,
                                attached_thread,
                                placement,
                                host_was_background: false,
                                attached_at: std::time::Instant::now(),
                            },
                        )
                    });
                    assert!(
                        !IsWindowVisible(frame.0).as_bool(),
                        "stage before revealing"
                    );
                    set_visible("route-test", true).unwrap();
                    assert!(IsWindowVisible(frame.0).as_bool() && !IsIconic(frame.0).as_bool());
                    assert_eq!(window_size(frame.0), (600, 400));
                    if docked {
                        assert_eq!(dock_owner(frame.0), Some(host.0));
                        assert!(
                            !IsChild(host.0, frame.0).as_bool(),
                            "keep GPU rendering top-level"
                        );
                    }
                    park("route-test").unwrap();
                    let flashed_on_exit = exposed.get();
                    assert!(
                        RemoveWindowSubclass(frame.0, Some(observe_desktop_frame), 2).as_bool()
                    );
                    assert!(!flashed_on_resume && !flashed_on_exit, "desktop frame flashed: resume={flashed_on_resume}, exit={flashed_on_exit}, docked={docked}");
                    let parked = PARKED.lock().unwrap().remove("route-test").unwrap();
                    assert!(resumable(&parked));
                    assert!(GetParent(frame.0).is_err());
                    let _ = ShowWindow(frame.0, SW_RESTORE);
                    assert!(
                        IsWindowVisible(frame.0).as_bool() && !IsChild(host.0, frame.0).as_bool()
                    );
                    assert!(
                        !resumable(&parked),
                        "do not recapture a frame opened on the desktop"
                    );
                    let mut rect = RECT::default();
                    GetWindowRect(frame.0, &mut rect).unwrap();
                    assert_eq!(rect, original);
                }
            }
        }

        /// Exercise actual HWND reparenting and geometry without touching any
        /// user's applications. The host stays offscreen throughout.
        #[test]
        fn native_hidden_panes_restore_original_frames_on_release() {
            let _fixture = FIXTURE_WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
            use windows::core::w;
            use windows::Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
            };
            struct TestWindow(HWND);
            impl Drop for TestWindow {
                fn drop(&mut self) {
                    unsafe {
                        let _ = DestroyWindow(self.0);
                    }
                }
            }
            unsafe {
                let host = TestWindow(
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        w!("STATIC"),
                        w!("Quick Apps test host"),
                        WS_OVERLAPPEDWINDOW,
                        -30000,
                        -30000,
                        1000,
                        700,
                        None,
                        None,
                        None,
                        None,
                    )
                    .unwrap(),
                );
                for (x, width, restore_visibility, maximized) in [
                    (0, 300, true, false),
                    (310, 690, true, false),
                    (310, 690, false, false),
                    (0, 300, true, true),
                ] {
                    let pane = TestWindow(
                        CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            w!("STATIC"),
                            w!("Quick Apps test pane"),
                            WS_OVERLAPPEDWINDOW,
                            120,
                            95,
                            600,
                            400,
                            None,
                            None,
                            None,
                            None,
                        )
                        .unwrap(),
                    );
                    if maximized {
                        let _ = ShowWindow(
                            pane.0,
                            windows::Win32::UI::WindowsAndMessaging::SW_SHOWMAXIMIZED,
                        );
                    }
                    let mut original_rect = RECT::default();
                    GetWindowRect(pane.0, &mut original_rect).unwrap();
                    let style = GetWindowLongPtrW(pane.0, GWL_STYLE)
                        | if x > 0 { WS_VISIBLE.0 as isize } else { 0 };
                    let exstyle = GetWindowLongPtrW(pane.0, GWL_EXSTYLE);
                    let (attached_thread, placement) = take_over(pane.0, host.0, false).unwrap();
                    place(pane.0, x as f64, 0.0, width as f64, 500.0, 1.0, false);
                    assert_eq!(GetParent(pane.0).unwrap(), host.0);
                    assert_eq!(
                        GetWindowLongPtrW(pane.0, GWL_STYLE) & WS_VISIBLE.0 as isize,
                        0
                    );
                    let mut rect = RECT::default();
                    GetWindowRect(pane.0, &mut rect).unwrap();
                    assert_eq!(rect.right - rect.left, width);
                    assert_eq!(rect.bottom - rect.top, 500);
                    let mut pid = 0;
                    GetWindowThreadProcessId(pane.0, Some(&mut pid));
                    release(
                        &Embedded {
                            hwnd: pane.0 .0 as isize,
                            pid,
                            title: String::new(),
                            class: "STATIC".into(),
                            parent: host.0 .0 as isize,
                            style,
                            exstyle,
                            owner: 0,
                            shown: 0,
                            attached_thread,
                            placement,
                            host_was_background: false,
                            attached_at: std::time::Instant::now(),
                        },
                        if restore_visibility {
                            ReleaseIntent::Cleanup
                        } else {
                            ReleaseIntent::Retire
                        },
                    )
                    .unwrap();
                    assert_eq!(GetParent(pane.0).unwrap_or_default(), HWND::default());
                    assert_eq!(
                        GetWindowLongPtrW(pane.0, GWL_STYLE) & WS_CHILD.0 as isize,
                        0
                    );
                    assert_eq!(
                        GetWindowLongPtrW(pane.0, GWL_STYLE) & WS_CAPTION.0 as isize,
                        style & WS_CAPTION.0 as isize
                    );
                    assert_eq!(IsWindowVisible(pane.0).as_bool(), (x > 0 || maximized) && restore_visibility,
                        "detach restores original visibility; replacement keeps a retired frame hidden");
                    if restore_visibility {
                        GetWindowRect(pane.0, &mut rect).unwrap();
                        assert_eq!(
                            rect, original_rect,
                            "return the desktop frame, not the hosted pane rect"
                        );
                        assert_eq!(IsZoomed(pane.0).as_bool(), maximized);
                        if maximized {
                            let _ = ShowWindow(pane.0, SW_RESTORE);
                            GetWindowRect(pane.0, &mut rect).unwrap();
                            assert_eq!(
                                (rect.right - rect.left, rect.bottom - rect.top),
                                (600, 400)
                            );
                        }
                    }
                }
            }
        }

        fn cand(class: &str, title: &str, visible: bool, style: isize, area: i64) -> Candidate {
            Candidate {
                hwnd: as_hwnd(0x1000),
                pid: 42,
                stem: "deepseek harness".into(),
                exe_path: None,
                class: class.into(),
                title: title.into(),
                visible,
                owned: false,
                toolwindow: false,
                iconic: false,
                style,
                area,
                foreground: visible,
            }
        }

        // A real Electron frame.
        const FRAME_STYLE: isize = (WS_CAPTION.0 as isize) | (WS_THICKFRAME.0 as isize);

        #[test]
        fn magpie_hidden_main_vs_tray_panel_and_event_window() {
            let main = Candidate {
                stem: "magpie".into(),
                ..cand("WailsWebviewWindow", "magpie", false, 0x04cf0000, 900_000)
            };
            // Observed on Windows when only Magpie's tray panel and event loop remained.
            let panel = Candidate {
                toolwindow: true,
                style: 0x04c00000,
                area: 484 * 616,
                ..main.clone()
            };
            let event_loop = Candidate {
                title: "__wails_hidden_mainthread".into(),
                area: 131 * 36,
                ..main.clone()
            };
            assert!(looks_like_main_frame_hidden(&main, "Magpie"));
            assert!(!looks_like_main_frame_hidden(&panel, "magpie"));
            assert!(is_non_ui_window(&panel) && is_non_ui_window(&event_loop));
        }

        #[test]
        fn electron_error_dialog_is_never_a_main_frame() {
            // The exact window the slot latched onto: #32770 "… is unavailable",
            // visible, captioned, half-a-megapixel. It passed every old check.
            let decoy = cand(
                "#32770",
                "DeepSeek Harness is unavailable",
                true,
                FRAME_STYLE,
                555_966,
            );
            assert!(is_crash_or_dialog_window(&decoy));
            assert!(!looks_like_main_frame(&decoy));
            assert!(is_non_ui_window(&decoy));
        }

        #[test]
        fn owned_dock_is_limited_to_known_top_level_renderers() {
            assert!(uses_owned_dock(&map_key("360ChromeX")));
            assert!(uses_owned_dock(&map_key(" 360ChromeX.EXE ")));
            assert!(uses_owned_dock(&map_key("DeepSeek Harness")));
            assert!(uses_owned_dock(&map_key(" DeepSeek Harness.EXE ")));
            for process in [
                "chrome",
                "msedge",
                "magpie",
                "deepseek harness-helper",
                "360ChromeX-helper",
            ] {
                assert!(!uses_owned_dock(process));
            }
        }

        #[test]
        fn real_chromium_frame_still_qualifies() {
            let frame = cand(
                "Chrome_WidgetWin_1",
                "DeepSeek Harness",
                true,
                FRAME_STYLE,
                3_920_304,
            );
            assert!(!is_crash_or_dialog_window(&frame));
            assert!(looks_like_main_frame(&frame));
            assert!(!is_non_ui_window(&frame));
        }

        #[test]
        fn unresponsive_title_is_rejected_even_on_other_classes() {
            let hung = cand(
                "Chrome_WidgetWin_1",
                "DeepSeek Harness (无响应)",
                true,
                FRAME_STYLE,
                3_920_304,
            );
            assert!(is_crash_or_dialog_window(&hung));
            assert!(!looks_like_main_frame(&hung));
        }

        #[test]
        fn tao_event_target_is_never_adopted() {
            // tao (Tauri) per-thread event pump: WS_POPUP|WS_VISIBLE, untitled,
            // enumerable before the real frame exists. Adopting it used to make
            // the launch look like "did not embed" while the real window sat on
            // the desktop.
            let tao_style = (WS_POPUP.0 as isize) | (WS_VISIBLE.0 as isize);
            let decoy = cand("Tao Thread Event Target", "", true, tao_style, 4_000_000);
            assert!(is_helper_class(&decoy.class));
            assert!(is_non_ui_window(&decoy));
            assert!(!looks_like_main_frame(&decoy));
            assert!(!is_offerable(&decoy));
            // The untitled-borderless shape is rejected even under another name.
            let stray = cand("SomeApp Helper", "", true, tao_style, 4_000_000);
            assert!(!is_non_ui_window(&stray));
            assert!(!looks_like_main_frame(&stray));
            assert!(!is_offerable(&stray));
            // EchoBird's single-instance helper: TITLED but still borderless and
            // WS_EX_TOOLWINDOW. A title alone must not make it adoptable.
            let helper = cand(
                "com.echobird.ai-sic",
                "com.echobird.ai-siw",
                true,
                tao_style,
                4_000_000,
            );
            let mut helper = helper;
            helper.toolwindow = true;
            assert!(!is_non_ui_window(&helper));
            assert!(!looks_like_main_frame(&helper));
            assert!(!is_offerable(&helper));
            // …and it must not win any find_window fallback rule either.
            assert!(!stray_frame_ok(&helper));
        }

        #[test]
        fn stem_of_path_drops_the_extension_in_any_case() {
            assert_eq!(stem_of_path(r"D:\apps\Foo Bar\foo.exe"), "foo");
            assert_eq!(stem_of_path(r"C:\TOOLS\GIT.EXE"), "GIT");
            assert_eq!(stem_of_path("cursor"), "cursor");
            assert_eq!(stem_of_path(r"C:\x.tool\thing"), "thing");
        }

        #[test]
        fn running_list_offers_app_frames_only() {
            let frame = cand(
                "Chrome_WidgetWin_1",
                "notes - Cursor",
                true,
                FRAME_STYLE,
                900_000,
            );
            assert!(is_offerable(&frame));

            // Shell surfaces look like frames but are never hostable apps.
            let desktop = cand("Progman", "Program Manager", true, FRAME_STYLE, 2_000_000);
            assert!(!is_offerable(&desktop));
            let uwp = cand(
                "ApplicationFrameWindow",
                "Calculator",
                true,
                FRAME_STYLE,
                600_000,
            );
            assert!(!is_offerable(&uwp));

            // Already parented into us, or an untitled stub.
            let hosted = cand(
                "Chrome_WidgetWin_1",
                "notes - Cursor",
                true,
                FRAME_STYLE | WS_CHILD.0 as isize,
                900_000,
            );
            assert!(!is_offerable(&hosted));
            let minimized = Candidate {
                iconic: true,
                ..cand(
                    "Chrome_WidgetWin_1",
                    "notes - Cursor",
                    true,
                    FRAME_STYLE,
                    900_000,
                )
            };
            assert!(is_offerable(&minimized));
            assert!(!is_offerable(&Candidate {
                owned: true,
                ..minimized.clone()
            }));
            assert!(!is_offerable(&Candidate {
                visible: false,
                ..minimized.clone()
            }));
            assert!(!is_offerable(&Candidate {
                toolwindow: true,
                ..minimized
            }));
            let untitled = cand("Chrome_WidgetWin_1", "  ", true, FRAME_STYLE, 900_000);
            assert!(!is_offerable(&untitled));
        }

        #[test]
        fn normalize_exe_key_ignores_case_and_separators() {
            assert_eq!(
                normalize_exe_key(r"C:\Program Files\App\App.EXE"),
                r"c:\program files\app\app.exe"
            );
            assert_eq!(
                normalize_exe_key("C:/Program Files/App/App.exe"),
                r"c:\program files\app\app.exe"
            );
            assert_eq!(normalize_exe_key("   "), "");
        }

        #[test]
        fn workspace_frame_wins_over_welcome_window() {
            let welcome = cand("Chrome_WidgetWin_1", "Cursor", true, FRAME_STYLE, 1_500_000);
            let workspace = cand(
                "Chrome_WidgetWin_1",
                "ai-workbench - Cursor",
                true,
                FRAME_STYLE,
                900_000,
            );
            assert!(better_frame(&workspace, &welcome));
            assert!(!better_frame(&welcome, &workspace));
        }
    }
}

/// Hand every adopted window back to the desktop. Called on exit: adopted
/// windows are our children, so Windows would destroy them with us.
pub fn release_all() {
    #[cfg(windows)]
    imp::detach_all();
}

/// Locate the desktop window for `process_name`. `attached` tells the two apart.
#[tauri::command]
pub async fn desktop_embed_find(process_name: String) -> Result<Option<DesktopWindowInfo>, String> {
    #[cfg(windows)]
    {
        Ok(imp::find_info(&process_name))
    }
    #[cfg(not(windows))]
    {
        let _ = process_name;
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// Every top-level window the process owns — the troubleshooting view shown
/// when adoption finds nothing usable.
#[tauri::command]
pub async fn desktop_embed_candidates(
    process_name: String,
) -> Result<Vec<DesktopWindowCandidate>, String> {
    #[cfg(windows)]
    {
        Ok(imp::describe_candidates(&process_name))
    }
    #[cfg(not(windows))]
    {
        let _ = process_name;
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// Every running app that could be hosted here — one row per process.
///
/// Powers the app library's "running now" list and the page's status dots.
/// A failure is not fatal for either caller: the page degrades to "no status
/// dots" and the library to "nothing running".
#[tauri::command]
pub async fn desktop_embed_running_apps() -> Result<Vec<DesktopRunningApp>, String> {
    #[cfg(windows)]
    {
        // EnumWindows plus one OpenProcess per unseen pid is tens of ms of
        // blocking work: keep it off the async runtime's worker threads.
        tokio::task::spawn_blocking(imp::all_running_apps)
            .await
            .map_err(|e| format!("扫描运行中的应用失败: {e}"))
    }
    #[cfg(not(windows))]
    {
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// Resolve the process that actually owns a window for `exe_path`.
///
/// Used when the name derived from the file name finds nothing: an app that
/// was added from the library or by picking an `.exe` may run under a different
/// image name (launcher, renamed vendor binary). `None` simply means "no window
/// for this path yet" — the caller keeps waiting for the launch.
#[tauri::command]
pub async fn desktop_embed_process_for_exe(exe_path: String) -> Result<Option<String>, String> {
    #[cfg(windows)]
    {
        tokio::task::spawn_blocking(move || imp::process_for_exe(&exe_path))
            .await
            .map_err(|e| format!("解析进程名失败: {e}"))
    }
    #[cfg(not(windows))]
    {
        let _ = exe_path;
        Ok(None)
    }
}

/// Take the window over and place it at the slot (logical coordinates).
#[tauri::command]
#[allow(clippy::too_many_arguments)] // IPC 命令的参数就是前端一次给的槽位几何
pub async fn desktop_embed_attach(
    app: tauri::AppHandle,
    process_name: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    dpr: Option<f64>,
) -> Result<DesktopWindowInfo, String> {
    #[cfg(windows)]
    {
        imp::attach(&app, &process_name, x, y, width, height, false, dpr)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, process_name, x, y, width, height, dpr);
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// Adopt with an in-process scan loop, so a window appearing on the desktop is
/// taken over within one frame of showing up (no desktop flash).
#[tauri::command]
#[allow(clippy::too_many_arguments)] // IPC 命令的参数就是前端一次给的槽位几何
pub async fn desktop_embed_attach_wait(
    app: tauri::AppHandle,
    process_name: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    wait_ms: u64,
    dpr: Option<f64>,
    request_id: Option<String>,
) -> Result<DesktopWindowInfo, String> {
    #[cfg(windows)]
    {
        let guard = request_id
            .as_deref()
            .map(crate::cancellation::CancelGuard::new);
        // Register before yielding to spawn_blocking so cancellation can see it.
        let owned_id = request_id.clone();
        let task = tokio::task::spawn_blocking(move || {
            imp::attach_wait(
                &app,
                &process_name,
                x,
                y,
                width,
                height,
                wait_ms,
                dpr,
                owned_id.as_deref(),
            )
        });
        let result = task.await.map_err(|e| format!("嵌入失败: {e}"))?;
        drop(guard);
        result
    }
    #[cfg(not(windows))]
    {
        let _ = (
            app,
            process_name,
            x,
            y,
            width,
            height,
            wait_ms,
            dpr,
            request_id,
        );
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// Adopt the window the user picked from the candidate list.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // IPC 命令的参数就是前端一次给的槽位几何
pub async fn desktop_embed_attach_window(
    app: tauri::AppHandle,
    process_name: String,
    hwnd: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    dpr: Option<f64>,
) -> Result<DesktopWindowInfo, String> {
    #[cfg(windows)]
    {
        imp::attach_window(&app, &process_name, &hwnd, x, y, width, height, dpr, true)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, process_name, hwnd, x, y, width, height, dpr);
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// Leave the route without leaving a child that the app can reveal over it.
#[tauri::command]
pub async fn desktop_embed_park(process_name: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::park(&process_name)
    }
    #[cfg(not(windows))]
    {
        let _ = process_name;
        Ok(())
    }
}

/// Reclaim only the exact window parked by us, if it is still minimized.
#[tauri::command]
pub async fn desktop_embed_resume(
    app: tauri::AppHandle,
    process_name: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    dpr: Option<f64>,
) -> Result<Option<DesktopWindowInfo>, String> {
    #[cfg(windows)]
    {
        imp::resume(&app, &process_name, x, y, width, height, dpr)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, process_name, x, y, width, height, dpr);
        Ok(None)
    }
}

/// Follow the slot while the page resizes; repairs the link when needed.
#[tauri::command]
pub async fn desktop_embed_relayout(
    app: tauri::AppHandle,
    process_name: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    dpr: Option<f64>,
) -> Result<DesktopRelayoutResult, String> {
    #[cfg(windows)]
    {
        imp::relayout(&app, &process_name, x, y, width, height, dpr)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, process_name, x, y, width, height, dpr);
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// Show or hide the adopted window (page switched away / app minimised).
#[tauri::command]
pub async fn desktop_embed_show(process_name: String, visible: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::set_visible(&process_name, visible)
    }
    #[cfg(not(windows))]
    {
        let _ = (process_name, visible);
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// When requested by the return button, also reveal the standalone window.
#[tauri::command]
pub async fn desktop_embed_detach(
    process_name: String,
    reveal: Option<bool>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::detach(&process_name, reveal.unwrap_or(false))
    }
    #[cfg(not(windows))]
    {
        let _ = (process_name, reveal);
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// Clear an app-side minimize/maximize on the hosted window.
#[tauri::command]
pub async fn desktop_embed_restore(process_name: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::restore(&process_name)
    }
    #[cfg(not(windows))]
    {
        let _ = process_name;
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// Keyboard focus for the hosted window (page bring-back / picker close).
#[tauri::command]
pub async fn desktop_embed_focus(
    app: tauri::AppHandle,
    process_name: String,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::focus(&app, &process_name);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (app, process_name);
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// Sync the reactivate veil color from the live theme (`--float-bar-bg` as
/// Win32 COLORREF `0x00BBGGRR`). Heartbeat-triggered reactivate uses the
/// last value stored here.
#[tauri::command]
pub async fn desktop_embed_set_veil_bgr(bgr: u32) -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::set_veil_bgr(bgr);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = bgr;
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// Release every adopted window (used on exit so they are not destroyed).
#[tauri::command]
pub async fn desktop_embed_detach_all() -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::detach_all();
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

/// Windows currently adopted into the workbench, for resyncing the page.
#[tauri::command]
pub async fn desktop_embed_list() -> Result<Vec<DesktopWindowInfo>, String> {
    #[cfg(windows)]
    {
        Ok(imp::list())
    }
    #[cfg(not(windows))]
    {
        Err("当前系统不支持嵌入桌面应用".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_dtos_use_camel_case_process_name() {
        let info = DesktopWindowInfo {
            process_name: "Cursor".into(),
            pid: 42,
            title: "workspace - Cursor".into(),
            class: "Chrome_WidgetWin_1".into(),
            attached: true,
            warning: String::new(),
        };
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(json["processName"], "Cursor");
        assert!(json.get("process_name").is_none());

        let relayout = DesktopRelayoutResult {
            state: "ok".into(),
            title: "workspace - Cursor".into(),
            class: "Chrome_WidgetWin_1".into(),
            warning: String::new(),
        };
        let json = serde_json::to_value(&relayout).unwrap();
        assert_eq!(json["state"], "ok");

        let candidate = DesktopWindowCandidate {
            process_name: "Cursor".into(),
            pid: 42,
            hwnd: "0x00010123".into(),
            class: "Chrome_WidgetWin_1".into(),
            title: "workspace - Cursor".into(),
            visible: true,
            owned: false,
            area: 100,
            width: 10,
            height: 10,
            recommended: true,
            current: false,
        };
        let json = serde_json::to_value(&candidate).unwrap();
        assert_eq!(json["processName"], "Cursor");
        assert!(json.get("process_name").is_none());
    }
}
