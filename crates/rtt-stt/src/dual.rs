use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, Phase, SentenceId, SentenceUpdate, SourceStatus,
    StopToken,
};
use rtt_session_core::MicCaptionMode;
use std::collections::{BTreeMap, HashMap};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    mpsc::{self, Receiver, Sender},
    Arc,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Creates the microphone source for `Solo` or `Room` captions.
pub type MicSourceFactory = Box<dyn Fn(MicCaptionMode) -> Box<dyn CaptionSource> + Send>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum StreamKind {
    System,
    Mic,
}

type StreamMsg = (StreamKind, u64, CaptionEvent);

/// Merges the system stream with a microphone stream that follows the caption mode.
pub struct DualCaptionSource {
    system: Box<dyn CaptionSource>,
    mic_mode: Arc<AtomicU8>,
    make_mic: MicSourceFactory,
}

impl DualCaptionSource {
    /// Creates a source whose `mic_mode` holds a [`MicCaptionMode`] value.
    pub fn new(
        system: Box<dyn CaptionSource>,
        mic_mode: Arc<AtomicU8>,
        make_mic: MicSourceFactory,
    ) -> Self {
        Self {
            system,
            mic_mode,
            make_mic,
        }
    }
}

impl CaptionSource for DualCaptionSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        let (tx, rx) = mpsc::channel();
        let system = Worker::spawn(self.system, StreamKind::System, 0, &tx, stop.clone());
        let mut merger = Merger {
            sink,
            next: SentenceId(1),
            ids: HashMap::new(),
            open_mic: BTreeMap::new(),
        };
        let mut mode = MicCaptionMode::Off;
        let mut stream_gen = 0;
        let mut mic = None;
        while !stop.is_stopped() {
            let wanted = MicCaptionMode::from_u8(self.mic_mode.load(Ordering::Acquire));
            if wanted != mode {
                merger.end_mic(mic.take(), &rx);
                if wanted != MicCaptionMode::Off {
                    stream_gen += 1;
                    let source = (self.make_mic)(wanted);
                    let stop = StopToken::new();
                    mic = Some(Worker::spawn(
                        source,
                        StreamKind::Mic,
                        stream_gen,
                        &tx,
                        stop,
                    ));
                }
                mode = wanted;
            }
            if let Ok(msg) = rx.recv_timeout(Duration::from_millis(20)) {
                merger.forward(msg);
            }
        }
        system.stop_and_join();
        merger.end_mic(mic, &rx);
    }
}

struct Worker {
    stop: StopToken,
    thread: JoinHandle<()>,
}

impl Worker {
    fn spawn(
        source: Box<dyn CaptionSource>,
        kind: StreamKind,
        stream_gen: u64,
        tx: &Sender<StreamMsg>,
        stop: StopToken,
    ) -> Self {
        let tx = tx.clone();
        let sink: CaptionSink = Box::new(move |event| {
            let _ = tx.send((kind, stream_gen, event));
        });
        let token = stop.clone();
        let thread = thread::spawn(move || source.run(sink, token));
        Self { stop, thread }
    }

    fn stop_and_join(self) {
        self.stop.stop();
        let _ = self.thread.join();
    }
}

struct Merger {
    sink: CaptionSink,
    next: SentenceId,
    ids: HashMap<(StreamKind, u64, SentenceId), SentenceId>,
    open_mic: BTreeMap<SentenceId, SentenceUpdate>,
}

impl Merger {
    fn forward(&mut self, (kind, stream_gen, event): StreamMsg) {
        let event = match event {
            CaptionEvent::Sentence(mut update) => {
                let next = &mut self.next;
                update.id = *self
                    .ids
                    .entry((kind, stream_gen, update.id))
                    .or_insert_with(|| {
                        let id = *next;
                        *next = id.next();
                        id
                    });
                if kind == StreamKind::Mic {
                    match update.phase {
                        Phase::Open => self.open_mic.insert(update.id, update.clone()),
                        Phase::Closed => self.open_mic.remove(&update.id),
                    };
                }
                CaptionEvent::Sentence(update)
            }
            // The system stream owns the overall status; the mic only reports what the user must fix.
            CaptionEvent::Status(status)
                if kind == StreamKind::Mic
                    && !matches!(status, SourceStatus::Unavailable { .. }) =>
            {
                return
            }
            event => event,
        };
        (self.sink)(event);
    }

    /// Stops the microphone stream, delivers what it already sent and closes its open sentences.
    fn end_mic(&mut self, mic: Option<Worker>, rx: &Receiver<StreamMsg>) {
        if let Some(mic) = mic {
            mic.stop_and_join();
        }
        rx.try_iter().for_each(|msg| self.forward(msg));
        for (_, mut update) in std::mem::take(&mut self.open_mic) {
            if !update.text.trim().is_empty() {
                update.phase = Phase::Closed;
                (self.sink)(CaptionEvent::Sentence(update));
            }
        }
        self.ids.retain(|(kind, ..), _| *kind == StreamKind::System);
    }
}
