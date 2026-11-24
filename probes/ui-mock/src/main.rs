#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, LogicalSize, SharedString, Timer, VecModel, WindowSize};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmSetWindowAttribute,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::BOOL;

slint::include_modules!();

#[derive(Clone, Copy, PartialEq, Eq)]
enum Variant {
    A,
    B,
    C,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scene {
    Done,
    Idle,
    Streaming,
    Alert,
}

struct Args {
    variant: Variant,
    scene: Scene,
    width: f32,
    height: f32,
    rows: usize,
    exit_after_ms: Option<u64>,
}

impl Args {
    fn parse() -> Self {
        let mut args = Self {
            variant: Variant::A,
            scene: Scene::Done,
            width: 520.0,
            height: 620.0,
            rows: 16,
            exit_after_ms: None,
        };
        let mut it = std::env::args().skip(1);
        while let Some(flag) = it.next() {
            match flag.as_str() {
                "--variant" => {
                    if let Some(v) = it.next() {
                        args.variant = match v.to_ascii_lowercase().as_str() {
                            "b" => Variant::B,
                            "c" => Variant::C,
                            _ => Variant::A,
                        };
                    }
                }
                "--scene" => {
                    if let Some(v) = it.next() {
                        args.scene = match v.to_ascii_lowercase().as_str() {
                            "idle" => Scene::Idle,
                            "streaming" => Scene::Streaming,
                            "alert" => Scene::Alert,
                            _ => Scene::Done,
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
                "--exit-after-ms" => {
                    args.exit_after_ms = it.next().and_then(|s| s.parse::<u64>().ok());
                }
                _ => {}
            }
        }
        args
    }
}

fn find_own_main_hwnd() -> Option<HWND> {
    struct Search {
        pid: u32,
        found: HWND,
    }
    // SAFETY: `EnumWindows` invokes this callback synchronously with a pointer to stack `Search`.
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

fn apply_dwm_dark_chrome(
    caption_rgb: (u8, u8, u8),
    border_rgb: (u8, u8, u8),
    text_rgb: (u8, u8, u8),
) {
    let Some(hwnd) = find_own_main_hwnd() else {
        return;
    };
    let dark: i32 = 1;
    let caption = rgb_to_colorref(caption_rgb.0, caption_rgb.1, caption_rgb.2);
    let border = rgb_to_colorref(border_rgb.0, border_rgb.1, border_rgb.2);
    let text = rgb_to_colorref(text_rgb.0, text_rgb.1, text_rgb.2);
    // SAFETY: `hwnd` is our own live top-level window and each attribute pointer points to a valid
    // 4-byte Win32 scalar (`BOOL`/`COLORREF`). Unsupported attributes on older Windows safely fail.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const caption).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const border).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&raw const text).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

fn build_rows(total: usize) -> Vec<MockHistoryRow> {
    let templates = [
        (
            "Hey everyone, welcome back to the voice channel! Are we starting the raid soon?",
            "다들 보이스 채널에 다시 온 걸 환영해! 레이드 곧 시작하는 거야?",
        ),
        (
            "Wait a second, let me check if my microphone gain is clipping when I laugh.",
            "잠깐만, 내가 웃을 때 마이크 게인이 찢어지는지 한번 확인해 볼게.",
        ),
        (
            "This longer sentence checks multi-line wrapping with punctuation and mixed terms like WebSocket and UI Automation.",
            "이 긴 문장은 구두점과 WebSocket, UI Automation 같은 영문 혼합 텍스트의 여러 줄 줄바꿈을 확인하기 위한 거야.",
        ),
        (
            "Nice, that fixed the stutter completely — frame time looks super smooth now!",
            "좋네, 그거 하니까 끊김이 완전히 잡혔다 — 프레임 타임이 엄청 부드러워!",
        ),
    ];

    let done_count = total.saturating_sub(3);
    let mut rows = Vec::with_capacity(total);
    for i in 0..done_count {
        let (en, ko) = templates[i % templates.len()];
        let sec = (i * 4) % 60;
        let min = ((i * 4) / 60) % 60;
        rows.push(MockHistoryRow {
            timestamp: SharedString::from(format!("21:{min:02}:{sec:02}")),
            source: SharedString::from(en),
            translation: SharedString::from(ko),
            state_kind: 0,
        });
    }

    let base_sec = done_count * 4;
    let fmt_ts = |offset: usize| {
        let total_s = base_sec + offset;
        let min = (total_s / 60) % 60;
        let sec = total_s % 60;
        SharedString::from(format!("21:{min:02}:{sec:02}"))
    };

    rows.push(MockHistoryRow {
        timestamp: fmt_ts(4),
        source: SharedString::from("Oops, that request timed out while the router rebooted."),
        translation: SharedString::from("(번역 실패)"),
        state_kind: 3,
    });
    rows.push(MockHistoryRow {
        timestamp: fmt_ts(7),
        source: SharedString::from(
            "Let's test whether partial translation shows cleanly while talking",
        ),
        translation: SharedString::from("말하는 도중에 중간 번역이 깔끔하게 보이는지 …"),
        state_kind: 1,
    });
    rows.push(MockHistoryRow {
        timestamp: fmt_ts(10),
        source: SharedString::from(
            "And here is an open sentence waiting for its first translation",
        ),
        translation: SharedString::from("번역 대기 중…"),
        state_kind: 2,
    });

    rows
}

fn build_reply_cards() -> Vec<MockReplyCard> {
    vec![
        MockReplyCard {
            index: SharedString::from("1"),
            en: SharedString::from("Yeah, it stays around 38 MB even with 2,000 lines loaded."),
            ko: SharedString::from("응, 2,000줄 채워 넣어도 38MB 근처에서 유지되더라."),
        },
        MockReplyCard {
            index: SharedString::from("2"),
            en: SharedString::from("Wait, and minimized CPU is basically zero too?"),
            ko: SharedString::from("잠깐, 최소화했을 때 CPU도 거의 0%인 거야?"),
        },
        MockReplyCard {
            index: SharedString::from("3"),
            en: SharedString::from("Awesome, that's way lighter than the old setup!"),
            ko: SharedString::from("대박, 예전 구성보다 훨씬 가볍네!"),
        },
    ]
}

fn schedule_exit(ms: Option<u64>) {
    if let Some(delay) = ms {
        Timer::single_shot(Duration::from_millis(delay), || {
            let _ = slint::quit_event_loop();
        });
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let args = Args::parse();
    let rows_model = Rc::new(VecModel::from(build_rows(args.rows)));
    let cards_model = Rc::new(VecModel::from(build_reply_cards()));

    match args.variant {
        Variant::A => {
            let win = WindowA::new()?;
            win.window().set_size(WindowSize::Logical(LogicalSize::new(
                args.width,
                args.height,
            )));
            win.set_history_rows(rows_model.into());
            win.set_reply_cards(cards_model.into());
            win.set_target_en(SharedString::from(
                "Did you notice how low memory stayed after switching to software rendering?",
            ));
            win.set_target_ko(SharedString::from(
                "소프트웨어 렌더링으로 바꾼 뒤에 메모리가 얼마나 낮게 유지되는지 봤어?",
            ));

            match args.scene {
                Scene::Done => {
                    win.set_source_state(0);
                    win.set_source_label(SharedString::from("LIVE · 라이브 캡션 연결됨"));
                    win.set_reply_mode(2);
                }
                Scene::Idle => {
                    win.set_source_state(0);
                    win.set_source_label(SharedString::from("LIVE · 라이브 캡션 연결됨"));
                    win.set_reply_mode(0);
                    win.set_show_jump_bottom(true);
                }
                Scene::Streaming => {
                    win.set_source_state(1);
                    win.set_source_label(SharedString::from("연결 중…"));
                    win.set_source_banner(SharedString::from("라이브 캡션 연결 중…"));
                    win.set_reply_mode(1);
                    win.set_reply_plain_text(SharedString::from(
                        "▶ Did you notice how low memory stayed...\n소프트웨어 렌더링으로 바꾼 뒤에 메모리가…",
                    ));
                }
                Scene::Alert => {
                    win.set_source_state(2);
                    win.set_source_label(SharedString::from("재연결 중…"));
                    win.set_source_banner(SharedString::from(
                        "라이브 캡션이 끊겼습니다. 다시 연결 중…",
                    ));
                    win.set_notice_text(SharedString::from(
                        "시간당 비용 상한($0.80)을 넘어 중간 번역을 잠시 껐습니다.",
                    ));
                    win.set_hotkey_failed(true);
                    win.set_stats_has_warning(true);
                    win.set_stats_warning(SharedString::from("오류 3 · 중간 번역 꺼짐"));
                    win.set_cost_short(SharedString::from("세션 $0.085 · 오늘 $0.214 · ~$0.92/h*"));
                    win.set_reply_mode(4);
                    win.set_reply_plain_text(SharedString::from("오류: 최근 자막이 없습니다."));
                }
            }

            win.show()?;
            let weak = win.as_weak();
            Timer::single_shot(Duration::from_millis(20), move || {
                apply_dwm_dark_chrome((0x11, 0x13, 0x18), (0x26, 0x2D, 0x3D), (0xCB, 0xD5, 0xE1));
                if let Some(w) = weak.upgrade() {
                    w.invoke_scroll_to_bottom();
                }
            });
            schedule_exit(args.exit_after_ms);
            slint::run_event_loop()
        }
        Variant::B => {
            let win = WindowB::new()?;
            win.window().set_size(WindowSize::Logical(LogicalSize::new(
                args.width,
                args.height,
            )));
            win.set_history_rows(rows_model.into());
            win.set_reply_cards(cards_model.into());
            win.set_target_en(SharedString::from(
                "Did you notice how low memory stayed after switching to software rendering?",
            ));
            win.set_target_ko(SharedString::from(
                "소프트웨어 렌더링으로 바꾼 뒤에 메모리가 얼마나 낮게 유지되는지 봤어?",
            ));
            win.show()?;
            let weak = win.as_weak();
            Timer::single_shot(Duration::from_millis(20), move || {
                if let Some(w) = weak.upgrade() {
                    w.invoke_scroll_to_bottom();
                }
            });
            schedule_exit(args.exit_after_ms);
            slint::run_event_loop()
        }
        Variant::C => {
            let win = WindowC::new()?;
            win.window().set_size(WindowSize::Logical(LogicalSize::new(
                args.width,
                args.height,
            )));
            win.set_history_rows(rows_model.into());
            win.set_reply_cards(cards_model.into());
            win.set_target_en(SharedString::from(
                "Did you notice how low memory stayed after switching to software rendering?",
            ));
            win.set_target_ko(SharedString::from(
                "소프트웨어 렌더링으로 바꾼 뒤에 메모리가 얼마나 낮게 유지되는지 봤어?",
            ));
            win.show()?;
            let weak = win.as_weak();
            Timer::single_shot(Duration::from_millis(20), move || {
                apply_dwm_dark_chrome((0x18, 0x17, 0x15), (0x38, 0x34, 0x2E), (0xE7, 0xE1, 0xD7));
                if let Some(w) = weak.upgrade() {
                    w.invoke_scroll_to_bottom();
                }
            });
            schedule_exit(args.exit_after_ms);
            slint::run_event_loop()
        }
    }
}
