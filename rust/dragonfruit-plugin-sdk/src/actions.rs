//! Actions contract v2 (`raycraft.actions`, contract version 2): a plugin
//! describes a menu of actions with typed options in its manifest, RayCraft
//! starts one action per job and shows typed result blocks.
//!
//! Both sides use the checks in this module: the host before it starts a job
//! and when blocks arrive, the plugin before it sends. Nothing here renders,
//! runs or follows anything the plugin sends; every text is plain text.
//!
//! ```text
//! → {"type":"hello",…,"features":["sceneRead","actions2"]}
//! → {"type":"job","id":7,"jobId":"…","kind":"action","params":{"action":"geometry.check","options":{…},"scope":{"kind":"all"},…}}
//! ← {"type":"resultBlock","id":7,"block":{"type":"metrics","id":"m1","items":[…]}}
//! ← {"type":"jobDone","id":7,"sceneRevision":42,"summary":{…}}
//! ```

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::read::JobRequest;

/// `actions.contractVersion` this SDK speaks.
pub const ACTIONS_CONTRACT_VERSION: u64 = 2;
/// Host feature in `hello.features`: actions, `resultBlock`, scope `none`.
pub const FEATURE_ACTIONS: &str = "actions2";
/// Later host features an action may name in `needs` (not served in step 3).
pub const FEATURE_PREVIEW: &str = "actions2.preview";
pub const FEATURE_BULK: &str = "actions2.bulk";
pub const FEATURE_PROPOSALS: &str = "actions2.proposals";
/// `job.kind` of an action run.
pub const JOB_KIND_ACTION: &str = "action";
/// `job.kind` of a short job that only answers one `choices` block.
pub const JOB_KIND_CHOICES: &str = "choices";

pub mod limits {
    use std::time::Duration;
    /// The `actions` manifest field as JSON: a quarter of the 1 MiB manifest cap.
    pub const MAX_ACTIONS_BYTES: usize = 256 * 1024;
    pub const MAX_GROUPS: usize = 16;
    pub const MAX_ACTIONS: usize = 64;
    pub const MAX_OPTIONS: usize = 32;
    pub const MAX_CHOICES: usize = 32;
    pub const MIN_CHOICES: usize = 2;
    pub const MAX_NEEDS: usize = 8;
    pub const MAX_ID_CHARS: usize = 48;
    pub const MAX_ORDER: u64 = 9999;
    pub const MAX_TITLE_CHARS: usize = 48;
    pub const MAX_SUBTITLE_CHARS: usize = 120;
    pub const MAX_LABEL_CHARS: usize = 48;
    pub const MAX_HELP_CHARS: usize = 400;
    pub const MAX_CONFIRM_CHARS: usize = 200;
    pub const MAX_PROGRESS_LABEL_CHARS: usize = 80;
    pub const MIN_TIMEOUT_S: u64 = 10;
    pub const MAX_TIMEOUT_S: u64 = 1800;
    pub const MAX_TEXT_OPTION_CHARS: u64 = 500;
    pub const MAX_NUMBER_DECIMALS: u64 = 4;
    pub const MAX_INTEGER_ABS: i64 = 1 << 31;
    pub const MAX_PROFILE_ID_CHARS: usize = 128;
    /// `job.params.options` as JSON.
    pub const MAX_OPTIONS_BYTES: usize = 64 * 1024;
    /// One attachment (`printSettings`) as JSON; at most one per job.
    pub const MAX_ATTACHMENT_BYTES: usize = 64 * 1024;
    pub const MAX_ATTACHMENTS: usize = 1;
    /// One `resultBlock` message.
    pub const MAX_BLOCK_MESSAGE_BYTES: usize = 1024 * 1024;
    pub const MAX_BLOCKS: usize = 64;
    /// All `resultBlock` messages of one job together.
    pub const MAX_BLOCKS_TOTAL_BYTES: usize = 8 * 1024 * 1024;
    pub const MAX_BLOCK_TITLE_CHARS: usize = 80;
    pub const MAX_METRICS: usize = 64;
    pub const MAX_METRIC_DECIMALS: u64 = 6;
    pub const MAX_UNIT_CHARS: usize = 16;
    pub const MAX_FINDINGS: usize = 500;
    pub const MAX_FINDING_CHARS: usize = 400;
    pub const MAX_COLUMNS: usize = 16;
    pub const MAX_ROWS: usize = 1000;
    pub const MAX_CELL_CHARS: usize = 200;
    pub const MAX_LINES: usize = 8;
    pub const MAX_POINTS: usize = 20_000;
    pub const MAX_THRESHOLDS: usize = 8;
    pub const MAX_PARAGRAPHS: usize = 20;
    pub const MAX_PARAGRAPH_CHARS: usize = 4000;
    pub const MAX_CHOICE_ITEMS: usize = 200;
    pub const MAX_CHOICE_VALUE_CHARS: usize = 64;
    pub const MAX_CHOICE_LABEL_CHARS: usize = 80;
    /// Deadline of a `choices` job.
    pub const CHOICES_TIMEOUT: Duration = Duration::from_secs(15);
}

/// Codes of the actions contract.
pub mod codes {
    /// Plugin, in `jobDone.code`: the action id is not one it knows.
    pub const UNKNOWN_ACTION: &str = "unknown-action";
    /// Plugin, in `jobDone.code`: an option failed the plugin's own check.
    pub const INVALID_OPTIONS: &str = "invalid-options";
    /// Plugin, in `jobDone.code`: nothing stored in the plugin's data folder yet.
    pub const NO_HISTORY: &str = "no-history";
    /// Plugin, in `jobDone.code`: an option value the plugin cannot handle.
    pub const UNSUPPORTED_OPTION: &str = "unsupported-option";
    /// The plugin codes above, for "is this code known".
    pub const PLUGIN_CODES: [&str; 4] = [UNKNOWN_ACTION, INVALID_OPTIONS, NO_HISTORY, UNSUPPORTED_OPTION];
    /// Host: a block message, the block count or the block total is too large.
    pub const RESULT_TOO_LARGE: &str = "result-too-large";
    pub const TOO_MANY_BLOCKS: &str = "too-many-blocks";
    /// Host: one block broke the contract and was dropped.
    pub const INVALID_BLOCK: &str = "invalid-block";
    /// Host: the manifest's `actions` field is unusable; the menu is hidden.
    pub const ACTIONS_MANIFEST_INVALID: &str = "actions-manifest-invalid";
    /// Host: a start was refused because of an attachment.
    pub const INVALID_ATTACHMENT: &str = "invalid-attachment";
}

