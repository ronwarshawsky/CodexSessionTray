use crate::scanner::{scan, Scan};
use std::{collections::BTreeSet, sync::Mutex, thread};
type H = isize;
const VERSION: &str = env!("CARGO_PKG_VERSION");
fn app_title() -> String {
    format!("Codex sessions | v{VERSION}")
}
fn show_version(h: H) {
    let exe = std::env::current_exe()
        .ok()
        .map(|x| x.display().to_string())
        .unwrap_or_default();
    let msg = format!(
        "Codex Session Tray v{VERSION}\r\nPID: {}\r\n{exe}",
        std::process::id()
    );
    unsafe {
        MessageBoxW(h, w(&msg).as_ptr(), w("Show version").as_ptr(), 0x40000);
    }
}
#[repr(C)]
struct Msg {
    hwnd: H,
    msg: u32,
    wp: usize,
    lp: isize,
    time: u32,
    x: i32,
    y: i32,
    private: u32,
}
#[repr(C)]
struct Wc {
    style: u32,
    proc: extern "system" fn(H, u32, usize, isize) -> isize,
    ce: i32,
    we: i32,
    instance: H,
    icon: H,
    cursor: H,
    brush: H,
    menu: *const u16,
    class: *const u16,
}
#[repr(C)]
struct Nid {
    size: u32,
    hwnd: H,
    id: u32,
    flags: u32,
    callback: u32,
    icon: H,
    tip: [u16; 128],
    state: u32,
    mask: u32,
    info: [u16; 256],
    timeout: u32,
    title: [u16; 64],
    info_flags: u32,
    guid: [u8; 16],
    balloon: H,
}
#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(c: *const Wc) -> u16;
    fn CreateWindowExW(
        ex: u32,
        c: *const u16,
        t: *const u16,
        s: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: H,
        menu: H,
        inst: H,
        param: H,
    ) -> H;
    fn DefWindowProcW(h: H, m: u32, w: usize, l: isize) -> isize;
    fn GetMessageW(m: *mut Msg, h: H, min: u32, max: u32) -> i32;
    fn DispatchMessageW(m: *const Msg) -> isize;
    fn SetTimer(h: H, id: usize, ms: u32, cb: H) -> usize;
    fn KillTimer(h: H, id: usize) -> i32;
    fn LoadIconW(h: H, name: usize) -> H;
    fn PostQuitMessage(code: i32);
    fn MessageBoxW(h: H, text: *const u16, caption: *const u16, kind: u32) -> i32;
    fn CreatePopupMenu() -> H;
    fn AppendMenuW(menu: H, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenu(menu: H, flags: u32, x: i32, y: i32, res: i32, h: H, r: H) -> i32;
    fn GetCursorPos(p: *mut i32) -> i32;
    fn DestroyMenu(menu: H) -> i32;
    fn SetForegroundWindow(h: H) -> i32;
    fn DestroyWindow(h: H) -> i32;
    fn ShowWindow(h: H, c: i32) -> i32;
    fn SetWindowPos(h: H, after: H, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
    fn MoveWindow(h: H, x: i32, y: i32, w: i32, hh: i32, redraw: i32) -> i32;
    fn SendMessageW(h: H, m: u32, w: usize, l: isize) -> isize;
    fn EnumWindows(cb: extern "system" fn(H, isize) -> i32, p: isize) -> i32;
    fn IsWindowVisible(h: H) -> i32;
    fn GetWindowTextW(h: H, b: *mut u16, n: i32) -> i32;
    fn GetClassNameW(h: H, b: *mut u16, n: i32) -> i32;
    fn IsIconic(h: H) -> i32;
    fn SetFocus(h: H) -> H;
    fn GetDlgItem(h: H, id: i32) -> H;
}
#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(m: u32, n: *const Nid) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(p: *const u16) -> H;
    fn CreateMutexW(a: H, b: i32, n: *const u16) -> H;
    fn GetLastError() -> u32;
}
const CALLBACK: u32 = 0x8001;
const SCAN_DONE: u32 = 0x8002;
const FOCUS_DONE: u32 = 0x8003;
const PIN_TIMER: usize = 201;
const VISIBLE_REFRESH_TIMER: usize = 202;
const PIN_MAX_ATTEMPTS: usize = 15;
static PIN_ATTEMPTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static PIN_QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
enum Navigation {
    Terminal(H),
    Project(H, String),
}
static FOCUS_RESULT: Mutex<Option<Result<Navigation, String>>> = Mutex::new(None);
static FOCUS_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[link(name = "user32")]
extern "system" {
    fn PostMessageW(h: H, m: u32, w: usize, l: isize) -> i32;
}
static PENDING: Mutex<Option<Scan>> = Mutex::new(None);
type Row = (bool, String, String, String, String);
static ROWS: Mutex<Vec<Row>> = Mutex::new(Vec::new());
static SHOWN: Mutex<Vec<Row>> = Mutex::new(Vec::new());
static PANEL: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static TRAY: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static MANUAL_REFRESH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static VIEW: Mutex<(Vec<String>, BTreeSet<String>, bool, bool)> =
    Mutex::new((Vec::new(), BTreeSet::new(), false, false));
