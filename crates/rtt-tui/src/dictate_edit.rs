//! Interactive terminal draft editor for `rtt dictate --edit` (`docs/dictate-live-edit-plan.md` v4).
//!
//! Speech is appended to a draft that the user edits, then sends with `F2` / `Ctrl+S` to the last
//! external window they dictated from, or copies with `Ctrl+Y`.

use std::collections::VecDeque;
use std::io;
use std::mem;
use std::num::NonZeroIsize;
use std::ops::{ControlFlow, Range};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use rtt_core::{SecretText, StopToken};
use rtt_runtime::dictate::{
    current_local_date, ActiveUtterance, DictateCostRecorder, DictationError, DictationOptions,
    DictationResult, DictationUpdate, PendingUtterance, TodayCost,
};
use rtt_uicommon::clipboard::{copy_text_to_clipboard, read_text_from_clipboard};
use rtt_uicommon::hotkey::{HoldEvent, HotkeyHandle};
use rtt_uicommon::inject::{
    focus_target_window, foreground_top_hwnd, inject_text_guarded_detailed, target_window_title,
    InjectDeliveryError, InjectError, InjectOptions, TargetIdentity,
};
use unicode_width::UnicodeWidthChar;

use crate::cli::DictateCliArgs;
use crate::dictate::{finish_usage, init_dictate_session, DictateSessionInit, USAGE_SAVE_BUDGET};
use crate::key_config::korean_jamo_for_ascii_letter;
use crate::terminal::{is_stdout_terminal, LiveTerminal};

const EVENT_POLL: Duration = Duration::from_millis(20);
const HEALTH_POLL: Duration = Duration::from_millis(50);
const FOCUS_TIMEOUT: Duration = Duration::from_millis(500);

const FINALIZING_HINT: &str =
    "Finalizing speech \u{2014} review draft, then press F2 or Ctrl+S to send";
const EMPTY_DRAFT: &str = "Draft is empty";
/// AltGr arrives as Ctrl+Alt and types a character.
const ALT_GR: KeyModifiers = KeyModifiers::CONTROL.union(KeyModifiers::ALT);

const HELP: &str = "F2/Ctrl+S: Send  Ctrl+Y: Copy  Ctrl+V: Paste  Ctrl+W: Del word  Ctrl+U: Clear  Ctrl+C: Quit (Left Ctrl with rctrl)";
const HELP_NARROW: &str =
    "F2/^S Send  ^Y Copy  ^V Paste  ^W Del word  ^U Clear  ^C Quit (Left Ctrl)";

type StartResult<A> = Result<(A, mpsc::Receiver<DictationUpdate>), String>;
type SendResult = Result<(), InjectDeliveryError>;
type SendFn = dyn Fn(&str, TargetIdentity) -> SendResult + Send + Sync;

/// Single-line draft text with an edit cursor that always sits on a UTF-8 char boundary.
#[derive(Debug, Default)]
struct DraftBuffer {
    text: String,
    cursor: usize,
}

impl DraftBuffer {
    fn insert_str(&mut self, s: &str) {
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    fn insert_char(&mut self, ch: char) {
        let ch = if matches!(ch, '\r' | '\n') { ' ' } else { ch };
        self.insert_str(ch.encode_utf8(&mut [0; 4]));
    }

    fn insert_pasted(&mut self, text: &str) {
        self.insert_str(&text.replace("\r\n", " ").replace(['\r', '\n'], " "));
    }

    fn insert_enter_space(&mut self) {
        let before = self.text[..self.cursor].chars().next_back();
        if before.is_some_and(|ch| !ch.is_whitespace()) {
            self.insert_char(' ');
        }
    }

    fn prev_boundary(&self) -> usize {
        let before = self.text[..self.cursor].char_indices().next_back();
        before.map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self) -> usize {
        let after = self.text[self.cursor..].chars().next();
        self.cursor + after.map_or(0, char::len_utf8)
    }

    fn delete_back_to(&mut self, start: usize) {
        self.text.drain(start..self.cursor);
        self.cursor = start;
    }

    fn backspace(&mut self) {
        self.delete_back_to(self.prev_boundary());
    }

    fn delete(&mut self) {
        self.text.drain(self.cursor..self.next_boundary());
    }

    fn delete_prev_word(&mut self) {
        let word_end = self.text[..self.cursor].trim_end();
        let start = word_end
            .char_indices()
            .rfind(|(_, ch)| ch.is_whitespace())
            .map_or(0, |(i, ch)| i + ch.len_utf8());
        self.delete_back_to(start);
    }

    fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    fn move_left(&mut self) {
        self.cursor = self.prev_boundary();
    }

    fn move_right(&mut self) {
        self.cursor = self.next_boundary();
    }

    fn move_home(&mut self) {
        self.cursor = 0;
    }

    fn move_end(&mut self) {
        self.cursor = self.text.len();
    }

    fn move_up(&mut self, width: usize) {
        self.move_rows(width, -1);
    }

    fn move_down(&mut self, width: usize) {
        self.move_rows(width, 1);
    }

    /// Moves by wrapped rows, keeping the display column as far as the new row reaches.
    fn move_rows(&mut self, width: usize, delta: isize) {
        let rows = wrap_rows(&self.text, width);
        let from = row_of(&rows, self.cursor);
        let Some(to) = from.checked_add_signed(delta).filter(|r| *r < rows.len()) else {
            return;
        };
        let goal = columns(&self.text[rows[from].start..self.cursor]);
        let mut col = 0;
        self.cursor = rows[to].start;
        for ch in self.text[rows[to].clone()].chars() {
            col += ch.width().unwrap_or(0);
            let next = self.cursor + ch.len_utf8();
            // The end of a wrapped row is the start of the next one, so stay before its last char.
            if col > goal || (next == rows[to].end && to + 1 < rows.len()) {
                break;
            }
            self.cursor = next;
        }
    }

    /// Text to add at the draft end for `delta`; the first piece of an utterance gets one
    /// separating space, later pieces keep Soniox spacing verbatim.
    fn dictated_piece(&self, delta: &str, utterance_started: bool) -> String {
        if utterance_started {
            return delta.to_string();
        }
        let first = delta.trim_start();
        let joined = self.text.is_empty() || self.text.ends_with(char::is_whitespace);
        if first.is_empty() || joined {
            first.to_string()
        } else {
            format!(" {first}")
        }
    }

    /// Appends speech at the draft end; the cursor follows only if it was already there, so a
    /// word being corrected earlier in the draft is never split.
    fn append_dictated(&mut self, delta: &str, utterance_started: &mut bool) {
        let piece = self.dictated_piece(delta, *utterance_started);
        if piece.is_empty() {
            return;
        }
        let was_at_end = self.cursor == self.text.len();
        self.text.push_str(&piece);
        *utterance_started = true;
        if was_at_end {
            self.cursor = self.text.len();
        }
    }
}

fn columns(text: &str) -> usize {
    text.chars().map(|ch| ch.width().unwrap_or(0)).sum()
}

/// Splits `text` into display rows of at most `width` columns, as contiguous byte ranges. A full last
/// row is followed by an empty one so the cursor always has a cell.
fn wrap_rows(text: &str, width: usize) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let (mut start, mut col) = (0, 0);
    for (i, ch) in text.char_indices() {
        let w = ch.width().unwrap_or(0);
        if col > 0 && col + w > width {
            rows.push(start..i);
            (start, col) = (i, 0);
        }
        col += w;
    }
    rows.push(start..text.len());
    if col >= width.max(1) {
        rows.push(text.len()..text.len());
    }
    rows
}

fn row_of(rows: &[Range<usize>], cursor: usize) -> usize {
    rows.iter().rposition(|r| r.start <= cursor).unwrap_or(0)
}

/// Tells the editor's own window apart from the external window to send to.
///
/// The own window is locked once, after two key presses in different event-loop ticks saw the same
/// foreground window. Until then the two latest recorded windows are kept, because one of them may
/// turn out to be the editor itself.
#[derive(Debug, Default)]
struct TargetTracker {
    self_top_hwnd: Option<NonZeroIsize>,
    pending_self_hwnd: Option<NonZeroIsize>,
    pending_self_tick: u64,
    target_candidates: Vec<(TargetIdentity, String)>,
}

impl TargetTracker {
    fn record(&mut self, target: TargetIdentity, title: String) {
        match self.self_top_hwnd {
            Some(own) if own == target.top_hwnd => {}
            Some(_) => self.target_candidates = vec![(target, title)],
            None => {
                self.target_candidates
                    .retain(|(t, _)| t.top_hwnd != target.top_hwnd);
                self.target_candidates.insert(0, (target, title));
                self.target_candidates.truncate(2);
            }
        }
    }

    fn clear_external(&mut self) {
        self.target_candidates.clear();
    }

    fn observe_key_press(&mut self, foreground: Option<NonZeroIsize>, tick: u64) {
        if self.self_top_hwnd.is_some() {
            return;
        }
        let Some(fg) = foreground else {
            self.pending_self_hwnd = None;
            return;
        };
        if self.pending_self_hwnd == Some(fg) && self.pending_self_tick != tick {
            self.self_top_hwnd = Some(fg);
            self.target_candidates.retain(|(t, _)| t.top_hwnd != fg);
        } else {
            self.pending_self_hwnd = Some(fg);
            self.pending_self_tick = tick;
        }
    }