pub const ICONS: [&str; 21] = [
    "dot", "cube", "orient", "support", "hole", "hollow", "layers", "variants", "plate", "history",
    "feedback", "forecast", "diagnose", "model", "recommend", "drift", "calibrate", "template",
    "repair", "warning", "settings",
];
pub const UNITS: [&str; 19] = [
    "mm", "um", "mm2", "mm3", "ml", "g", "deg", "rad", "s", "min", "h", "pct", "mm_s", "mm_min",
    "layers", "count", "mw_cm2", "n", "none",
];
pub const CATEGORIES: [&str; 4] = ["analysis", "proposal", "history", "input"];
pub const SCOPES: [&str; 4] = ["all", "plates", "models", "none"];
pub const REQUIRES: [&str; 3] = ["sceneRead", "meshRead", "pluginData"];
pub const OPTION_TYPES: [&str; 6] = ["toggle", "choice", "number", "integer", "text", "profile"];
pub const PROFILE_SOURCES: [&str; 3] = ["host.printer", "host.resin", "plugin.list"];
pub const ATTACHMENTS: [&str; 1] = ["printSettings"];
/// Block types a step-3 host shows.
pub const BLOCK_TYPES: [&str; 6] = ["metrics", "findings", "table", "series", "text", "choices"];
/// Block types fixed by the contract for later steps; hidden until then.
pub const LATER_BLOCK_TYPES: [&str; 5] = ["markers", "supports", "holes", "orientation", "proposal"];
pub const RATINGS: [&str; 4] = ["ok", "warn", "bad", "info"];
pub const SEVERITIES: [&str; 3] = ["info", "warning", "error"];

// ------------------------------------------------------------ helpers ----

/// `^[a-z][a-z0-9._-]{0,47}$`
pub fn is_action_id(id: &str) -> bool {
    let mut chars = id.chars();
    matches!(chars.next(), Some('a'..='z'))
        && id.chars().count() <= limits::MAX_ID_CHARS
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

fn is_choice_value(value: &str) -> bool {
    !value.is_empty()
        && value.chars().count() <= limits::MAX_CHOICE_VALUE_CHARS
        && value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'))
}

/// Plain text: no control characters, `\n` only where `newlines`.
fn plain(text: &str, newlines: bool) -> bool {
    text.chars().all(|c| !c.is_control() || (newlines && c == '\n'))
}

fn check_plain(text: &str, max: usize, newlines: bool) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("is empty".into());
    }
    let count = text.chars().count();
    if count > max {
        return Err(format!("has {count} characters, at most {max}"));
    }
    if !plain(text, newlines) {
        return Err("contains control characters".into());
    }
    Ok(())
}

/// A text in both languages: `{"en": "…", "de": "…"}`, both required.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Text2 {
    pub en: String,
    pub de: String,
}

impl Text2 {
    pub fn new(en: &str, de: &str) -> Self {
        Self { en: en.into(), de: de.into() }
    }
    /// The text for `locale` (`de` or else English).
    pub fn pick(&self, locale: &str) -> &str {
        if locale == "de" { &self.de } else { &self.en }
    }
}

fn text2(value: Option<&Value>, max: usize, newlines: bool, at: &str, problems: &mut Vec<String>) -> Option<Text2> {
    let Some(object) = value.and_then(Value::as_object) else {
        problems.push(format!("{at}: needs {{\"en\", \"de\"}}"));
        return None;
    };
    let mut ok = true;
    for lang in ["en", "de"] {
        match object.get(lang).and_then(Value::as_str) {
            Some(text) => {
                if let Err(why) = check_plain(text, max, newlines) {
                    problems.push(format!("{at}.{lang} {why}"));
                    ok = false;
                }
            }
            None => {
                problems.push(format!("{at}.{lang} missing"));
                ok = false;
            }
        }
    }
    ok.then(|| Text2::new(object["en"].as_str().unwrap_or(""), object["de"].as_str().unwrap_or("")))
}

fn opt_text2(value: Option<&Value>, max: usize, at: &str, problems: &mut Vec<String>) -> Option<Text2> {
    match value {
        None | Some(Value::Null) => None,
        some => text2(some, max, false, at, problems),
    }
}

fn whole(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64)
}

fn string_list(value: Option<&Value>, at: &str, problems: &mut Vec<String>) -> Vec<String> {
    match value {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| {
                let text = item.as_str().map(str::to_string);
                if text.is_none() {
                    problems.push(format!("{at}: entries must be strings"));
                }
                text
            })
            .collect(),
        Some(_) => {
            problems.push(format!("{at} must be a list"));
            Vec::new()
        }
    }
}

// --------------------------------------------------------------- menu ----

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuGroup {
    pub id: String,
    pub order: u64,
    pub title: Text2,
}

/// One action as the host's UI needs it. `options` are the declarations as
/// checked (plain JSON, see the contract §3.1).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuAction {
    pub id: String,
    pub group: String,
    pub order: u64,
    pub icon: String,
    pub title: Text2,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<Text2>,
    pub category: String,
    pub requires: Vec<String>,
    pub scopes: Vec<String>,
    pub default_scope: String,
    pub timeout_s: u64,
    pub needs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<Text2>,
    pub accepts: Vec<String>,
    pub options: Vec<Value>,
    /// Shown but not startable (for example an option type this host does
    /// not know). English, for the UI's detail text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<String>,
}