static POPUP_REQUESTS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn popup_requests(previous: &BTreeSet<String>, rows: &[Row]) -> (BTreeSet<String>, bool) {
    let mut next = BTreeSet::new();
    let mut new_request = false;
    for (_, status, _, id, _) in rows {
        if id.is_empty() {
            continue;
        }
        if matches!(
            status.as_str(),
            "REVIEW_REQUEST" | "INPUT_REQUEST" | "POSSIBLE_QUESTION"
        ) {
            if !previous.contains(id) {
                new_request = true;
            }
            next.insert(id.clone());
        } else if !matches!(status.as_str(), "ACTIVE" | "IDLE") && previous.contains(id) {
            // Unknown history is not evidence that the request was resolved.
            next.insert(id.clone());
        }
    }
    (next, new_request)
}
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn fill(dst: &mut [u16], s: &str) {
    let max = dst.len().saturating_sub(1);
    for (d, c) in dst.iter_mut().take(max).zip(s.encode_utf16()) {
        *d = c;
    }
}
fn nid(h: H, flags: u32, icon: usize) -> Nid {
    unsafe {
        let mut n: Nid = std::mem::zeroed();
        n.size = std::mem::size_of::<Nid>() as u32;
        n.hwnd = h;
        n.id = 1;
        n.flags = flags;
        n.callback = CALLBACK;
        n.icon = LoadIconW(0, icon);
        n
    }
}

