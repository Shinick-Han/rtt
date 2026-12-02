//! Read-only Obsidian vault AutoRAG adapter feeding `PromptContext` (`m2-obsidian-rag-plan` M2-C4).
//!
//! Uses `bitefoundry-obsidian` through [`CliRunner`]: `notes list --all` for the vault
//! auto-glossary, per-term FTS5 `search`, and `notes read --full` for excerpts plus one
//! linked neighbor.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rtt_core::{GlossaryEntry, NotesExport, VaultContextSource, VaultGlossaryLoad};
use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::cli::{
    find_cli, format_cli_run_error, parse_json_cli_output, sanitize_error_message, CliKind,
    CliRunner, SystemCliRunner,
};

/// Timeout for each vault CLI call (headroom for a cold reindex on large vaults).
pub const RAG_CLI_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum number of query terms searched per background refresh.
pub const VAULT_SEARCH_MAX_TERMS: usize = 3;
/// `search --limit` passed for each query term.
pub const VAULT_SEARCH_LIMIT_PER_TERM: usize = 3;
/// Maximum number of background excerpts returned per refresh.
pub const VAULT_MAX_BACKGROUND_ITEMS: usize = 3;
/// Number of top-ranked search hits read in full.
pub const VAULT_PRIMARY_READS: usize = 2;
/// Maximum characters of one background excerpt (title prefix excluded).
pub const VAULT_EXCERPT_MAX_CHARS: usize = 280;

const NOTICE_CLI_NOT_FOUND: &str = "Obsidian context unavailable: bitefoundry-obsidian not found.";

/// Resolves the vault queried for context: `cli_override`, then `config_vault`, then the
/// Obsidian export vault. A non-blank `"off"` (any ASCII case) disables vault context.
#[must_use]
pub fn resolve_context_vault(
    cli_override: Option<&str>,
    config_vault: &str,
    notes_export: &NotesExport,
) -> Option<String> {
    let explicit = cli_override
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .or_else(|| Some(config_vault.trim()).filter(|v| !v.is_empty()));
    match (explicit, notes_export) {
        (Some(v), _) if v.eq_ignore_ascii_case("off") => None,
        (Some(v), _) => Some(v.to_string()),
        (None, NotesExport::Obsidian { vault, .. }) => Some(vault.clone()),
        (None, _) => None,
    }
}

/// [`VaultContextSource`] backed by the `bitefoundry-obsidian` CLI. Blocking; call off the UI thread.
pub struct ObsidianContextSource {
    vault: String,
    review_prefix: Option<String>,
    runner: Arc<dyn CliRunner>,
    path_override: Option<OsString>,
    bin: OnceLock<Option<PathBuf>>,
}

impl fmt::Debug for ObsidianContextSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObsidianContextSource")
            .field("vault", &self.vault)
            .finish_non_exhaustive()
    }
}

impl ObsidianContextSource {
    /// Creates a source using [`SystemCliRunner`] and the process `PATH`.
    ///
    /// `exclude_review_folder` is the RTT export folder whose `<folder>/Review/` drafts are skipped.
    #[must_use]
    pub fn system(vault: String, exclude_review_folder: Option<String>) -> Self {
        Self::with_runner(
            vault,
            exclude_review_folder,
            Arc::new(SystemCliRunner),
            None,
        )
    }

    /// Creates a source with an injected [`CliRunner`] and optional `PATH` override (offline tests).
    #[must_use]
    pub fn with_runner(
        vault: String,
        exclude_review_folder: Option<String>,
        runner: Arc<dyn CliRunner>,
        path_override: Option<OsString>,
    ) -> Self {
        Self {
            vault,
            review_prefix: exclude_review_folder.map(|folder| format!("{folder}/Review/")),
            runner,
            path_override,
            bin: OnceLock::new(),
        }
    }

    fn bin(&self) -> Option<&Path> {
        self.bin
            .get_or_init(|| {
                let path_var = self
                    .path_override
                    .clone()
                    .unwrap_or_else(|| std::env::var_os("PATH").unwrap_or_default());
                find_cli(CliKind::Obsidian, &path_var, self.runner.as_ref())
            })
            .as_deref()
    }