impl MenuAction {
    /// `true` when the action never reads the scene (`scopes: ["none"]`).
    pub fn sceneless(&self) -> bool {
        self.scopes.iter().all(|scope| scope == "none")
    }
}

/// An action left out of the menu, with the reason (for the log).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HiddenAction {
    pub id: String,
    pub reason: String,
}

/// The checked menu: groups and visible actions in display order.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Menu {
    pub groups: Vec<MenuGroup>,
    pub actions: Vec<MenuAction>,
    pub hidden: Vec<HiddenAction>,
}

impl Menu {
    pub fn action(&self, id: &str) -> Option<&MenuAction> {
        self.actions.iter().find(|action| action.id == id)
    }
}

/// Checks the manifest field `actions`. `capabilities` are the manifest's
/// (`sceneRead`, `meshRead`, …), `host_features` the features this host
/// serves (`actions2`, later `actions2.preview` …).
///
/// `Err` = the whole field is unusable (`actions-manifest-invalid`): the host
/// hides the menu and never refuses the package for it. Soft problems hide or
/// lock single actions and land in [`Menu::hidden`] / [`MenuAction::locked`].
pub fn parse_menu(actions: &Value, capabilities: &[&str], host_features: &[&str]) -> Result<Menu, Vec<String>> {
    let mut problems = Vec::new();
    let size = serde_json::to_vec(actions).map(|bytes| bytes.len()).unwrap_or(usize::MAX);
    if size > limits::MAX_ACTIONS_BYTES {
        return Err(vec![format!("actions is {size} bytes, at most {}", limits::MAX_ACTIONS_BYTES)]);
    }
    let Some(root) = actions.as_object() else {
        return Err(vec!["actions must be an object".into()]);
    };
    if whole(root.get("contractVersion")) != Some(ACTIONS_CONTRACT_VERSION) {
        return Err(vec![format!("actions.contractVersion must be {ACTIONS_CONTRACT_VERSION}")]);
    }
    let (Some(groups), Some(items)) = (
        root.get("groups").and_then(Value::as_array),
        root.get("items").and_then(Value::as_array),
    ) else {
        return Err(vec!["actions.groups and actions.items must be lists".into()]);
    };
    if groups.len() > limits::MAX_GROUPS {
        problems.push(format!("{} groups, at most {}", groups.len(), limits::MAX_GROUPS));
    }
    if items.len() > limits::MAX_ACTIONS {
        problems.push(format!("{} actions, at most {}", items.len(), limits::MAX_ACTIONS));
    }
    if !problems.is_empty() {
        return Err(problems);
    }

    let mut menu_groups = Vec::new();
    let mut group_ids = HashSet::new();
    for (index, group) in groups.iter().enumerate() {
        let at = format!("groups[{index}]");
        let id = group.get("id").and_then(Value::as_str).unwrap_or("");
        if !is_action_id(id) {
            problems.push(format!("{at}.id '{id}' is not a valid id"));
            continue;
        }
        if !group_ids.insert(id.to_string()) {
            problems.push(format!("{at}.id '{id}' is used twice"));
        }
        let order = order_of(group.get("order"), &at, &mut problems);
        if let Some(title) = text2(group.get("title"), limits::MAX_TITLE_CHARS, false, &format!("{at}.title"), &mut problems) {
            menu_groups.push((index, MenuGroup { id: id.into(), order, title }));
        }
    }

    let mut actions_out = Vec::new();
    let mut hidden = Vec::new();
    let mut action_ids = HashSet::new();
    for (index, item) in items.iter().enumerate() {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("");
        if !is_action_id(id) {
            problems.push(format!("items[{index}].id '{id}' is not a valid id"));
            continue;
        }
        if !action_ids.insert(id.to_string()) {
            problems.push(format!("action '{id}' is declared twice"));
            continue;
        }
        match parse_action(item, id, capabilities, &mut problems) {
            Some(mut action) => {
                let reason = if !group_ids.contains(&action.group) {
                    Some(format!("group '{}' is not declared", action.group))
                } else if !CATEGORIES.contains(&action.category.as_str()) {
                    Some(format!("category '{}' is unknown", action.category))
                } else if let Some(missing) = action.needs.iter().find(|need| !host_features.contains(&need.as_str())) {
                    Some(format!("needs host feature '{missing}'"))
                } else if action.category == "proposal" && !host_features.contains(&FEATURE_PROPOSALS) {
                    Some(format!("category proposal needs host feature '{FEATURE_PROPOSALS}'"))
                } else {
                    None
                };
                if let Some(reason) = reason {
                    hidden.push(HiddenAction { id: id.into(), reason });
                } else {
                    if !ICONS.contains(&action.icon.as_str()) {
                        action.icon = "dot".into();
                    }
                    actions_out.push((index, action));
                }
            }
            None => {}
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    menu_groups.sort_by_key(|(index, group)| (group.order, *index));
    actions_out.sort_by_key(|(index, action)| (action.order, *index));
    Ok(Menu {
        groups: menu_groups.into_iter().map(|(_, group)| group).collect(),
        actions: actions_out.into_iter().map(|(_, action)| action).collect(),
        hidden,
    })
}

fn order_of(value: Option<&Value>, at: &str, problems: &mut Vec<String>) -> u64 {
    match value {
        None | Some(Value::Null) => 0,
        Some(value) => match value.as_u64().filter(|order| *order <= limits::MAX_ORDER) {
            Some(order) => order,
            None => {
                problems.push(format!("{at}.order must be a whole number 0..={}", limits::MAX_ORDER));
                0
            }
        },
    }
}

fn parse_action(item: &Value, id: &str, capabilities: &[&str], problems: &mut Vec<String>) -> Option<MenuAction> {
    let at = format!("action '{id}'");
    let before = problems.len();
    let group = item.get("group").and_then(Value::as_str).unwrap_or("").to_string();
    let order = order_of(item.get("order"), &at, problems);
    let icon = item.get("icon").and_then(Value::as_str).unwrap_or("dot").to_string();
    let title = text2(item.get("title"), limits::MAX_TITLE_CHARS, false, &format!("{at}.title"), problems);
    let subtitle = opt_text2(item.get("subtitle"), limits::MAX_SUBTITLE_CHARS, &format!("{at}.subtitle"), problems);
    let category = item.get("category").and_then(Value::as_str).unwrap_or("").to_string();
    let requires = string_list(item.get("requires"), &format!("{at}.requires"), problems);
    for need in &requires {
        if !REQUIRES.contains(&need.as_str()) {
            problems.push(format!("{at}.requires: '{need}' is unknown"));
        } else if need != "pluginData" && !capabilities.contains(&need.as_str()) {
            problems.push(format!("{at}.requires '{need}' but the manifest does not declare it"));
        }
    }
    let scopes = string_list(item.get("scopes"), &format!("{at}.scopes"), problems);
    if scopes.is_empty() {
        problems.push(format!("{at}.scopes must name at least one scope"));
    }
    for scope in &scopes {
        if !SCOPES.contains(&scope.as_str()) {
            problems.push(format!("{at}.scopes: '{scope}' is unknown"));
        }
    }
    let sceneless = scopes.iter().any(|scope| scope == "none");
    if sceneless && scopes.len() != 1 {
        problems.push(format!("{at}: scope none must stand alone"));
    }
    if sceneless && requires.iter().any(|need| need == "sceneRead" || need == "meshRead") {
        problems.push(format!("{at}: scope none cannot require sceneRead or meshRead"));
    }
    let default_scope = item
        .get("defaultScope")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| scopes.first().cloned().unwrap_or_default());
    if !scopes.contains(&default_scope) {
        problems.push(format!("{at}.defaultScope '{default_scope}' is not in scopes"));
    }
    let timeout_s = match item.get("timeoutS") {
        None | Some(Value::Null) => limits::MAX_TIMEOUT_S,
        Some(value) => match value.as_u64().filter(|s| (limits::MIN_TIMEOUT_S..=limits::MAX_TIMEOUT_S).contains(s)) {
            Some(seconds) => seconds,
            None => {
                problems.push(format!("{at}.timeoutS must be {}..={}", limits::MIN_TIMEOUT_S, limits::MAX_TIMEOUT_S));
                limits::MAX_TIMEOUT_S
            }
        },
    };
    let needs = string_list(item.get("needs"), &format!("{at}.needs"), problems);
    if needs.len() > limits::MAX_NEEDS {
        problems.push(format!("{at}.needs has {} entries, at most {}", needs.len(), limits::MAX_NEEDS));
    }
    let confirm = opt_text2(item.get("confirm"), limits::MAX_CONFIRM_CHARS, &format!("{at}.confirm"), problems);
    let accepts = string_list(item.get("accepts"), &format!("{at}.accepts"), problems);
    let raw_options = match item.get("options") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(list)) => list.clone(),
        Some(_) => {
            problems.push(format!("{at}.options must be a list"));
            Vec::new()
        }
    };
    if raw_options.len() > limits::MAX_OPTIONS {
        problems.push(format!("{at} has {} options, at most {}", raw_options.len(), limits::MAX_OPTIONS));
    }
    let mut locked = None;
    let mut seen: HashMap<String, Value> = HashMap::new();
    for option in &raw_options {
        match check_option_decl(option, &seen, &at, problems) {
            DeclCheck::Known(id) => {
                seen.insert(id, option.clone());
            }
            DeclCheck::UnknownType(id, kind) => {
                seen.insert(id, option.clone());
                locked.get_or_insert(format!("option type '{kind}' needs a newer RayCraft"));
            }
            DeclCheck::Invalid => {}
        }
    }
    if problems.len() > before {
        return None;
    }
    Some(MenuAction {
        id: id.into(),
        group,
        order,
        icon,
        title: title?,
        subtitle,
        category,
        requires,
        scopes,
        default_scope,
        timeout_s,
        needs,
        confirm,
        accepts,
        options: raw_options,
        locked,
    })
}