fn target_matches(title: &str, session: &str, id: &str) -> bool {
    let t = title.trim().to_lowercase();
    let s = session.trim().to_lowercase();
    (!id.is_empty() && t.contains(&id.to_lowercase()))
        || (!s.is_empty()
            && s != "(untitled)"
            && (t == s
                || t == format!("codex - {s}")
                || t == format!("{s} - codex")
                || t == format!("{s} — codex")))
}
extern "system" fn collect_terminal(h: H, p: isize) -> i32 {
    unsafe {
        if IsWindowVisible(h) == 0 {
            return 1;
        }
        let mut class = [0u16; 128];
        let mut title = [0u16; 512];
        let nc = GetClassNameW(h, class.as_mut_ptr(), 128);
        let nt = GetWindowTextW(h, title.as_mut_ptr(), 512);
        if nc > 0 && nt > 0 {
            let c = String::from_utf16_lossy(&class[..nc as usize]);
            if c == "ConsoleWindowClass" || c == "CASCADIA_HOSTING_WINDOW_CLASS" {
                (&mut *(p as *mut Vec<(H, String)>))
                    .push((h, String::from_utf16_lossy(&title[..nt as usize])));
            }
        }
    }
    1
}
fn focus_session_ide(session_id: &str, session_name: &str) -> Result<H, String> {
    crate::ide::focus_session(session_id, session_name)
}
fn open_row(panel: H) {
    let idx = unsafe { SendMessageW(GetDlgItem(panel, 101), 0x100c, usize::MAX, 2) };
    if idx < 0 {
        return;
    }
    let Some((_, status, title, id, age)) = SHOWN.lock().unwrap().get(idx as usize).cloned() else {
        return;
    };
    let actual_title = title.rsplit_once(" [").map(|x| x.0).unwrap_or(&title);
    let mut windows: Vec<(H, String)> = Vec::new();
    unsafe {
        EnumWindows(collect_terminal, &mut windows as *mut _ as isize);
    }
    let found: Vec<_> = windows
        .iter()
        .filter(|(_, text)| target_matches(text, actual_title, &id))
        .collect();
    if let [(h, _)] = found.as_slice() {
        unsafe {
            if IsIconic(*h) != 0 {
                ShowWindow(*h, 9);
            }
            if SetForegroundWindow(*h) != 0 {
                ShowWindow(panel, 0);
                return;
            }
        }
    }
    if !FOCUS_BUSY.swap(true, std::sync::atomic::Ordering::AcqRel) {
        let actual_title = actual_title.to_owned();
        thread::spawn(move || {
            let result = match focus_session_ide(&id, &actual_title) {
                Ok(hwnd) => Ok(Navigation::Terminal(hwnd)),
                Err(error) => match crate::ide::project_window(&id) {
                    Ok(hwnd) => Ok(Navigation::Project(hwnd, actual_title.clone())),
                    Err(_) => Err(format!("{title}\r\n{status} | Last log update: {age} ago\r\nSession ID: {id}\r\n\r\n{error}\r\nFind this session in your terminal.\r\nTip: Ctrl+C copies this dialog's text.")),
                },
            };
            *FOCUS_RESULT.lock().unwrap() = Some(result);
            unsafe {
                PostMessageW(panel, FOCUS_DONE, 0, 0);
            }
        });
    }
}
extern "system" fn panel_proc(h: H, m: u32, wp: usize, l: isize) -> isize {
    match m {
        0x10 => {
            unsafe {
                KillTimer(h, PIN_TIMER);
                KillTimer(h, VISIBLE_REFRESH_TIMER);
                ShowWindow(h, 0);
            }
            0
        }
        0x113 if wp == PIN_TIMER => {
            attempt_pin(h);
            0
        }
        0x113 if wp == VISIBLE_REFRESH_TIMER => {
            unsafe {
                PostMessageW(TRAY.load(std::sync::atomic::Ordering::Relaxed), 0x113, 1, 0);
            }
            0
        }
        FOCUS_DONE => {
            FOCUS_BUSY.store(false, std::sync::atomic::Ordering::Release);
            let r = FOCUS_RESULT.lock().unwrap().take();
            match r {
                Some(Ok(navigation)) => unsafe {
                    let (target, warning) = match navigation {
                        Navigation::Terminal(hwnd) => (hwnd, None),
                        Navigation::Project(hwnd, session) => (hwnd, Some(session)),
                    };
                    if IsIconic(target) != 0 {
                        ShowWindow(target, 9);
                    }
                    if SetForegroundWindow(target) != 0 {
                        KillTimer(h, VISIBLE_REFRESH_TIMER);
                        ShowWindow(h, 0);
                        if let Some(session) = warning {
                            MessageBoxW(target, w(&format!("Opened the application window. The terminal for '{session}' could not be identified; please select its tab manually.")).as_ptr(), w("Codex session").as_ptr(), 0x40);
                        }
                    } else {
                        let message = if warning.is_some() {
                            "Windows did not bring the application window to the front. Switch to that application and select the session's terminal tab manually."
                        } else {
                            "The terminal tab was selected, but Windows did not bring its application to the front. Switch to that application to see it."
                        };
                        MessageBoxW(h, w(message).as_ptr(), w("Codex session").as_ptr(), 0);
                    }
                },
                Some(Err(msg)) => unsafe {
                    MessageBoxW(h, w(&msg).as_ptr(), w("Codex session").as_ptr(), 0);
                },
                _ => {}
            }
            0
        }
        5 => {
            let width = (l as u32 & 0xffff) as i32;
            let height = ((l as u32 >> 16) & 0xffff) as i32;
            unsafe {
                MoveWindow(
                    GetDlgItem(h, 101),
                    10,
                    10,
                    (width - 20).max(0),
                    (height - 57).max(0),
                    1,
                );
                MoveWindow(GetDlgItem(h, 102), 10, (height - 36).max(0), 160, 26, 1);
                MoveWindow(GetDlgItem(h, 103), 180, (height - 36).max(0), 100, 26, 1);
                MoveWindow(
                    GetDlgItem(h, 104),
                    290,
                    (height - 32).max(0),
                    (width - 300).max(0),
                    22,
                    1,
                );
            }
            0
        }
        0x111 => {
            if wp & 0xffff == 102 {
                open_row(h);
            } else if wp & 0xffff == 103 {
                MANUAL_REFRESH.store(true, std::sync::atomic::Ordering::Release);
                unsafe {
                    PostMessageW(TRAY.load(std::sync::atomic::Ordering::Relaxed), 0x113, 1, 0);
                }
            }
            0
        }
        0x4e => {
            if l != 0 {
                let q = unsafe { &*(l as *const Hdr) };
                if q.id == 101 {
                    if q.code == -3 {
                        open_row(h);
                    } else if q.code == -12 {
                        let d = unsafe { &mut *(l as *mut ListDraw) };
                        if d.draw.stage == 1 {
                            return 0x20;
                        }
                        if d.draw.stage == 0x10001 && d.draw.state & 1 == 0 {
                            if let Some(row) = SHOWN.lock().unwrap().get(d.draw.item) {
                                d.text = match row.1.as_str() {
                                    "ACTIVE" | "RECENT_ACTIVITY" => 0x004c2100,
                                    "REVIEW_REQUEST"
                                    | "INPUT_REQUEST"
                                    | "POSSIBLE_QUESTION"
                                    | "INPUT_UNKNOWN"
                                    | "ACTIVE_INPUT_UNKNOWN"
                                    | "IDLE_INPUT_UNKNOWN"
                                    | "CHECK_CONSOLE" => 0x00004a90,
                                    _ => 0x00606060,
                                };
                                return 2;
                            }
                        }
                    }
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(h, m, wp, l) },
    }
}

#[repr(C)]
struct Col {
    mask: u32,
    fmt: i32,
    cx: i32,
    text: *const u16,
    max: i32,
    sub: i32,
    image: i32,
    order: i32,
    min: i32,
    default: i32,
    ideal: i32,
}
#[repr(C)]
struct Item {
    mask: u32,
    row: i32,
    col: i32,
    state: u32,
    state_mask: u32,
    text: *const u16,
    max: i32,
    image: i32,
    param: isize,
    indent: i32,
    group: i32,
    cols: u32,
    col_ptr: usize,
    fmt_ptr: usize,
    group_idx: i32,
}
#[repr(C)]
struct Draw {
    hdr: Hdr,
    stage: u32,
    hdc: H,
    rect: [i32; 4],
    item: usize,
    state: u32,
    param: isize,
}
#[repr(C)]
struct ListDraw {
    draw: Draw,
    text: u32,
    background: u32,
}
#[repr(C)]
struct Hdr {
    from: H,
    id: usize,
    code: i32,
}
#[link(name = "comctl32")]
extern "system" {
    fn InitCommonControls();
}
fn refresh_panel(h: H, rows: Vec<Row>) {
    unsafe {
        let lb = GetDlgItem(h, 101);
        if lb == 0 {
            return;
        }
        let selected = SendMessageW(lb, 0x100c, usize::MAX, 2);
        let old = SHOWN
            .lock()
            .unwrap()
            .get(selected as usize)
            .map(|r| r.3.clone());
        if *SHOWN.lock().unwrap() == rows {
            return;
        }
        SendMessageW(lb, 0x1009, 0, 0);
        for (index, (_, status, title, _, age)) in rows.iter().enumerate() {
            let display_status = match status.as_str() {
                "ACTIVE_INPUT_UNKNOWN" => "ACTIVE / INPUT?",
                "IDLE_INPUT_UNKNOWN" => "IDLE / INPUT?",
                _ => status.as_str(),
            };
            let (name, project) = title
                .rsplit_once(" [")
                .map(|(a, b)| (a, b.trim_end_matches(']')))
                .unwrap_or((title, ""));
            for (sub, value) in [display_status, age.as_str(), name, project]
                .iter()
                .enumerate()
            {
                let text = w(value);
                let mut item: Item = std::mem::zeroed();
                item.mask = 1;
                item.row = index as i32;
                item.col = sub as i32;
                item.text = text.as_ptr();
                if sub == 0 {
                    SendMessageW(lb, 0x104d, 0, &item as *const _ as isize);
                } else {
                    SendMessageW(lb, 0x1074, index, &item as *const _ as isize);
                }
            }
        }
        let sel = old
            .and_then(|id| rows.iter().position(|r| r.3 == id))
            .unwrap_or(0);
        *SHOWN.lock().unwrap() = rows;
        let mut selected: Item = std::mem::zeroed();
        selected.state = 3;
        selected.state_mask = 3;
        SendMessageW(lb, 0x102b, sel, &selected as *const _ as isize);
    }
}
fn should_retry_pin(error: &crate::virtual_desktop::ShellError, attempt: usize) -> bool {
    error.view_not_ready() && attempt < PIN_MAX_ATTEMPTS
}

fn attempt_pin(h: H) {
    unsafe {
        if !crate::virtual_desktop::enabled() || IsWindowVisible(h) == 0 {
            KillTimer(h, PIN_TIMER);
            return;
        }
        match crate::virtual_desktop::set_window_pinned(h, true) {
            Ok(_) => {
                KillTimer(h, PIN_TIMER);
            }
            Err(error) => {
                let attempt = PIN_ATTEMPTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                if should_retry_pin(&error, attempt) {
                    if SetTimer(h, PIN_TIMER, 200, 0) != 0 {
                        return;
                    }
                }
                KillTimer(h, PIN_TIMER);
                let message =
                    format!("Could not show this window on all virtual desktops: {error}");
                if PIN_QUIET.load(std::sync::atomic::Ordering::Relaxed) {
                    let mut notification =
                        nid(TRAY.load(std::sync::atomic::Ordering::Relaxed), 16, 32516);
                    fill(&mut notification.title, "Virtual desktops");
                    fill(&mut notification.info, &message);
                    notification.info_flags = 2;
                    Shell_NotifyIconW(1, &notification);
                } else {
                    MessageBoxW(h, w(&message).as_ptr(), w("Virtual desktops").as_ptr(), 0);
                }
            }
        }
    }
}

fn list(tray: H, activate: bool) {
    unsafe {
        let mut h = PANEL.load(std::sync::atomic::Ordering::Relaxed);
        if h == 0 {
            let i = GetModuleHandleW(std::ptr::null());
            let cls = w("CodexSessionList");
            let wc = Wc {
                style: 0,
                proc: panel_proc,
                ce: 0,
                we: 0,
                instance: i,
                icon: 0,
                cursor: 0,
                brush: 6,
                menu: std::ptr::null(),
                class: cls.as_ptr(),
            };
            if RegisterClassW(&wc) == 0 {
                return;
            }
            h = CreateWindowExW(
                0,
                cls.as_ptr(),
                w(&app_title()).as_ptr(),
                0x00cf0000,
                180,
                130,
                790,
                380,
                0,
                0,
                i,
                0,
            );
            if h == 0 {
                return;
            }
            InitCommonControls();
            let lv = CreateWindowExW(
                0x200,
                w("SysListView32").as_ptr(),
                w("").as_ptr(),
                0x5001000d,
                10,
                10,
                750,
                285,
                h,
                101,
                i,
                0,
            );
            if lv == 0 {
                DestroyWindow(h);
                return;
            }
            SendMessageW(lv, 0x1036, 0x21, 0x21);
            for (j, (name, width)) in [
                ("Status", 160),
                ("Last log update", 115),
                ("Session", 320),
                ("Project", 155),
            ]
            .iter()
            .enumerate()
            {
                let text = w(name);
                let mut col: Col = std::mem::zeroed();
                col.mask = 6;
                col.cx = *width;
                col.text = text.as_ptr();
                SendMessageW(lv, 0x1061, j, &col as *const _ as isize);
            }
            CreateWindowExW(
                0,
                w("BUTTON").as_ptr(),
                w("Go to console").as_ptr(),
                0x50010000,
                10,
                300,
                160,
                26,
                h,
                102,
                i,
                0,
            );
            CreateWindowExW(
                0,
                w("BUTTON").as_ptr(),
                w("Refresh").as_ptr(),
                0x50010000,
                180,
                300,
                100,
                26,
                h,
                103,
                i,
                0,
            );
            CreateWindowExW(
                0,
                w("STATIC").as_ptr(),
                w("Local server only; INPUT? = question status unknown.").as_ptr(),
                0x50000000,
                290,
                304,
                450,
                22,
                h,
                104,
                i,
                0,
            );
            PANEL.store(h, std::sync::atomic::Ordering::Relaxed);
        }
        refresh_panel(h, ROWS.lock().unwrap().clone());
        if activate {
            ShowWindow(h, 5);
        } else {
            if IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
                ShowWindow(h, 4); // SW_SHOWNOACTIVATE
            }
            SetWindowPos(h, 0, 0, 0, 0, 0, 0x0013); // HWND_TOP, no move, resize, or activation
        }
        PIN_QUIET.store(!activate, std::sync::atomic::Ordering::Relaxed);
        PIN_ATTEMPTS.store(0, std::sync::atomic::Ordering::Relaxed);
        attempt_pin(h);
        SetTimer(h, VISIBLE_REFRESH_TIMER, 2000, 0);
        if activate {
            PostMessageW(tray, 0x113, 1, 0);
            SetForegroundWindow(h);
            SetFocus(GetDlgItem(h, 101));
        }
    }
}
extern "system" fn wnd(h: H, m: u32, wp: usize, l: isize) -> isize {
    match m {
        0x113 => {
            let mut v = VIEW.lock().unwrap();
            if !v.2 {
                v.2 = true;
                MANUAL_REFRESH.store(false, std::sync::atomic::Ordering::Release);
                thread::spawn(move || {
                    *PENDING.lock().unwrap() = Some(scan());
                    unsafe {
                        PostMessageW(h, SCAN_DONE, 0, 0);
                    }
                });
            }
            0
        }
        SCAN_DONE => {
            if let Some(s) = PENDING.lock().unwrap().take() {
                let mut v = VIEW.lock().unwrap();
                v.2 = false;
                if let Some(e) = s.error {
                    v.0 = vec![e.clone()];
                    let rows = vec![(true, "UNKNOWN".into(), e, String::new(), String::new())];
                    *ROWS.lock().unwrap() = rows.clone();
                    let panel = PANEL.load(std::sync::atomic::Ordering::Relaxed);
                    if panel != 0 {
                        refresh_panel(panel, rows);
                    }
                    let mut n = nid(h, 6, 32516);
                    fill(&mut n.tip, "Codex: status unavailable");
                    unsafe {
                        Shell_NotifyIconW(1, &n);
                        if MANUAL_REFRESH.load(std::sync::atomic::Ordering::Acquire) {
                            PostMessageW(h, 0x113, 1, 0);
                        }
                    }
                    return 0;
                }
                let mut next = BTreeSet::new();
                let mut notifications = Vec::new();
                let mut lines = Vec::new();
                let mut rows = Vec::new();
                for (status, title, id, age) in s.lines {
                    let attention = status == "CHECK_CONSOLE"
                        || status == "REVIEW_REQUEST"
                        || status == "INPUT_REQUEST"
                        || status == "POSSIBLE_QUESTION";
                    if attention {
                        let key = format!("{status}:{id}");
                        if !v.1.contains(&key) {
                            notifications.push(title.clone());
                        }
                        next.insert(key);
                    }
                    lines.push((!attention, format!("{status}  {title}")));
                    rows.push((!attention, status, title, id, age));
                }
                lines.sort_by_key(|x| x.0);
                v.0 = lines.into_iter().map(|x| x.1).collect();
                v.1 = next;
                v.3 = true;
                rows.sort_by_key(|x| x.0);
                let new_popup = {
                    let mut previous = POPUP_REQUESTS.lock().unwrap();
                    let (next, is_new) = popup_requests(&previous, &rows);
                    *previous = next;
                    is_new
                };
                *ROWS.lock().unwrap() = rows.clone();
                let panel = PANEL.load(std::sync::atomic::Ordering::Relaxed);
                if panel != 0 {
                    refresh_panel(panel, rows);
                }
                let count = v.1.len();
                let mut n = nid(h, 6, if count > 0 { 32515 } else { 32512 });
                fill(&mut n.tip, &format!("Codex: {count} need a console check"));
                unsafe {
                    Shell_NotifyIconW(1, &n);
                }
                if !notifications.is_empty() {
                    let mut n = nid(h, 16, 32515);
                    n.info_flags = 2;
                    fill(&mut n.title, "Codex: check console");
                    fill(&mut n.info, &notifications.join("\n"));
                    unsafe {
                        Shell_NotifyIconW(1, &n);
                    }
                }
                drop(v);
                if new_popup && crate::virtual_desktop::auto_popup_enabled() {
                    list(h, false);
                }
                if MANUAL_REFRESH.load(std::sync::atomic::Ordering::Acquire) {
                    unsafe {
                        PostMessageW(h, 0x113, 1, 0);
                    }
                }
            }
            0
        }
        CALLBACK => {
            match l as u32 {
                0x202 | 0x203 | 0x405 => list(h, true),
                0x205 => unsafe {
                    let menu = CreatePopupMenu();
                    let mut p = [0, 0];
                    GetCursorPos(p.as_mut_ptr());
                    AppendMenuW(menu, 0, 1, w("Show sessions").as_ptr());
                    AppendMenuW(
                        menu,
                        if crate::virtual_desktop::enabled() {
                            8
                        } else {
                            0
                        },
                        4,
                        w("Show on all virtual desktops").as_ptr(),
                    );
                    AppendMenuW(
                        menu,
                        if crate::virtual_desktop::auto_popup_enabled() {
                            8
                        } else {
                            0
                        },
                        5,
                        w("Automatically show requests").as_ptr(),
                    );
                    AppendMenuW(menu, 0, 3, w("Show version").as_ptr());
                    AppendMenuW(menu, 0, 2, w("Exit").as_ptr());
                    SetForegroundWindow(h);
                    let sel = TrackPopupMenu(menu, 0x102, p[0], p[1], 0, h, 0);
                    DestroyMenu(menu);
                    if sel == 1 {
                        list(h, true)
                    } else if sel == 5 {
                        let next = !crate::virtual_desktop::auto_popup_enabled();
                        if let Err(error) = crate::virtual_desktop::save_auto_popup(next) {
                            MessageBoxW(h, w(&error).as_ptr(), w("Automatic requests").as_ptr(), 0);
                        }
                    } else if sel == 4 {
                        let previous = crate::virtual_desktop::enabled();
                        let panel = PANEL.load(std::sync::atomic::Ordering::Relaxed);
                        let changed = if panel != 0 {
                            crate::virtual_desktop::set_window_pinned(panel, !previous)
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        } else {
                            Ok(())
                        };
                        let result =
                            changed.and_then(|()| crate::virtual_desktop::save_enabled(!previous));
                        if let Err(error) = result {
                            if panel != 0 {
                                let _ = crate::virtual_desktop::set_window_pinned(panel, previous);
                            }
                            MessageBoxW(h, w(&error).as_ptr(), w("Virtual desktops").as_ptr(), 0);
                        }
                    } else if sel == 3 {
                        show_version(h)
                    } else if sel == 2 {
                        DestroyWindow(h);
                    }
                },
                _ => {}
            }
            0
        }
        2 => {
            unsafe {
                Shell_NotifyIconW(2, &nid(h, 0, 32512));
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(h, m, wp, l) },
    }
}
pub(crate) fn run() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--probe-project") {
        if let Some(id) = args.get(i + 1) {
            match crate::ide::project_window(id) {
                Ok(_) => println!("Matched a unique project window; terminal not identified"),
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(2);
                }
            }
        } else {
            eprintln!("Expected session ID");
            std::process::exit(2);
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--probe-session") {
        if let (Some(id), Some(name)) = (args.get(i + 1), args.get(i + 2)) {
            match crate::ide::session(id, name, false) {
                Ok(_) => println!("Matched a unique IDE terminal"),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(2);
                }
            }
        } else {
            eprintln!("Expected session ID and name");
            std::process::exit(2);
        }
        return;
    }
    if std::env::args().any(|a| a == "--version") {
        println!("{VERSION}");
        return;
    }
    if std::env::args().any(|a| a == "--check") {
        let s = scan();
        if let Some(e) = s.error {
            eprintln!("{e}");
            std::process::exit(1)
        }
        println!("{} sessions", s.lines.len());
        if args.iter().any(|a| a == "--verbose") {
            for (status, title, id, age) in s.lines {
                println!("{status} | {age} | {title} | {id}");
            }
        }
        return;
    }
    unsafe {
        let _mutex = CreateMutexW(0, 0, w("Local\\CodexSessionTray").as_ptr());
        if GetLastError() == 183 {
            return;
        }
        let i = GetModuleHandleW(std::ptr::null());
        let cls = w("CodexSessionTray");
        let wc = Wc {
            style: 0,
            proc: wnd,
            ce: 0,
            we: 0,
            instance: i,
            icon: 0,
            cursor: 0,
            brush: 0,
            menu: std::ptr::null(),
            class: cls.as_ptr(),
        };
        if RegisterClassW(&wc) == 0 {
            return;
        }
        let h = CreateWindowExW(0, cls.as_ptr(), cls.as_ptr(), 0, 0, 0, 0, 0, 0, 0, i, 0);
        if h == 0 {
            return;
        }
        TRAY.store(h, std::sync::atomic::Ordering::Relaxed);
        let mut n = nid(h, 7, 32512);
        fill(&mut n.tip, "Codex sessions");
        if Shell_NotifyIconW(0, &n) == 0 {
            return;
        }
        SetTimer(h, 1, 10000, 0);
        PostMessageW(h, 0x113, 1, 0);
        if args.iter().any(|arg| arg == "--show") {
            list(h, true);
        }
        let mut msg: Msg = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    }
}

