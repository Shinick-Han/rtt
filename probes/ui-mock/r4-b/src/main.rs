#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, LogicalSize, SharedString, Timer, VecModel, WindowSize};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::{BOOL, PCWSTR};

const CF_UNICODETEXT: u32 = 13;

slint::include_modules!();

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ThemeArg {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Scene {
    Listen,
    Replies,
    Generating,
    Alert,
    FailedRow,
    NoTransRow,
    Weights,
}

struct Args {
    theme: ThemeArg,
    scene: Scene,
    width: f32,
    height: f32,
    rows: usize,
    hover_index: i32,
    bench_hover_hz: u64,
    bench_scroll_hz: u64,
    no_fade: bool,
    exit_after_ms: Option<u64>,
    log_file: Option<PathBuf>,
}

impl Args {
    fn parse() -> Self {
        let mut args = Self {
            theme: ThemeArg::System,
            scene: Scene::Listen,
            width: 440.0,
            height: 660.0,
            rows: 10,
            hover_index: -1,
            bench_hover_hz: 0,
            bench_scroll_hz: 0,
            no_fade: false,
            exit_after_ms: None,
            log_file: None,
        };
        let mut it = std::env::args().skip(1);
        while let Some(flag) = it.next() {
            match flag.as_str() {
                "--theme" => {
                    if let Some(v) = it.next() {
                        args.theme = match v.to_ascii_lowercase().as_str() {
                            "light" => ThemeArg::Light,
                            "dark" => ThemeArg::Dark,
                            _ => ThemeArg::System,
                        };
                    }
                }
                "--scene" => {
                    if let Some(v) = it.next() {
                        args.scene = match v.to_ascii_lowercase().as_str() {
                            "replies" => Scene::Replies,
                            "generating" => Scene::Generating,
                            "alert" => Scene::Alert,
                            "failed" => Scene::FailedRow,
                            "notrans" => Scene::NoTransRow,
                            "weights" => Scene::Weights,
                            _ => Scene::Listen,
                        };
                    }
                }
                "--width" => {
                    if let Some(v) = it.next().and_then(|s| s.parse::<f32>().ok()) {
                        args.width = v;
                    }
                }
                "--height" => {
                    if let Some(v) = it.next().and_then(|s| s.parse::<f32>().ok()) {
                        args.height = v;
                    }
                }
                "--rows" => {
                    if let Some(v) = it.next().and_then(|s| s.parse::<usize>().ok()) {
                        args.rows = v;
                    }
                }
                "--hover-index" => {
                    if let Some(v) = it.next().and_then(|s| s.parse::<i32>().ok()) {
                        args.hover_index = v;
                    }
                }
                "--bench-hover-hz" => {
                    if let Some(v) = it.next().and_then(|s| s.parse::<u64>().ok()) {
                        args.bench_hover_hz = v;
                    }
                }
                "--bench-scroll-hz" => {
                    if let Some(v) = it.next().and_then(|s| s.parse::<u64>().ok()) {
                        args.bench_scroll_hz = v;
                    }
                }
                "--no-fade" => {
                    args.no_fade = true;
                }
                "--exit-after-ms" => {
                    args.exit_after_ms = it.next().and_then(|s| s.parse::<u64>().ok());
                }
                "--log-file" => {
                    if let Some(v) = it.next() {
                        args.log_file = Some(PathBuf::from(v));
                    }
                }
                _ => {}
            }
        }
        args
    }
}

fn log_line(path: &Option<PathBuf>, line: &str) {
    if let Some(p) = path
        && let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p)
    {
        let _ = writeln!(f, "{line}");
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Reads Windows app theme from HKCU (read-only; never modifies Windows settings).
/// Returns `Some(true)` for Dark, `Some(false)` for Light, `None` if unavailable.
fn read_windows_apps_dark_mode() -> Option<bool> {
    let subkey = to_wide_null("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let value = to_wide_null("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    // SAFETY: `subkey` and `value` are NUL-terminated UTF-16 strings; `data` is a stack `u32`
    // matching `size` for `RRF_RT_REG_DWORD`. Read-only registry query.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&raw mut size),
        )
    };
    if status.is_ok() {
        Some(data == 0)
    } else {
        None
    }
}

fn find_own_main_hwnd() -> Option<HWND> {
    struct Search {
        pid: u32,
        found: HWND,
    }
    // SAFETY: `EnumWindows` invokes `enum_proc` synchronously with a pointer to stack `Search`.
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut Search) };
        let mut win_pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut win_pid));
        }
        if win_pid == state.pid && unsafe { IsWindowVisible(hwnd).as_bool() } {
            let mut r = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut r).is_ok() }
                && (r.right - r.left) > 100
                && (r.bottom - r.top) > 100
            {
                state.found = hwnd;
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut search = Search {
        // SAFETY: `GetCurrentProcessId` has no preconditions.
        pid: unsafe { GetCurrentProcessId() },
        found: HWND::default(),
    };
    let ptr = (&mut search as *mut Search) as isize;
    // SAFETY: `enum_proc` accesses `search` only during the synchronous `EnumWindows` call.
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(ptr));
    }
    if search.found.is_invalid() {
        None
    } else {
        Some(search.found)
    }
}

