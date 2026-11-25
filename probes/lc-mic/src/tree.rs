//! Pure UIA tree model, caption-text redaction, target matching, and formatting.
//!
//! Kept free of Win32/COM calls so P1a can be unit-tested exhaustively on fake trees
//! without touching a live `LiveCaptions.exe` process.

use std::collections::HashSet;
use std::fmt::Write as _;

/// AutomationId values whose `Name` contains user caption text and must NEVER be printed.
pub const REDACTED_AUTOMATION_IDS: &[&str] = &["CaptionsTextBlock", "ReadyToCaptionTextBlock"];

/// AutomationId values whose own `Name` AND entire descendant subtree contain user caption text
/// and must NEVER be printed (observed in P1a: `CaptionsScrollViewer` exposes caption text in `Name`).
pub const REDACTED_SUBTREE_AUTOMATION_IDS: &[&str] = &["CaptionsScrollViewer"];

/// UIA ToggleState summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleKind {
    /// Toggle is off (`ToggleState_Off`).
    Off,
    /// Toggle is on (`ToggleState_On`).
    On,
    /// Toggle is indeterminate (`ToggleState_Indeterminate`).
    Indeterminate,
}

impl ToggleKind {
    /// Returns a compact display label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::On => "On",
            Self::Indeterminate => "Indeterminate",
        }
    }
}

/// UIA ExpandCollapseState summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpandKind {
    /// Element is collapsed.
    Collapsed,
    /// Element is expanded.
    Expanded,
    /// Element is partially expanded.
    PartiallyExpanded,
    /// Leaf node that cannot expand or collapse.
    LeafNode,
}

impl ExpandKind {
    /// Returns a compact display label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Collapsed => "Collapsed",
            Self::Expanded => "Expanded",
            Self::PartiallyExpanded => "PartiallyExpanded",
            Self::LeafNode => "LeafNode",
        }
    }
}

/// Supported UIA control patterns detected on a node.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodePatterns {
    /// Supports `InvokePattern`.
    pub invoke: bool,
    /// Supports `TogglePattern`, with its current state.
    pub toggle: Option<ToggleKind>,
    /// Supports `ExpandCollapsePattern`, with its current state.
    pub expand_collapse: Option<ExpandKind>,
    /// Supports `SelectionItemPattern`, with `IsSelected`.
    pub selection_item: Option<bool>,
    /// Supports `ValuePattern`.
    pub value: bool,
}

impl NodePatterns {
    /// Formats supported patterns as a comma-separated list (or `none`).
    #[must_use]
    pub fn format_summary(&self) -> String {
        let mut parts = Vec::new();
        if self.invoke {
            parts.push("Invoke".to_string());
        }
        if let Some(t) = self.toggle {
            parts.push(format!("Toggle({})", t.as_str()));
        }
        if let Some(e) = self.expand_collapse {
            parts.push(format!("ExpandCollapse({})", e.as_str()));
        }
        if let Some(sel) = self.selection_item {
            parts.push(format!("SelectionItem(selected={sel})"));
        }
        if self.value {
            parts.push("Value".to_string());
        }
        if parts.is_empty() {
            "none".to_string()
        } else {
            parts.join(", ")
        }
    }
}

/// Strategy used to activate an element for `dump --invoke`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationKind {
    /// Invoke via `InvokePattern::Invoke`.
    Invoke,
    /// Expand via `ExpandCollapsePattern::Expand`.
    Expand,
}

/// Chooses how `dump --invoke` activates a matched element.
#[must_use]
pub fn choose_activation(patterns: &NodePatterns) -> Option<ActivationKind> {
    if patterns.invoke {
        Some(ActivationKind::Invoke)
    } else if patterns
        .expand_collapse
        .is_some_and(|e| e != ExpandKind::LeafNode)
    {
        Some(ActivationKind::Expand)
    } else {
        None
    }
}

