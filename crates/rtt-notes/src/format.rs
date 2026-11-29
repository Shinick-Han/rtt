//! Note data model, Markdown rendering, and chunk splitting (`notes-plan` N-X2, N-X3, N-C13).

use rtt_core::{Keynote, NoteId, NotesExport, NotesView, ReviewState, SummaryState, Timestamp};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, UtcOffset};

/// Markdown heading emitted at the start of each key-points block (N-C13).
pub const KEY_POINTS_HEADING: &str = "## Key points";

/// Prefix for summary block headings, followed by local `HH:MM` (N-C13).
pub const SUMMARY_HEADING_PREFIX: &str = "## Summary · ";

/// Maximum characters sent in a single Obsidian `notes append` / `notes create` payload (N-X7).
pub const OBSIDIAN_MAX_CHUNK_CHARS: usize = 8_000;

/// One ordered content block inside a persisted note (N-X2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum NoteBlock {
    /// Consecutive live key points grouped under a single `## Key points` heading.
    Keynotes {
        /// Key points in arrival order.
        items: Vec<Keynote>,
    },
    /// One generated meeting summary.
    Summary {
        /// UTC timestamp when the summary completed.
        at: Timestamp,
        /// Trimmed Markdown body of the summary.
        markdown: String,
    },
}

/// Persisted remote export cursor and status for one note (N-X4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteExportRecord {
    /// Export destination captured when the note started (3.4).
    pub target: NotesExport,
    /// Remote identifier (`rel_path` for Obsidian, page `id` or title for Notion).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_handle: Option<String>,
    /// Index of the current block being exported (`0..=blocks.len()`).
    #[serde(default)]
    pub exported_blocks: usize,
    /// When `blocks[exported_blocks]` is `Keynotes`, number of items already exported.
    #[serde(default)]
    pub exported_items_in_block: usize,
    /// When `blocks[exported_blocks]` is `Summary` and was split across multiple Obsidian
    /// calls, number of characters of the rendered summary block already exported.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub exported_summary_chars: usize,
    /// Whether the one-time N-C6 failure notice has already been emitted for this note.
    #[serde(default)]
    pub failure_notified: bool,
    /// Most recent sanitized export failure message while pending retry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl NoteExportRecord {
    /// Creates a fresh export record bound to `target`.
    #[must_use]
    pub fn new(target: NotesExport) -> Self {
        Self {
            target,
            remote_handle: None,
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: None,
        }
    }
}

/// Complete persisted state written to `<data_dir>/notes/<id>.json` (N-X2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteRecord {
    /// Unique note identifier (`YYYYMMDD-HHMMSS`).
    pub id: NoteId,
    /// Human-readable note title (`RTT YYYY-MM-DD HH:MM`).
    pub title: String,
    /// UTC timestamp when the note started.
    pub started_at: Timestamp,
    /// Ordered blocks of keynotes and summaries.
    #[serde(default)]
    pub blocks: Vec<NoteBlock>,
    /// Whether `NoteEvent::Ended` has been received for this note.
    #[serde(default)]
    pub ended: bool,
    /// Remote export target and incremental progress cursor.
    pub export: NoteExportRecord,
}

impl NoteRecord {
    /// Creates a new note record with no blocks yet.
    #[must_use]
    pub fn new(id: NoteId, title: String, started_at: Timestamp, target: NotesExport) -> Self {
        Self {
            id,
            title,
            started_at,
            blocks: Vec::new(),
            ended: false,
            export: NoteExportRecord::new(target),
        }
    }

    /// Appends a batch of keynotes, merging into the trailing `Keynotes` block when present (N-X2).
    ///
    /// Returns `true` if at least one item was added.
    pub fn push_keynotes(&mut self, items: Vec<Keynote>) -> bool {
        if items.is_empty() {
            return false;
        }
        if let Some(NoteBlock::Keynotes {
            items: existing_items,
        }) = self.blocks.last_mut()
        {
            existing_items.extend(items);
        } else {
            self.blocks.push(NoteBlock::Keynotes { items });
        }
        true
    }

    /// Appends a new summary block.
    pub fn push_summary(&mut self, at: Timestamp, markdown: String) {
        self.blocks.push(NoteBlock::Summary { at, markdown });
    }