    /// Returns the window to send to, or what the user should do instead.
    fn send_target(
        &self,
        foreground: Option<NonZeroIsize>,
    ) -> Result<(TargetIdentity, String), &'static str> {
        if self.self_top_hwnd.is_none() || foreground != self.self_top_hwnd {
            return Err(
                "Editor window is not focused (draft kept; focus it and retry, or Ctrl+Y to copy)",
            );
        }
        self.target_candidates
            .first()
            .filter(|(t, _)| Some(t.top_hwnd) != self.self_top_hwnd)
            .cloned()
            .ok_or(
                "No target window (draft kept; focus it and press the hotkey, or Ctrl+Y to copy)",
            )
    }
}

/// Recognizes `ESC[200~` / `ESC[201~` paste markers that Windows consoles deliver as raw key presses.
#[derive(Debug, Default)]
struct PasteFilter {
    held: Vec<KeyEvent>,
    in_paste: bool,
}

impl PasteFilter {
    fn continues_marker(&self, code: KeyCode) -> bool {
        match self.held.len() {
            0 => code == KeyCode::Esc,
            1 => code == KeyCode::Char('['),
            2 => code == KeyCode::Char('2'),
            3 => code == KeyCode::Char('0'),
            4 => matches!(code, KeyCode::Char('0' | '1')),
            _ => code == KeyCode::Char('~'),
        }
    }

    /// Returns the keys to handle now: none while a marker may still be arriving, and the held
    /// keys as well once it turns out not to be one.
    fn feed(&mut self, key: KeyEvent) -> Vec<KeyEvent> {
        if self.continues_marker(key.code) {
            self.held.push(key);
            if self.held.len() == 6 {
                self.in_paste = self.held[4].code == KeyCode::Char('0');
                self.held.clear();
            }
            return Vec::new();
        }
        let mut keys = mem::take(&mut self.held);
        if self.continues_marker(key.code) {
            self.held.push(key);
        } else {
            keys.push(key);
        }
        keys
    }
}

/// What the editor needs from the microphone, Windows, and the clipboard; tests supply fakes.
struct EditHost<A, P> {
    start: Box<dyn Fn() -> StartResult<A>>,
    has_early_failure: fn(&A) -> bool,
    stop_capture: fn(A) -> P,
    abort: fn(A) -> Option<String>,
    is_finished: fn(&P) -> bool,
    wait: fn(P) -> Result<DictationResult, DictationError>,
    capture_target: Box<dyn Fn() -> Result<(TargetIdentity, String), String>>,
    foreground: Box<dyn Fn() -> Option<NonZeroIsize>>,
    copy: Box<dyn Fn(&str) -> bool>,
    read_clipboard: Box<dyn Fn() -> Option<String>>,
    send: Arc<SendFn>,
    /// `None` leaves costs out of the screen.
    cost: Option<EditCostHooks>,
}

/// Where the header gets today's cost from.
struct EditCostHooks {
    current_day: Box<dyn Fn() -> String>,
    seed_day_if_missing: Box<dyn Fn(&str)>,
    today_cost: Box<dyn Fn(&str) -> TodayCost>,
    take_unreported_error: Box<dyn Fn() -> Option<String>>,
}

impl EditCostHooks {
    fn new(cost_recorder: &Arc<DictateCostRecorder>) -> Self {
        let (seed, today, errors) = (
            Arc::clone(cost_recorder),
            Arc::clone(cost_recorder),
            Arc::clone(cost_recorder),
        );
        Self {
            current_day: Box::new(current_local_date),
            seed_day_if_missing: Box::new(move |day| seed.seed_day_if_missing(day)),
            today_cost: Box::new(move |day| today.today_cost(day)),
            take_unreported_error: Box::new(move || errors.take_unreported_error()),
        }
    }
}

fn live_host(
    api_key: SecretText,
    options: DictationOptions,
    app_stop: StopToken,
    submit: bool,
    trigger_held: Arc<AtomicBool>,
    cost_recorder: Arc<DictateCostRecorder>,
) -> EditHost<ActiveUtterance, PendingUtterance> {
    let stt_stop = app_stop.clone();
    let cost = Some(EditCostHooks::new(&cost_recorder));
    EditHost {
        start: Box::new(move || {
            cost_recorder.start_streaming_utterance(
                api_key.clone(),
                options.clone(),
                stt_stop.clone(),
            )
        }),
        has_early_failure: ActiveUtterance::has_early_failure,
        stop_capture: ActiveUtterance::stop_capture,
        abort: ActiveUtterance::abort,
        is_finished: PendingUtterance::is_finished,
        wait: PendingUtterance::wait,
        capture_target: Box::new(|| {
            TargetIdentity::capture().map(|t| (t, target_window_title(t.top_hwnd)))
        }),
        foreground: Box::new(foreground_top_hwnd),
        copy: Box::new(copy_text_to_clipboard),
        read_clipboard: Box::new(read_text_from_clipboard),
        send: Arc::new(move |text, target| {
            focus_target_window(target, &app_stop, FOCUS_TIMEOUT).map_err(|err| match err {
                InjectError::Cancelled => InjectDeliveryError::Cancelled { partial: false },
                InjectError::Failed(reason) => InjectDeliveryError::Failed {
                    reason,
                    partial: false,
                },
            })?;
            let opts = InjectOptions { submit };
            inject_text_guarded_detailed(text, target, opts, &app_stop, &trigger_held)
        }),
        cost,
    }
}

/// Live transcript of one utterance.
struct Transcript {
    updates: mpsc::Receiver<DictationUpdate>,
    started: bool,
    interim: String,
}

impl Transcript {
    /// Moves every queued update into `draft`; returns `true` once the STT worker has hung up.
    fn drain_into(&mut self, draft: &mut DraftBuffer) -> bool {
        loop {
            match self.updates.try_recv() {
                Ok(update) => {
                    if !update.final_delta.is_empty() {
                        draft.append_dictated(&update.final_delta, &mut self.started);
                    }
                    self.interim = update.interim;
                }
                Err(err) => return err == mpsc::TryRecvError::Disconnected,
            }
        }
    }

    fn preview(&self, draft: &DraftBuffer) -> String {
        draft.dictated_piece(&self.interim, self.started)
    }
}

enum Outcome<P> {
    Pending(P),
    /// Aborted with its error, or `None` if the recording was cancelled.
    Aborted(Option<String>),
}

struct SendTask {
    worker: JoinHandle<SendResult>,
    title: String,
    chars: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SendKeyKind {
    F2,
    CtrlS,
}

impl SendKeyKind {
    fn from_press(key: &KeyEvent) -> Option<Self> {
        if key.kind != KeyEventKind::Press {
            return None;
        }
        match key.code {
            KeyCode::F(2) => Some(Self::F2),
            KeyCode::Char(ch) if is_ctrl(key) && is_letter(ch, 's') => Some(Self::CtrlS),
            _ => None,
        }
    }

    /// Matches `s` without `Ctrl` too, so lifting `Ctrl` first still counts as releasing `Ctrl+S`.
    fn from_release(code: KeyCode) -> Option<Self> {
        match code {
            KeyCode::F(2) => Some(Self::F2),
            KeyCode::Char(ch) if is_letter(ch, 's') => Some(Self::CtrlS),
            _ => None,
        }
    }
}

/// Independent held-key latches for `F2` and `Ctrl+S`, updated even while sending so neither
/// auto-repeat nor overlapping holds can fire a send without a physical key release.
#[derive(Debug, Default)]
struct SendKeyLatches {
    f2: bool,
    ctrl_s: bool,
}

impl SendKeyLatches {
    fn any(&self) -> bool {
        self.f2 || self.ctrl_s
    }

    fn latch(&mut self, kind: SendKeyKind) {
        match kind {
            SendKeyKind::F2 => self.f2 = true,
            SendKeyKind::CtrlS => self.ctrl_s = true,
        }
    }

    fn release(&mut self, kind: SendKeyKind) {
        match kind {
            SendKeyKind::F2 => self.f2 = false,
            SendKeyKind::CtrlS => self.ctrl_s = false,
        }
    }
}

/// Matches a shortcut letter also while the Korean IME is on.
fn is_letter(ch: char, ascii: char) -> bool {
    ch.eq_ignore_ascii_case(&ascii) || korean_jamo_for_ascii_letter(ascii) == Some(ch)
}

fn is_ctrl(key: &KeyEvent) -> bool {
    key.modifiers & ALT_GR == KeyModifiers::CONTROL
}

struct Editor<A, P> {
    host: EditHost<A, P>,
    app_stop: StopToken,
    hotkey: String,
    draft: DraftBuffer,
    targets: TargetTracker,
    active: Option<(A, Transcript)>,
    finalizing: VecDeque<(Outcome<P>, Transcript)>,
    sending: Option<SendTask>,
    send_latches: SendKeyLatches,
    paste: PasteFilter,
    status: String,
    body_width: usize,
    /// Local date that `today_usd` belongs to.
    today_day: String,
    today_usd: Option<f64>,
}

impl<A, P> Editor<A, P> {
    fn new(host: EditHost<A, P>, app_stop: StopToken, hotkey: String) -> Self {
        let (mut today_day, mut today_usd) = (String::new(), None);
        if let Some(hooks) = &host.cost {
            today_day = (hooks.current_day)();
            if let TodayCost::Amount(usd) = (hooks.today_cost)(&today_day) {
                today_usd = Some(usd);
            }
        }
        Self {
            host,
            app_stop,
            status: format!("Focus a target window and press {hotkey} to dictate"),
            hotkey,
            draft: DraftBuffer::default(),
            targets: TargetTracker::default(),
            active: None,
            finalizing: VecDeque::new(),
            sending: None,
            send_latches: SendKeyLatches::default(),
            paste: PasteFilter::default(),
            body_width: 80,
            today_day,
            today_usd,
        }
    }