/// Serializable-style snapshot of one UIA element in a window tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiNode {
    /// Numeric UIA `ControlTypePropertyId`.
    pub control_type_id: i32,
    /// Human-readable control type name (e.g. `Button`, `MenuItem`).
    pub control_type_name: String,
    /// UIA `AutomationId` (empty if unset).
    pub automation_id: String,
    /// UIA `Name` (redacted if this node holds caption text).
    pub name: String,
    /// UIA `ClassName` (empty if unset).
    pub class_name: String,
    /// UIA `IsEnabled`.
    pub is_enabled: bool,
    /// UIA `IsOffscreen`.
    pub is_offscreen: bool,
    /// Detected UIA patterns.
    pub patterns: NodePatterns,
    /// Child nodes in raw/control tree order.
    pub children: Vec<UiNode>,
}

/// Snapshot of the main window tree plus any same-PID popup windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowTreeSnapshot {
    /// Root tree of `LiveCaptionsDesktopWindow`.
    pub main_window: UiNode,
    /// Additional top-level popup windows owned by the same process.
    pub popups: Vec<UiNode>,
}

/// Converts a standard UIA `ControlType` numeric ID to a readable name.
#[must_use]
pub fn control_type_label(id: i32) -> &'static str {
    match id {
        50000 => "Button",
        50001 => "Calendar",
        50002 => "CheckBox",
        50003 => "ComboBox",
        50004 => "Edit",
        50005 => "Hyperlink",
        50006 => "Image",
        50007 => "ListItem",
        50008 => "List",
        50009 => "Menu",
        50010 => "MenuBar",
        50011 => "MenuItem",
        50012 => "ProgressBar",
        50013 => "RadioButton",
        50014 => "ScrollBar",
        50015 => "Slider",
        50016 => "Spinner",
        50017 => "StatusBar",
        50018 => "Tab",
        50019 => "TabItem",
        50020 => "Text",
        50021 => "ToolBar",
        50022 => "ToolTip",
        50023 => "Tree",
        50024 => "TreeItem",
        50025 => "Custom",
        50026 => "Group",
        50027 => "Thumb",
        50028 => "DataGrid",
        50029 => "DataItem",
        50030 => "Document",
        50031 => "SplitButton",
        50032 => "Window",
        50033 => "Pane",
        50034 => "Header",
        50035 => "HeaderItem",
        50036 => "Table",
        50037 => "TitleBar",
        50038 => "Separator",
        50039 => "SemanticZoom",
        50040 => "AppBar",
        _ => "Unknown",
    }
}

/// Returns `true` if `automation_id` corresponds to a Live Captions text block whose
/// `Name` may contain private user captions and must be redacted.
#[must_use]
pub fn is_caption_text_automation_id(automation_id: &str) -> bool {
    REDACTED_AUTOMATION_IDS
        .iter()
        .any(|&id| id.eq_ignore_ascii_case(automation_id))
}

/// Returns `true` if `automation_id` roots a subtree whose own `Name` and all descendant `Name`s
/// may contain private user captions and must be redacted.
#[must_use]
pub fn is_redacted_subtree_automation_id(automation_id: &str) -> bool {
    REDACTED_SUBTREE_AUTOMATION_IDS
        .iter()
        .any(|&id| id.eq_ignore_ascii_case(automation_id))
}

/// Redacts caption text in-place for caption text elements and redacted subtrees (privacy guard).
pub fn redact_node_tree(node: &mut UiNode) {
    redact_node_tree_inner(node, false);
}

fn redact_node_tree_inner(node: &mut UiNode, under_redacted_subtree: bool) {
    let starts_redacted_subtree = is_redacted_subtree_automation_id(&node.automation_id);
    let in_redacted = under_redacted_subtree || starts_redacted_subtree;
    if (in_redacted || is_caption_text_automation_id(&node.automation_id))
        && !node.name.starts_with("[REDACTED")
    {
        let len = node.name.len();
        node.name = format!("[REDACTED len={len}]");
    }
    for child in &mut node.children {
        redact_node_tree_inner(child, in_redacted);
    }
}

/// Redacts caption text across the entire snapshot.
pub fn redact_snapshot(snapshot: &mut WindowTreeSnapshot) {
    redact_node_tree(&mut snapshot.main_window);
    for popup in &mut snapshot.popups {
        redact_node_tree(popup);
    }
}