enum DeclCheck {
    Known(String),
    UnknownType(String, String),
    Invalid,
}

fn finite(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|x| x.is_finite())
}

fn check_option_decl(option: &Value, earlier: &HashMap<String, Value>, action: &str, problems: &mut Vec<String>) -> DeclCheck {
    let before = problems.len();
    let id = option.get("id").and_then(Value::as_str).unwrap_or("");
    let at = format!("{action} option '{id}'");
    if !is_action_id(id) {
        problems.push(format!("{at}: not a valid id"));
        return DeclCheck::Invalid;
    }
    if earlier.contains_key(id) {
        problems.push(format!("{at}: declared twice"));
        return DeclCheck::Invalid;
    }
    let kind = option.get("type").and_then(Value::as_str).unwrap_or("");
    text2(option.get("label"), limits::MAX_LABEL_CHARS, false, &format!("{at}.label"), problems);
    opt_text2(option.get("help"), limits::MAX_HELP_CHARS, &format!("{at}.help"), problems);
    for flag in ["required", "remember", "multiline"] {
        if option.get(flag).is_some_and(|v| !v.is_boolean()) {
            problems.push(format!("{at}.{flag} must be true or false"));
        }
    }
    if let Some(condition) = option.get("visibleIf") {
        let target = condition.get("option").and_then(Value::as_str).unwrap_or("");
        if !earlier.contains_key(target) {
            problems.push(format!("{at}.visibleIf names '{target}', which is not an earlier option"));
        }
        let equals = condition.get("equals").is_some();
        let within = condition.get("in").and_then(Value::as_array).is_some();
        if equals == within {
            problems.push(format!("{at}.visibleIf needs exactly one of equals or in"));
        }
    }
    if !OPTION_TYPES.contains(&kind) {
        if kind.is_empty() {
            problems.push(format!("{at}: type missing"));
            return DeclCheck::Invalid;
        }
        return if problems.len() > before { DeclCheck::Invalid } else { DeclCheck::UnknownType(id.into(), kind.into()) };
    }
    match kind {
        "choice" => match option.get("choices").and_then(Value::as_array) {
            Some(choices) if (limits::MIN_CHOICES..=limits::MAX_CHOICES).contains(&choices.len()) => {
                let mut values = HashSet::new();
                for choice in choices {
                    let value = choice.get("value").and_then(Value::as_str).unwrap_or("");
                    if !is_action_id(value) || !values.insert(value) {
                        problems.push(format!("{at}: choice value '{value}' is invalid or repeated"));
                    }
                    text2(choice.get("label"), limits::MAX_LABEL_CHARS, false, &format!("{at} choice '{value}'"), problems);
                }
            }
            _ => problems.push(format!("{at}: choices needs {}..={} entries", limits::MIN_CHOICES, limits::MAX_CHOICES)),
        },
        "number" => {
            let (min, max, step) = (finite(option.get("min")), finite(option.get("max")), finite(option.get("step")));
            match (min, max, step) {
                (Some(min), Some(max), Some(step)) if min < max && step > 0.0 => {}
                _ => problems.push(format!("{at}: number needs finite min < max and step > 0")),
            }
            if option.get("decimals").is_some_and(|d| d.as_u64().is_none_or(|d| d > limits::MAX_NUMBER_DECIMALS)) {
                problems.push(format!("{at}.decimals must be 0..={}", limits::MAX_NUMBER_DECIMALS));
            }
            if option.get("unit").is_some_and(|unit| unit.as_str().is_none_or(|u| u.chars().count() > limits::MAX_UNIT_CHARS)) {
                problems.push(format!("{at}.unit must be a short string"));
            }
        }
        "integer" => {
            let bound = |key: &str| option.get(key).and_then(Value::as_i64).filter(|v| v.abs() <= limits::MAX_INTEGER_ABS);
            match (bound("min"), bound("max")) {
                (Some(min), Some(max)) if min <= max => {}
                _ => problems.push(format!("{at}: integer needs whole min <= max within ±2^31")),
            }
        }
        "text" => {
            if whole(option.get("maxLength")).is_none_or(|n| n == 0 || n > limits::MAX_TEXT_OPTION_CHARS) {
                problems.push(format!("{at}.maxLength must be 1..={}", limits::MAX_TEXT_OPTION_CHARS));
            }
        }
        "profile" => {
            let source = option.get("source").and_then(Value::as_str).unwrap_or("");
            if !PROFILE_SOURCES.contains(&source) {
                problems.push(format!("{at}.source '{source}' is unknown"));
            }
            if source == "plugin.list" && !option.get("listId").and_then(Value::as_str).is_some_and(is_action_id) {
                problems.push(format!("{at}: plugin.list needs a listId"));
            }
        }
        _ => {}
    }
    if problems.len() > before {
        return DeclCheck::Invalid;
    }
    // The default must pass the same check as a value from the UI.
    match option.get("default") {
        None | Some(Value::Null) if kind == "profile" => {}
        None => problems.push(format!("{at}: default missing")),
        Some(default) => {
            if let Err(why) = check_value(option, default) {
                problems.push(format!("{at}: default {why}"));
            }
        }
    }
    if problems.len() > before { DeclCheck::Invalid } else { DeclCheck::Known(id.into()) }
}