    /// Handles the global hotkey. Toggle mode sends only `Press`, so a second one stops.
    fn on_hotkey(&mut self, event: HoldEvent) {
        match event {
            HoldEvent::Press if self.active.is_none() => self.start_recording(),
            HoldEvent::Press | HoldEvent::Release => {
                self.stop_recording();
            }
            HoldEvent::Cancel => self.abort_recording(None),
        }
    }

    fn start_recording(&mut self) {
        if self.sending.is_some() {
            return;
        }
        let target = (self.host.capture_target)();
        match (self.host.start)() {
            Ok((recording, updates)) => {
                let transcript = Transcript {
                    updates,
                    started: false,
                    interim: String::new(),
                };
                self.active = Some((recording, transcript));
                self.status = match target {
                    Ok((target, title)) => {
                        self.targets.record(target, title);
                        "Listening".to_string()
                    }
                    Err(err) => {
                        // Do not keep an earlier window as the target when capture fails in a new
                        // context, or the new speech would be sent to the wrong window.
                        self.targets.clear_external();
                        format!("Listening (target cleared: {err}; use Ctrl+Y to copy)")
                    }
                };
            }
            Err(err) => self.status = format!("[error] {err}"),
        }
    }

    /// Stops any recording and asks for a review; returns `false` if all speech is already in.
    fn stop_recording(&mut self) -> bool {
        if let Some((recording, transcript)) = self.active.take() {
            let pending = (self.host.stop_capture)(recording);
            self.finalizing
                .push_back((Outcome::Pending(pending), transcript));
        }
        let finalizing = !self.finalizing.is_empty();
        if finalizing {
            self.status = FINALIZING_HINT.to_string();
        }
        finalizing
    }

    fn abort_recording(&mut self, default_error: Option<&str>) {
        if let Some((recording, transcript)) = self.active.take() {
            let err = (self.host.abort)(recording).or(default_error.map(str::to_string));
            self.finalizing
                .push_back((Outcome::Aborted(err), transcript));
        }
    }

    fn check_health(&mut self) {
        let failed = |(recording, _): &(A, Transcript)| (self.host.has_early_failure)(recording);
        if self.active.as_ref().is_some_and(failed) {
            self.abort_recording(Some("Dictation stream ended unexpectedly"));
        }
    }

    /// Feeds speech into the draft strictly in recording order: a later utterance stays queued in
    /// its channel until every earlier one is complete.
    fn drain_utterances(&mut self) {
        while let Some((outcome, mut transcript)) = self.finalizing.pop_front() {
            let hung_up = transcript.drain_into(&mut self.draft);
            let complete = match &outcome {
                Outcome::Pending(pending) => (self.host.is_finished)(pending),
                Outcome::Aborted(_) => hung_up,
            };
            if !complete {
                self.finalizing.push_front((outcome, transcript));
                return;
            }
            let result = match outcome {
                Outcome::Pending(pending) => (self.host.wait)(pending),
                Outcome::Aborted(Some(err)) => Err(DictationError::Failed(err)),
                Outcome::Aborted(None) => Err(DictationError::Cancelled),
            };
            // The worker is joined now, so its last update is already in the channel.
            transcript.drain_into(&mut self.draft);
            match result {
                Err(DictationError::Failed(err)) => self.status = format!("[error] {err}"),
                Err(DictationError::Cancelled) => self.status = "Recording cancelled".to_string(),
                Ok(_) if self.active.is_some() => {}
                Ok(_) if transcript.started => {
                    self.status = "Review draft, then press F2 or Ctrl+S to send".to_string();
                }
                Ok(_) => self.status = "No speech detected".to_string(),
            }
        }
        if let Some((_, transcript)) = &mut self.active {
            transcript.drain_into(&mut self.draft);
        }
    }

    /// Updates the header's cost, reading the new day once after midnight, and adds a usage save
    /// error to the status. Runs right before drawing, so a taken error is always shown; an
    /// `[error]` status is more important and keeps it waiting.
    fn sync_cost_display(&mut self) {
        let Some(hooks) = &self.host.cost else {
            return;
        };
        let day = (hooks.current_day)();
        if day != self.today_day {
            self.today_day = day;
            self.today_usd = None;
            (hooks.seed_day_if_missing)(&self.today_day);
        }
        match (hooks.today_cost)(&self.today_day) {
            TodayCost::Amount(usd) => self.today_usd = Some(usd),
            TodayCost::Failed => self.today_usd = None,
            TodayCost::Unchanged => {}
        }
        if !self.status.starts_with("[error]") {
            if let Some(err) = (hooks.take_unreported_error)() {
                let suffix = format!(" (usage save failed: {err})");
                if self.status.is_empty() {
                    self.status = format!("[warn] usage save failed: {err}");
                } else if columns(&self.status) + columns(&suffix) <= self.body_width {
                    self.status.push_str(&suffix);
                } else {
                    self.status = format!("[warn] usage save failed: {err} | {}", self.status);
                }
            }
        }
    }

    fn on_event(&mut self, event: Event, tick: u64) -> ControlFlow<()> {
        match event {
            Event::Key(key) => return self.on_key(key, tick),
            Event::Paste(text) if self.sending.is_none() => self.draft.insert_pasted(&text),
            _ => {}
        }
        ControlFlow::Continue(())
    }

    fn on_key(&mut self, key: KeyEvent, tick: u64) -> ControlFlow<()> {
        if key.kind == KeyEventKind::Release {
            if let Some(kind) = SendKeyKind::from_release(key.code) {
                self.send_latches.release(kind);
            }
            return ControlFlow::Continue(());
        }
        // A key that helps confirm the editor window must not also send on that same evidence.
        let own_window_known = self.targets.self_top_hwnd.is_some();
        if key.kind == KeyEventKind::Press && !own_window_known && !self.send_latches.any() {
            self.targets
                .observe_key_press((self.host.foreground)(), tick);
        }
        if is_ctrl(&key) && matches!(key.code, KeyCode::Char(ch) if is_letter(ch, 'c')) {
            return ControlFlow::Break(());
        }
        for key in self.paste.feed(key) {
            if !self.paste.in_paste {
                if let Some(kind) = SendKeyKind::from_press(&key) {
                    let blocked = self.send_latches.any();
                    self.send_latches.latch(kind);
                    if self.sending.is_none() && !blocked {
                        self.on_send_key(own_window_known);
                    }
                    continue;
                }
            }
            if self.sending.is_none() {
                self.apply_key(key);
            }
        }
        ControlFlow::Continue(())
    }

    fn apply_key(&mut self, key: KeyEvent) {
        let press = key.kind == KeyEventKind::Press;
        if self.paste.in_paste {
            match key.code {
                KeyCode::Enter | KeyCode::Tab => self.draft.insert_char(' '),
                KeyCode::Char(ch)
                    if !is_ctrl(&key) && key.modifiers & ALT_GR != KeyModifiers::ALT =>
                {
                    self.draft.insert_char(ch);
                }
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char(ch) if is_ctrl(&key) => {
                if press {
                    self.on_ctrl_letter(ch);
                }
            }
            // Plain Alt chords are not text, but AltGr (Ctrl+Alt) characters are.
            KeyCode::Char(ch) if key.modifiers & ALT_GR != KeyModifiers::ALT => {
                self.draft.insert_char(ch);
            }
            KeyCode::Enter if press => self.on_enter(),
            KeyCode::Backspace => self.draft.backspace(),
            KeyCode::Delete => self.draft.delete(),
            KeyCode::Left => self.draft.move_left(),
            KeyCode::Right => self.draft.move_right(),
            KeyCode::Home => self.draft.move_home(),
            KeyCode::End => self.draft.move_end(),
            KeyCode::Up => self.draft.move_up(self.body_width),
            KeyCode::Down => self.draft.move_down(self.body_width),
            _ => {}
        }
    }

    fn on_ctrl_letter(&mut self, ch: char) {
        if is_letter(ch, 'y') {
            self.copy_draft();
        } else if is_letter(ch, 'v') {
            match (self.host.read_clipboard)() {
                Some(text) if !text.is_empty() => self.draft.insert_pasted(&text),
                _ => self.status = "Clipboard has no text".to_string(),
            }
        } else if is_letter(ch, 'w') {
            self.draft.delete_prev_word();
        } else if is_letter(ch, 'u') {
            self.draft.clear();
        }
    }

    /// Bare Enter never sends: pasted line breaks arrive as the same key.
    fn on_enter(&mut self) {
        if self.stop_recording() {
            return;
        }
        if self.draft.text.is_empty() {
            self.status = EMPTY_DRAFT.to_string();
        } else {
            self.draft.insert_enter_space();
            self.status = "Press F2 or Ctrl+S to send to target".to_string();
        }
    }

    fn on_send_key(&mut self, own_window_known: bool) {
        if self.stop_recording() {
            return;
        }
        let text = self.draft.text.trim();
        if text.is_empty() {
            self.status = EMPTY_DRAFT.to_string();
            return;
        }
        if !own_window_known {
            self.status = "Checking editor window: press F2 or Ctrl+S again to send".to_string();
            return;
        }
        let (target, title) = match self.targets.send_target((self.host.foreground)()) {
            Ok(found) => found,
            Err(guide) => {
                self.status = guide.to_string();
                return;
            }
        };
        self.status = format!("Sending to {title}");
        let (send, text) = (Arc::clone(&self.host.send), text.to_string());
        self.sending = Some(SendTask {
            title,
            chars: text.chars().count(),
            worker: thread::spawn(move || send(&text, target)),
        });
    }

    fn poll_send(&mut self) {
        let Some(task) = self.sending.take_if(|task| task.worker.is_finished()) else {
            return;
        };
        let result = task.worker.join().unwrap_or_else(|_| {
            Err(InjectDeliveryError::Failed {
                reason: "Send worker panicked".to_string(),
                partial: true,
            })
        });
        self.status = match result {
            Ok(()) => {
                self.draft.clear();
                format!("Sent {} chars to {}", task.chars, task.title)
            }
            Err(err) => {
                let (InjectDeliveryError::Cancelled { partial }
                | InjectDeliveryError::Failed { partial, .. }) = err;
                let note = if partial {
                    "(partial text may have been typed; draft kept, Ctrl+Y to copy)"
                } else {
                    "(draft kept; Ctrl+Y to copy)"
                };
                format!("[error] {err} {note}")
            }
        };
    }

    fn copy_draft(&mut self) {
        let text = self.draft.text.trim();
        self.status = if text.is_empty() {
            EMPTY_DRAFT.to_string()
        } else if (self.host.copy)(text) {
            format!("Copied {} chars to clipboard", text.chars().count())
        } else {
            "[error] Could not copy to clipboard (draft kept; retry Ctrl+Y)".to_string()
        };
    }

    /// Stops every worker that can still type or record, and waits for it.
    fn shutdown(mut self) {
        self.app_stop.stop();
        self.stop_recording();
        for (outcome, _) in self.finalizing {
            if let Outcome::Pending(pending) = outcome {
                let _ = (self.host.wait)(pending);
            }
        }
        if let Some(task) = self.sending {
            let _ = task.worker.join();
        }
    }

    fn state_label(&self) -> &'static str {
        match (&self.sending, &self.active, self.finalizing.front()) {
            (Some(_), _, _) => "sending",
            (_, Some(_), _) => "listening",
            (_, _, Some(_)) => "finalizing",
            _ => "idle",
        }
    }