#[test]
fn window_matching() {
    assert!(target_matches("Codex - Blander", "Blander", "id-test"));
    assert!(!target_matches("Blander - Browser", "Blander", "id-test"));
    assert!(!target_matches("PowerShell", "Blander", "id-test"));
}

#[test]
fn popup_tracks_new_requests_without_reopening_for_the_same_session() {
    fn row(status: &str, id: &str) -> Row {
        (false, status.into(), "title".into(), id.into(), "0m".into())
    }
    let (pending, show) = popup_requests(
        &BTreeSet::new(),
        &[
            row("ACTIVE", "a"),
            row("IDLE", "b"),
            row("CHECK_CONSOLE", "c"),
        ],
    );
    assert!(!show && pending.is_empty());
    let (pending, show) = popup_requests(&pending, &[row("POSSIBLE_QUESTION", "a")]);
    assert!(show && pending.contains("a"));
    let (pending, show) = popup_requests(&pending, &[row("REVIEW_REQUEST", "a")]);
    assert!(!show && pending.contains("a"));
    let (pending, show) = popup_requests(&pending, &[row("ACTIVE_INPUT_UNKNOWN", "a")]);
    assert!(!show && pending.contains("a"));
    let (pending, show) = popup_requests(
        &pending,
        &[row("POSSIBLE_QUESTION", "a"), row("INPUT_REQUEST", "b")],
    );
    assert!(show && pending.contains("a") && pending.contains("b"));
    let (pending, show) = popup_requests(&pending, &[row("ACTIVE", "a"), row("IDLE", "b")]);
    assert!(!show && pending.is_empty());
    let (_, show) = popup_requests(&pending, &[row("INPUT_REQUEST", "a")]);
    assert!(show);
}

#[test]
fn retries_only_transient_missing_shell_views_with_a_limit() {
    use crate::virtual_desktop::ShellError;
    let missing_view = ShellError::Failure("window lookup", 0x8002802bu32 as i32);
    assert!(should_retry_pin(&missing_view, 1));
    assert!(should_retry_pin(&missing_view, PIN_MAX_ATTEMPTS - 1));
    assert!(!should_retry_pin(&missing_view, PIN_MAX_ATTEMPTS));
    assert!(!should_retry_pin(
        &ShellError::Failure("pin update", 0x8002802bu32 as i32),
        1
    ));
    assert!(!should_retry_pin(
        &ShellError::Failure("window lookup", 0x80004005u32 as i32),
        1
    ));
}