    fn is_excluded(&self, rel_path: &str) -> bool {
        self.review_prefix
            .as_deref()
            .is_some_and(|prefix| rel_path.starts_with(prefix))
    }

    fn run_json<T: DeserializeOwned>(
        &self,
        bin: &Path,
        label: &str,
        command: &[&str],
    ) -> Result<T, String> {
        let mut args = vec![
            "--json".to_string(),
            "--vault".to_string(),
            self.vault.clone(),
        ];
        args.extend(command.iter().map(|s| (*s).to_string()));
        let out = self
            .runner
            .run(bin, &args, RAG_CLI_TIMEOUT)
            .map_err(|err| format_cli_run_error(label, &err))?;
        let value = parse_json_cli_output(label, &out).map_err(|fail| fail.message)?;
        serde_json::from_value(value).map_err(|_| "unexpected CLI output".to_string())
    }

    fn read_note(&self, bin: &Path, rel_path: &str) -> Option<NoteDetail> {
        self.run_json(
            bin,
            "obsidian notes read",
            &["notes", "read", "--full", rel_path],
        )
        .inspect_err(|_| log::warn!("vault context read skipped"))
        .ok()
    }

    fn neighbor(&self, detail: &NoteDetail, read: &HashSet<String>) -> Option<String> {
        detail
            .outgoing_links
            .iter()
            .filter(|link| link.resolved)
            .filter_map(|link| link.target_resolved_path.as_deref())
            .chain(detail.backlinks.iter().map(|b| b.source_path.as_str()))
            .find(|p| !p.is_empty() && !read.contains(*p) && !self.is_excluded(p))
            .map(str::to_string)
    }
}

impl VaultContextSource for ObsidianContextSource {
    fn load_glossary(&self) -> VaultGlossaryLoad {
        let Some(bin) = self.bin() else {
            return VaultGlossaryLoad {
                entries: Vec::new(),
                notice: Some(NOTICE_CLI_NOT_FOUND.to_string()),
            };
        };
        let list: NoteList =
            match self.run_json(bin, "obsidian notes list", &["notes", "list", "--all"]) {
                Ok(list) => list,
                Err(err) => {
                    return VaultGlossaryLoad {
                        entries: Vec::new(),
                        notice: Some(format!(
                            "Could not load Obsidian context for '{}': {}",
                            self.vault,
                            sanitize_error_message(&err)
                        )),
                    }
                }
            };

        let mut notes: Vec<ListedNote> = list
            .notes
            .into_iter()
            .filter(|n| {
                let title = n.title.trim();
                !title.is_empty()
                    && !title.starts_with("RTT 20")
                    && !is_iso_date(title)
                    && !self.is_excluded(&n.rel_path)
            })
            .collect();
        notes.sort_by(|a, b| {
            (b.backlink_count + b.outgoing_count)
                .cmp(&(a.backlink_count + a.outgoing_count))
                .then(b.mtime_ms.cmp(&a.mtime_ms))
                .then_with(|| a.title.trim().cmp(b.title.trim()))
        });
        let mut seen = HashSet::new();
        let entries = notes
            .into_iter()
            .filter(|n| seen.insert(n.title.trim().to_lowercase()))
            .map(|n| GlossaryEntry {
                term: n.title.trim().to_string(),
                aliases: n
                    .aliases
                    .iter()
                    .map(|a| a.trim())
                    .filter(|a| !a.is_empty())
                    .map(str::to_string)
                    .collect(),
                note: None,
            })
            .collect();
        VaultGlossaryLoad {
            entries,
            notice: None,
        }
    }

