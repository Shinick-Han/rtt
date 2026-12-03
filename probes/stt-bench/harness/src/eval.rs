use crate::{PreparedStream, SttEvent, TurnSpan};

/// Detect Korean from two or more Hangul syllables in a transcript.
pub fn has_hangul_ko(text: &str) -> bool {
    text.chars()
        .filter(|c| ('가'..='힣').contains(c))
        .nth(1)
        .is_some()
}

fn normalized(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect()
}

fn error_rate<T: Eq>(reference: Vec<T>, hypothesis: Vec<T>) -> f64 {
    let mut row: Vec<_> = (0..=hypothesis.len()).collect();
    for (i, expected) in reference.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, actual) in hypothesis.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1)
                .min(row[j] + 1)
                .min(diagonal + usize::from(expected != actual));
            diagonal = above;
        }
    }
    row[hypothesis.len()] as f64 / reference.len().max(1) as f64
}

/// Character error rate after removing punctuation, case and whitespace.
pub fn cer(reference: &str, hypothesis: &str) -> f64 {
    let chars = |s: &str| {
        normalized(s)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    };
    error_rate(chars(reference), chars(hypothesis))
}

/// Word error rate after removing punctuation and case.
pub fn wer(reference: &str, hypothesis: &str) -> f64 {
    let (r, h) = (normalized(reference), normalized(hypothesis));
    error_rate(
        r.split_whitespace().collect(),
        h.split_whitespace().collect(),
    )
}

#[derive(Default)]
struct Transcript<'a> {
    finals: Vec<&'a str>,
    lang: Option<&'a str>,
    first_ms: Option<u64>,
    final_ms: Option<i128>,
    partials: usize,
    rewrites: usize,
    previous: &'a str,
}

fn align<'a>(turns: &[TurnSpan], events: &'a [SttEvent]) -> Vec<Transcript<'a>> {
    use SttEvent::{Final, Partial};
    let mut rows: Vec<_> = turns.iter().map(|_| Transcript::default()).collect();
    let mut ordered: Vec<_> = events
        .iter()
        .map(|event| match event {
            Partial { at_ms, text } | Final { at_ms, text, .. } => (*at_ms, text, event),
        })
        .collect();
    ordered.sort_by_key(|&(at, _, _)| at);
    for (at, text, event) in ordered {
        let Some(i) = turns.partition_point(|t| t.start_ms <= at).checked_sub(1) else {
            continue;
        };
        let row = &mut rows[i];
        if !text.trim().is_empty() {
            row.first_ms.get_or_insert(at - turns[i].start_ms);
        }
        match event {
            Partial { .. } => {
                row.partials += 1;
                row.rewrites += usize::from(!text.starts_with(row.previous));
                row.previous = text;
            }
            Final { detected_lang, .. } => {
                if !text.trim().is_empty() {
                    row.finals.push(text.trim());
                }
                row.lang = detected_lang.as_deref().or(row.lang);
                row.final_ms = Some(i128::from(at) - i128::from(turns[i].end_ms));
            }
        }
    }
    rows
}

fn percent(sum: f64, count: usize) -> String {
    if count == 0 {
        return "-".into();
    }
    format!("{:.1}%", 100.0 * sum / count as f64)
}

fn quantiles<T: Ord + std::fmt::Display>(mut times: Vec<T>) -> String {
    if times.is_empty() {
        return "- / -".into();
    }
    times.sort_unstable();
    let rank = |p: usize| &times[(times.len() * p).div_ceil(100) - 1];
    format!("{} / {}", rank(50), rank(95))
}

fn cell(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\r', '\n'], " ")
}

fn display_ms(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "-".into(), |n| n.to_string())
}

fn report(backend: &str, model: &str, stream: &PreparedStream, events: &[SttEvent]) -> String {
    let rows = align(&stream.turns, events);
    let ttfp = quantiles(rows.iter().filter_map(|r| r.first_ms).collect());
    let latency = quantiles(rows.iter().filter_map(|r| r.final_ms).collect());
    let partials = rows.iter().map(|r| r.partials).sum::<usize>();
    let rewrites = rows.iter().map(|r| r.rewrites).sum::<usize>();
    let (mut ko, mut en) = (Vec::new(), Vec::new());
    let (mut hits, mut terms) = (0, 0);
    let (mut false_lang, mut false_text) = (0, 0);
    let mut table = Vec::new();
    for (turn, row) in stream.turns.iter().zip(rows) {
        let hyp = row.finals.join(" ");
        let expected = matches!(turn.lang.as_str(), "ko" | "ko-en");
        let native = row.lang == Some("ko");
        let hangul = has_hangul_ko(&hyp);
        if turn.lang == "en" {
            false_lang += usize::from(native);
            false_text += usize::from(hangul);
        }
        if let Some(reference) = &turn.reference {
            if expected {
                ko.push(cer(reference, &hyp));
            } else if turn.lang == "en" {
                en.push(wer(reference, &hyp));
            }
            let (r, h) = (reference.to_lowercase(), hyp.to_lowercase());
            for term in stream
                .terms
                .iter()
                .map(|s| s.to_lowercase())
                .filter(|s| !s.is_empty() && r.contains(s))
            {
                terms += 1;
                hits += usize::from(h.contains(&term));
            }
        }
        table.push(format!(
            "| {} | {} | {} | {} | {} | {expected} / {native} / {hangul} | {} | {} |",
            cell(&turn.id),
            cell(&turn.lang),
            cell(turn.reference.as_deref().unwrap_or("-")),
            cell(&hyp),
            cell(row.lang.unwrap_or("-")),
            display_ms(row.first_ms),
            display_ms(row.final_ms)
        ));
    }
    let (flicker, recall) = (
        percent(rewrites as f64, partials),
        percent(hits as f64, terms),
    );
    let (cer, wer) = (
        percent(ko.iter().sum(), ko.len()),
        percent(en.iter().sum(), en.len()),
    );
    format!(
        "## Summary\n\n| Metric | Value |\n|---|---|\n\
        | Stream / backend / model | {} / {} / {} |\n\
        | TTFP p50 / p95 (ms) | {ttfp} |\n| Final p50 / p95 (ms) | {latency} |\n\
        | Partial rewrites | {rewrites}/{partials} ({flicker}) |\n\
        | Mean CER (ko, ko-en) | {cer} |\n| Mean WER (en) | {wer} |\n\
        | Term recall | {hits}/{terms} ({recall}) |\n\
        | English false skips (detected / Hangul) | {false_lang} / {false_text} |\n\n\
        ## Per-Turn\n\nSkip order: expected / detected / Hangul.\n\n\
        | id | lang | ref | hyp | det_lang | skip_ko | ttfp_ms | final_ms |\n\
        |---|---|---|---|---|---|---:|---:|\n{}",
        cell(&stream.name),
        cell(backend),
        cell(model),
        table.join("\n")
    )
}

/// Print Markdown summary metrics and aligned per-turn transcripts.
pub fn print_report(backend: &str, model: &str, stream: &PreparedStream, events: &[SttEvent]) {
    println!("{}", report(backend, model, stream, events));
}

#[cfg(test)]
mod tests;
