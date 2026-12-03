pub mod audio;
pub mod eval;
pub mod ws;

/// One manifest turn's speech interval in the stitched stream.
pub struct TurnSpan {
    pub id: String,
    pub lang: String,
    pub reference: Option<String>,
    pub start_ms: u64,
    pub end_ms: u64,
}

/// Mono PCM with inter-turn pauses and a final silence for endpointing.
pub struct PreparedStream {
    pub name: String,
    pub sample_rate_hz: u32,
    pub pcm: Vec<i16>,
    pub terms: Vec<String>,
    pub turns: Vec<TurnSpan>,
}

/// A transcript update timestamped from the start of streaming.
pub enum SttEvent {
    Partial {
        text: String,
        at_ms: u64,
    },
    Final {
        text: String,
        at_ms: u64,
        detected_lang: Option<String>,
    },
}