/// Formats a [`UiNode`] tree with indentation, control type, AutomationId, Name, ClassName,
/// enabled/offscreen flags, and supported UIA patterns.
#[must_use]
pub fn format_tree(root: &UiNode) -> String {
    let mut out = String::new();
    format_node_rec(root, 0, false, &mut out);
    out
}

fn format_node_rec(node: &UiNode, depth: usize, under_redacted_subtree: bool, out: &mut String) {
    for _ in 0..depth {
        out.push_str("  ");
    }
    let in_redacted =
        under_redacted_subtree || is_redacted_subtree_automation_id(&node.automation_id);
    let must_redact = in_redacted || is_caption_text_automation_id(&node.automation_id);
    let display_name = if must_redact && !node.name.starts_with("[REDACTED") {
        format!("[REDACTED len={}]", node.name.len())
    } else {
        sanitize_single_line(&node.name)
    };
    let aid = sanitize_single_line(&node.automation_id);
    let cls = sanitize_single_line(&node.class_name);
    let _ = writeln!(
        out,
        "- {}({}) aid={:?} name={:?} class={:?} enabled={} offscreen={} patterns=[{}]",
        node.control_type_name,
        node.control_type_id,
        aid,
        display_name,
        cls,
        node.is_enabled,
        node.is_offscreen,
        node.patterns.format_summary()
    );
    for child in &node.children {
        format_node_rec(child, depth + 1, in_redacted, out);
    }
}

fn sanitize_single_line(raw: &str) -> String {
    raw.replace(['\r', '\n'], " ")
}

/// Match quality when searching for a `--invoke` target in a UIA tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchTier {
    /// Exact `AutomationId` match (highest priority).
    ExactAutomationId = 0,
    /// Case-insensitive exact `Name` match.
    ExactName = 1,
    /// Case-insensitive substring match on `Name`.
    ContainsName = 2,
}

/// Evaluates whether a node matches `query` (by AutomationId or Name), excluding redacted
/// caption text nodes so caption contents are never matched or acted upon.
#[must_use]
pub fn match_node(node: &UiNode, query: &str) -> Option<MatchTier> {
    let q = query.trim();
    if q.is_empty() || is_caption_text_automation_id(&node.automation_id) {
        return None;
    }
    if !node.automation_id.is_empty() && node.automation_id == q {
        return Some(MatchTier::ExactAutomationId);
    }
    let q_lower = q.to_ascii_lowercase();
    let name_lower = node.name.to_ascii_lowercase();
    if !name_lower.is_empty() && name_lower == q_lower {
        return Some(MatchTier::ExactName);
    }
    if !name_lower.is_empty() && name_lower.contains(&q_lower) {
        return Some(MatchTier::ContainsName);
    }
    None
}

/// Path locating a node inside a [`WindowTreeSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeLocator {
    /// `None` for `main_window`, `Some(idx)` for `popups[idx]`.
    pub popup_index: Option<usize>,
    /// Index path from that root down to the target node.
    pub child_indices: Vec<usize>,
    /// Tier of the match.
    pub tier: MatchTier,
    /// Activation strategy supported by the matched node.
    pub activation: ActivationKind,
}

/// Searches `snapshot` (popups first if `prefer_popups`, then main window) for the best
/// activatable node matching `query`.
#[must_use]
pub fn find_target(snapshot: &WindowTreeSnapshot, query: &str) -> Option<NodeLocator> {
    let mut best: Option<NodeLocator> = None;

    // Search popups first so chained `--invoke` steps naturally target newly opened flyouts.
    for (idx, popup) in snapshot.popups.iter().enumerate() {
        let mut path = Vec::new();
        search_rec(popup, Some(idx), query, &mut path, &mut best);
    }
    let mut main_path = Vec::new();
    search_rec(
        &snapshot.main_window,
        None,
        query,
        &mut main_path,
        &mut best,
    );

    best
}