const fn rgb_to_colorref(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Applies Win11 DWM caption/text colors matching R4-B tokens (`bg` + `t3`).
fn apply_dwm_titlebar(is_dark: bool, log_path: &Option<PathBuf>) {
    let Some(hwnd) = find_own_main_hwnd() else {
        log_line(log_path, "dwm=hwnd_not_found");
        return;
    };
    let dark_flag: i32 = if is_dark { 1 } else { 0 };
    // Light: bg #ffffff, t3 #8b95a1 | Dark: bg #17171c, t3 #74777f
    let caption = if is_dark {
        rgb_to_colorref(0x17, 0x17, 0x1c)
    } else {
        rgb_to_colorref(0xff, 0xff, 0xff)
    };
    let text = if is_dark {
        rgb_to_colorref(0x74, 0x77, 0x7f)
    } else {
        rgb_to_colorref(0x8b, 0x95, 0xa1)
    };
    // SAFETY: `hwnd` is our own live top-level window; each pointer targets a valid 4-byte scalar.
    let (r_dark, r_cap, r_txt) = unsafe {
        let a = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark_flag).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let b = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const caption).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let c = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&raw const text).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        (a.is_ok(), b.is_ok(), c.is_ok())
    };
    log_line(
        log_path,
        &format!("dwm_applied is_dark={is_dark} dark_mode={r_dark} caption={r_cap} text={r_txt}"),
    );
}

fn copy_text_to_clipboard(text: &str) {
    let wide = to_wide_null(text);
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    // SAFETY: Standard Win32 clipboard sequence (`OpenClipboard` -> `GlobalAlloc`/`GlobalLock` ->
    // `SetClipboardData` -> `CloseClipboard`). On success Windows owns the HGLOBAL memory.
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) {
            let ptr = GlobalLock(hmem);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr.cast::<u16>(), wide.len());
                let _ = GlobalUnlock(hmem);
                let _ = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

/// Exact sentences from `docs/reference/ui-r4/ui-mock-r4.html`.
fn html_base_lines() -> [(&'static str, &'static str); 9] {
    [
        (
            "So the whole plugin is Rust now?",
            "그럼 플러그인 전체가 이제 Rust야?",
        ),
        (
            "Pretty much, only the UI glue is still Lua.",
            "거의 그래, UI 붙이는 부분만 아직 Lua야.",
        ),
        (
            "I just compile everything on a remote box now, my laptop can't take it.",
            "이제 전부 원격 서버에서 컴파일해. 내 노트북으론 감당이 안 돼.",
        ),
        (
            "Yeah, Rust builds are brutal on sixteen gigs.",
            "맞아, 16GB로 Rust 빌드는 진짜 힘들지.",
        ),
        (
            "I think a lot of people use the biggest model just because they can, right?",
            "다들 그냥 쓸 수 있으니까 제일 큰 모델을 쓰는 것 같아, 그치?",
        ),
        (
            "If we had stopped at Opus 4.6 I would have still been happy.",
            "Opus 4.6에서 멈췄어도 난 충분히 만족했을 거야.",
        ),
        (
            "Most of what I do doesn't need more than that.",
            "내가 하는 일 대부분은 그 이상이 필요 없거든.",
        ),
        (
            "Did you start out with AI, or did you ever write code by hand?",
            "처음부터 AI로 시작했어, 아니면 손으로 코딩해 본 적 있어?",
        ),
        (
            "By hand. I was fifteen, it was HTML, CSS and JavaScript.",
            "손으로 했지. 열다섯 살 때 HTML, CSS, JavaScript였어.",
        ),
    ]
}