    /// Advances the export cursor past any completed leading `Keynotes` block when a later
    /// block has since been appended.
    pub fn normalize_export_cursor(&mut self) {
        while self.export.exported_blocks + 1 < self.blocks.len() {
            match &self.blocks[self.export.exported_blocks] {
                NoteBlock::Keynotes { items }
                    if self.export.exported_items_in_block >= items.len() =>
                {
                    self.export.exported_blocks += 1;
                    self.export.exported_items_in_block = 0;
                    self.export.exported_summary_chars = 0;
                }
                _ => break,
            }
        }
    }

    /// Returns `true` if remote export is enabled and there is unexported content remaining.
    #[must_use]
    pub fn has_pending_export(&self) -> bool {
        if self.export.target == NotesExport::Off {
            return false;
        }
        if self.export.exported_blocks >= self.blocks.len() {
            return false;
        }
        match &self.blocks[self.export.exported_blocks] {
            NoteBlock::Keynotes { items } => {
                if self.export.exported_items_in_block < items.len() {
                    true
                } else {
                    self.export.exported_blocks + 1 < self.blocks.len()
                }
            }
            NoteBlock::Summary { .. } => true,
        }
    }
}

/// Returns `true` when `record` has at least one key point or a non-empty summary (`keep-plan` 3.2).
#[must_use]
pub fn note_record_has_content(record: &NoteRecord) -> bool {
    record.blocks.iter().any(|block| match block {
        NoteBlock::Keynotes { items } => !items.is_empty(),
        NoteBlock::Summary { markdown, .. } => !markdown.trim().is_empty(),
    })
}

/// Returns the most recent timestamp recorded inside `record` (maximum of `started_at`,
/// keynote timestamps, and summary timestamps).
#[must_use]
pub fn note_record_last_activity_at(record: &NoteRecord) -> Timestamp {
    let mut last = record.started_at;
    for block in &record.blocks {
        match block {
            NoteBlock::Keynotes { items } => {
                for item in items {
                    if item.at > last {
                        last = item.at;
                    }
                }
            }
            NoteBlock::Summary { at, .. } => {
                if *at > last {
                    last = *at;
                }
            }
        }
    }
    last
}

/// Converts a persisted [`NoteRecord`] into a read-only [`NotesView`] for display
/// (`keep-plan` 3.2 `PreviousNote`).
#[must_use]
pub fn note_record_to_view(record: &NoteRecord) -> NotesView {
    let mut keynotes = Vec::new();
    let mut summary = SummaryState::Idle;

    for block in &record.blocks {
        match block {
            NoteBlock::Keynotes { items } => keynotes.extend(items.iter().cloned()),
            NoteBlock::Summary { at, markdown } => {
                if !markdown.trim().is_empty() {
                    summary = SummaryState::Done {
                        at: *at,
                        markdown: markdown.clone(),
                    };
                }
            }
        }
    }

    NotesView {
        id: Some(record.id.clone()),
        title: record.title.clone(),
        lines: 0,
        keynotes,
        updating: false,
        summary,
        review: ReviewState::Idle,
    }
}