/// Checks one option value against its (already checked) declaration and
/// returns the normalised value (numbers snapped to the step grid).
fn check_value(option: &Value, value: &Value) -> Result<Value, String> {
    let kind = option.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "toggle" => value.as_bool().map(Value::Bool).ok_or_else(|| "must be true or false".into()),
        "choice" => {
            let picked = value.as_str().ok_or("must be one of the choices")?;
            let known = option["choices"].as_array().into_iter().flatten().any(|choice| choice["value"] == picked);
            if known { Ok(value.clone()) } else { Err(format!("'{picked}' is not one of the choices")) }
        }
        "number" => {
            let x = value.as_f64().filter(|x| x.is_finite()).ok_or("must be a number")?;
            let (min, max, step) = (option["min"].as_f64().unwrap_or(0.0), option["max"].as_f64().unwrap_or(0.0), option["step"].as_f64().unwrap_or(1.0));
            if x < min || x > max {
                return Err(format!("{x} is outside {min}..={max}"));
            }
            let k = (x - min) / step;
            if (k - k.round()).abs() > 1e-9 * k.abs().max(1.0) {
                return Err(format!("{x} is not on the step {step} from {min}"));
            }
            let snapped = (min + k.round() * step).clamp(min, max);
            serde_json::Number::from_f64(snapped).map(Value::Number).ok_or_else(|| "must be finite".into())
        }
        "integer" => {
            let n = value.as_i64().ok_or("must be a whole number")?;
            let (min, max) = (option["min"].as_i64().unwrap_or(0), option["max"].as_i64().unwrap_or(0));
            if n < min || n > max { Err(format!("{n} is outside {min}..={max}")) } else { Ok(value.clone()) }
        }
        "text" => {
            let text = value.as_str().ok_or("must be text")?;
            let max = option["maxLength"].as_u64().unwrap_or(0) as usize;
            let multiline = option.get("multiline").and_then(Value::as_bool).unwrap_or(false);
            if text.chars().count() > max {
                return Err(format!("is longer than {max} characters"));
            }
            if !plain(text, multiline) {
                return Err("contains control characters".into());
            }
            Ok(value.clone())
        }
        "profile" => {
            if value.is_null() {
                return if option.get("required").and_then(Value::as_bool).unwrap_or(true) {
                    Err("a profile is required".into())
                } else {
                    Ok(Value::Null)
                };
            }
            let source = value.get("source").and_then(Value::as_str);
            let id = value.get("id").and_then(Value::as_str).unwrap_or("");
            if source != option.get("source").and_then(Value::as_str) {
                return Err("source does not match the declaration".into());
            }
            if id.is_empty() || id.chars().count() > limits::MAX_PROFILE_ID_CHARS || !plain(id, false) {
                return Err("needs a plain profile id".into());
            }
            Ok(serde_json::json!({ "source": source, "id": id }))
        }
        other => Err(format!("type '{other}' is unknown")),
    }
}

