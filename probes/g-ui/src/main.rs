#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model, SharedString, Timer, VecModel};

slint::include_modules!();

struct ProbeArgs {
    initial_rows: usize,
    exit_after_ms: Option<u64>,
    grow_to: Option<usize>,
    grow_at_ms: u64,
    scroll_sweep_at_ms: Option<u64>,
    auto_follow_test_at_ms: Option<u64>,
    update_hz: Option<u64>,
    update_start_ms: u64,
    update_duration_ms: u64,
    minimize_at_ms: Option<u64>,
    restore_at_ms: Option<u64>,
    log_file: Option<PathBuf>,
}

impl ProbeArgs {
    fn parse() -> Self {
        let mut args = Self {
            initial_rows: 300,
            exit_after_ms: None,
            grow_to: None,
            grow_at_ms: 0,
            scroll_sweep_at_ms: None,
            auto_follow_test_at_ms: None,
            update_hz: None,
            update_start_ms: 0,
            update_duration_ms: 0,
            minimize_at_ms: None,
            restore_at_ms: None,
            log_file: None,
        };
        let mut it = std::env::args().skip(1);
        while let Some(flag) = it.next() {
            let next_u64 = |it: &mut std::iter::Skip<std::env::Args>| -> Option<u64> {
                it.next().and_then(|v| v.parse::<u64>().ok())
            };
            match flag.as_str() {
                "--rows" => {
                    if let Some(v) = next_u64(&mut it) {
                        args.initial_rows = v as usize;
                    }
                }
                "--exit-after-ms" => args.exit_after_ms = next_u64(&mut it),
                "--grow-to" => {
                    if let Some(v) = next_u64(&mut it) {
                        args.grow_to = Some(v as usize);
                    }
                }
                "--grow-at-ms" => {
                    if let Some(v) = next_u64(&mut it) {
                        args.grow_at_ms = v;
                    }
                }
                "--scroll-sweep-at-ms" => args.scroll_sweep_at_ms = next_u64(&mut it),
                "--auto-follow-test-at-ms" => args.auto_follow_test_at_ms = next_u64(&mut it),
                "--update-hz" => args.update_hz = next_u64(&mut it),
                "--update-start-ms" => {
                    if let Some(v) = next_u64(&mut it) {
                        args.update_start_ms = v;
                    }
                }
                "--update-duration-ms" => {
                    if let Some(v) = next_u64(&mut it) {
                        args.update_duration_ms = v;
                    }
                }
                "--minimize-at-ms" => args.minimize_at_ms = next_u64(&mut it),
                "--restore-at-ms" => args.restore_at_ms = next_u64(&mut it),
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

fn log_line(path: &Option<PathBuf>, msg: &str) {
    if let Some(p) = path
        && let Ok(mut file) = OpenOptions::new().create(true).append(true).open(p)
    {
        let _ = writeln!(file, "{msg}");
    }
}

fn make_row(index: usize) -> HistoryRow {
    let sec = index % 60;
    let min = (index / 60) % 60;
    let hour = 21 + (index / 3600) % 3;
    let timestamp = SharedString::from(format!("{hour:02}:{min:02}:{sec:02}"));

    let (source, translation) = match index % 6 {
        0 => (
            "Yeah, I was thinking we could test the new mic settings before the stream starts tonight.",
            "응, 오늘 밤 방송 시작하기 전에 새 마이크 설정 한번 테스트해 보면 좋을 것 같았어.",
        ),
        1 => (
            "Wait, did everyone hear that loud pop or was it just my headset acting up again?",
            "잠깐, 방금 큰 잡음 다들 들었어 아니면 내 헤드셋만 또 이상한 거야?",
        ),
        2 => (
            "Let's push one more round and then take a quick five-minute break so people can grab water.",
            "한 판만 더 돌리고 다들 물 마시게 잠깐 5분 쉬었다 가자.",
        ),
        3 => (
            "Honestly this long sentence is here to verify word wrapping across multiple lines when someone on Discord keeps talking without stopping for breath.",
            "솔직히 이 긴 문장은 디스코드에서 누군가 숨도 안 쉬고 계속 말할 때 여러 줄로 자동 줄바꿈이 깔끔하게 되는지 확인하려고 넣어 둔 거야.",
        ),
        4 => (
            "Oh nice, that actually fixed the frame drops completely!",
            "오 좋네, 그거 하니까 프레임 드랍이 완전히 잡혔다!",
        ),
        _ => (
            "Hold on, check the chat — someone just asked about the build order from earlier.",
            "잠깐만, 채팅창 봐봐 — 누가 아까 빌드 오더에 대해 물어봤어.",
        ),
    };

    HistoryRow {
        timestamp,
        source: SharedString::from(format!("[#{:04}] {source}", index + 1)),
        translation: SharedString::from(translation),
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let t0 = Instant::now();
    let args = ProbeArgs::parse();
    let log_file = args.log_file.clone();

    let window = MainWindow::new()?;
    let rows: Vec<HistoryRow> = (0..args.initial_rows).map(make_row).collect();
    let model = Rc::new(VecModel::from(rows));
    window.set_history_rows(model.clone().into());
    window.set_status_text(SharedString::from(format!(
        "번역 {}회 · 토큰 42,150/11,820",
        args.initial_rows
    )));

    window.on_request_reply({
        let weak = window.as_weak();
        let log_file = log_file.clone();
        move || {
            if let Some(w) = weak.upgrade() {
                w.set_target_en(SharedString::from(
                    "▶ Nice, let's keep that setup if nothing breaks.",
                ));
                w.set_target_ko(SharedString::from(
                    "좋네, 문제 없으면 그 설정으로 계속 가자.",
                ));
                log_line(&log_file, "event=request_reply_clicked");
            }
        }
    });

    window.show()?;

    // Scroll to bottom and record first event-loop readiness time.
    let weak_ready = window.as_weak();
    let log_ready = log_file.clone();
    Timer::single_shot(Duration::from_millis(16), move || {
        if let Some(w) = weak_ready.upgrade() {
            w.invoke_scroll_to_bottom();
            log_line(
                &log_ready,
                &format!("startup_ready_ms={}", t0.elapsed().as_millis()),
            );
        }
    });

    let stop_flag = Arc::new(AtomicBool::new(false));
    let mut worker_handles = Vec::new();

    // Optional: scroll sweep from bottom to top and back to bottom.
    if let Some(at_ms) = args.scroll_sweep_at_ms {
        let weak = window.as_weak();
        let log = log_file.clone();
        let stop = stop_flag.clone();
        worker_handles.push(thread::spawn(move || {
            thread::sleep(Duration::from_millis(at_ms));
            for step in 0..=40 {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let frac = 1.0 - (step as f32 / 40.0);
                let w = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w.upgrade() {
                        win.invoke_set_scroll_fraction(frac);
                    }
                });
                thread::sleep(Duration::from_millis(25));
            }
            for step in 0..=40 {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let frac = step as f32 / 40.0;
                let w = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w.upgrade() {
                        win.invoke_set_scroll_fraction(frac);
                    }
                });
                thread::sleep(Duration::from_millis(25));
            }
            let w = weak.clone();
            let l = log.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = w.upgrade() {
                    win.invoke_scroll_to_bottom();
                    log_line(
                        &l,
                        &format!(
                            "scroll_sweep_done=true viewport_y={:.1} viewport_h={:.1} visible_h={:.1} at_bottom={}",
                            win.invoke_get_viewport_y(),
                            win.invoke_get_viewport_height(),
                            win.invoke_get_visible_height(),
                            win.get_at_bottom(),
                        ),
                    );
                }
            });
        }));
    }

    // Optional: verify auto-follow rule (paused when scrolled up, resumes at bottom).
    if let Some(at_ms) = args.auto_follow_test_at_ms {
        let weak = window.as_weak();
        let log = log_file.clone();
        let stop = stop_flag.clone();
        worker_handles.push(thread::spawn(move || {
            thread::sleep(Duration::from_millis(at_ms));
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let saved_y = Arc::new(std::sync::Mutex::new(0.0_f32));

            // Step 1: scroll up to 20%, let ListView settle one layout pass, then record y
            {
                let w = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w.upgrade() {
                        win.invoke_set_scroll_fraction(0.2);
                    }
                });
            }
            thread::sleep(Duration::from_millis(200));
            {
                let w = weak.clone();
                let l = log.clone();
                let sy = saved_y.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w.upgrade() {
                        let y = win.invoke_get_viewport_y();
                        if let Ok(mut guard) = sy.lock() {
                            *guard = y;
                        }
                        log_line(
                            &l,
                            &format!(
                                "autofollow_step1_up y={y:.1} at_bottom={}",
                                win.get_at_bottom()
                            ),
                        );
                    }
                });
            }
            thread::sleep(Duration::from_millis(100));

            // Step 2: append while scrolled up (must NOT auto-scroll)
            {
                let w = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w.upgrade() {
                        let follow = win.get_at_bottom();
                        let model_rc = win.get_history_rows();
                        if let Some(vm) = model_rc.as_any().downcast_ref::<VecModel<HistoryRow>>() {
                            let idx = vm.row_count();
                            vm.push(make_row(idx));
                        }
                        if follow {
                            win.invoke_scroll_to_bottom();
                        }
                    }
                });
            }
            thread::sleep(Duration::from_millis(200));

            // Step 3: verify viewport stayed up
            {
                let w = weak.clone();
                let l = log.clone();
                let sy = saved_y.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w.upgrade() {
                        let y_after = win.invoke_get_viewport_y();
                        let y_before = sy.lock().map(|g| *g).unwrap_or(0.0);
                        let stayed = (y_after - y_before).abs() < 1.0 && !win.get_at_bottom();
                        log_line(
                            &l,
                            &format!(
                                "autofollow_step2_stayed_up={stayed} y_before={y_before:.1} y_after={y_after:.1}"
                            ),
                        );
                    }
                });
            }
            thread::sleep(Duration::from_millis(200));

            // Step 4: scroll back to bottom and append (must follow to bottom)
            {
                let w = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w.upgrade() {
                        win.invoke_scroll_to_bottom();
                    }
                });
            }
            thread::sleep(Duration::from_millis(200));
            {
                let w = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w.upgrade() {
                        let follow = win.get_at_bottom();
                        let model_rc = win.get_history_rows();
                        if let Some(vm) = model_rc.as_any().downcast_ref::<VecModel<HistoryRow>>() {
                            let idx = vm.row_count();
                            vm.push(make_row(idx));
                        }
                        if follow {
                            let w2 = w.clone();
                            Timer::single_shot(Duration::from_millis(32), move || {
                                if let Some(win2) = w2.upgrade() {
                                    win2.invoke_scroll_to_bottom();
                                }
                            });
                        }
                    }
                });
            }
            thread::sleep(Duration::from_millis(250));
            {
                let w = weak.clone();
                let l = log.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w.upgrade() {
                        let bottom_y = (win.invoke_get_visible_height()
                            - win.invoke_get_viewport_height())
                        .min(0.0);
                        let y_now = win.invoke_get_viewport_y();
                        let followed = (y_now - bottom_y).abs() <= 24.0 && win.get_at_bottom();
                        log_line(
                            &l,
                            &format!(
                                "autofollow_step3_followed={followed} y_now={y_now:.1} bottom_y={bottom_y:.1}"
                            ),
                        );
                    }
                });
            }
        }));
    }

    // Optional: grow model to target size (e.g. 2,000 rows).
    if let Some(target_rows) = args.grow_to {
        let weak = window.as_weak();
        let model_clone = model.clone();
        let log = log_file.clone();
        Timer::single_shot(Duration::from_millis(args.grow_at_ms), move || {
            let current = model_clone.row_count();
            for i in current..target_rows {
                model_clone.push(make_row(i));
            }
            if let Some(win) = weak.upgrade() {
                win.set_status_text(SharedString::from(format!(
                    "번역 {}회 · 토큰 281,400/79,120",
                    model_clone.row_count()
                )));
                let w2 = weak.clone();
                Timer::single_shot(Duration::from_millis(32), move || {
                    if let Some(w) = w2.upgrade() {
                        w.invoke_scroll_to_bottom();
                    }
                });
            }
            log_line(&log, &format!("grew_rows={}", model_clone.row_count()));
        });
    }

    // Optional: minimize and restore window for minimized CPU test.
    if let Some(at_ms) = args.minimize_at_ms {
        let weak = window.as_weak();
        let log = log_file.clone();
        Timer::single_shot(Duration::from_millis(at_ms), move || {
            if let Some(win) = weak.upgrade() {
                win.window().set_minimized(true);
                log_line(&log, "window_minimized=true");
            }
        });
    }
    if let Some(at_ms) = args.restore_at_ms {
        let weak = window.as_weak();
        let log = log_file.clone();
        Timer::single_shot(Duration::from_millis(at_ms), move || {
            if let Some(win) = weak.upgrade() {
                win.window().set_minimized(false);
                log_line(&log, "window_minimized=false");
            }
        });
    }

    // Optional: background thread sending updates at N Hz via slint::invoke_from_event_loop.
    if let Some(hz) = args.update_hz
        && hz > 0
    {
        let weak = window.as_weak();
        let log = log_file.clone();
        let stop = stop_flag.clone();
        let start_ms = args.update_start_ms;
        let duration_ms = args.update_duration_ms;

        // Keep model handle only on the UI thread via thread-local or weak/channel.
        // Here we store a Weak reference to the window and read its VecModel on UI thread.
        worker_handles.push(thread::spawn(move || {
            thread::sleep(Duration::from_millis(start_ms));
            let period = Duration::from_micros(1_000_000 / hz);
            let started = Instant::now();
            let mut tick: u64 = 0;
            log_line(&log, &format!("updates_started_hz={hz}"));
            while !stop.load(Ordering::Relaxed)
                && (duration_ms == 0 || started.elapsed().as_millis() < u128::from(duration_ms))
            {
                tick += 1;
                let w = weak.clone();
                let current_tick = tick;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w.upgrade() {
                        let model_rc = win.get_history_rows();
                        if let Some(vec_model) =
                            model_rc.as_any().downcast_ref::<VecModel<HistoryRow>>()
                        {
                            let count = vec_model.row_count();
                            if count > 0 {
                                let last_idx = count - 1;
                                let mut row = make_row(last_idx);
                                row.source = SharedString::from(format!(
                                    "[#{:04}] Live streaming caption update tick #{current_tick} — checking 20Hz UI refresh stability.",
                                    last_idx + 1
                                ));
                                row.translation = SharedString::from(format!(
                                    "실시간 스트리밍 자막 갱신 틱 #{current_tick} — 초당 20회 UI 갱신 안정성 확인 중."
                                ));
                                vec_model.set_row_data(last_idx, row);
                            }
                        }
                        if current_tick.is_multiple_of(hz) {
                            win.set_cost_text(SharedString::from(format!(
                                "세션 ${:.3} · 오늘 ${:.3} · 시간당 ~$0.35",
                                0.012 + (current_tick as f64) * 0.0001,
                                0.048 + (current_tick as f64) * 0.0001
                            )));
                        }
                    }
                });
                thread::sleep(period);
            }
            log_line(&log, &format!("updates_done_ticks={tick}"));
        }));
    }

    // Optional: clean self-exit after elapsed time.
    if let Some(ms) = args.exit_after_ms {
        let log = log_file.clone();
        Timer::single_shot(Duration::from_millis(ms), move || {
            log_line(&log, &format!("exiting_at_ms={}", t0.elapsed().as_millis()));
            let _ = slint::quit_event_loop();
        });
    }

    let result = slint::run_event_loop();
    stop_flag.store(true, Ordering::Relaxed);
    let _ = window.hide();
    for handle in worker_handles {
        let _ = handle.join();
    }
    result
}
