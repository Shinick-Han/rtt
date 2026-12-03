use harness::ws::{WssSocket, connect_wss, is_would_block};
use harness::{SttEvent, audio::load_stream, eval::print_report};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use std::{collections::BTreeMap, env, path::Path, thread};
use tungstenite::Message;

const URL: &str = "wss://stt-rt.soniox.com/transcribe-websocket";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const RATE: usize = 16_000;
const USAGE: &str = "Usage: probe-soniox --manifest <path.json> [--model stt-rt-v6] [--no-terms]";

fn build_init_config(model: &str, terms: &[String], use_terms: bool) -> Value {
    let mut config = json!({
        "model": model, "audio_format": "pcm_s16le", "sample_rate": RATE, "num_channels": 1,
        "language_hints": ["ko", "en"], "enable_endpoint_detection": true,
        "enable_language_identification": true
    });
    if use_terms && !terms.is_empty() {
        config["context"] = json!({"terms": terms});
    }
    config
}

#[derive(Deserialize)]
struct Token {
    text: String,
    is_final: bool,
    language: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Response {
    tokens: Vec<Token>,
    finished: bool,
    error_code: Value,
    error_message: Option<String>,
}

#[derive(Default)]
struct TokenAssembler {
    final_buf: String,
    languages: BTreeMap<String, usize>,
    last_partial: String,
    events: Vec<SttEvent>,
}

impl TokenAssembler {
    fn finish_turn(&mut self, at_ms: u64) {
        let weights = std::mem::take(&mut self.languages);
        let text = self.final_buf.trim();
        if !text.is_empty() {
            let detected_lang = weights
                .into_iter()
                .max_by_key(|(_, n)| *n)
                .map(|(lang, _)| lang);
            self.events.push(SttEvent::Final {
                text: text.into(),
                at_ms,
                detected_lang,
            });
        }
        self.final_buf.clear();
        self.last_partial.clear();
    }

    fn receive(&mut self, frame: &str, at_ms: u64) -> Result<bool> {
        let response: Response =
            serde_json::from_str(frame).map_err(|_| "Invalid Soniox response")?;
        let code = response.error_code;
        if let Some(n) = code.as_u64() {
            return Err(format!("Soniox error {n}").into());
        }
        if (!code.is_null() && code != "") || response.error_message.is_some_and(|s| !s.is_empty())
        {
            return Err("Soniox returned a transcription error".into());
        }
        let mut interim = String::new();
        for token in response.tokens {
            if !token.is_final {
                interim.push_str(&token.text);
            } else if matches!(token.text.as_str(), "<end>" | "<fin>") {
                self.finish_turn(at_ms);
            } else {
                self.final_buf.push_str(&token.text);
                let weight = token.text.chars().filter(|c| !c.is_whitespace()).count();
                if let Some(lang) = token.language
                    && weight > 0
                {
                    *self.languages.entry(lang).or_default() += weight;
                }
            }
        }
        let combined = format!("{}{interim}", self.final_buf);
        let text = combined.trim();
        if !text.is_empty() && text != self.last_partial {
            self.last_partial = text.into();
            self.events.push(SttEvent::Partial {
                text: text.into(),
                at_ms,
            });
        }
        if response.finished {
            self.finish_turn(at_ms);
        }
        Ok(response.finished)
    }
}

// WouldBlock leaves the frame queued in tungstenite. Retry only the flush.
fn writable(result: tungstenite::Result<()>) -> Result<bool> {
    match result {
        Err(e) if is_would_block(&e) => Ok(false),
        Ok(()) => Ok(true),
        Err(e) => Err(e.into()),
    }
}

fn transcribe(mut ws: WssSocket, config: Value, pcm: &[i16]) -> Result<Vec<SttEvent>> {
    writable(ws.send(Message::text(config.to_string())))?;
    let mut assembler = TokenAssembler::default();
    let start = Instant::now();
    let at_ms = || start.elapsed().as_millis() as u64;
    let mut next_chunk = start;
    let mut chunks = pcm.chunks(RATE / 10);
    let mut eof = false;
    let mut quiet_since = None;
    'stream: loop {
        loop {
            let message = match ws.read() {
                Ok(message) => message,
                Err(e) if is_would_block(&e) => break,
                Err(e) => return Err(e.into()),
            };
            quiet_since = quiet_since.map(|_| Instant::now());
            match message {
                Message::Text(frame) if assembler.receive(&frame, at_ms())? => break 'stream,
                Message::Close(_) => break 'stream,
                _ => {}
            }
        }
        if writable(ws.flush())? {
            if eof {
                if quiet_since.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(3)
                {
                    break;
                }
            } else if Instant::now() >= next_chunk {
                let chunk = chunks.next().unwrap_or_default();
                let bytes: Vec<_> = chunk.iter().flat_map(|s| s.to_le_bytes()).collect();
                writable(ws.send(Message::binary(bytes)))?;
                eof = chunk.is_empty();
                next_chunk += Duration::from_secs_f64(chunk.len() as f64 / RATE as f64);
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    assembler.finish_turn(at_ms());
    Ok(assembler.events)
}

fn run() -> Result<()> {
    let key = env::var("SONIOX_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .ok_or("Missing SONIOX_API_KEY environment variable")?;
    let mut args = env::args().skip(1);
    let mut manifest = None;
    let mut model = String::from("stt-rt-v6");
    let mut use_terms = true;
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .filter(|s| !s.starts_with("--") && !s.is_empty())
                .ok_or(USAGE)
        };
        match arg.as_str() {
            "--manifest" => manifest = Some(value()?),
            "--model" => model = value()?,
            "--no-terms" => use_terms = false,
            _ => return Err(USAGE.into()),
        }
    }
    let stream = load_stream(Path::new(&manifest.ok_or(USAGE)?), RATE as u32)?;
    let config = build_init_config(&model, &stream.terms, use_terms);
    let ws = connect_wss(URL, &[("Authorization", &format!("Bearer {key}"))])?;
    let events = transcribe(ws, config, &stream.pcm)?;
    print_report("soniox-rt", &model, &stream, &events);
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests;