    fn render(&mut self, frame: &mut Frame<'_>) {
        let dim = Style::default().fg(Color::DarkGray);
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(2),
        ])
        .areas(frame.area());

        let target = self.targets.target_candidates.first();
        let target = target.map_or("clipboard (Ctrl+Y)", |(_, title)| title.as_str());
        let (state, hotkey) = (self.state_label(), &self.hotkey);
        let header_text = match self.today_usd {
            None => format!("rtt dictate --edit | {state} | Hotkey: {hotkey} | Target: {target}"),
            Some(usd) => {
                let full_prefix = format!(
                    "rtt dictate --edit | {state} | Hotkey: {hotkey} | Today ${usd:.4} | Target: "
                );
                // Keep at least 16 columns for the target.
                if full_prefix.len() + 16 <= usize::from(header.width) {
                    full_prefix + target
                } else {
                    format!("dictate --edit | {state} | {hotkey} | ${usd:.4} | {target}")
                }
            }
        };
        frame.render_widget(Paragraph::new(header_text).style(dim), header);

        self.body_width = usize::from(body.width);
        let draft_len = self.draft.text.len();
        let interim = match (self.finalizing.front(), &self.active) {
            (Some((_, first)), _) => first.preview(&self.draft),
            (None, Some((_, active))) => active.preview(&self.draft),
            (None, None) => String::new(),
        };
        let text = format!("{}{interim}", self.draft.text);
        let rows = wrap_rows(&text, self.body_width);
        let cursor_row = row_of(&rows, self.draft.cursor);
        // Follow the end of the draft unless the cursor is above that view.
        let height = usize::from(body.height);
        let top = rows.len().saturating_sub(height).min(cursor_row);
        let lines: Vec<Line<'_>> = rows[top..]
            .iter()
            .take(height)
            .map(|row| {
                let split = draft_len.clamp(row.start, row.end);
                Line::from(vec![
                    Span::raw(&text[row.start..split]),
                    Span::styled(&text[split..row.end], dim),
                ])
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), body);
        if !body.is_empty() {
            let col = columns(&text[rows[cursor_row].start..self.draft.cursor]);
            frame.set_cursor_position((
                body.x + (col as u16).min(body.width - 1),
                body.y + (cursor_row - top) as u16,
            ));
        }

        let fits = usize::from(footer.width) >= HELP.len();
        let help = if fits { HELP } else { HELP_NARROW };
        let footer_lines = vec![Line::raw(&self.status), Line::styled(help, dim)];
        frame.render_widget(Paragraph::new(footer_lines), footer);
    }
}

/// Runs the standalone `rtt dictate --edit` interactive draft editor until `Ctrl+C`.
pub fn run_dictate_edit_cli(data_dir: &Path, args: &DictateCliArgs) -> Result<(), String> {
    if !is_stdout_terminal() {
        return Err("rtt dictate --edit requires an interactive terminal".to_string());
    }
    let DictateSessionInit {
        _instance_guard,
        api_key,
        stt_options: options,
        cost_recorder,
    } = init_dictate_session(data_dir, args.to)?;
    let app_stop = StopToken::new();

    let mut terminal =
        LiveTerminal::enter().map_err(|err| format!("Could not open the draft editor: {err}"))?;
    let (hotkey_tx, hotkey_rx) = mpsc::channel::<HoldEvent>();
    let (hotkey, stop) = (args.hotkey.clone(), app_stop.clone());
    let hotkey_handle = if args.hold {
        let on_event = move |event| hotkey_tx.send(event).unwrap_or(());
        HotkeyHandle::start_hold_checked(hotkey, stop, Box::new(on_event))?
    } else {
        let on_trigger = move || hotkey_tx.send(HoldEvent::Press).unwrap_or(());
        HotkeyHandle::start_checked(hotkey, stop, Box::new(on_trigger))?
    };
    let host = live_host(
        api_key,
        options,
        app_stop.clone(),
        args.submit,
        hotkey_handle.trigger_held(),
        Arc::clone(&cost_recorder),
    );
    let mut editor = Editor::new(host, app_stop, args.hotkey.clone());

    let result = run_loop(&mut terminal, &mut editor, &hotkey_rx);
    let shutdown_deadline = Instant::now() + USAGE_SAVE_BUDGET;
    editor.shutdown();
    hotkey_handle.stop_and_join();
    let restored = terminal.restore();
    // A warning printed before the restore would vanish with the alternate screen.
    finish_usage(&cost_recorder, shutdown_deadline);
    result
        .and(restored)
        .map_err(|err| format!("Draft editor terminal error: {err}"))
}