    fn search_background(&self, terms: &[String]) -> Vec<String> {
        let terms: Vec<&str> = terms
            .iter()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .take(VAULT_SEARCH_MAX_TERMS)
            .collect();
        if terms.is_empty() {
            return Vec::new();
        }
        let Some(bin) = self.bin() else {
            return Vec::new();
        };

        // (rel_path, matched_term_count, mtime_ms)
        let mut hits: Vec<(String, usize, i64)> = Vec::new();
        let limit = VAULT_SEARCH_LIMIT_PER_TERM.to_string();
        for term in &terms {
            let found: SearchResults =
                match self.run_json(bin, "obsidian search", &["search", "--limit", &limit, term]) {
                    Ok(found) => found,
                    Err(_) => {
                        log::warn!("vault context search skipped");
                        continue;
                    }
                };
            for hit in found.results {
                if self.is_excluded(&hit.rel_path) {
                    continue;
                }
                match hits.iter_mut().find(|h| h.0 == hit.rel_path) {
                    Some(h) => h.1 += 1,
                    None => hits.push((hit.rel_path, 1, hit.mtime_ms)),
                }
            }
        }
        hits.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then(b.2.cmp(&a.2))
                .then_with(|| a.0.cmp(&b.0))
        });

        let mut read = HashSet::new();
        let mut items = Vec::new();
        let mut top = None;
        for (rank, (rel_path, ..)) in hits.iter().take(VAULT_PRIMARY_READS).enumerate() {
            read.insert(rel_path.clone());
            let Some(detail) = self.read_note(bin, rel_path) else {
                continue;
            };
            items.extend(background_item(&detail, &terms));
            if rank == 0 {
                top = Some(detail);
            }
        }
        if items.len() < VAULT_MAX_BACKGROUND_ITEMS {
            let neighbor = top.as_ref().and_then(|d| self.neighbor(d, &read));
            if let Some(detail) = neighbor.and_then(|p| self.read_note(bin, &p)) {
                items.extend(background_item(&detail, &terms));
            }
        }
        items
    }
}

/// `[{title}] {excerpt}` for a read note, or `None` when its body is blank.
fn background_item(detail: &NoteDetail, terms: &[&str]) -> Option<String> {
    let body = detail
        .parsed
        .as_ref()
        .map_or(detail.raw_markdown.as_str(), |p| p.body_plain.as_str());
    let excerpt = excerpt(body, terms);
    (!excerpt.is_empty()).then(|| format!("[{}] {excerpt}", detail.summary.title.trim()))
}

/// Whitespace-collapsed window of at most [`VAULT_EXCERPT_MAX_CHARS`] chars, centered on the
/// earliest case-insensitive match of any term (else the opening text).
fn excerpt(text: &str, terms: &[&str]) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = flat.chars().collect();
    if chars.len() <= VAULT_EXCERPT_MAX_CHARS {
        return flat;
    }
    let lower = flat.to_lowercase();
    let hit = terms
        .iter()
        .filter_map(|t| lower.find(&t.to_lowercase()))
        .min()
        .map_or(0, |byte| lower[..byte].chars().count());
    let start = hit
        .saturating_sub(VAULT_EXCERPT_MAX_CHARS / 2)
        .min(chars.len() - VAULT_EXCERPT_MAX_CHARS);
    chars[start..start + VAULT_EXCERPT_MAX_CHARS]
        .iter()
        .collect()
}

/// `true` for Daily Note titles shaped `YYYY-MM-DD`.
fn is_iso_date(title: &str) -> bool {
    let bytes = title.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        })
}

#[derive(Deserialize)]
struct NoteList {
    notes: Vec<ListedNote>,
}

#[derive(Deserialize)]
struct ListedNote {
    rel_path: String,
    title: String,
    aliases: Vec<String>,
    backlink_count: u64,
    outgoing_count: u64,
    mtime_ms: i64,
}

#[derive(Deserialize)]
struct SearchResults {
    results: Vec<SearchHit>,
}

#[derive(Deserialize)]
struct SearchHit {
    rel_path: String,
    mtime_ms: i64,
}

#[derive(Deserialize)]
struct NoteDetail {
    summary: DetailSummary,
    raw_markdown: String,
    parsed: Option<ParsedBody>,
    backlinks: Vec<Backlink>,
    outgoing_links: Vec<OutgoingLink>,
}

#[derive(Deserialize)]
struct DetailSummary {
    title: String,
}

#[derive(Deserialize)]
struct ParsedBody {
    body_plain: String,
}

#[derive(Deserialize)]
struct Backlink {
    source_path: String,
}

#[derive(Deserialize)]
struct OutgoingLink {
    resolved: bool,
    target_resolved_path: Option<String>,
}