fn search_rec(
    node: &UiNode,
    popup_index: Option<usize>,
    query: &str,
    path: &mut Vec<usize>,
    best: &mut Option<NodeLocator>,
) {
    // Never search or match inside the captions scroll viewer subtree.
    if is_redacted_subtree_automation_id(&node.automation_id) {
        return;
    }

    if let Some(tier) = match_node(node, query) {
        if let Some(activation) = choose_activation(&node.patterns) {
            let is_better = best.as_ref().is_none_or(|current| tier < current.tier);
            if is_better {
                *best = Some(NodeLocator {
                    popup_index,
                    child_indices: path.clone(),
                    tier,
                    activation,
                });
            }
        }
    }

    for (idx, child) in node.children.iter().enumerate() {
        path.push(idx);
        search_rec(child, popup_index, query, path, best);
        path.pop();
    }
}

/// Resolves a [`NodeLocator`] back to its [`UiNode`] inside `snapshot`.
#[must_use]
pub fn resolve_locator<'a>(
    snapshot: &'a WindowTreeSnapshot,
    locator: &NodeLocator,
) -> Option<&'a UiNode> {
    let mut current = match locator.popup_index {
        None => &snapshot.main_window,
        Some(idx) => snapshot.popups.get(idx)?,
    };
    for &idx in &locator.child_indices {
        current = current.children.get(idx)?;
    }
    Some(current)
}

/// Counts total nodes in a tree.
#[must_use]
pub fn count_nodes(node: &UiNode) -> usize {
    1 + node.children.iter().map(count_nodes).sum::<usize>()
}

/// Counts total nodes across the main window and all popups.
#[must_use]
pub fn count_snapshot_nodes(snapshot: &WindowTreeSnapshot) -> usize {
    count_nodes(&snapshot.main_window) + snapshot.popups.iter().map(count_nodes).sum::<usize>()
}

/// Returns top-level subtrees inside `after.main_window` whose signature was not present
/// in `before.main_window` (useful for highlighting in-window XAML flyouts).
#[must_use]
pub fn find_new_subtrees<'a>(before: &UiNode, after: &'a UiNode) -> Vec<&'a UiNode> {
    let mut existing = HashSet::new();
    collect_signatures(before, &mut existing);
    let mut newly_appeared = Vec::new();
    collect_new_subtrees_rec(after, &existing, &mut newly_appeared);
    newly_appeared
}

fn node_signature(node: &UiNode) -> (i32, String, String, String) {
    (
        node.control_type_id,
        node.automation_id.clone(),
        node.name.clone(),
        node.class_name.clone(),
    )
}

fn collect_signatures(node: &UiNode, out: &mut HashSet<(i32, String, String, String)>) {
    out.insert(node_signature(node));
    for child in &node.children {
        collect_signatures(child, out);
    }
}

fn collect_new_subtrees_rec<'a>(
    node: &'a UiNode,
    existing: &HashSet<(i32, String, String, String)>,
    out: &mut Vec<&'a UiNode>,
) {
    if !existing.contains(&node_signature(node)) {
        out.push(node);
        return;
    }
    for child in &node.children {
        collect_new_subtrees_rec(child, existing, out);
    }
}

/// Backend abstraction enabling full end-to-end testing of `dump` and `dump --invoke` on fake trees.
pub trait ProbeBackend {
    /// Captures the current Live Captions main window tree and same-PID popup windows.
    fn snapshot(&mut self) -> Result<WindowTreeSnapshot, String>;

    /// Activates the element located by `locator` via `locator.activation`.
    fn activate(&mut self, locator: &NodeLocator) -> Result<(), String>;

    /// Closes any open menus/popups (e.g., by sending Esc / collapsing) and restores window state.
    fn close_menus(&mut self, depth: usize);
}