fn run_loop<A, P>(
    terminal: &mut LiveTerminal,
    editor: &mut Editor<A, P>,
    hotkey_rx: &mpsc::Receiver<HoldEvent>,
) -> io::Result<()> {
    let mut last_health_check = Instant::now();
    let mut tick = 0;
    loop {
        tick += 1;
        for event in hotkey_rx.try_iter() {
            editor.on_hotkey(event);
        }
        if last_health_check.elapsed() >= HEALTH_POLL {
            last_health_check = Instant::now();
            editor.check_health();
        }
        editor.drain_utterances();
        editor.poll_send();
        editor.sync_cost_display();
        terminal.terminal_mut().draw(|frame| editor.render(frame))?;

        let mut wait = EVENT_POLL;
        while event::poll(wait)? {
            if editor.on_event(event::read()?, tick).is_break() {
                return Ok(());
            }
            wait = Duration::ZERO;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::num::NonZeroU32;
    use std::rc::Rc;
    use std::sync::atomic::Ordering;
    use std::sync::Mutex;

    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    const EDITOR: isize = 100;
    const A: isize = 1;
    const B: isize = 2;
    const CTRL: KeyModifiers = KeyModifiers::CONTROL;
    const NONE: KeyModifiers = KeyModifiers::NONE;

    /// Fake recording or finalizing utterance; `last` is published only when it is joined.
    struct FakeSpeech {
        tx: mpsc::Sender<DictationUpdate>,
        control: Rc<SpeechControl>,
    }

    #[derive(Default)]
    struct SpeechControl {
        failed: Cell<bool>,
        finished: Cell<bool>,
        last: RefCell<Vec<&'static str>>,
        /// Keeps the channel open after an abort, like an STT worker that has not exited yet.
        late_worker: RefCell<Option<mpsc::Sender<DictationUpdate>>>,
        error: RefCell<Option<&'static str>>,
    }

    #[derive(Default)]
    struct World {
        foreground: Cell<Option<isize>>,
        speeches: RefCell<Vec<(mpsc::Sender<DictationUpdate>, Rc<SpeechControl>)>>,
        clipboard: RefCell<Option<String>>,
        copy_fails: Cell<bool>,
        copied: RefCell<Vec<String>>,
    }

    impl World {
        fn say(&self, speech: usize, delta: &str) {
            let update = DictationUpdate {
                final_delta: delta.to_string(),
                interim: String::new(),
                interim_is_source_fallback: false,
                is_final_packet: false,
            };
            self.speeches.borrow()[speech].0.send(update).unwrap();
        }

        fn control(&self, speech: usize) -> Rc<SpeechControl> {
            Rc::clone(&self.speeches.borrow()[speech].1)
        }

        /// Drops the test's own sender so only the fake worker keeps the channel open.
        fn finish(&self, speech: usize) {
            let mut speeches = self.speeches.borrow_mut();
            speeches[speech].0 = mpsc::channel().0;
            speeches[speech].1.finished.set(true);
        }
    }

    type Sent = Arc<Mutex<Vec<(String, isize)>>>;
    type TestEditor = Editor<FakeSpeech, FakeSpeech>;

    struct Rig {
        ed: TestEditor,
        world: Rc<World>,
        sent: Sent,
        send_result: Arc<Mutex<SendResult>>,
        /// While `true`, a send blocks until the app stops, like waiting for held modifiers.
        send_blocks: Arc<AtomicBool>,
        tick: u64,
    }

    fn identity(id: isize) -> TargetIdentity {
        TargetIdentity {
            top_hwnd: NonZeroIsize::new(id).unwrap(),
            pid: NonZeroU32::new(id as u32).unwrap(),
            focus_hwnd: NonZeroIsize::new(id + 1000).unwrap(),
        }
    }

    fn rig() -> Rig {
        rig_with_cost(None)
    }

    fn rig_with_cost(cost: Option<EditCostHooks>) -> Rig {
        let world = Rc::new(World::default());
        world.foreground.set(Some(EDITOR));
        let sent = Sent::default();
        let send_result = Arc::new(Mutex::new(Ok(())));
        let send_blocks = Arc::new(AtomicBool::new(false));
        let app_stop = StopToken::new();
        let (w1, w2, w3, w4, w5) = (
            Rc::clone(&world),
            Rc::clone(&world),
            Rc::clone(&world),
            Rc::clone(&world),
            Rc::clone(&world),
        );
        let (log, result, blocks, stop) = (
            Arc::clone(&sent),
            Arc::clone(&send_result),
            Arc::clone(&send_blocks),
            app_stop.clone(),
        );
        let host = EditHost {
            start: Box::new(move || {
                let (tx, rx) = mpsc::channel();
                let control = Rc::new(SpeechControl::default());
                let entry = (tx.clone(), Rc::clone(&control));
                w1.speeches.borrow_mut().push(entry);
                Ok((FakeSpeech { tx, control }, rx))
            }),
            has_early_failure: |speech| speech.control.failed.get(),
            stop_capture: |speech| speech,
            abort: |speech| {
                *speech.control.late_worker.borrow_mut() = Some(speech.tx);
                speech.control.error.borrow().map(str::to_string)
            },
            is_finished: |speech| speech.control.finished.get(),
            wait: |speech| {
                for delta in speech.control.last.borrow().iter() {
                    let update = DictationUpdate {
                        final_delta: (*delta).to_string(),
                        interim: String::new(),
                        interim_is_source_fallback: false,
                        is_final_packet: true,
                    };
                    speech.tx.send(update).unwrap();
                }
                match *speech.control.error.borrow() {
                    Some(err) => Err(DictationError::Failed(err.to_string())),
                    None => Ok(DictationResult {
                        text: String::new(),
                        audio_ms: 0,
                    }),
                }
            },
            capture_target: Box::new(move || {
                let id = w2.foreground.get().ok_or("No foreground window")?;
                Ok((identity(id), format!("window {id}")))
            }),
            foreground: Box::new(move || w3.foreground.get().and_then(NonZeroIsize::new)),
            copy: Box::new(move |text| {
                w4.copied.borrow_mut().push(text.to_string());
                !w4.copy_fails.get()
            }),
            read_clipboard: Box::new(move || w5.clipboard.borrow().clone()),
            send: Arc::new(move |text, target| {
                log.lock()
                    .unwrap()
                    .push((text.to_string(), target.top_hwnd.get()));
                while blocks.load(Ordering::Acquire) {
                    if stop.is_stopped() {
                        return Err(InjectDeliveryError::Cancelled { partial: false });
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                result.lock().unwrap().clone()
            }),
            cost,
        };
        Rig {
            ed: Editor::new(host, app_stop, "rctrl".to_string()),
            world,
            sent,
            send_result,
            send_blocks,
            tick: 0,
        }
    }

    impl Rig {
        fn key_kind(&mut self, code: KeyCode, mods: KeyModifiers, kind: KeyEventKind) -> bool {
            self.tick += 1;
            let key = KeyEvent::new_with_kind(code, mods, kind);
            self.ed.on_event(Event::Key(key), self.tick).is_break()
        }

        fn press(&mut self, code: KeyCode, mods: KeyModifiers) -> bool {
            self.key_kind(code, mods, KeyEventKind::Press)
        }

        fn release(&mut self, code: KeyCode, mods: KeyModifiers) {
            self.key_kind(code, mods, KeyEventKind::Release);
        }

        fn type_text(&mut self, text: &str) {
            for ch in text.chars() {
                self.press(KeyCode::Char(ch), NONE);
            }
        }

        fn record_from(&mut self, window: isize) {
            self.world.foreground.set(Some(window));
            self.ed.on_hotkey(HoldEvent::Press);
            self.world.foreground.set(Some(EDITOR));
        }

        /// Records an empty utterance so `window` becomes a target candidate.
        fn target(&mut self, window: isize) {
            self.record_from(window);
            self.ed.on_hotkey(HoldEvent::Release);
            let speech = self.world.speeches.borrow().len() - 1;
            self.world.finish(speech);
            self.ed.drain_utterances();
        }

        fn wait_for_send(&mut self) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while self.ed.sending.is_some() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
                self.ed.poll_send();
            }
            assert!(self.ed.sending.is_none());
        }

        fn sent(&self) -> Vec<(String, isize)> {
            self.sent.lock().unwrap().clone()
        }

        fn candidates(&self) -> Vec<isize> {
            let all = self.ed.targets.target_candidates.iter();
            all.map(|(t, _)| t.top_hwnd.get()).collect()
        }

        fn own_window(&self) -> Option<isize> {
            self.ed.targets.self_top_hwnd.map(NonZeroIsize::get)
        }
    }

    fn draft(text: &str, cursor: usize) -> DraftBuffer {
        DraftBuffer {
            text: text.to_string(),
            cursor,
        }
    }

    // DraftBuffer

    #[test]
    fn draft_edits_korean_and_emoji_on_char_boundaries() {
        let mut d = DraftBuffer::default();
        for ch in "가😀b".chars() {
            d.insert_char(ch);
        }
        assert_eq!(d.cursor, 8);
        d.move_left();
        d.move_left();
        assert_eq!(d.cursor, 3);
        d.delete();
        assert_eq!((d.text.as_str(), d.cursor), ("가b", 3));
        d.backspace();
        assert_eq!((d.text.as_str(), d.cursor), ("b", 0));
        d.backspace();
        d.move_left();
        d.move_end();
        d.delete();
        d.move_right();
        assert_eq!((d.text.as_str(), d.cursor), ("b", 1));
        d.move_home();
        d.insert_char('\n');
        d.insert_char('나');
        assert_eq!((d.text.as_str(), d.cursor), (" 나b", 4));
        d.clear();
        assert_eq!((d.text.as_str(), d.cursor), ("", 0));
    }

    #[test]
    fn draft_deletes_previous_word_before_cursor_only() {
        let mut d = draft("안녕 세계  끝", "안녕 세계  ".len());
        d.delete_prev_word();
        assert_eq!((d.text.as_str(), d.cursor), ("안녕 끝", "안녕 ".len()));
        d.delete_prev_word();
        assert_eq!((d.text.as_str(), d.cursor), ("끝", 0));
        d.delete_prev_word();
        assert_eq!(d.text, "끝");
    }

    #[test]
    fn draft_moves_vertically_by_display_columns() {
        // Width 4 rows: "가나" | "abcd" | "다"
        let mut d = draft("가나abcd다", "가".len());
        d.move_up(4);
        assert_eq!(d.cursor, "가".len());
        d.move_down(4);
        assert_eq!(d.cursor, "가나ab".len());
        d.move_down(4);
        assert_eq!(d.cursor, "가나abcd다".len());
        d.move_down(4);
        assert_eq!(d.cursor, "가나abcd다".len());
        d.move_up(4);
        assert_eq!(d.cursor, "가나ab".len());
        // Column 3 falls inside a wide char, so the cursor lands before it.
        d.cursor = "가나abc".len();
        d.move_up(4);
        assert_eq!(d.cursor, "가".len());
    }

    #[test]
    fn draft_pastes_line_breaks_as_single_spaces_at_cursor() {
        let mut d = draft("[]", 1);
        d.insert_pasted("하나\r\n둘\n셋\r넷");
        assert_eq!(d.text, "[하나 둘 셋 넷]");
        assert_eq!(d.cursor, d.text.len() - 1);
    }

    #[test]
    fn draft_enter_space_never_leads_or_doubles() {
        let mut d = DraftBuffer::default();
        d.insert_enter_space();
        assert_eq!(d.text, "");
        d.insert_pasted("a");
        d.insert_enter_space();
        d.insert_enter_space();
        assert_eq!(d.text, "a ");
    }

    #[test]
    fn dictation_appends_at_end_without_splitting_the_word_being_edited() {
        let mut d = draft("첫 문장", "첫 문장".len());
        let mut started = false;
        d.append_dictated("  ", &mut started);
        assert!(!started);
        assert_eq!(d.text, "첫 문장");
        d.append_dictated(" hel", &mut started);
        d.append_dictated("lo", &mut started);
        assert_eq!(d.text, "첫 문장 hello");
        assert_eq!(d.cursor, d.text.len());

        d.cursor = "첫".len();
        d.append_dictated(" world", &mut started);
        assert_eq!(d.text, "첫 문장 hello world");
        assert_eq!(d.cursor, "첫".len());

        let mut next = false;
        d.text.push(' ');
        d.append_dictated("next", &mut next);
        assert_eq!(d.text, "첫 문장 hello world next");
    }

    // B3: own window and external target

    #[test]
    fn delayed_first_send_key_over_external_window_neither_locks_nor_sends() {
        let mut r = rig();
        r.target(A);
        r.target(EDITOR);
        assert_eq!(r.candidates(), [EDITOR, A]);
        r.ed.draft = draft("hello", 5);

        r.world.foreground.set(Some(A));
        r.press(KeyCode::F(2), NONE);
        r.release(KeyCode::F(2), NONE);
        assert_eq!(r.own_window(), None);
        assert_eq!(r.candidates(), [EDITOR, A]);
        assert_eq!(r.ed.draft.text, "hello");
        assert!(r.ed.status.contains("again to send"));

        r.world.foreground.set(Some(EDITOR));
        r.press(KeyCode::F(2), NONE);
        r.release(KeyCode::F(2), NONE);
        assert_eq!(r.own_window(), None);
        r.press(KeyCode::F(2), NONE);
        r.release(KeyCode::F(2), NONE);
        assert_eq!(r.own_window(), Some(EDITOR));
        assert_eq!(r.candidates(), [A]);
        assert!(r.sent().is_empty(), "the confirming key must not send");

        r.press(KeyCode::F(2), NONE);
        r.release(KeyCode::F(2), NONE);
        r.wait_for_send();
        assert_eq!(r.sent(), [("hello".to_string(), A)]);
        assert_eq!(r.ed.draft.text, "");
        assert_eq!(r.ed.status, "Sent 5 chars to window 1");
    }

    #[test]
    fn own_window_needs_two_consecutive_non_null_ticks_and_is_never_overwritten() {
        let mut t = TargetTracker::default();
        let (editor, a) = (NonZeroIsize::new(EDITOR), NonZeroIsize::new(A));
        t.observe_key_press(editor, 7);
        t.observe_key_press(editor, 7);
        assert_eq!(t.self_top_hwnd, None, "same tick is one observation");
        // A NULL foreground between observations breaks consecutive confirmation.
        t.observe_key_press(None, 8);
        t.observe_key_press(editor, 9);
        assert_eq!(t.self_top_hwnd, None, "None must reset pending observation");
        t.observe_key_press(editor, 10);
        assert_eq!(t.self_top_hwnd, editor);
        t.observe_key_press(a, 11);
        t.observe_key_press(a, 12);
        assert_eq!(t.self_top_hwnd, editor);
    }

    #[test]
    fn capture_failure_clears_previous_external_target_while_self_capture_preserves_it() {
        let mut r = rig();
        r.type_text("first ");
        r.record_from(A);
        r.world.say(0, "in-a");
        r.ed.on_hotkey(HoldEvent::Release);
        r.world.finish(0);
        r.ed.drain_utterances();
        assert_eq!(r.candidates(), [A]);

        // Capturing the editor itself preserves external target A.
        r.record_from(EDITOR);
        r.world.say(1, "more");
        r.ed.on_hotkey(HoldEvent::Release);
        r.world.finish(1);
        r.ed.drain_utterances();
        assert_eq!(r.candidates(), [A]);

        // Capture failure in another context keeps recording & draft but clears target A.
        r.world.foreground.set(None);
        r.ed.on_hotkey(HoldEvent::Press);
        assert!(r.ed.active.is_some());
        assert!(r.candidates().is_empty());
        r.world.say(2, "in-b");
        r.ed.on_hotkey(HoldEvent::Release);
        r.world.finish(2);
        r.ed.drain_utterances();
        assert_eq!(r.ed.draft.text, "first in-a more in-b");

        r.world.foreground.set(Some(EDITOR));
        r.press(KeyCode::F(2), NONE);
        r.release(KeyCode::F(2), NONE);
        assert!(r.ed.status.starts_with("No target window"));
        assert!(r.sent().is_empty());
        assert_eq!(r.ed.draft.text, "first in-a more in-b");
    }

    #[test]
    fn candidates_keep_two_windows_until_confirmed_then_only_the_latest_external() {
        let mut r = rig();
        for window in [A, B, A, EDITOR] {
            r.target(window);
        }
        assert_eq!(r.candidates(), [EDITOR, A]);
        r.type_text("hi");
        assert_eq!(r.own_window(), Some(EDITOR));
        assert_eq!(r.candidates(), [A]);
        r.target(EDITOR);
        assert_eq!(r.candidates(), [A]);
        r.target(B);
        assert_eq!(r.candidates(), [B]);
    }

    #[test]
    fn send_refuses_without_external_target_or_when_editor_is_not_in_front() {
        let mut r = rig();
        r.target(EDITOR);
        r.type_text("hi");
        r.press(KeyCode::F(2), NONE);
        r.release(KeyCode::F(2), NONE);
        assert!(r.ed.status.starts_with("No target window"));

        r.target(A);
        r.world.foreground.set(Some(B));
        r.press(KeyCode::Char('s'), CTRL);
        r.release(KeyCode::Char('s'), NONE);
        assert!(r.ed.status.starts_with("Editor window is not focused"));
        assert_eq!(r.own_window(), Some(EDITOR));

        r.ed.targets.target_candidates = vec![(identity(EDITOR), "self".to_string())];
        r.world.foreground.set(Some(EDITOR));
        r.press(KeyCode::F(2), NONE);
        r.release(KeyCode::F(2), NONE);
        assert!(r.ed.status.starts_with("No target window"));
        assert!(r.sent().is_empty());
        assert_eq!(r.ed.draft.text, "hi");
    }

    // B4: utterance order and lossless drain

    #[test]
    fn overlapping_utterances_reach_the_draft_in_recording_order() {
        let mut r = rig();
        r.record_from(A);
        r.world.say(0, "A1");
        r.ed.drain_utterances();
        assert_eq!(r.ed.draft.text, "A1");
        r.ed.on_hotkey(HoldEvent::Press);
        r.record_from(A);
        r.world.say(1, "B1");
        r.ed.drain_utterances();
        assert_eq!(r.ed.draft.text, "A1");
        r.world.say(0, " A2");
        r.ed.drain_utterances();
        assert_eq!(r.ed.draft.text, "A1 A2");
        r.world.finish(0);
        r.ed.drain_utterances();
        r.world.say(1, " B2");
        r.ed.drain_utterances();
        assert_eq!(r.ed.draft.text, "A1 A2 B1 B2");
    }

    #[test]
    fn pending_utterance_keeps_updates_published_right_before_worker_exit() {
        let mut r = rig();
        r.record_from(A);
        r.world.say(0, "one");
        r.ed.on_hotkey(HoldEvent::Release);
        *r.world.control(0).last.borrow_mut() = vec![" two", " three"];
        r.world.finish(0);
        r.ed.drain_utterances();
        assert_eq!(r.ed.draft.text, "one two three");
        assert!(r.ed.finalizing.is_empty());
    }

    #[test]
    fn finalization_error_keeps_the_draft() {
        let mut r = rig();
        r.record_from(A);
        r.world.say(0, "kept");
        r.ed.on_hotkey(HoldEvent::Release);
        *r.world.control(0).error.borrow_mut() = Some("mic lost");
        r.world.finish(0);
        r.ed.drain_utterances();
        assert_eq!(r.ed.draft.text, "kept");
        assert_eq!(r.ed.status, "[error] mic lost");
    }

    #[test]
    fn aborted_utterance_waits_for_its_worker_and_blocks_later_speech() {
        let mut r = rig();
        r.record_from(A);
        r.world.say(0, "A1");
        r.world.control(0).failed.set(true);
        r.ed.check_health();
        assert!(r.ed.active.is_none());
        r.record_from(A);
        r.world.say(1, "B1");
        r.ed.drain_utterances();
        assert_eq!(r.ed.finalizing.len(), 1, "kept while the channel is empty");

        r.world.say(0, " late");
        r.world.finish(0);
        r.world.control(0).late_worker.take();
        r.ed.drain_utterances();
        assert_eq!(r.ed.draft.text, "A1 late B1");
        assert!(r.ed.finalizing.is_empty());
        assert_eq!(r.ed.status, "[error] Dictation stream ended unexpectedly");
    }

    #[test]
    fn cancelled_recording_keeps_the_draft() {
        let mut r = rig();
        r.record_from(A);
        r.world.say(0, "text");
        r.ed.on_hotkey(HoldEvent::Cancel);
        r.world.finish(0);
        r.world.control(0).late_worker.take();
        r.ed.drain_utterances();
        assert_eq!(r.ed.draft.text, "text");
        assert_eq!(r.ed.status, "Recording cancelled");
    }

    // B5: send keys, paste, async send

    #[test]
    fn send_key_held_since_recording_does_not_send_until_released() {
        let keys = [
            (KeyCode::F(2), NONE, KeyCode::F(2)),
            (KeyCode::Char('s'), CTRL, KeyCode::Char('s')),
            (KeyCode::Char('ㄴ'), CTRL, KeyCode::Char('ㄴ')),
        ];
        for (code, mods, released) in keys {
            let mut r = rig();
            r.type_text("x ");
            r.record_from(A);
            r.world.say(0, "speech");
            r.press(code, mods);
            assert!(r.ed.active.is_none());
            assert_eq!(r.ed.status, FINALIZING_HINT);
            r.press(code, mods);
            r.world.finish(0);
            r.ed.drain_utterances();
            for _ in 0..5 {
                r.press(code, mods);
            }
            assert!(r.ed.sending.is_none() && r.sent().is_empty());

            r.release(KeyCode::Char('q'), NONE);
            let _ = r.ed.on_event(Event::FocusLost, 0);
            let _ = r.ed.on_event(Event::FocusGained, 0);
            r.press(KeyCode::Char('!'), NONE);
            r.press(code, mods);
            assert!(
                r.ed.sending.is_none(),
                "focus change, other key press, or another key release must not clear latch"
            );

            // Ctrl was lifted first, so the letter is released without it.
            r.release(released, NONE);
            r.press(code, mods);
            r.release(released, NONE);
            r.wait_for_send();
            assert_eq!(r.sent(), [("x speech!".to_string(), A)]);
        }

        // Partial send failure while key is still held must not auto-retry until Release.
        let mut r = rig();
        *r.send_result.lock().unwrap() = Err(InjectDeliveryError::Failed {
            reason: "partial".to_string(),
            partial: true,
        });
        r.target(A);
        r.type_text("keep");
        r.press(KeyCode::F(2), NONE);
        r.wait_for_send();
        assert_eq!(r.sent().len(), 1);
        assert_eq!(r.ed.draft.text, "keep");
        // Repeated Press while still held must be ignored even after worker finished.
        for _ in 0..3 {
            r.press(KeyCode::F(2), NONE);
        }
        assert!(r.ed.sending.is_none());
        assert_eq!(r.sent().len(), 1);
        // After Release, a fresh Press can retry.
        *r.send_result.lock().unwrap() = Ok(());
        r.release(KeyCode::F(2), NONE);
        r.press(KeyCode::F(2), NONE);
        r.release(KeyCode::F(2), NONE);
        r.wait_for_send();
        assert_eq!(r.sent().len(), 2);
        assert_eq!(r.ed.draft.text, "");

        // Overlapping F2 + Ctrl+S hold while finalizing must keep Ctrl+S latched after F2 release.
        let mut r = rig();
        r.type_text("overlap ");
        r.record_from(A);
        r.world.say(0, "ok");
        r.press(KeyCode::F(2), NONE);
        r.press(KeyCode::Char('s'), CTRL);
        r.release(KeyCode::F(2), NONE);
        r.world.finish(0);
        r.ed.drain_utterances();
        for _ in 0..3 {
            r.press(KeyCode::Char('s'), CTRL);
        }
        assert!(r.ed.sending.is_none() && r.sent().is_empty());
        r.release(KeyCode::Char('s'), NONE);
        r.press(KeyCode::Char('s'), CTRL);
        r.release(KeyCode::Char('s'), NONE);
        r.wait_for_send();
        assert_eq!(r.sent(), [("overlap ok".to_string(), A)]);

        // Re-holding a send key while `sending.is_some()` must stay latched across partial failure.
        let mut r = rig();
        r.send_blocks.store(true, Ordering::Release);
        *r.send_result.lock().unwrap() = Err(InjectDeliveryError::Failed {
            reason: "partial".to_string(),
            partial: true,
        });
        r.target(A);
        r.type_text("mid");
        r.press(KeyCode::F(2), NONE);
        r.release(KeyCode::F(2), NONE);
        assert!(r.ed.sending.is_some());
        r.press(KeyCode::F(2), NONE);
        r.send_blocks.store(false, Ordering::Release);
        r.wait_for_send();
        assert_eq!(r.sent().len(), 1);
        for _ in 0..3 {
            r.press(KeyCode::F(2), NONE);
        }
        assert!(r.ed.sending.is_none());
        assert_eq!(r.sent().len(), 1);
        r.release(KeyCode::F(2), NONE);
        *r.send_result.lock().unwrap() = Ok(());
        r.press(KeyCode::F(2), NONE);
        r.release(KeyCode::F(2), NONE);
        r.wait_for_send();
        assert_eq!(r.sent().len(), 2);
        assert_eq!(r.ed.draft.text, "");
    }

    #[test]
    fn enter_stops_recording_and_never_sends() {
        let mut r = rig();
        r.target(A);
        r.press(KeyCode::Enter, NONE);
        assert_eq!(r.ed.status, EMPTY_DRAFT);
        r.type_text("hi");
        r.press(KeyCode::Enter, NONE);
        r.press(KeyCode::Enter, NONE);
        assert_eq!(r.ed.draft.text, "hi ");
        assert_eq!(r.ed.status, "Press F2 or Ctrl+S to send to target");

        r.record_from(A);
        r.press(KeyCode::Enter, NONE);
        assert!(r.ed.active.is_none());
        // A held Enter must not put a space inside a word that is still arriving.
        r.world.say(1, "wo");
        r.ed.drain_utterances();
        r.press(KeyCode::Enter, NONE);
        r.world.say(1, "rd");
        r.ed.drain_utterances();
        assert_eq!(r.ed.draft.text, "hi word");
        assert!(r.ed.sending.is_none() && r.sent().is_empty());
    }

    #[test]
    fn every_paste_path_joins_lines_and_never_sends() {
        let mut r = rig();
        r.target(A);
        r.type_text("> ");
        assert_eq!(r.own_window(), Some(EDITOR));

        *r.world.clipboard.borrow_mut() = Some("a\r\nb\n".to_string());
        r.press(KeyCode::Char('v'), CTRL);
        assert_eq!(r.ed.draft.text, "> a b ");
        let _ = r.ed.on_event(Event::Paste("c\nd ".to_string()), 0);
        assert_eq!(r.ed.draft.text, "> a b c d ");

        r.press(KeyCode::Esc, NONE);
        r.type_text("[200~e");
        r.press(KeyCode::Enter, NONE);
        r.press(KeyCode::Tab, NONE);
        r.press(KeyCode::F(2), NONE);
        r.press(KeyCode::Char('s'), CTRL);
        r.type_text("f[2");
        r.press(KeyCode::Esc, NONE);
        r.type_text("[201~");
        assert_eq!(r.ed.draft.text, "> a b c d e  f[2");
        assert!(!r.ed.paste.in_paste);

        *r.world.clipboard.borrow_mut() = None;
        r.press(KeyCode::Char('ㅍ'), CTRL);
        assert_eq!(r.ed.status, "Clipboard has no text");
        assert!(r.ed.sending.is_none() && r.sent().is_empty());
    }

    #[test]
    fn bracketed_paste_during_recording_does_not_stop_it() {
        let mut r = rig();
        r.record_from(A);
        r.press(KeyCode::Esc, NONE);
        r.type_text("[200~a");
        r.press(KeyCode::Enter, NONE);
        assert!(r.ed.active.is_some());
        assert_eq!(r.ed.draft.text, "a ");
    }

    #[test]
    fn incomplete_paste_marker_is_typed_as_text() {
        let mut r = rig();
        r.press(KeyCode::Esc, NONE);
        r.type_text("[2x");
        assert_eq!(r.ed.draft.text, "[2x");
        r.press(KeyCode::Char('@'), CTRL | KeyModifiers::ALT);
        r.press(KeyCode::Char('z'), KeyModifiers::ALT);
        assert_eq!(r.ed.draft.text, "[2x@");
    }

    #[test]
    fn sending_blocks_edits_and_duplicates_and_quits_fast_on_ctrl_c() {
        let mut r = rig();
        r.send_blocks.store(true, Ordering::Release);
        r.target(A);
        r.type_text("hi");
        r.press(KeyCode::F(2), NONE);
        assert_eq!(r.ed.state_label(), "sending");
        r.press(KeyCode::F(2), NONE);
        r.press(KeyCode::Char('s'), CTRL);
        r.type_text("more");
        let _ = r.ed.on_event(Event::Paste("more".to_string()), 0);
        r.record_from(B);
        assert!(r.ed.active.is_none());
        assert_eq!(r.ed.draft.text, "hi");

        let started = Instant::now();
        assert!(r.press(KeyCode::Char('ㅊ'), CTRL));
        let sent = Arc::clone(&r.sent);
        r.ed.shutdown();
        assert!(started.elapsed() < Duration::from_millis(500));
        assert_eq!(sent.lock().unwrap().len(), 1);
    }

    #[test]
    fn failed_send_keeps_the_draft_and_reports_partial_text() {
        for (partial, note) in [
            (false, "[error] denied (draft kept; Ctrl+Y to copy)"),
            (
                true,
                "[error] denied (partial text may have been typed; draft kept, Ctrl+Y to copy)",
            ),
        ] {
            let mut r = rig();
            *r.send_result.lock().unwrap() = Err(InjectDeliveryError::Failed {
                reason: "denied".to_string(),
                partial,
            });
            r.target(A);
            r.type_text("hi");
            r.press(KeyCode::F(2), NONE);
            r.wait_for_send();
            assert_eq!(r.ed.draft.text, "hi");
            assert_eq!(r.ed.status, note);
        }
    }

    // B6: clipboard copy

    #[test]
    fn copy_reports_failure_and_keeps_the_draft() {
        let mut r = rig();
        r.press(KeyCode::Char('y'), CTRL);
        assert_eq!(r.ed.status, EMPTY_DRAFT);
        r.type_text(" 한글 ");
        r.world.copy_fails.set(true);
        r.press(KeyCode::Char('y'), CTRL);
        assert_eq!(
            r.ed.status,
            "[error] Could not copy to clipboard (draft kept; retry Ctrl+Y)"
        );
        r.world.copy_fails.set(false);
        r.press(KeyCode::Char('ㅛ'), CTRL);
        assert_eq!(r.ed.status, "Copied 2 chars to clipboard");
        assert_eq!(r.ed.draft.text, " 한글 ");
        assert_eq!(*r.world.copied.borrow(), ["한글", "한글"]);
    }

    // Screen

    fn screen(ed: &mut TestEditor, width: u16, height: u16) -> (Vec<String>, (u16, u16)) {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| ed.render(frame)).unwrap();
        let cursor = terminal.get_cursor_position().unwrap();
        let buffer = terminal.backend().buffer();
        let rows = (0..height)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect();
        (rows, (cursor.x, cursor.y))
    }

    #[test]
    fn screen_shows_draft_interim_cursor_and_help() {
        let mut r = rig();
        r.record_from(A);
        r.world.say(0, "hello");
        let interim = DictationUpdate {
            final_delta: String::new(),
            interim: " wor".to_string(),
            interim_is_source_fallback: false,
            is_final_packet: false,
        };
        r.world.speeches.borrow()[0].0.send(interim).unwrap();
        r.ed.drain_utterances();
        let (rows, cursor) = screen(&mut r.ed, 80, 8);
        assert_eq!(
            rows[0].trim_end(),
            "rtt dictate --edit | listening | Hotkey: rctrl | Target: window 1"
        );
        assert_eq!(rows[1].trim_end(), "hello wor");
        assert_eq!(cursor, (5, 1));
        assert_eq!(rows[6].trim_end(), "Listening");
        assert_eq!(rows[7].trim_end(), HELP_NARROW);
        assert_eq!(screen(&mut r.ed, 130, 8).0[7].trim_end(), HELP);
    }

    #[test]
    fn small_screen_scrolls_to_the_cursor() {
        let mut r = rig();
        r.ed.draft = draft("aaaabbbbccccdddd", 16);
        let (rows, cursor) = screen(&mut r.ed, 4, 5);
        assert_eq!(rows[1..3], ["dddd".to_string(), "    ".to_string()]);
        assert_eq!(cursor, (0, 2));
        r.ed.draft.move_home();
        let (rows, cursor) = screen(&mut r.ed, 4, 5);
        assert_eq!(rows[1..3], ["aaaa".to_string(), "bbbb".to_string()]);
        assert_eq!(cursor, (0, 1));
        for (width, height) in [(1, 1), (1, 3), (2, 2)] {
            screen(&mut r.ed, width, height);
        }
    }

    // Usage cost

    struct FakeCost {
        day: RefCell<&'static str>,
        cost: Cell<TodayCost>,
        /// What reading a new day yields; `None` if the read fails.
        on_seed: Cell<Option<TodayCost>>,
        seeded: RefCell<Vec<String>>,
        error: RefCell<Option<String>>,
    }

    impl FakeCost {
        fn new(cost: TodayCost) -> Rc<Self> {
            Rc::new(Self {
                day: RefCell::new("2026-12-24"),
                cost: Cell::new(cost),
                on_seed: Cell::new(None),
                seeded: RefCell::default(),
                error: RefCell::default(),
            })
        }

        fn hooks(self: &Rc<Self>) -> EditCostHooks {
            let (c1, c2, c3, c4) = (
                Rc::clone(self),
                Rc::clone(self),
                Rc::clone(self),
                Rc::clone(self),
            );
            EditCostHooks {
                current_day: Box::new(move || c1.day.borrow().to_string()),
                seed_day_if_missing: Box::new(move |day| {
                    c2.seeded.borrow_mut().push(day.to_string());
                    c2.cost
                        .set(c2.on_seed.get().unwrap_or(TodayCost::Unchanged));
                }),
                today_cost: Box::new(move |_| c3.cost.get()),
                take_unreported_error: Box::new(move || c4.error.borrow_mut().take()),
            }
        }
    }

    fn header(ed: &mut TestEditor, width: u16) -> String {
        screen(ed, width, 8).0[0].trim_end().to_string()
    }

    #[test]
    fn header_shows_today_from_the_start_and_keeps_the_target_at_80_columns() {
        let cost = FakeCost::new(TodayCost::Amount(0.0142));
        let mut r = rig_with_cost(Some(cost.hooks()));
        r.target(A);
        assert_eq!(
            header(&mut r.ed, 130),
            "rtt dictate --edit | idle | Hotkey: rctrl | Today $0.0142 | Target: window 1"
        );
        // The full prefix is 68 columns, so it needs 84 to leave 16 for the target.
        assert!(header(&mut r.ed, 84).starts_with("rtt dictate --edit"));
        for width in [80, 83] {
            assert_eq!(
                header(&mut r.ed, width),
                "dictate --edit | idle | rctrl | $0.0142 | window 1"
            );
        }
        r.ed.hotkey = "ctrl+shift+f9".to_string();
        assert_eq!(
            header(&mut r.ed, 80),
            "dictate --edit | idle | ctrl+shift+f9 | $0.0142 | window 1"
        );
    }

    #[test]
    fn header_hides_a_failed_amount_and_keeps_it_while_unchanged() {
        const WITHOUT_COST: &str =
            "rtt dictate --edit | idle | Hotkey: rctrl | Target: clipboard (Ctrl+Y)";
        let cost = FakeCost::new(TodayCost::Failed);
        let mut r = rig_with_cost(Some(cost.hooks()));
        assert_eq!(header(&mut r.ed, 130), WITHOUT_COST);

        cost.cost.set(TodayCost::Amount(0.5));
        r.ed.sync_cost_display();
        assert!(header(&mut r.ed, 130).contains("| Today $0.5000 |"));
        cost.cost.set(TodayCost::Unchanged);
        r.ed.sync_cost_display();
        assert!(header(&mut r.ed, 130).contains("| Today $0.5000 |"));
        cost.cost.set(TodayCost::Failed);
        r.ed.sync_cost_display();
        assert_eq!(header(&mut r.ed, 130), WITHOUT_COST);
        assert!(cost.seeded.borrow().is_empty());
    }

    #[test]
    fn midnight_reads_the_new_day_once_and_never_shows_the_old_amount() {
        let cost = FakeCost::new(TodayCost::Amount(0.5));
        let mut r = rig_with_cost(Some(cost.hooks()));
        *cost.day.borrow_mut() = "2026-12-25";
        cost.on_seed.set(Some(TodayCost::Amount(0.0)));
        r.ed.sync_cost_display();
        r.ed.sync_cost_display();
        assert_eq!(*cost.seeded.borrow(), ["2026-12-25"]);
        assert!(header(&mut r.ed, 130).contains("| Today $0.0000 |"));

        // The new day cannot be read: no amount rather than yesterday's.
        *cost.day.borrow_mut() = "2026-12-26";
        cost.on_seed.set(None);
        r.ed.sync_cost_display();
        assert!(!header(&mut r.ed, 130).contains("Today"));
    }

    #[test]
    fn save_error_joins_the_status_but_waits_behind_an_error() {
        let cost = FakeCost::new(TodayCost::Failed);
        let mut r = rig_with_cost(Some(cost.hooks()));
        *cost.error.borrow_mut() = Some("disk full".to_string());
        r.ed.status = "[error] mic lost".to_string();
        r.ed.check_health();
        r.ed.drain_utterances();
        r.ed.sync_cost_display();
        assert_eq!(r.ed.status, "[error] mic lost");
        assert!(cost.error.borrow().is_some());

        r.ed.status = "Listening".to_string();
        r.ed.sync_cost_display();
        r.ed.sync_cost_display();
        assert_eq!(r.ed.status, "Listening (usage save failed: disk full)");
    }

    #[test]
    fn header_adds_an_utterance_at_once_while_the_usage_lock_is_taken() {
        let name = format!("rtt_tui_edit_cost_{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let today = current_local_date();
        let usage_json = format!("{{\"{today}\": 0.01}}");
        std::fs::write(dir.join("usage.json"), usage_json).unwrap();
        let recorder = DictateCostRecorder::new(dir.clone());
        let mut r = rig_with_cost(Some(EditCostHooks::new(&recorder)));
        assert!(header(&mut r.ed, 130).contains("| Today $0.0100 |"));

        let lock = std::fs::File::create(dir.join("usage.json.lock")).unwrap();
        lock.lock().unwrap();
        recorder.enqueue_for_test(today, 1_000);
        r.ed.sync_cost_display();
        assert!(header(&mut r.ed, 130).contains("| Today $0.0110 |"));
        drop(lock);

        // Still right once the saved cost has left the unsaved ledger.
        let saved = recorder.finish_by(Instant::now() + Duration::from_secs(5));
        assert_eq!(saved, None);
        r.ed.sync_cost_display();
        assert!(header(&mut r.ed, 130).contains("| Today $0.0110 |"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_error_remains_visible_at_80_columns_over_a_full_width_status() {
        let cost = FakeCost::new(TodayCost::Failed);
        let mut r = rig_with_cost(Some(cost.hooks()));
        *cost.error.borrow_mut() = Some("disk full".to_string());
        r.ed.status =
            "Editor window is not focused (draft kept; focus it and retry, or Ctrl+Y to copy)"
                .to_string();
        r.ed.sync_cost_display();
        let mut terminal = Terminal::new(TestBackend::new(80, 8)).unwrap();
        terminal.draw(|frame| r.ed.render(frame)).unwrap();
        let buf = terminal.backend().buffer();
        let row: String = (0..80).map(|x| buf[(x, 6)].symbol()).collect();
        assert!(
            row.contains("usage save failed: disk full"),
            "status row clipped save warning: {row:?}"
        );
    }
}