/// Checks the options of one start against the action's declarations, on
/// either side. Invisible options (`visibleIf`) are dropped, missing visible
/// ones get their default, unknown keys are ignored. Returns the object the
/// host sends as `job.params.options`.
pub fn check_options(action: &MenuAction, values: &Value) -> Result<Map<String, Value>, Vec<String>> {
    if let Some(reason) = &action.locked {
        return Err(vec![format!("action '{}' is locked: {reason}", action.id)]);
    }
    let empty = Map::new();
    let given = match values {
        Value::Null => &empty,
        Value::Object(map) => map,
        _ => return Err(vec!["options must be an object".into()]),
    };
    if serde_json::to_vec(values).map(|b| b.len()).unwrap_or(usize::MAX) > limits::MAX_OPTIONS_BYTES {
        return Err(vec![format!("options above {} bytes", limits::MAX_OPTIONS_BYTES)]);
    }
    let mut out = Map::new();
    let mut problems = Vec::new();
    for option in &action.options {
        let id = option["id"].as_str().unwrap_or("");
        if let Some(condition) = option.get("visibleIf") {
            let target = condition["option"].as_str().unwrap_or("");
            let Some(current) = out.get(target) else {
                continue; // the option it depends on is itself invisible
            };
            let visible = match (condition.get("equals"), condition.get("in").and_then(Value::as_array)) {
                (Some(equals), _) => current == equals,
                (_, Some(list)) => list.contains(current),
                _ => false,
            };
            if !visible {
                continue;
            }
        }
        let value = match given.get(id) {
            Some(value) => value,
            None => match option.get("default") {
                Some(default) => default,
                None => &Value::Null,
            },
        };
        match check_value(option, value) {
            Ok(value) => {
                out.insert(id.to_string(), value);
            }
            Err(why) => problems.push(format!("option '{id}' {why}")),
        }
    }
    if problems.is_empty() { Ok(out) } else { Err(problems) }
}

/// Checks `job.params.attachments` against what the action accepts.
pub fn check_attachments(action: &MenuAction, attachments: &Value) -> Result<(), String> {
    let list = match attachments {
        Value::Null => return Ok(()),
        Value::Array(list) => list,
        _ => return Err("attachments must be a list".into()),
    };
    if list.len() > limits::MAX_ATTACHMENTS {
        return Err(format!("at most {} attachment", limits::MAX_ATTACHMENTS));
    }
    for attachment in list {
        let kind = attachment.get("kind").and_then(Value::as_str).unwrap_or("");
        if !ATTACHMENTS.contains(&kind) {
            return Err(format!("attachment kind '{kind}' is unknown"));
        }
        if !action.accepts.iter().any(|accepted| accepted == kind) {
            return Err(format!("action '{}' does not accept '{kind}'", action.id));
        }
        if kind == "printSettings" && !(attachment.get("printer").is_some_and(Value::is_object) && attachment.get("resin").is_some_and(Value::is_object)) {
            return Err("printSettings needs printer and resin objects".into());
        }
        if serde_json::to_vec(attachment).map(|b| b.len()).unwrap_or(usize::MAX) > limits::MAX_ATTACHMENT_BYTES {
            return Err(format!("attachment above {} bytes", limits::MAX_ATTACHMENT_BYTES));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- job ----

/// Accessors for `job.params` of an action or choices job.
impl JobRequest {
    /// `params.action` (`kind: "action"` and `"choices"`).
    pub fn action(&self) -> Option<&str> {
        self.params.get("action").and_then(Value::as_str)
    }
    /// `params.options`; an empty object when absent.
    pub fn options(&self) -> &Value {
        static EMPTY: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
        self.params.get("options").unwrap_or_else(|| EMPTY.get_or_init(|| Value::Object(Map::new())))
    }
    /// `params.locale`: `de` or `en` (anything else counts as `en`). The plugin
    /// writes `jobDone` texts in this language.
    pub fn locale(&self) -> &str {
        match self.params.get("locale").and_then(Value::as_str) {
            Some("de") => "de",
            _ => "en",
        }
    }
    /// `params.attachments`; empty when absent.
    pub fn attachments(&self) -> &[Value] {
        self.params.get("attachments").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
    }
    /// `true` for jobs that never need the scene: `choices`, or an action
    /// with scope `none`. Their `jobDone` may name `sceneRevision: null`.
    pub fn sceneless(&self) -> bool {
        self.kind == JOB_KIND_CHOICES
            || (self.kind == JOB_KIND_ACTION && self.params.pointer("/scope/kind").and_then(Value::as_str) == Some("none"))
    }
}

/// The `params` the host sends with `kind: "action"`.
pub fn action_params(
    action: &str,
    options: Map<String, Value>,
    scope: Value,
    include_hidden: bool,
    scene_revision_at_start: Option<u64>,
    host_session_id: &str,
    locale: &str,
    attachments: Vec<Value>,
) -> Value {
    serde_json::json!({
        "scope": scope,
        "includeHidden": include_hidden,
        "action": action,
        "options": options,
        "sceneRevisionAtStart": scene_revision_at_start,
        "hostSessionId": host_session_id,
        "locale": locale,
        "attachments": attachments,
    })
}

/// The `params` the host sends with `kind: "choices"` (no scene).
pub fn choices_params(action: &str, option: &str, list_id: &Value, locale: &str) -> Value {
    serde_json::json!({
        "scope": { "kind": "none" },
        "action": action,
        "option": option,
        "listId": list_id,
        "locale": locale,
    })
}

/// The `printSettings` attachment: the `printer` and `resin` objects of a
/// `sceneReadResult` (read contract v1), nothing else. RayCraft sends it only
/// when the user ticks it in the action's form.
pub fn print_settings_attachment(scene: &Value) -> Value {
    serde_json::json!({ "kind": "printSettings", "printer": scene["printer"], "resin": scene["resin"] })
}

// ------------------------------------------------------------- blocks ----

/// What became of one block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockVerdict {
    /// Shown. Carries the block type.
    Valid(String),
    /// Unknown type or a later step's type: hidden, counted.
    Hidden(String),
    /// Broke the contract: dropped, counted (`invalid-block`).
    Invalid(Vec<String>),
}

/// What the receiver knows when it checks a block.
#[derive(Debug, Clone, Default)]
pub struct BlockContext {
    /// Model ids a block may name; `None` = not checked (plugin side).
    pub model_ids: Option<HashSet<String>>,
    /// `true` only for a `choices` job, where the `choices` block belongs.
    pub choices_job: bool,
}

/// Size and count limits of one job's blocks, on either side.
#[derive(Debug, Clone, Default)]
pub struct BlockBudget {
    pub blocks: usize,
    pub bytes: usize,
    ids: HashSet<String>,
}

impl BlockBudget {
    /// Counts one `resultBlock` message of `raw_len` bytes. `Err` carries
    /// the code: the job then fails (`result-too-large`, `too-many-blocks`).
    pub fn admit(&mut self, raw_len: usize) -> Result<(), &'static str> {
        if raw_len > limits::MAX_BLOCK_MESSAGE_BYTES {
            return Err(codes::RESULT_TOO_LARGE);
        }
        if self.blocks + 1 > limits::MAX_BLOCKS {
            return Err(codes::TOO_MANY_BLOCKS);
        }
        if self.bytes + raw_len > limits::MAX_BLOCKS_TOTAL_BYTES {
            return Err(codes::RESULT_TOO_LARGE);
        }
        self.blocks += 1;
        self.bytes += raw_len;
        Ok(())
    }
    /// `false` when a block id repeats within the job.
    pub fn claim_id(&mut self, id: &str) -> bool {
        self.ids.insert(id.to_string())
    }
}

fn model_ok(value: Option<&Value>, ctx: &BlockContext, at: &str, problems: &mut Vec<String>) {
    match value {
        None | Some(Value::Null) => {}
        Some(Value::String(id)) => {
            if ctx.model_ids.as_ref().is_some_and(|ids| !ids.contains(id)) {
                problems.push(format!("{at}.modelId '{id}' is not a model of this job"));
            }
        }
        Some(_) => problems.push(format!("{at}.modelId must be a string or null")),
    }
}

fn list<'v>(value: &'v Value, key: &str, min: usize, max: usize, problems: &mut Vec<String>) -> &'v [Value] {
    match value.get(key).and_then(Value::as_array) {
        Some(items) if items.len() >= min && items.len() <= max => items,
        Some(items) => {
            problems.push(format!("{key} has {} entries, allowed {min}..={max}", items.len()));
            &[]
        }
        None => {
            problems.push(format!("{key} must be a list"));
            &[]
        }
    }
}

