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
    CueSheet,
    WhisperRibbon,
    LiveStage,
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
            variant: Variant::CueSheet,
            scene: Scene::Done,
            width: 520.0,
            height: 620.0,
            rows: 18,
            exit_after_ms: None,
        };
        let mut it = std::env::args().skip(1);
        while let Some(flag) = it.next() {
            match flag.as_str() {
                "--variant" => {
                    if let Some(v) = it.next() {
                        args.variant = match v.to_ascii_lowercase().as_str() {
                            "whisper" | "r2-2" | "b" => Variant::WhisperRibbon,
                            "stage" | "livestage" | "r2-3" | "c" => Variant::LiveStage,
                            _ => Variant::CueSheet,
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
    // 4-byte Win32 scalar (`BOOL`/`COLORREF`).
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

fn build_rows(total: usize, include_live_tail: bool) -> Vec<MockHistoryRow> {
    let templates = [
        (
            "We moved the WebSocket buffer into a ring queue so GC pauses stopped showing up.",
            "웹소켓 버퍼를 링 큐로 옮겼더니 GC 멈춤 현상이 싹 사라졌어.",
        ),
        (
            "Wait, did that drop frame times on the Linux build too or only on Windows?",
            "잠깐, 그게 리눅스 빌드에서도 프레임 타임이 줄어든 거야 아니면 윈도우만?",
        ),
        (
            "Both actually — CPU usage went from twelve percent down to under two.",
            "둘 다 — CPU 사용량이 12퍼센트에서 2퍼센트 아래로 내려왔어.",
        ),
        (
            "Honestly, ditching Electron was the best call we made all quarter.",
            "솔직히 일렉트론을 버린 게 이번 분기에서 제일 잘한 결정이었어.",
        ),
        (
            "Did you notice how low memory stayed after switching to software rendering?",
            "소프트웨어 렌더링으로 바꾼 뒤에 메모리가 얼마나 낮게 유지되는지 봤어?",
        ),
    ];

    let tail_count = if include_live_tail { 2 } else { 0 };
    let done_count = total.saturating_sub(tail_count);
    let mut rows = Vec::with_capacity(total);
    for i in 0..done_count {
        let (en, ko) = templates[i % templates.len()];
        let total_s = i * 5;
        let min = (total_s / 60) % 60;
        let sec = total_s % 60;
        let from_end = done_count.saturating_sub(1).saturating_sub(i);
        let recency = if from_end == 0 {
            2
        } else if from_end <= 2 {
            1
        } else {
            0
        };
        rows.push(MockHistoryRow {
            timestamp: SharedString::from(format!("21:{min:02}:{sec:02}")),
            source: SharedString::from(en),
            translation: SharedString::from(ko),
            state_kind: 0,
            recency,
        });
    }

    if include_live_tail {
        let base_s = done_count * 5;
        let fmt_ts = |off: usize| {
            let s = base_s + off;
            SharedString::from(format!("21:{:02}:{:02}", (s / 60) % 60, s % 60))
        };
        rows.push(MockHistoryRow {
            timestamp: fmt_ts(4),
            source: SharedString::from("Yeah, and it boots almost instantly even on cold start"),
            translation: SharedString::from("응, 그리고 콜드 스타트에서도 거의 즉시 켜지더라 …"),
            state_kind: 1,
            recency: 2,
        });
        rows.push(MockHistoryRow {
            timestamp: fmt_ts(7),
            source: SharedString::from("Are you planning to open-source the benchmark script too"),
            translation: SharedString::from("번역 중…"),
            state_kind: 2,
            recency: 2,
        });
    }

    rows
}

fn build_alert_rows(total: usize) -> Vec<MockHistoryRow> {
    let mut rows = build_rows(total.saturating_sub(1), false);
    rows.push(MockHistoryRow {
        timestamp: SharedString::from("21:02:14"),
        source: SharedString::from("Oops, that request timed out while the router rebooted."),
        translation: SharedString::from("번역 실패 — 네트워크 시간 초과"),
        state_kind: 3,
        recency: 2,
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
    let cards_model = Rc::new(VecModel::from(build_reply_cards()));
    let target_en = "Did you notice how low memory stayed after switching to software rendering?";
    let target_ko = "소프트웨어 렌더링으로 바꾼 뒤에 메모리가 얼마나 낮게 유지되는지 봤어?";

    match args.variant {
        Variant::CueSheet => {
            let win = WindowR2CueSheet::new()?;
            win.window().set_size(WindowSize::Logical(LogicalSize::new(
                args.width,
                args.height,
            )));
            let rows = if args.scene == Scene::Alert {
                build_alert_rows(args.rows)
            } else {
                build_rows(args.rows, true)
            };
            win.set_history_rows(Rc::new(VecModel::from(rows)).into());
            win.set_reply_cards(cards_model.into());
            win.set_target_en(SharedString::from(target_en));
            win.set_target_ko(SharedString::from(target_ko));

            match args.scene {
                Scene::Done => {
                    win.set_source_state(0);
                    win.set_reply_mode(2);
                }
                Scene::Idle => {
                    win.set_source_state(0);
                    win.set_reply_mode(0);
                    win.set_show_jump_bottom(false);
                }
                Scene::Streaming => {
                    win.set_source_state(1);
                    win.set_source_banner(SharedString::from("라이브 캡션 연결 중…"));
                    win.set_reply_mode(1);
                    win.set_reply_plain_text(SharedString::from(
                        "Did you notice how low memory stayed…\n응, 2,000줄 채워 넣어도 38MB 근처에서…",
                    ));
                }
                Scene::Alert => {
                    win.set_source_state(2);
                    win.set_source_banner(SharedString::from(
                        "라이브 캡션이 끊겼습니다. 다시 연결 중…",
                    ));
                    win.set_notice_text(SharedString::from(
                        "시간당 비용 상한($0.80)을 넘어 중간 번역을 잠시 껐습니다.",
                    ));
                    win.set_warning_inline(SharedString::from("오늘 $0.214 · 중간 번역 꺼짐"));
                    win.set_reply_mode(4);
                    win.set_reply_plain_text(SharedString::from("최근 자막이 없습니다."));
                }
            }

            win.show()?;
            let weak = win.as_weak();
            Timer::single_shot(Duration::from_millis(20), move || {
                apply_dwm_dark_chrome((0x15, 0x14, 0x12), (0x27, 0x24, 0x20), (0xD6, 0xD0, 0xC6));
                if let Some(w) = weak.upgrade() {
                    w.invoke_scroll_to_bottom();
                }
            });
            schedule_exit(args.exit_after_ms);
            slint::run_event_loop()
        }
        Variant::WhisperRibbon => {
            let win = WindowR2WhisperRibbon::new()?;
            win.window().set_size(WindowSize::Logical(LogicalSize::new(
                args.width,
                args.height,
            )));
            let rows = if args.scene == Scene::Alert {
                build_alert_rows(args.rows)
            } else {
                build_rows(args.rows, true)
            };
            win.set_history_rows(Rc::new(VecModel::from(rows)).into());
            win.set_reply_cards(cards_model.into());
            win.set_target_en(SharedString::from(target_en));
            win.set_target_ko(SharedString::from(target_ko));

            match args.scene {
                Scene::Done => {
                    win.set_source_state(0);
                    win.set_reply_mode(2);
                }
                Scene::Idle => {
                    win.set_source_state(0);
                    win.set_reply_mode(0);
                }
                Scene::Streaming => {
                    win.set_source_state(1);
                    win.set_source_banner(SharedString::from("라이브 캡션 연결 중…"));
                    win.set_reply_mode(1);
                    win.set_reply_plain_text(SharedString::from(
                        "Yeah, it stays around 38 MB even with…",
                    ));
                }
                Scene::Alert => {
                    win.set_source_state(2);
                    win.set_source_banner(SharedString::from("라이브 캡션 끊김 · 다시 연결 중…"));
                    win.set_notice_text(SharedString::from(
                        "시간당 비용 상한($0.80)을 넘어 중간 번역을 잠시 껐습니다.",
                    ));
                    win.set_reply_mode(4);
                    win.set_reply_plain_text(SharedString::from(
                        "최근 자막이 없습니다. 자막이 쌓인 뒤 다시 눌러 주세요.",
                    ));
                }
            }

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
        Variant::LiveStage => {
            let win = WindowR2LiveStage::new()?;
            win.window().set_size(WindowSize::Logical(LogicalSize::new(
                args.width,
                args.height,
            )));
            // Tier 1 strictly holds PAST utterances (excluding the sentence shown on the Focus Stage).
            let mut past_rows = build_rows(args.rows, false);
            if past_rows
                .last()
                .is_some_and(|r| r.source.as_str() == target_en)
            {
                past_rows.pop();
            }
            win.set_past_rows(Rc::new(VecModel::from(past_rows)).into());
            win.set_reply_cards(cards_model.into());
            win.set_stage_en(SharedString::from(target_en));
            win.set_stage_ko(SharedString::from(target_ko));

            match args.scene {
                Scene::Done => {
                    win.set_source_state(0);
                    win.set_stage_state(0);
                    win.set_reply_mode(2);
                }
                Scene::Idle => {
                    win.set_source_state(0);
                    win.set_stage_state(1);
                    win.set_stage_en(SharedString::from(
                        "Yeah, and it boots almost instantly even on cold start",
                    ));
                    win.set_stage_ko(SharedString::from(
                        "응, 그리고 콜드 스타트에서도 거의 즉시 켜지더라 …",
                    ));
                    win.set_reply_mode(0);
                }
                Scene::Streaming => {
                    win.set_source_state(1);
                    win.set_stage_state(1);
                    win.set_source_banner(SharedString::from("라이브 캡션 연결 중…"));
                    win.set_reply_mode(1);
                    win.set_reply_plain_text(SharedString::from(
                        "답변 생성 중… Yeah, it stays around 38 MB…",
                    ));
                }
                Scene::Alert => {
                    win.set_source_state(2);
                    win.set_stage_state(2);
                    win.set_source_banner(SharedString::from(
                        "라이브 캡션이 끊겼습니다. 다시 연결 중…",
                    ));
                    win.set_notice_text(SharedString::from(
                        "시간당 비용 상한($0.80)을 넘어 중간 번역을 잠시 껐습니다.",
                    ));
                    win.set_stage_en(SharedString::from(
                        "Oops, that request timed out while the router rebooted.",
                    ));
                    win.set_stage_ko(SharedString::from("번역 실패 — 네트워크 시간 초과"));
                    win.set_reply_mode(4);
                    win.set_reply_plain_text(SharedString::from(
                        "오류: 최근 자막이 없습니다. 자막이 쌓인 뒤 다시 시도하세요.",
                    ));
                }
            }

            win.show()?;
            let weak = win.as_weak();
            Timer::single_shot(Duration::from_millis(20), move || {
                apply_dwm_dark_chrome((0x12, 0x15, 0x13), (0x24, 0x2B, 0x26), (0xCF, 0xD8, 0xD1));
                if let Some(w) = weak.upgrade() {
                    w.invoke_scroll_to_bottom();
                }
            });
            schedule_exit(args.exit_after_ms);
            slint::run_event_loop()
        }
    }
}