fn build_rows(scene: Scene, total_rows: usize) -> Vec<HistoryRow> {
    let base = html_base_lines();
    let past_count = total_rows.saturating_sub(1);
    let mut rows = Vec::with_capacity(total_rows.max(1));

    if past_count <= base.len() {
        let start = base.len() - past_count;
        for &(en, ko) in &base[start..] {
            rows.push(HistoryRow {
                timestamp: SharedString::default(),
                source: SharedString::from(en),
                translation: SharedString::from(ko),
                state_kind: 0,
            });
        }
    } else {
        for i in 0..past_count {
            let (en, ko) = base[i % base.len()];
            rows.push(HistoryRow {
                timestamp: SharedString::default(),
                source: SharedString::from(en),
                translation: SharedString::from(ko),
                state_kind: 0,
            });
        }
    }

    match scene {
        Scene::Listen => {
            // Exact LIVE entry from HTML
            rows.push(HistoryRow {
                timestamp: SharedString::default(),
                source: SharedString::from("What about you, how did you get into"),
                translation: SharedString::from("너는 어때, 어떻게 시작하게"),
                state_kind: 1,
            });
        }
        Scene::Replies | Scene::Generating | Scene::Alert | Scene::Weights => {
            // Exact FIN entry from HTML
            rows.push(HistoryRow {
                timestamp: SharedString::default(),
                source: SharedString::from("What about you, how did you get into this?"),
                translation: SharedString::from("너는 어때, 어떻게 이 일을 시작하게 됐어?"),
                state_kind: 0,
            });
        }
        Scene::FailedRow => {
            // Insert one past failed row AND one current finalized row + failed example
            if let Some(prev) = rows.last_mut() {
                prev.translation = SharedString::default();
                prev.state_kind = 2;
            }
            rows.push(HistoryRow {
                timestamp: SharedString::default(),
                source: SharedString::from("What about you, how did you get into this?"),
                translation: SharedString::from("너는 어때, 어떻게 이 일을 시작하게 됐어?"),
                state_kind: 0,
            });
        }
        Scene::NoTransRow => {
            // Current row has no translation yet -> only English shows
            rows.push(HistoryRow {
                timestamp: SharedString::default(),
                source: SharedString::from("What about you, how did you get into"),
                translation: SharedString::default(),
                state_kind: 1,
            });
        }
    }

    rows
}

/// Exact 3 replies from `docs/reference/ui-r4/ui-mock-r4.html`.
fn html_replies() -> Vec<ReplyOption> {
    vec![
        ReplyOption {
            en: SharedString::from("Same, by hand first. Mostly C++ back then."),
            ko: SharedString::from("나도 처음엔 손으로 했어. 그땐 거의 C++였지."),
        },
        ReplyOption {
            en: SharedString::from("School, then a lot of side projects."),
            ko: SharedString::from("학교에서 배우고, 그다음엔 사이드 프로젝트를 많이 했어."),
        },
        ReplyOption {
            en: SharedString::from("Honestly? AI is what got me shipping things."),
            ko: SharedString::from("솔직히 말하면 AI 덕분에 뭔가를 끝까지 만들게 됐어."),
        },
    ]
}