/// Executes `dump` (and optional chained `--invoke` steps), always closing opened menus even on error.
pub fn run_dump_with_backend(
    backend: &mut dyn ProbeBackend,
    invoke_targets: &[String],
) -> Result<String, String> {
    let mut out = String::new();
    let mut initial = backend.snapshot()?;
    redact_snapshot(&mut initial);

    let _ = writeln!(out, "=== LiveCaptions UIA Tree (initial) ===");
    out.push_str(&format_tree(&initial.main_window));
    if !initial.popups.is_empty() {
        for (idx, popup) in initial.popups.iter().enumerate() {
            let _ = writeln!(out, "--- Initial Popup #{idx} ---");
            out.push_str(&format_tree(popup));
        }
    }

    if invoke_targets.is_empty() {
        return Ok(out);
    }

    let mut current = initial;
    let mut opened_steps = 0usize;
    let mut step_error: Option<String> = None;

    for (step_idx, target) in invoke_targets.iter().enumerate() {
        let Some(locator) = find_target(&current, target) else {
            step_error = Some(format!(
                "invoke target #{step_idx} ({target:?}) not found or has no Invoke/ExpandCollapse pattern"
            ));
            break;
        };

        let matched_desc = resolve_locator(&current, &locator)
            .map(|n| {
                format!(
                    "{} aid={:?} name={:?} via {:?}",
                    n.control_type_name, n.automation_id, n.name, locator.activation
                )
            })
            .unwrap_or_else(|| format!("{:?}", locator.activation));

        if let Err(err) = backend.activate(&locator) {
            step_error = Some(format!(
                "failed to activate target #{step_idx} ({target:?}, {matched_desc}): {err}"
            ));
            break;
        }
        opened_steps += 1;

        match backend.snapshot() {
            Ok(mut after) => {
                redact_snapshot(&mut after);
                let _ = writeln!(
                    out,
                    "\n=== After --invoke #{step_idx} ({target:?} -> {matched_desc}) ==="
                );

                let new_subtrees = find_new_subtrees(&current.main_window, &after.main_window);
                if !new_subtrees.is_empty() {
                    let _ = writeln!(out, "--- Newly appeared in-window subtrees ---");
                    for subtree in new_subtrees {
                        out.push_str(&format_tree(subtree));
                    }
                }

                if !after.popups.is_empty() {
                    for (idx, popup) in after.popups.iter().enumerate() {
                        let _ = writeln!(out, "--- Popup Window #{idx} ---");
                        out.push_str(&format_tree(popup));
                    }
                } else {
                    let _ = writeln!(out, "--- Popup Windows: (none) ---");
                }

                current = after;
            }
            Err(err) => {
                step_error = Some(format!(
                    "failed to re-snapshot after activating #{step_idx} ({target:?}): {err}"
                ));
                break;
            }
        }
    }

    if opened_steps > 0 {
        backend.close_menus(opened_steps);
        let _ = writeln!(out, "\n=== Menus closed (steps={opened_steps}) ===");
    }

    if let Some(err) = step_error {
        return Err(format!("{err}\n\nPartial output before failure:\n{out}"));
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_node(
        control_type_id: i32,
        aid: &str,
        name: &str,
        class_name: &str,
        patterns: NodePatterns,
        children: Vec<UiNode>,
    ) -> UiNode {
        UiNode {
            control_type_id,
            control_type_name: control_type_label(control_type_id).to_string(),
            automation_id: aid.to_string(),
            name: name.to_string(),
            class_name: class_name.to_string(),
            is_enabled: true,
            is_offscreen: false,
            patterns,
            children,
        }
    }

    fn fake_initial_window() -> UiNode {
        make_node(
            50032,
            "",
            "Live captions",
            "LiveCaptionsDesktopWindow",
            NodePatterns::default(),
            vec![
                make_node(
                    50020,
                    "CaptionsTextBlock",
                    "SECRET PRIVATE CAPTION TEXT",
                    "TextBlock",
                    NodePatterns::default(),
                    vec![],
                ),
                make_node(
                    50020,
                    "ReadyToCaptionTextBlock",
                    "Ready to caption in English",
                    "TextBlock",
                    NodePatterns::default(),
                    vec![],
                ),
                make_node(
                    50000,
                    "SettingsButton",
                    "Settings",
                    "Button",
                    NodePatterns {
                        invoke: true,
                        ..Default::default()
                    },
                    vec![],
                ),
            ],
        )
    }

    fn fake_settings_popup() -> UiNode {
        make_node(
            50032,
            "",
            "Popup",
            "Xaml_WindowedPopupClass",
            NodePatterns::default(),
            vec![make_node(
                50009,
                "SettingsFlyout",
                "Settings",
                "MenuFlyoutPresenter",
                NodePatterns::default(),
                vec![make_node(
                    50011,
                    "PreferencesMenuItem",
                    "Preferences",
                    "MenuFlyoutSubItem",
                    NodePatterns {
                        expand_collapse: Some(ExpandKind::Collapsed),
                        ..Default::default()
                    },
                    vec![],
                )],
            )],
        )
    }

    fn fake_preferences_submenu_popup() -> UiNode {
        make_node(
            50032,
            "",
            "SubPopup",
            "Xaml_WindowedPopupClass",
            NodePatterns::default(),
            vec![make_node(
                50009,
                "PreferencesSubFlyout",
                "Preferences",
                "MenuFlyoutPresenter",
                NodePatterns::default(),
                vec![make_node(
                    50011,
                    "IncludeMicrophoneMenuItem",
                    "Include microphone audio",
                    "ToggleMenuFlyoutItem",
                    NodePatterns {
                        invoke: true,
                        toggle: Some(ToggleKind::Off),
                        ..Default::default()
                    },
                    vec![],
                )],
            )],
        )
    }

    struct FakeBackend {
        stage: usize,
        activations: Vec<(Option<usize>, Vec<usize>, ActivationKind)>,
        close_calls: Vec<usize>,
    }

    impl FakeBackend {
        fn new() -> Self {
            Self {
                stage: 0,
                activations: Vec::new(),
                close_calls: Vec::new(),
            }
        }
    }

    impl ProbeBackend for FakeBackend {
        fn snapshot(&mut self) -> Result<WindowTreeSnapshot, String> {
            let popups = match self.stage {
                0 => vec![],
                1 => vec![fake_settings_popup()],
                _ => vec![fake_settings_popup(), fake_preferences_submenu_popup()],
            };
            Ok(WindowTreeSnapshot {
                main_window: fake_initial_window(),
                popups,
            })
        }

        fn activate(&mut self, locator: &NodeLocator) -> Result<(), String> {
            self.activations.push((
                locator.popup_index,
                locator.child_indices.clone(),
                locator.activation,
            ));
            self.stage += 1;
            Ok(())
        }

        fn close_menus(&mut self, depth: usize) {
            self.close_calls.push(depth);
            self.stage = 0;
        }
    }

    #[test]
    fn dump_redacts_caption_text_and_lists_patterns() {
        let mut backend = FakeBackend::new();
        let out = run_dump_with_backend(&mut backend, &[]).expect("dump succeeds");

        assert!(
            !out.contains("SECRET PRIVATE CAPTION TEXT"),
            "caption text must never appear in dump output"
        );
        assert!(
            !out.contains("Ready to caption"),
            "ready guidance text must also be redacted"
        );
        assert!(out.contains("CaptionsTextBlock"));
        assert!(out.contains("[REDACTED len=27]"));
        assert!(out.contains("SettingsButton"));
        assert!(out.contains("patterns=[Invoke]"));
        assert!(backend.close_calls.is_empty());
    }

    #[test]
    fn dump_chained_invoke_opens_popups_and_always_closes_menus() {
        let mut backend = FakeBackend::new();
        let targets = vec!["SettingsButton".to_string(), "Preferences".to_string()];
        let out = run_dump_with_backend(&mut backend, &targets).expect("chained invoke succeeds");

        assert_eq!(backend.activations.len(), 2);
        assert_eq!(backend.activations[0].2, ActivationKind::Invoke);
        assert_eq!(backend.activations[1].2, ActivationKind::Expand);
        assert_eq!(backend.close_calls, vec![2]);

        assert!(out.contains("IncludeMicrophoneMenuItem"));
        assert!(out.contains("Include microphone audio"));
        assert!(out.contains("Toggle(Off)"));
        assert!(!out.contains("SECRET PRIVATE CAPTION TEXT"));
    }

    #[test]
    fn dump_invoke_still_closes_opened_menu_when_second_target_missing() {
        let mut backend = FakeBackend::new();
        let targets = vec!["SettingsButton".to_string(), "NonExistentItem".to_string()];
        let err = run_dump_with_backend(&mut backend, &targets).expect_err("missing target fails");

        assert!(err.contains("NonExistentItem"));
        assert_eq!(
            backend.close_calls,
            vec![1],
            "previously opened menu must still be closed on error"
        );
    }

    #[test]
    fn match_priority_prefers_exact_automation_id_over_name_and_skips_caption_nodes() {
        let snapshot = WindowTreeSnapshot {
            main_window: fake_initial_window(),
            popups: vec![fake_settings_popup()],
        };
        // Never matches redacted caption text even if queried directly.
        assert!(find_target(&snapshot, "SECRET").is_none());

        let by_aid = find_target(&snapshot, "SettingsButton").expect("find by aid");
        assert_eq!(by_aid.tier, MatchTier::ExactAutomationId);
        assert_eq!(by_aid.activation, ActivationKind::Invoke);

        let by_name = find_target(&snapshot, "preferences").expect("find by name");
        assert_eq!(by_name.tier, MatchTier::ExactName);
        assert_eq!(by_name.popup_index, Some(0));
        assert_eq!(by_name.activation, ActivationKind::Expand);
    }

    #[test]
    fn find_new_subtrees_detects_in_window_flyout_additions() {
        let before = fake_initial_window();
        let mut after = fake_initial_window();
        after.children.push(make_node(
            50009,
            "InWindowMenu",
            "Settings",
            "MenuFlyoutPresenter",
            NodePatterns::default(),
            vec![],
        ));

        let diff = find_new_subtrees(&before, &after);
        assert_eq!(diff.len(), 1);
        assert_eq!(diff[0].automation_id, "InWindowMenu");
    }

    #[test]
    fn dump_redacts_captions_scroll_viewer_and_entire_subtree() {
        struct ScrollViewerBackend;
        impl ProbeBackend for ScrollViewerBackend {
            fn snapshot(&mut self) -> Result<WindowTreeSnapshot, String> {
                Ok(WindowTreeSnapshot {
                    main_window: make_node(
                        50032,
                        "",
                        "라이브 캡션",
                        "LiveCaptionsDesktopWindow",
                        NodePatterns::default(),
                        vec![
                            make_node(
                                50033,
                                "CaptionsScrollViewer",
                                "SECRET SCROLL VIEWER TEXT",
                                "ScrollViewer",
                                NodePatterns::default(),
                                vec![
                                    make_node(
                                        50020,
                                        "CaptionsTextBlock",
                                        "SECRET CAPTION LINE",
                                        "TextBlock",
                                        NodePatterns::default(),
                                        vec![],
                                    ),
                                    make_node(
                                        50020,
                                        "",
                                        "SECRET UNNAMED CHILD CAPTION",
                                        "TextBlock",
                                        NodePatterns::default(),
                                        vec![],
                                    ),
                                ],
                            ),
                            make_node(
                                50000,
                                "SettingsButton",
                                "설정",
                                "Button",
                                NodePatterns {
                                    invoke: true,
                                    ..Default::default()
                                },
                                vec![],
                            ),
                        ],
                    ),
                    popups: vec![],
                })
            }

            fn activate(&mut self, _locator: &NodeLocator) -> Result<(), String> {
                Ok(())
            }

            fn close_menus(&mut self, _depth: usize) {}
        }

        let mut backend = ScrollViewerBackend;
        let out = run_dump_with_backend(&mut backend, &[]).expect("dump succeeds");
        assert!(!out.contains("SECRET SCROLL VIEWER TEXT"));
        assert!(!out.contains("SECRET CAPTION LINE"));
        assert!(!out.contains("SECRET UNNAMED CHILD CAPTION"));
        assert!(out.contains("CaptionsScrollViewer"));
        assert!(out.contains("[REDACTED len=25]"));
        assert!(out.contains("[REDACTED len=19]"));
        assert!(out.contains("[REDACTED len=28]"));
        assert!(out.contains("설정"));
    }
}