fn unit_ok(value: Option<&Value>, at: &str, problems: &mut Vec<String>) {
    // Unknown units are shown without unit; only the shape is checked.
    if value.is_some_and(|unit| unit.as_str().is_none_or(|u| u.chars().count() > limits::MAX_UNIT_CHARS || !plain(u, false))) {
        problems.push(format!("{at}.unit must be a short string"));
    }
}

fn rating_ok(value: Option<&Value>, at: &str, problems: &mut Vec<String>) {
    match value {
        None | Some(Value::Null) => {}
        Some(rating) if rating.as_str().is_some_and(|r| RATINGS.contains(&r)) => {}
        Some(_) => problems.push(format!("{at}.rating must be ok, warn, bad, info or null")),
    }
}

/// Checks one block (the `block` of a `resultBlock` message). The caller
/// handles the size budget and the id's uniqueness ([`BlockBudget`]).
pub fn check_block(block: &Value, ctx: &BlockContext) -> BlockVerdict {
    let mut problems = Vec::new();
    let Some(kind) = block.get("type").and_then(Value::as_str) else {
        return BlockVerdict::Invalid(vec!["block type missing".into()]);
    };
    if !block.get("id").and_then(Value::as_str).is_some_and(is_action_id) {
        problems.push("block id is not a valid id".into());
    }
    if !BLOCK_TYPES.contains(&kind) {
        return if problems.is_empty() { BlockVerdict::Hidden(kind.into()) } else { BlockVerdict::Invalid(problems) };
    }
    opt_text2(block.get("title"), limits::MAX_BLOCK_TITLE_CHARS, "title", &mut problems);
    model_ok(block.get("modelId"), ctx, "block", &mut problems);
    if block.get("order").is_some_and(|order| order.as_u64().is_none_or(|o| o > limits::MAX_ORDER)) {
        problems.push("order must be a whole number 0..=9999".into());
    }
    match kind {
        "metrics" => {
            for (i, item) in list(block, "items", 1, limits::MAX_METRICS, &mut problems).iter().enumerate() {
                let at = format!("items[{i}]");
                if !item.get("key").and_then(Value::as_str).is_some_and(is_action_id) {
                    problems.push(format!("{at}.key is not a valid id"));
                }
                text2(item.get("label"), limits::MAX_LABEL_CHARS, false, &format!("{at}.label"), &mut problems);
                if !matches!(item.get("value"), Some(Value::Number(_) | Value::Bool(_) | Value::Null)) {
                    problems.push(format!("{at}.value must be a number, true/false or null"));
                }
                unit_ok(item.get("unit"), &at, &mut problems);
                if item.get("decimals").is_some_and(|d| d.as_u64().is_none_or(|d| d > limits::MAX_METRIC_DECIMALS)) {
                    problems.push(format!("{at}.decimals must be 0..=6"));
                }
                rating_ok(item.get("rating"), &at, &mut problems);
                opt_text2(item.get("help"), limits::MAX_HELP_CHARS, &format!("{at}.help"), &mut problems);
                model_ok(item.get("modelId"), ctx, &at, &mut problems);
            }
        }
        "findings" => {
            for (i, item) in list(block, "items", 0, limits::MAX_FINDINGS, &mut problems).iter().enumerate() {
                let at = format!("items[{i}]");
                if !item.get("severity").and_then(Value::as_str).is_some_and(|s| SEVERITIES.contains(&s)) {
                    problems.push(format!("{at}.severity must be info, warning or error"));
                }
                if !item.get("code").and_then(Value::as_str).is_some_and(is_action_id) {
                    problems.push(format!("{at}.code is not a valid id"));
                }
                text2(item.get("text"), limits::MAX_FINDING_CHARS, false, &format!("{at}.text"), &mut problems);
                model_ok(item.get("modelId"), ctx, &at, &mut problems);
                if item.get("locationsRef").is_some_and(|r| !r.is_null() && r.as_str().is_none_or(|r| !is_action_id(r))) {
                    problems.push(format!("{at}.locationsRef is not a valid id"));
                }
            }
        }
        "table" => {
            let columns = list(block, "columns", 1, limits::MAX_COLUMNS, &mut problems);
            let mut kinds = HashMap::new();
            for (i, column) in columns.iter().enumerate() {
                let at = format!("columns[{i}]");
                let key = column.get("key").and_then(Value::as_str).unwrap_or("");
                let kind = column.get("kind").and_then(Value::as_str).unwrap_or("");
                if !is_action_id(key) || kinds.insert(key.to_string(), kind.to_string()).is_some() {
                    problems.push(format!("{at}.key is invalid or repeated"));
                }
                if !["number", "text", "bool"].contains(&kind) {
                    problems.push(format!("{at}.kind must be number, text or bool"));
                }
                text2(column.get("label"), limits::MAX_LABEL_CHARS, false, &format!("{at}.label"), &mut problems);
                unit_ok(column.get("unit"), &at, &mut problems);
            }
            for (i, row) in list(block, "rows", 0, limits::MAX_ROWS, &mut problems).iter().enumerate() {
                let Some(cells) = row.as_object() else {
                    problems.push(format!("rows[{i}] must be an object"));
                    continue;
                };
                for (key, kind) in &kinds {
                    let ok = match (kind.as_str(), cells.get(key)) {
                        (_, None | Some(Value::Null)) => true,
                        ("number", Some(Value::Number(_))) | ("bool", Some(Value::Bool(_))) => true,
                        ("text", Some(Value::String(text))) => text.chars().count() <= limits::MAX_CELL_CHARS && plain(text, false),
                        _ => false,
                    };
                    if !ok {
                        problems.push(format!("rows[{i}].{key} does not fit the column"));
                    }
                }
            }
        }
        "series" => {
            let x = block.get("x");
            let x_kind = x.and_then(|x| x.get("kind")).and_then(Value::as_str).unwrap_or("");
            if !["layer", "zMm", "index"].contains(&x_kind) {
                problems.push("x.kind must be layer, zMm or index".into());
            }
            text2(x.and_then(|x| x.get("label")), limits::MAX_LABEL_CHARS, false, "x.label", &mut problems);
            unit_ok(x.and_then(|x| x.get("unit")), "x", &mut problems);
            if x_kind == "layer" && !finite(block.get("layerHeightMm")).is_some_and(|h| h > 0.0) {
                problems.push("x.kind layer needs layerHeightMm > 0".into());
            }
            let lines = list(block, "lines", 1, limits::MAX_LINES, &mut problems);
            let mut keys = HashSet::new();
            let mut length = None;
            for (i, line) in lines.iter().enumerate() {
                let at = format!("lines[{i}]");
                if !line.get("key").and_then(Value::as_str).is_some_and(|k| is_action_id(k) && keys.insert(k.to_string())) {
                    problems.push(format!("{at}.key is invalid or repeated"));
                }
                text2(line.get("label"), limits::MAX_LABEL_CHARS, false, &format!("{at}.label"), &mut problems);
                unit_ok(line.get("unit"), &at, &mut problems);
                match line.get("values").and_then(Value::as_array) {
                    Some(values) if values.len() <= limits::MAX_POINTS => {
                        if values.iter().any(|v| !(v.is_number() || v.is_null())) {
                            problems.push(format!("{at}.values must be numbers or null"));
                        }
                        if *length.get_or_insert(values.len()) != values.len() {
                            problems.push(format!("{at}.values differ in length from the first line"));
                        }
                    }
                    _ => problems.push(format!("{at}.values must be a list of at most {}", limits::MAX_POINTS)),
                }
            }
            if let Some(thresholds) = block.get("thresholds") {
                for (i, threshold) in list(block, "thresholds", 0, limits::MAX_THRESHOLDS, &mut problems).iter().enumerate() {
                    let key = threshold.get("lineKey").and_then(Value::as_str).unwrap_or("");
                    if !keys.contains(key) || finite(threshold.get("value")).is_none() {
                        problems.push(format!("thresholds[{i}] needs a lineKey of this block and a value"));
                    }
                    rating_ok(threshold.get("rating"), &format!("thresholds[{i}]"), &mut problems);
                }
                let _ = thresholds;
            }
        }
        "text" => {
            for (i, paragraph) in list(block, "paragraphs", 1, limits::MAX_PARAGRAPHS, &mut problems).iter().enumerate() {
                text2(Some(paragraph), limits::MAX_PARAGRAPH_CHARS, true, &format!("paragraphs[{i}]"), &mut problems);
            }
        }
        "choices" => {
            if !ctx.choices_job {
                problems.push("a choices block belongs to a choices job".into());
            }
            let mut values = HashSet::new();
            for (i, item) in list(block, "items", 0, limits::MAX_CHOICE_ITEMS, &mut problems).iter().enumerate() {
                let value = item.get("value").and_then(Value::as_str).unwrap_or("");
                if !is_choice_value(value) || !values.insert(value.to_string()) {
                    problems.push(format!("items[{i}].value is invalid or repeated"));
                }
                text2(item.get("label"), limits::MAX_CHOICE_LABEL_CHARS, false, &format!("items[{i}].label"), &mut problems);
            }
        }
        _ => {}
    }
    if problems.is_empty() { BlockVerdict::Valid(kind.into()) } else { BlockVerdict::Invalid(problems) }
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;