fn main() -> Result<(), slint::PlatformError> {
    let args = Args::parse();
    let log_path = args.log_file.clone();

    let reg_dark = read_windows_apps_dark_mode();
    let win = MainWindow::new()?;
    let slint_sys_dark = win.invoke_is_system_dark();
    log_line(
        &log_path,
        &format!(
            "theme_detect reg_apps_dark={reg_dark:?} slint_palette_dark={slint_sys_dark} arg={:?}",
            args.theme
        ),
    );

    let theme_override = match args.theme {
        ThemeArg::System => 0,
        ThemeArg::Light => 1,
        ThemeArg::Dark => 2,
    };
    win.set_theme_override(theme_override);
    win.window().set_size(WindowSize::Logical(LogicalSize::new(
        args.width,
        args.height,
    )));
    win.set_cost_text(SharedString::from("오늘 $0.05"));
    win.set_forced_hover_index(args.hover_index);
    win.set_show_top_fade(!args.no_fade);

    let rows_model = Rc::new(VecModel::from(build_rows(args.scene, args.rows)));
    let replies_model = Rc::new(VecModel::from(html_replies()));
    win.set_history_rows(rows_model.into());
    win.set_reply_options(replies_model.into());

    match args.scene {
        Scene::Listen | Scene::FailedRow | Scene::NoTransRow => {
            win.set_reply_mode(0);
            win.set_reply_generating(false);
        }
        Scene::Replies => {
            win.set_reply_mode(1);
            win.set_reply_generating(false);
        }
        Scene::Generating => {
            win.set_reply_mode(0);
            win.set_reply_generating(true);
        }
        Scene::Alert => {
            win.set_reply_mode(0);
            win.set_reply_generating(false);
            win.set_source_banner(SharedString::from(
                "라이브 캡션을 사용할 수 없습니다: LiveCaptions.exe를 찾을 수 없음",
            ));
            win.set_source_banner_error(true);
        }
        Scene::Weights => {
            win.set_show_weight_probe(true);
        }
    }

    // Wire interactive callbacks for manual testing / hover & copy behavior.
    {
        let weak = win.as_weak();
        win.on_request_reply(move || {
            if let Some(w) = weak.upgrade() {
                w.set_reply_generating(false);
                w.set_reply_mode(1);
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_dismiss_replies(move || {
            if let Some(w) = weak.upgrade() {
                w.set_reply_mode(0);
            }
        });
    }
    win.on_copy_reply(|text| {
        copy_text_to_clipboard(text.as_str());
    });
    {
        let lp = log_path.clone();
        win.on_theme_changed(move |dark| {
            apply_dwm_titlebar(dark, &lp);
        });
    }

    win.show()?;

    let initial_dark = win.get_is_dark();
    let weak = win.as_weak();
    let lp_init = log_path.clone();
    Timer::single_shot(Duration::from_millis(20), move || {
        apply_dwm_titlebar(initial_dark, &lp_init);
        if let Some(w) = weak.upgrade() {
            w.invoke_scroll_to_bottom();
        }
    });

    let _hover_timer = 1000_u64.checked_div(args.bench_hover_hz).map(|raw_ms| {
        let period_ms = raw_ms.max(16);
        let t = Timer::default();
        let weak_h = win.as_weak();
        let step = std::cell::Cell::new(0usize);
        let seq = [0_i32, 1, 2, 1];
        t.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(period_ms),
            move || {
                if let Some(w) = weak_h.upgrade() {
                    let s = step.get();
                    w.set_forced_hover_index(seq[s % seq.len()]);
                    step.set(s + 1);
                }
            },
        );
        t
    });

    let _scroll_timer = 1000_u64.checked_div(args.bench_scroll_hz).map(|raw_ms| {
        let period_ms = raw_ms.max(16);
        let t = Timer::default();
        let weak_s = win.as_weak();
        let step = std::cell::Cell::new(0usize);
        let fracs = [0.99_f32, 0.995, 1.0, 0.995];
        t.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(period_ms),
            move || {
                if let Some(w) = weak_s.upgrade() {
                    let s = step.get();
                    w.invoke_set_scroll_fraction(fracs[s % fracs.len()]);
                    step.set(s + 1);
                }
            },
        );
        t
    });

    if let Some(ms) = args.exit_after_ms {
        Timer::single_shot(Duration::from_millis(ms), || {
            let _ = slint::quit_event_loop();
        });
    }

    slint::run_event_loop()
}