/// Converts a human-readable note title (`RTT YYYY-MM-DD HH:MM`) into a Windows-safe filename
/// title (`RTT YYYY-MM-DD HHMM`) as required by `notes-plan` 3.1 and N-X7.
#[must_use]
pub fn filename_safe_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    for ch in title.chars() {
        match ch {
            ':' => {}
            '<' | '>' | '"' | '/' | '\\' | '|' | '?' | '*' => out.push('-'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.trim().trim_end_matches('.').trim().to_string()
}

/// Formats `at` as local `HH:MM` using `offset`.
#[must_use]
pub fn format_local_hhmm(at: Timestamp, offset: UtcOffset) -> String {
    let nanos = i128::from(at.as_millis()).saturating_mul(1_000_000);
    let dt = OffsetDateTime::from_unix_timestamp_nanos(nanos)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
        .to_offset(offset);
    format!("{:02}:{:02}", dt.hour(), dt.minute())
}

/// Formats a single keynote line as `- HH:MM {text}` (N-X3).
#[must_use]
pub fn format_keynote_line(keynote: &Keynote, offset: UtcOffset) -> String {
    let hhmm = format_local_hhmm(keynote.at, offset);
    let clean = sanitize_single_line(&keynote.text);
    format!("- {hhmm} {clean}")
}

fn sanitize_single_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_nl = false;
    for ch in text.chars() {
        if ch == '\r' || ch == '\n' {
            if !prev_nl {
                out.push(' ');
                prev_nl = true;
            }
        } else {
            out.push(ch);
            prev_nl = false;
        }
    }
    out.trim().to_string()
}

/// Demotes Markdown ATX headings inside a summary so level-2 (`##`) becomes level-3 (`###`)
/// and deeper headings shift down by one level (capped at `######`), leaving fenced code
/// blocks untouched (N-X3).
#[must_use]
pub fn demote_summary_headings(markdown: &str) -> String {
    let normalized = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let mut out_lines = Vec::new();
    let mut in_fence: Option<char> = None;

    for line in trimmed.split('\n') {
        let trim_start = line.trim_start();
        if let Some(fence_ch) = in_fence {
            if trim_start.starts_with(&fence_ch.to_string().repeat(3)) {
                in_fence = None;
            }
            out_lines.push(line.to_string());
            continue;
        }

        if trim_start.starts_with("```") {
            in_fence = Some('`');
            out_lines.push(line.to_string());
            continue;
        }
        if trim_start.starts_with("~~~") {
            in_fence = Some('~');
            out_lines.push(line.to_string());
            continue;
        }

        let leading_spaces = line.len() - trim_start.len();
        if leading_spaces <= 3 && trim_start.starts_with('#') {
            let hashes = trim_start.bytes().take_while(|&b| b == b'#').count();
            let rest = &trim_start[hashes..];
            if hashes <= 6 && (rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t')) {
                let new_hashes = if hashes == 1 { 3 } else { (hashes + 1).min(6) };
                let prefix = &line[..leading_spaces];
                out_lines.push(format!("{prefix}{}{rest}", "#".repeat(new_hashes)));
                continue;
            }
        }

        out_lines.push(line.to_string());
    }

    out_lines.join("\n")
}

/// Renders one summary block (`## Summary · HH:MM\n<demoted body>`) without leading blank line.
#[must_use]
pub fn render_summary_block(at: Timestamp, markdown: &str, offset: UtcOffset) -> String {
    let hhmm = format_local_hhmm(at, offset);
    let body = demote_summary_headings(markdown);
    if body.is_empty() {
        format!("{SUMMARY_HEADING_PREFIX}{hhmm}")
    } else {
        format!("{SUMMARY_HEADING_PREFIX}{hhmm}\n{body}")
    }
}

/// Renders the full Markdown body (without `# {title}`) for `blocks` (N-X3).
///
/// Joining all incrementally exported remote chunks with `"\n"` reproduces this exact string.
#[must_use]
pub fn render_body(blocks: &[NoteBlock], offset: UtcOffset) -> String {
    let mut parts = Vec::with_capacity(blocks.len());
    for block in blocks {
        match block {
            NoteBlock::Keynotes { items } if !items.is_empty() => {
                let mut lines = Vec::with_capacity(items.len() + 1);
                lines.push(KEY_POINTS_HEADING.to_string());
                for item in items {
                    lines.push(format_keynote_line(item, offset));
                }
                parts.push(lines.join("\n"));
            }
            NoteBlock::Keynotes { .. } => {}
            NoteBlock::Summary { at, markdown } => {
                parts.push(render_summary_block(*at, markdown, offset));
            }
        }
    }
    parts.join("\n\n")
}

/// Renders the complete local Markdown file (`# {title}` followed by body) (N-X3, N-C13).
#[must_use]
pub fn render_local_markdown(record: &NoteRecord, offset: UtcOffset) -> String {
    let body = render_body(&record.blocks, offset);
    if body.is_empty() {
        format!("# {}\n", record.title)
    } else {
        format!("# {}\n\n{body}\n", record.title)
    }
}

/// Splits `text` into chunks of at most `max_chars` Unicode scalar values, breaking at line
/// (`\n`) boundaries whenever possible (N-X7).
///
/// For any input whose individual lines do not exceed `max_chars`, `chunks.join("\n") == text`.
#[must_use]
pub fn split_chunks(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(1);
    if text.chars().count() <= max_chars {
        return vec![text.to_string()];
    }

    let mut chunks = Vec::new();
    let mut current: Option<(String, usize)> = None;

    for line in text.split('\n') {
        let line_len = line.chars().count();

        if line_len > max_chars {
            if let Some((buf, _)) = current.take() {
                chunks.push(buf);
            }
            let mut slice = String::new();
            let mut slice_len = 0usize;
            for ch in line.chars() {
                slice.push(ch);
                slice_len += 1;
                if slice_len == max_chars {
                    chunks.push(std::mem::take(&mut slice));
                    slice_len = 0;
                }
            }
            if !slice.is_empty() {
                current = Some((slice, slice_len));
            }
            continue;
        }

        match &mut current {
            None => {
                current = Some((line.to_string(), line_len));
            }
            Some((buf, buf_len)) => {
                if *buf_len + 1 + line_len <= max_chars {
                    buf.push('\n');
                    buf.push_str(line);
                    *buf_len += 1 + line_len;
                } else {
                    chunks.push(std::mem::take(buf));
                    *buf = line.to_string();
                    *buf_len = line_len;
                }
            }
        }
    }

    if let Some((buf, _)) = current {
        chunks.push(buf);
    }

    chunks
}

/// Renders the next incremental unit of unexported text for `record` and returns
/// `(text, next_blocks, next_items_in_block, next_summary_chars)`.
///
/// When `max_chars` is `Some(limit)`, chunks `Keynotes` on item boundaries and `Summary`
/// on line boundaries so every returned payload stays within `limit`.
#[must_use]
pub fn next_export_chunk(
    record: &NoteRecord,
    offset: UtcOffset,
    max_chars: Option<usize>,
) -> Option<(String, usize, usize, usize)> {
    let mut block_idx = record.export.exported_blocks;
    let mut item_idx = record.export.exported_items_in_block;
    let mut summary_chars = record.export.exported_summary_chars;

    while block_idx < record.blocks.len() {
        let block_has_prior = record.blocks[..block_idx]
            .iter()
            .any(|b| !matches!(b, NoteBlock::Keynotes { items } if items.is_empty()));

        match &record.blocks[block_idx] {
            NoteBlock::Keynotes { items } => {
                if item_idx >= items.len() {
                    if block_idx + 1 < record.blocks.len() {
                        block_idx += 1;
                        item_idx = 0;
                        summary_chars = 0;
                        continue;
                    }
                    return None;
                }

                let starting_new_block = item_idx == 0;
                let mut text = String::new();
                let mut text_chars = 0usize;

                if starting_new_block {
                    if block_has_prior {
                        text.push('\n');
                        text_chars += 1;
                    }
                    text.push_str(KEY_POINTS_HEADING);
                    text_chars += KEY_POINTS_HEADING.chars().count();
                }

                let mut end_idx = item_idx;
                while end_idx < items.len() {
                    let line = format_keynote_line(&items[end_idx], offset);
                    let line_chars = line.chars().count();
                    let sep = usize::from(!text.is_empty());
                    if let Some(limit) = max_chars {
                        if end_idx > item_idx && text_chars + sep + line_chars > limit {
                            break;
                        }
                    }
                    if sep == 1 {
                        text.push('\n');
                        text_chars += 1;
                    }
                    text.push_str(&line);
                    text_chars += line_chars;
                    end_idx += 1;
                }

                let (next_block, next_item) =
                    if end_idx >= items.len() && block_idx + 1 < record.blocks.len() {
                        (block_idx + 1, 0)
                    } else {
                        (block_idx, end_idx)
                    };

                return Some((text, next_block, next_item, 0));
            }
            NoteBlock::Summary { at, markdown } => {
                let rendered = render_summary_block(*at, markdown, offset);
                let full_text = if block_has_prior {
                    format!("\n{rendered}")
                } else {
                    rendered
                };

                let total_chars = full_text.chars().count();
                if summary_chars >= total_chars {
                    block_idx += 1;
                    item_idx = 0;
                    summary_chars = 0;
                    continue;
                }

                let (remaining, had_leading_sep) = if summary_chars == 0 {
                    (full_text, false)
                } else {
                    let tail: String = full_text.chars().skip(summary_chars).collect();
                    if let Some(stripped) = tail.strip_prefix('\n') {
                        (stripped.to_string(), true)
                    } else {
                        (tail, false)
                    }
                };

                let Some(limit) = max_chars else {
                    return Some((remaining, block_idx + 1, 0, 0));
                };

                let pieces = split_chunks(&remaining, limit);
                let first = pieces.into_iter().next().unwrap_or_default();
                let consumed = first.chars().count();
                let new_offset = summary_chars + usize::from(had_leading_sep) + consumed;

                if new_offset >= total_chars {
                    return Some((first, block_idx + 1, 0, 0));
                }
                return Some((first, block_idx, 0, new_offset));
            }
        }
    }

    None
}
