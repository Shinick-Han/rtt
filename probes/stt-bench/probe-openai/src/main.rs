use base64::{Engine, engine::general_purpose::STANDARD};
use harness::{
    SttEvent,
    audio::load_stream,
    eval::print_report,
    ws::{WssSocket, connect_wss, is_would_block},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    path::Path,
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};
use tungstenite::Message;

const URL: &str = "wss://api.openai.com/v1/realtime?intent=transcription";
const USAGE: &str = "Usage: probe-openai --manifest <path.json> [--model <model>] [--vad server|semantic] [--no-terms]";

fn build_session_update(model: &str, vad: &str, terms: &[String], use_terms: bool) -> Value {
    let mut transcription = json!({"model": model});
    if use_terms && !terms.is_empty() {
        transcription["prompt"] = json!(format!("Domain terms: {}", terms.join(", ")));
    }
    json!({"type": "session.update", "session": {"type": "transcription", "audio": {"input": {
        "format": {"type": "audio/pcm", "rate": 24000},
        "transcription": transcription,
        "turn_detection": {"type": vad}
    }}}})
}

fn encode_audio_append(samples: &[i16]) -> Value {
    let bytes: Vec<_> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    json!({"type": "input_audio_buffer.append", "audio": STANDARD.encode(bytes)})
}

fn handle_server_message(
    text: &str,
    at_ms: u64,
    partials: &mut HashMap<String, String>,
    events: &mut Vec<SttEvent>,
) -> Result<(), String> {
    let msg: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let field = |name: &str| {
        msg[name]
            .as_str()
            .ok_or_else(|| format!("Missing server event field: {name}"))
    };
    match field("type")? {
        "conversation.item.input_audio_transcription.delta" => {
            let delta = field("delta")?;
            let partial = partials.entry(field("item_id")?.to_owned()).or_default();
            partial.push_str(delta);
            events.push(SttEvent::Partial {
                text: partial.clone(),
                at_ms,
            });
        }
        "conversation.item.input_audio_transcription.completed" => {
            let transcript = field("transcript")?.trim();
            partials.remove(field("item_id")?);
            if !transcript.is_empty() {
                events.push(SttEvent::Final {
                    text: transcript.to_owned(),
                    at_ms,
                    detected_lang: msg["language"].as_str().map(str::to_owned),
                });
            }
        }
        "error" | "conversation.item.input_audio_transcription.failed" => {
            return Err(msg["error"]["message"]
                .as_str()
                .unwrap_or("OpenAI transcription failed")
                .to_owned());
        }
        _ => {}
    }
    Ok(())
}

// Tungstenite retains the frame on WouldBlock. Retry the flush, never the message.
fn send_json(ws: &mut WssSocket, msg: Value) -> Result<(), String> {
    match ws.send(Message::text(msg.to_string())) {
        Err(e) if !is_would_block(&e) => Err(e.to_string()),
        _ => Ok(()),
    }
}

fn run(api_key: &str) -> Result<(), String> {
    let mut args = env::args().skip(1);
    let mut manifest = None;
    let mut model = "gpt-4o-mini-transcribe".to_owned();
    let mut vad = "server_vad";
    let mut use_terms = true;
    while let Some(flag) = args.next() {
        let mut value = || args.next().filter(|v| !v.starts_with("--")).ok_or(USAGE);
        match flag.as_str() {
            "--manifest" => manifest = Some(value()?),
            "--model" => model = value()?,
            "--vad" => {
                vad = match value()?.as_str() {
                    "server" => "server_vad",
                    "semantic" => "semantic_vad",
                    _ => return Err(USAGE.into()),
                }
            }
            "--no-terms" => use_terms = false,
            _ => return Err(USAGE.into()),
        }
    }
    let stream = load_stream(Path::new(&manifest.ok_or(USAGE)?), 24_000)?;
    let mut ws = connect_wss(URL, &[("Authorization", &format!("Bearer {api_key}"))])?;
    send_json(
        &mut ws,
        build_session_update(&model, vad, &stream.terms, use_terms),
    )?;

    let mut chunks = stream.pcm.chunks(2400);
    let start = Instant::now();
    let mut next_chunk = start;
    let mut committed = false;
    let mut last_activity = start;
    let mut partials = HashMap::new();
    let mut events = Vec::new();
    'streaming: loop {
        loop {
            match ws.read() {
                Ok(Message::Text(text)) => {
                    last_activity = Instant::now();
                    let at_ms = last_activity.duration_since(start).as_millis() as u64;
                    handle_server_message(&text, at_ms, &mut partials, &mut events)?;
                }
                Ok(Message::Close(_)) if committed => break 'streaming,
                Ok(Message::Close(_)) => return Err("WebSocket closed before audio commit".into()),
                Ok(_) => {}
                Err(e) if is_would_block(&e) => break,
                Err(e) => return Err(e.to_string()),
            }
        }
        match ws.flush() {
            Ok(()) if !committed && Instant::now() >= next_chunk => {
                if let Some(samples) = chunks.next() {
                    send_json(&mut ws, encode_audio_append(samples))?;
                    next_chunk += Duration::from_millis(100);
                }
                if chunks.len() == 0 {
                    // VAD auto-commits during the trailing 2s silence; manual commit fails on an empty buffer.
                    committed = true;
                    last_activity = Instant::now();
                }
                continue;
            }
            Ok(()) if committed && last_activity.elapsed() >= Duration::from_secs(3) => break,
            Ok(()) => {}
            Err(e) if is_would_block(&e) => last_activity = Instant::now(),
            Err(e) => return Err(e.to_string()),
        }
        thread::sleep(Duration::from_millis(5));
    }
    let _ = ws.close(None);
    print_report("openai-realtime", &model, &stream, &events);
    Ok(())
}

fn main() -> ExitCode {
    let api_key = env::var("OPENAI_API_KEY").unwrap_or_default();
    if api_key.trim().is_empty() {
        eprintln!("Missing OPENAI_API_KEY environment variable");
        return ExitCode::FAILURE;
    }
    match run(&api_key) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", error.replace(&api_key, "[redacted]"));
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
