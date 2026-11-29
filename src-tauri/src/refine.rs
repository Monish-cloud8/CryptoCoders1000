//! Turning what the user typed into what an agent can actually be sent.
//!
//! The bug this module exists to kill: the Manager used to put the user's
//! sentence in the OBJECTIVE field and call it an assignment. "make the setting
//! button more rounded" is a thing a person says to another person who already
//! has all the context. It is not an assignment, and an agent given it as one
//! guesses at the rest.
//!
//! Three ideas hold this module together.
//!
//! The first is that the raw request is evidence, not instruction. It is kept,
//! quoted and shown — and never used as the whole objective. What the agent is
//! sent is a *refined* objective that names the outcome, what must not change,
//! and how it will be judged.
//!
//! The second is that relevance depends on the task. A styling change and a
//! dependency bump want completely different files, and the old scorer gave
//! both the same answer: whatever was near the project root with a matching
//! name. `settings.gradle.kts` ranked top for "the Settings button" on the word
//! "settings" alone.
//!
//! The third is that FlagForge AI asks rather than assumes when the answer would
//! change the work, and refuses to act at all on destructive wording until a
//! person has said what they actually meant. "Delete all the content" is not a
//! specification.

use crate::classify::{TaskClassification, TaskComplexity};
use crate::context::ProjectContext;
use crate::store::now_millis;
use serde::{Deserialize, Serialize};

/* --- what kind of request is this --- */

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RequestType {
    /// How something looks. No behaviour change intended.
    VisualStyling,
    /// How something behaves in the interface.
    UiBehavior,
    BugFix,
    RuntimeError,
    BuildError,
    /// Existing behaviour that should do something different. The commonest
    /// request of all, and the one that had no type: "change the greeting so it
    /// ends with an exclamation mark" is neither a new feature nor a bug, and
    /// with nowhere to land it read as unclear and stopped to ask a question
    /// about a request that was perfectly clear.
    BehaviorChange,
    FeatureAddition,
    FeatureRedesign,
    ArchitectureChange,
    DataMigration,
    /// "Delete everything and…". Never dispatched as written.
    DestructiveRewrite,
    Testing,
    Review,
    Performance,
    Security,
    #[default]
    Unclear,
}

impl RequestType {
    pub fn label(self) -> &'static str {
        match self {
            RequestType::VisualStyling => "visual styling",
            RequestType::UiBehavior => "interface behaviour",
            RequestType::BugFix => "bug fix",
            RequestType::RuntimeError => "runtime error",
            RequestType::BuildError => "build error",
            RequestType::BehaviorChange => "change to existing behaviour",
            RequestType::FeatureAddition => "new feature",
            RequestType::FeatureRedesign => "feature redesign",
            RequestType::ArchitectureChange => "architecture change",
            RequestType::DataMigration => "data migration",
            RequestType::DestructiveRewrite => "destructive rewrite",
            RequestType::Testing => "testing",
            RequestType::Review => "review",
            RequestType::Performance => "performance",
            RequestType::Security => "security",
            RequestType::Unclear => "unclear",
        }
    }

    /// Whether build configuration is part of the job. Everything else gets
    /// build files kept out of its way.
    pub fn touches_build_system(self) -> bool {
        matches!(
            self,
            RequestType::BuildError
                | RequestType::ArchitectureChange
                | RequestType::DataMigration
                | RequestType::DestructiveRewrite
                | RequestType::Security
                | RequestType::Performance
        )
    }

    fn is_interface(self) -> bool {
        matches!(self, RequestType::VisualStyling | RequestType::UiBehavior)
    }
}

/// Phrases that mean "remove what is there", in the wording people really use.
const DESTRUCTIVE_SIGNALS: &[&str] = &[
    "delete all",
    "delete everything",
    "delete the app",
    "delete all the content",
    "erase everything",
    "erase the app",
    "wipe the project",
    "wipe everything",
    "remove all content",
    "remove everything",
    "replace all code",
    "replace everything",
    "start over",
    "start from scratch",
    "clean slate",
    "nuke",
    "rewrite the whole",
    "scrap everything",
    "throw it all away",
    "get rid of everything",
];

const STYLING_SIGNALS: &[&str] = &[
    "rounded",
    "radius",
    "corner",
    "colour",
    "color",
    "padding",
    "margin",
    "spacing",
    "font",
    "shadow",
    "gradient",
    "opacity",
    "border",
    "styling",
    "style",
    "look",
    "prettier",
    "cleaner",
    "theme",
    "icon size",
    "bigger",
    "smaller",
];

const BEHAVIOR_SIGNALS: &[&str] = &[
    "animation",
    "transition",
    "hover",
    "click",
    "tap",
    "scroll",
    "swipe",
    "focus",
    "keyboard",
    "navigate",
    "open when",
    "close when",
    "toggle",
];

const ERROR_SIGNALS: &[&str] = &[
    "exception",
    "traceback",
    "stack trace",
    "panicked",
    "crash",
    "npe",
    "nullpointer",
    "segfault",
    "unhandled",
];

const BUILD_SIGNALS: &[&str] = &[
    "build fails",
    "build error",
    "compile error",
    "compilation",
    "gradle",
    "cargo build",
    "linker",
    "unresolved reference",
    "cannot find symbol",
    "dependency",
];

const FEATURE_SIGNALS: &[&str] = &["add ", "build ", "create ", "implement ", "support for"];

/// Verbs that act on something the project already has.
const CHANGE_SIGNALS: &[&str] = &[
    "change ",
    "update ",
    "modify ",
    "rename ",
    "replace ",
    "adjust ",
    "so it ",
    "so that it ",
    "instead of",
    "make it ",
    "make the ",
];

const REDESIGN_SIGNALS: &[&str] = &[
    "redesign",
    "rebuild",
    "rework",
    "turn this into",
    "make this a",
];

const ARCHITECTURE_SIGNALS: &[&str] = &[
    "architecture",
    "refactor the whole",
    "restructure",
    "split the",
    "extract a module",
    "migrate to",
];

const MIGRATION_SIGNALS: &[&str] = &[
    "migration",
    "migrate the database",
    "schema change",
    "backfill",
];

const TEST_SIGNALS: &[&str] = &["test", "spec", "coverage", "regression suite"];

const REVIEW_SIGNALS: &[&str] = &["review", "audit", "look over", "check my"];

const PERFORMANCE_SIGNALS: &[&str] = &["slow", "performance", "faster", "optimi", "lag", "janky"];

const SECURITY_SIGNALS: &[&str] = &[
    "security",
    "vulnerab",
    "auth",
    "token",
    "secret",
    "injection",
];

const BUG_SIGNALS: &[&str] = &[
    "bug",
    "broken",
    "does not work",
    "doesn't work",
    "wrong",
    "fix ",
];

fn mentions(text: &str, signals: &[&str]) -> bool {
    signals.iter().any(|signal| text.contains(signal))
}

/// The part of a request before its first "and also" clause.
///
/// A request usually names its real job first and hangs the follow-on work off
/// it: "change the greeting … *and update its test*". Matching a test or review
/// word anywhere in that sentence made the whole request a testing request, and
/// the greeting — the actual change — vanished from the objective the agent was
/// given. What the request is *about* is decided by its leading clause; the
/// trailing clauses are extra work, not a different job.
pub fn leading_clause(text: &str) -> &str {
    let cut = [", and ", " and then ", " and also ", " and ", "; ", ", "]
        .iter()
        .filter_map(|separator| text.find(separator))
        .min()
        .unwrap_or(text.len());
    text[..cut].trim()
}

/// Whether testing is a job of its own here, or part of somebody else's change.
///
/// "Update its test" is one existing test moving with the code that changed, and
/// the builder does it while it is in there. "Test both greetings" is work with
/// its own deliverable. Getting this wrong costs a whole extra agent and a whole
/// extra terminal on a one-line change.
pub fn tests_are_their_own_job(text: &str) -> bool {
    let lower = text.to_lowercase();
    if !mentions(&lower, TEST_SIGNALS) {
        return false;
    }
    const ALREADY_EXISTS: &[&str] = &[
        "its test",
        "its tests",
        "the test",
        "the tests",
        "existing test",
        "the spec",
        "its spec",
    ];
    !ALREADY_EXISTS.iter().any(|phrase| lower.contains(phrase))
}

/// What kind of work this is, from the wording plus what the project already
/// told us.
///
/// Order matters: destructive wording wins over everything, because a request
/// that says "delete everything and build a habit tracker" is both a feature
/// request and a demolition, and the demolition is the part that needs a person.
pub fn classify_request(text: &str, classification: &TaskClassification) -> RequestType {
    let lower = text.to_lowercase();

    if mentions(&lower, DESTRUCTIVE_SIGNALS) {
        return RequestType::DestructiveRewrite;
    }
    if classification.touches_sensitive_area || mentions(&lower, SECURITY_SIGNALS) {
        return RequestType::Security;
    }
    if mentions(&lower, MIGRATION_SIGNALS) {
        return RequestType::DataMigration;
    }
    if mentions(&lower, BUILD_SIGNALS) {
        return RequestType::BuildError;
    }
    if mentions(&lower, ERROR_SIGNALS) {
        return RequestType::RuntimeError;
    }
    if mentions(&lower, ARCHITECTURE_SIGNALS) {
        return RequestType::ArchitectureChange;
    }
    if mentions(&lower, REDESIGN_SIGNALS) {
        return RequestType::FeatureRedesign;
    }
    if mentions(&lower, PERFORMANCE_SIGNALS) {
        return RequestType::Performance;
    }
    // Testing and review are the two that routinely arrive as a trailing
    // clause on somebody else's change, so they are matched against the
    // leading clause only. "Add tests for the greeting" is still a testing
    // request; "change the greeting and update its test" is not.
    let leading = leading_clause(&lower);
    if mentions(leading, REVIEW_SIGNALS) {
        return RequestType::Review;
    }
    if mentions(leading, TEST_SIGNALS) {
        return RequestType::Testing;
    }
    // Styling before behaviour: "smooth the hover animation" is both, and the
    // styling reading is the narrower, cheaper plan.
    if mentions(&lower, STYLING_SIGNALS) {
        return RequestType::VisualStyling;
    }
    if mentions(&lower, BEHAVIOR_SIGNALS) {
        return RequestType::UiBehavior;
    }
    if mentions(&lower, BUG_SIGNALS) {
        return RequestType::BugFix;
    }
    if mentions(&lower, FEATURE_SIGNALS) {
        return RequestType::FeatureAddition;
    }
    // Last of the real types: acting on something that already exists. Checked
    // after the specific ones so "add a settings page" is still a feature and
    // "fix the crash" is still a bug.
    if mentions(&lower, CHANGE_SIGNALS) {
        return RequestType::BehaviorChange;
    }
    if text.split_whitespace().count() < 4 {
        return RequestType::Unclear;
    }
    match classification.complexity {
        TaskComplexity::High => RequestType::FeatureAddition,
        _ => RequestType::Unclear,
    }
}

/* --- the subject of the request --- */

/// Interface nouns, longest first so "settings screen" beats "screen".
const UI_NOUNS: &[&str] = &[
    "button", "screen", "page", "dialog", "sheet", "card", "list", "row", "header", "footer",
    "menu", "toolbar", "tab", "field", "input", "icon", "banner", "toast", "badge", "chip",
    "switch", "slider", "avatar", "modal", "drawer", "panel", "view",
];

/// The thing the request is about, in the user's own words.
///
/// "Make the Settings button more rounded" → "Settings button". Used to name
/// the subject in the refined objective and to seed the search terms, so the
/// agent looks for the right component instead of the right filename.
pub fn subject_of(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    for (index, word) in words.iter().enumerate() {
        let bare = word
            .trim_matches(|c: char| !c.is_ascii_alphanumeric())
            .to_lowercase();
        if !UI_NOUNS.contains(&bare.as_str()) {
            continue;
        }
        // Take the qualifier in front of it when there is one: "Settings" in
        // "the Settings button", but not "the" in "the button".
        let qualifier = index
            .checked_sub(1)
            .map(|before| words[before].trim_matches(|c: char| !c.is_ascii_alphanumeric()))
            .filter(|before| {
                before.len() > 2
                    && !matches!(
                        before.to_lowercase().as_str(),
                        "the" | "this" | "that" | "and" | "for" | "its" | "our" | "all"
                    )
            });
        return Some(match qualifier {
            Some(qualifier) => format!("{qualifier} {bare}"),
            None => bare,
        });
    }
    None
}

/* --- the interface technology --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UiStack {
    AndroidCompose,
    AndroidXml,
    Web,
    Unknown,
}

/// Which interface technology this project actually uses, read off the tree
/// rather than assumed from the request.
pub fn detect_ui_stack(context: &ProjectContext) -> UiStack {
    let paths: Vec<String> = context
        .limited_file_tree
        .iter()
        .map(|entry| entry.path.to_lowercase())
        .chain(
            context
                .relevant_files
                .iter()
                .map(|file| file.relative_path.to_lowercase()),
        )
        .collect();

    let android = paths
        .iter()
        .any(|path| path.contains("androidmanifest.xml") || path.contains("app/src/main/"));
    if android {
        // Compose lives in Kotlin; a project with res/layout is the XML one.
        let has_layout = paths.iter().any(|path| path.contains("res/layout"));
        let has_kotlin = paths.iter().any(|path| path.ends_with(".kt"));
        return if has_kotlin && !has_layout {
            UiStack::AndroidCompose
        } else if has_layout {
            UiStack::AndroidXml
        } else {
            UiStack::AndroidCompose
        };
    }
    if paths
        .iter()
        .any(|path| path.ends_with(".tsx") || path.ends_with(".jsx") || path.ends_with(".vue"))
    {
        return UiStack::Web;
    }
    UiStack::Unknown
}

impl UiStack {
    /// The folders an interface change is allowed to roam within when the exact
    /// file is not known yet. Bounded: never the whole project.
    fn search_roots(self) -> Vec<String> {
        match self {
            UiStack::AndroidCompose => vec![
                "app/src/main/java".to_string(),
                "app/src/main/kotlin".to_string(),
                "app/src/main/res".to_string(),
            ],
            UiStack::AndroidXml => vec![
                "app/src/main/res/layout".to_string(),
                "app/src/main/res/drawable".to_string(),
                "app/src/main/res/values".to_string(),
                "app/src/main/java".to_string(),
            ],
            UiStack::Web => vec!["src".to_string()],
            UiStack::Unknown => Vec::new(),
        }
    }

    /// The symbols worth grepping for when the component has to be found.
    fn symbols(self, subject: Option<&str>) -> Vec<String> {
        let name = subject
            .and_then(|subject| subject.split_whitespace().next())
            .unwrap_or("Settings")
            .to_string();
        match self {
            UiStack::AndroidCompose => vec![
                "@Composable".to_string(),
                format!("\"{name}\""),
                format!("R.string.{}", name.to_lowercase()),
                "Button(".to_string(),
                "IconButton(".to_string(),
                "RoundedCornerShape".to_string(),
                "MaterialTheme.shapes".to_string(),
                "Modifier.clip".to_string(),
            ],
            UiStack::AndroidXml => vec![
                format!("android:text=\"{name}\""),
                "res/values/styles.xml".to_string(),
                "res/values/themes.xml".to_string(),
                "shape".to_string(),
                "cornerRadius".to_string(),
                "@drawable/".to_string(),
            ],
            UiStack::Web => vec![
                format!(">{name}<"),
                "className".to_string(),
                "border-radius".to_string(),
            ],
            UiStack::Unknown => vec![name],
        }
    }
}

/* --- file selection --- */

/// Path fragments that are never the answer to a question about the interface.
const BUILD_AND_TOOLING: &[&str] = &[
    "settings.gradle",
    "build.gradle",
    "gradle.properties",
    "gradle/wrapper",
    "gradlew",
    "local.properties",
    "libs.versions.toml",
    "androidmanifest.xml",
    "proguard",
    "package.json",
    "package-lock.json",
    "cargo.toml",
    "cargo.lock",
    "tsconfig",
    "vite.config",
    "pom.xml",
    "makefile",
    "dockerfile",
];

const IDE_METADATA: &[&str] = &[".idea/", ".vscode/", ".gradle/", "*.iml", ".DS_Store"];

/// What the worker is told to look at, what it may look for, and what was
/// deliberately kept out of its way.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelevantFileSelectionResult {
    /// High confidence: inspect these first.
    pub selected_files: Vec<String>,
    /// Bounded folders the worker may search within to find the real file.
    pub likely_files: Vec<String>,
    /// Dropped, with the reason, so the choice can be argued with.
    pub excluded_files: Vec<String>,
    pub search_terms: Vec<String>,
    pub selection_reasons: Vec<String>,
    pub confidence: f32,
    pub missing_context: Vec<String>,
    /// True when the exact component was not found and the worker must locate it.
    pub requires_agent_discovery: bool,
}

fn is_build_or_tooling(path: &str) -> bool {
    let lower = path.to_lowercase();
    BUILD_AND_TOOLING
        .iter()
        .any(|fragment| lower.contains(fragment))
}

fn is_ide_metadata(path: &str) -> bool {
    let lower = path.to_lowercase();
    IDE_METADATA.iter().any(|fragment| {
        if let Some(extension) = fragment.strip_prefix('*') {
            lower.ends_with(extension)
        } else {
            lower.contains(fragment)
        }
    })
}

/// Whether a path looks like interface source rather than anything else.
fn is_interface_file(path: &str, stack: UiStack) -> bool {
    let lower = path.to_lowercase();
    match stack {
        UiStack::AndroidCompose => {
            (lower.ends_with(".kt") || lower.ends_with(".java")) && !lower.ends_with(".gradle.kts")
        }
        UiStack::AndroidXml => {
            lower.contains("/res/layout")
                || lower.contains("/res/drawable")
                || lower.contains("/res/values")
                || lower.ends_with(".kt")
                || lower.ends_with(".java")
        }
        UiStack::Web => {
            lower.ends_with(".tsx")
                || lower.ends_with(".jsx")
                || lower.ends_with(".css")
                || lower.ends_with(".scss")
        }
        UiStack::Unknown => true,
    }
}

/// Chooses the files this task actually wants.
///
/// The old behaviour was one ranking for every request, so a question about the
/// Settings *button* was answered with `settings.gradle.kts` — the filename
/// matched. Here the task type decides what may be in the list at all, and a
/// list that ends up empty is an honest "go and find it" rather than a
/// confident wrong answer.
pub fn select_files(
    request_type: RequestType,
    context: &ProjectContext,
    subject: Option<&str>,
    protected_paths: &[String],
) -> RelevantFileSelectionResult {
    let stack = detect_ui_stack(context);
    let mut result = RelevantFileSelectionResult {
        confidence: 0.0,
        ..RelevantFileSelectionResult::default()
    };

    let wants_build = request_type.touches_build_system();
    let interface = request_type.is_interface();

    for file in &context.relevant_files {
        let path = &file.relative_path;

        if protected_paths
            .iter()
            .any(|protected| !protected.is_empty() && path.contains(protected.as_str()))
        {
            result.excluded_files.push(path.clone());
            result
                .selection_reasons
                .push(format!("{path}: you asked for this not to change."));
            continue;
        }
        if is_ide_metadata(path) {
            result.excluded_files.push(path.clone());
            continue;
        }
        if is_build_or_tooling(path) && !wants_build {
            result.excluded_files.push(path.clone());
            result.selection_reasons.push(format!(
                "{path}: build configuration, and this is a {} task.",
                request_type.label()
            ));
            continue;
        }
        if interface && !is_interface_file(path, stack) {
            result.excluded_files.push(path.clone());
            continue;
        }
        result.selected_files.push(path.clone());
    }

    result.selected_files.truncate(8);

    // A styling task whose only candidates were build files has, correctly,
    // nothing left. Say so and hand over bounded search instructions.
    result.requires_agent_discovery = result.selected_files.is_empty();
    result.likely_files = if interface {
        stack.search_roots()
    } else {
        Vec::new()
    };
    result.search_terms = if interface || result.requires_agent_discovery {
        stack.symbols(subject)
    } else {
        subject.map(|s| vec![s.to_string()]).unwrap_or_default()
    };

    result.confidence = if result.selected_files.is_empty() {
        0.25
    } else if result.selected_files.len() >= 3 {
        0.8
    } else {
        0.6
    };

    if result.requires_agent_discovery {
        result.missing_context.push(match subject {
            Some(subject) => format!(
                "FlagForge AI could not identify the file that renders the {subject} from names alone."
            ),
            None => "FlagForge AI could not identify the exact files this touches.".to_string(),
        });
        if result.likely_files.is_empty() {
            result
                .missing_context
                .push("No bounded interface folder was recognised in this project.".to_string());
        }
    }
    if !result.excluded_files.is_empty() && !wants_build {
        result.selection_reasons.push(
            "Build and tooling files were kept out: nothing in this task changes how the project is built."
                .to_string(),
        );
    }

    result
}

/* --- destructive requests --- */

/// What FlagForge AI makes of destructive wording, and what it refuses to do
/// about it without a person.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DestructiveChangeAssessment {
    pub destructive_language_detected: bool,
    pub likely_user_intent: String,
    pub affected_areas: Vec<String>,
    /// What FlagForge AI recommends keeping, and why it is worth keeping.
    pub preservation_candidates: Vec<String>,
    pub explicit_confirmation_required: bool,
    pub safe_alternative: String,
    pub questions: Vec<String>,
}

/// Reads destructive wording without acting on it.
///
/// "Delete all the content" almost never means "delete the repository". It
/// usually means "replace what this app does". The gap between those two is
/// somebody's signing config, so this returns a recommendation and a question,
/// never a plan.
pub fn assess_destructive(text: &str, context: &ProjectContext) -> DestructiveChangeAssessment {
    let lower = text.to_lowercase();
    if !mentions(&lower, DESTRUCTIVE_SIGNALS) {
        return DestructiveChangeAssessment::default();
    }

    let mut preservation = vec![
        "Git history — FlagForge AI never rewrites or resets it.".to_string(),
        "Build configuration, so the project still compiles and packages.".to_string(),
        "Package identity and signing configuration, which are painful to recreate.".to_string(),
    ];
    if context
        .limited_file_tree
        .iter()
        .any(|entry| entry.path.to_lowercase().contains("/res/"))
    {
        preservation
            .push("App resources and assets, unless you say they should go too.".to_string());
    }
    if !context.likely_test_commands.is_empty() {
        preservation
            .push("The existing test setup, so the replacement can be checked.".to_string());
    }

    DestructiveChangeAssessment {
        destructive_language_detected: true,
        likely_user_intent:
            "Replace what the app currently does, rather than delete the project it is built from."
                .to_string(),
        affected_areas: vec![
            "Application features and screens".to_string(),
            "Data model and persistence".to_string(),
            "Navigation".to_string(),
        ],
        preservation_candidates: preservation,
        explicit_confirmation_required: true,
        safe_alternative:
            "Keep the project infrastructure and replace only the application's features."
                .to_string(),
        questions: vec![
            "What should be preserved?".to_string(),
            "Which features are required for the first version?".to_string(),
        ],
    }
}

/* --- clarification --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QuestionType {
    SingleChoice,
    MultipleChoice,
    YesNo,
    FreeText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionOption {
    pub id: String,
    pub label: String,
    pub description: String,
}

/// One question the Manager needs answered before it can plan honestly.
///
/// A blocking question stops approval outright. That is the whole safety
/// property for destructive requests: there is no path from "delete everything"
/// to a running agent that does not go through a person choosing an option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClarificationQuestion {
    pub id: String,
    pub conversation_id: String,
    pub request_id: String,
    pub question: String,
    pub description: String,
    #[serde(rename = "type")]
    pub question_type: QuestionType,
    pub options: Vec<QuestionOption>,
    pub allow_custom_answer: bool,
    pub blocking: bool,
    pub created_at: u64,
    pub answered_at: Option<u64>,
    pub selected_option_ids: Vec<String>,
    pub custom_answer: Option<String>,
}

impl ClarificationQuestion {
    pub fn is_answered(&self) -> bool {
        self.answered_at.is_some()
    }

    /// The answer in the words that will be shown and sent, or `None` when it
    /// has not been answered.
    pub fn answer_text(&self) -> Option<String> {
        self.answered_at?;
        let mut parts: Vec<String> = self
            .selected_option_ids
            .iter()
            .filter_map(|id| {
                self.options
                    .iter()
                    .find(|option| &option.id == id)
                    .map(|option| option.label.clone())
            })
            .collect();
        if let Some(custom) = self.custom_answer.as_deref().map(str::trim) {
            if !custom.is_empty() {
                parts.push(custom.to_string());
            }
        }
        Some(parts.join("; "))
    }
}

fn option(id: &str, label: &str, description: &str) -> QuestionOption {
    QuestionOption {
        id: id.to_string(),
        label: label.to_string(),
        description: description.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn question(
    conversation_id: &str,
    request_id: &str,
    index: usize,
    question: &str,
    description: &str,
    question_type: QuestionType,
    options: Vec<QuestionOption>,
    blocking: bool,
) -> ClarificationQuestion {
    ClarificationQuestion {
        // Derived from the request, so asking twice cannot produce two copies
        // and the renderer cannot invent an id that resolves to anything.
        id: format!("clq_{request_id}_{index}"),
        conversation_id: conversation_id.to_string(),
        request_id: request_id.to_string(),
        question: question.to_string(),
        description: description.to_string(),
        question_type,
        options,
        allow_custom_answer: true,
        blocking,
        created_at: now_millis(),
        answered_at: None,
        selected_option_ids: Vec::new(),
        custom_answer: None,
    }
}

/// The questions worth asking, and no others.
///
/// A question costs the user a turn, so it has to change the work. "Make the
/// Settings button more rounded" gets none. "Delete everything and make it a
/// habit tracker" gets two, and neither is optional.
pub fn questions_for(
    request_type: RequestType,
    destructive: &DestructiveChangeAssessment,
    conversation_id: &str,
    request_id: &str,
) -> Vec<ClarificationQuestion> {
    if destructive.destructive_language_detected {
        return vec![
            question(
                conversation_id,
                request_id,
                0,
                "Before I plan this, what should be preserved?",
                "Deleting the whole project would take the build configuration and signing setup with it. Those are painful to recreate and rarely what people mean.",
                QuestionType::SingleChoice,
                vec![
                    option(
                        "keep-structure",
                        "Keep the project structure, replace only the app's features",
                        "Build files, package identity and signing stay. Screens, data and navigation are replaced.",
                    ),
                    option(
                        "keep-branding",
                        "Keep branding and navigation, replace the screens and data model",
                        "The shell stays recognisable; what it shows and stores is new.",
                    ),
                    option(
                        "clean-module",
                        "Start from a clean app module, keeping build and package configuration",
                        "The most thorough option that still leaves the project buildable.",
                    ),
                ],
                true,
            ),
            question(
                conversation_id,
                request_id,
                1,
                "Which features are required for the first version?",
                "Pick everything that has to work. Anything you leave out can be added later.",
                QuestionType::MultipleChoice,
                vec![
                    option("create-edit", "Create and edit habits", ""),
                    option("daily", "Daily completion tracking", ""),
                    option("streaks", "Streaks", ""),
                    option("reminders", "Reminders", "Needs notification permission."),
                    option("stats", "Statistics", ""),
                    option("categories", "Categories", ""),
                    option("local", "Local-only storage", "No account, no network."),
                    option("cloud", "Cloud sync", "Needs a backend decision first."),
                ],
                true,
            ),
        ];
    }

    // An unreadable request gets one open question rather than a guessed plan.
    if request_type == RequestType::Unclear {
        return vec![question(
            conversation_id,
            request_id,
            0,
            "What should be different once this is done?",
            "I could not tell what outcome you are after, and guessing would waste an agent.",
            QuestionType::FreeText,
            Vec::new(),
            true,
        )];
    }

    // A whole-feature redesign changes the plan enough that the direction is
    // worth one non-blocking question.
    if request_type == RequestType::FeatureRedesign {
        return vec![question(
            conversation_id,
            request_id,
            0,
            "What visual direction should this follow?",
            "Skip this and I will keep the existing design system.",
            QuestionType::SingleChoice,
            vec![
                option("keep", "Keep the current design", ""),
                option("system", "Use the existing design system", ""),
                option("minimal", "Minimal, quiet interface", ""),
                option("bright", "Bright and friendly", ""),
            ],
            false,
        )];
    }

    Vec::new()
}

/* --- refinement --- */

/// Everything FlagForge AI made of the request, kept beside the request itself.
///
/// `raw_user_request` is never overwritten and never used as the whole
/// objective — that is the bug this type exists to make impossible.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptRefinementResult {
    pub raw_user_request: String,
    pub request_type: RequestType,
    pub interpreted_intent: String,
    pub refined_objective: String,
    pub inferred_requirements: Vec<String>,
    pub assumptions: Vec<String>,
    pub ambiguities: Vec<String>,
    pub destructive_risk: DestructiveChangeAssessment,
    pub clarification_required: bool,
    pub clarification_questions: Vec<ClarificationQuestion>,
    pub suggested_acceptance_criteria: Vec<String>,
    pub suggested_verification: Vec<String>,
    /// Requirements a person actually confirmed, in their own words.
    pub confirmed_requirements: Vec<String>,
    pub files: RelevantFileSelectionResult,
    pub confidence: f32,
}

impl PromptRefinementResult {
    /// A short title for the assignment, from what the work is rather than from
    /// the user's sentence.
    pub fn assignment_title(&self) -> String {
        match self.request_type {
            RequestType::VisualStyling => "Restyle the control".to_string(),
            RequestType::UiBehavior => "Change the interaction".to_string(),
            RequestType::BugFix | RequestType::RuntimeError => "Fix the defect".to_string(),
            RequestType::BuildError => "Fix the build".to_string(),
            RequestType::BehaviorChange => "Change the behaviour".to_string(),
            RequestType::FeatureAddition => "Build the feature".to_string(),
            RequestType::FeatureRedesign | RequestType::DestructiveRewrite => {
                "Rebuild the product surface".to_string()
            }
            RequestType::ArchitectureChange => "Restructure the code".to_string(),
            RequestType::DataMigration => "Migrate the data".to_string(),
            RequestType::Testing => "Cover it with tests".to_string(),
            RequestType::Review => "Review the work".to_string(),
            RequestType::Performance => "Make it faster".to_string(),
            RequestType::Security => "Handle the sensitive area".to_string(),
            RequestType::Unclear => "Implement the change".to_string(),
        }
    }

    /// What the agent may touch.
    ///
    /// Confirmed files when they were found, and a bounded folder when they
    /// were not — never the whole project, and never a strict list built out of
    /// weak guesses, which is what locked agents to `settings.gradle.kts`.
    pub fn working_scope(&self) -> Vec<String> {
        if !self.files.selected_files.is_empty() {
            let mut scope = self.files.selected_files.clone();
            for folder in &self.files.likely_files {
                scope.push(format!(
                    "{folder} — you may open other files here if the change needs them"
                ));
            }
            return scope;
        }
        if !self.files.likely_files.is_empty() {
            return self
                .files
                .likely_files
                .iter()
                .map(|folder| format!("{folder} — locate the right file here"))
                .collect();
        }
        vec!["The files this change requires, and no others".to_string()]
    }
}

/// Whether a path is build or tooling configuration. Used by the prompt checker
/// to catch a file list that is all build system and no task.
pub fn looks_like_build_file(path: &str) -> bool {
    is_build_or_tooling(path) || is_ide_metadata(path)
}

/// The concrete change an appearance word is asking for.
fn styling_change(text: &str) -> &'static str {
    let lower = text.to_lowercase();
    if lower.contains("round") || lower.contains("corner") || lower.contains("radius") {
        "a visibly larger corner radius"
    } else if lower.contains("padding") || lower.contains("spacing") || lower.contains("margin") {
        "more comfortable internal spacing"
    } else if lower.contains("colour") || lower.contains("color") {
        "the colour treatment described"
    } else if lower.contains("shadow") || lower.contains("elevation") {
        "the elevation treatment described"
    } else if lower.contains("font") || lower.contains("text size") {
        "the type treatment described"
    } else {
        "the appearance change described"
    }
}

fn normalized(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether an objective is really just the request wearing a hat.
pub fn is_raw_repetition(raw: &str, objective: &str) -> bool {
    let raw = normalized(raw);
    let objective = normalized(objective);
    objective == raw || (objective.len() < raw.len() + 24 && objective.contains(&raw))
}

/// Turns a request into something an agent can be sent.
///
/// Everything inferred here is ordinary and reversible — preserve behaviour,
/// preserve accessibility, check the states a change like this usually breaks.
/// Nothing that decides a product (a database, an auth provider, a brand) is
/// inferred; those become questions instead.
pub fn refine(
    raw_user_request: &str,
    classification: &TaskClassification,
    context: &ProjectContext,
    protected_paths: &[String],
    conversation_id: &str,
    request_id: &str,
    answers: &[ClarificationQuestion],
) -> PromptRefinementResult {
    let raw = raw_user_request.trim();
    let request_type = classify_request(raw, classification);
    let destructive = assess_destructive(raw, context);
    let subject = subject_of(raw);
    let stack = detect_ui_stack(context);
    let files = select_files(request_type, context, subject.as_deref(), protected_paths);

    let confirmed: Vec<String> = answers
        .iter()
        .filter(|question| question.request_id == request_id)
        .filter_map(|question| {
            question
                .answer_text()
                .map(|answer| format!("{} → {answer}", question.question))
        })
        .collect();

    let outstanding: Vec<ClarificationQuestion> =
        questions_for(request_type, &destructive, conversation_id, request_id)
            .into_iter()
            .filter(|candidate| {
                !answers
                    .iter()
                    .any(|answered| answered.id == candidate.id && answered.is_answered())
            })
            .collect();

    let subject_name = subject
        .clone()
        .unwrap_or_else(|| "the affected area".to_string());
    let mut assumptions = Vec::new();
    let mut inferred = Vec::new();
    let mut acceptance = Vec::new();
    let mut verification = Vec::new();
    let mut ambiguities = Vec::new();

    let (intent, objective) = match request_type {
        RequestType::VisualStyling => {
            inferred.extend([
                "Preserve the control's dimensions, label, icon and click behaviour.".to_string(),
                "Preserve accessibility semantics, including the content description or label."
                    .to_string(),
                "Keep the surrounding layout stable — no reflow of neighbouring controls."
                    .to_string(),
                "Change no application logic, data handling or build configuration.".to_string(),
            ]);
            assumptions.push(
                "This is a presentation change only: no behaviour was asked to change.".to_string(),
            );
            acceptance.extend([
                format!(
                    "The {subject_name} shows {} compared with before.",
                    styling_change(raw)
                ),
                "Label, icon, dimensions, click action and accessibility semantics are unchanged."
                    .to_string(),
                "Pressed, focused, disabled and dark-mode presentations remain visually correct."
                    .to_string(),
                "No build configuration, manifest or unrelated screen was changed.".to_string(),
            ]);
            verification.extend([
                format!(
                    "Show the {subject_name} before and after, including its pressed, focused and disabled states."
                ),
                "Confirm dark mode renders correctly if the project supports it.".to_string(),
                "Build the project and report the result.".to_string(),
            ]);
            (
                format!(
                    "A presentation-only change to the {subject_name}: {}, with behaviour, layout and accessibility untouched.",
                    styling_change(raw)
                ),
                format!(
                    "Update the {subject_name} styling so it has {} while preserving its size, label, icon, click behaviour, accessibility semantics and consistency with nearby controls.",
                    styling_change(raw)
                ),
            )
        }
        RequestType::UiBehavior => {
            inferred.extend([
                "Preserve the control's appearance unless the change requires otherwise."
                    .to_string(),
                "Preserve keyboard and screen-reader access to the same actions.".to_string(),
                "Respect the platform's reduced-motion setting for any animation.".to_string(),
            ]);
            acceptance.extend([
                format!("The {subject_name} behaves as described, observed by running the app."),
                "Keyboard and screen-reader access to the same action still works.".to_string(),
                "No unrelated screen or backend behaviour changed.".to_string(),
            ]);
            verification.push(
                "Exercise the interaction in a running build and describe what you observed."
                    .to_string(),
            );
            (
                format!("An interaction change to the {subject_name}, with its appearance and accessibility preserved."),
                format!(
                    "Change how the {subject_name} behaves as described, keeping its appearance, accessibility and the surrounding screen's behaviour unchanged."
                ),
            )
        }
        RequestType::RuntimeError | RequestType::BugFix => {
            inferred.extend([
                "Reproduce the problem before changing anything.".to_string(),
                "Fix the cause rather than suppressing the symptom.".to_string(),
                "Add or extend a check that would have caught this.".to_string(),
            ]);
            ambiguities.push(
                "The exact reproduction steps were not given, so the agent must establish them."
                    .to_string(),
            );
            acceptance.extend([
                "The reported problem is reproduced first, then no longer occurs.".to_string(),
                "The cause is named, not just the line that was changed.".to_string(),
                "Nothing that already worked regressed.".to_string(),
            ]);
            verification.extend([
                "Show the failure before the change and its absence after.".to_string(),
                "Run the existing tests and report the real output.".to_string(),
            ]);
            (
                "A defect to be traced to its cause and fixed at that cause.".to_string(),
                format!(
                    "Reproduce, diagnose and fix the reported defect at its cause, leaving behaviour that already worked unchanged. Reported as: {raw}"
                ),
            )
        }
        RequestType::BuildError => {
            inferred.push(
                "Build configuration may change here, because that is what the task is."
                    .to_string(),
            );
            acceptance.extend([
                "The build completes, and the exact command and output are reported.".to_string(),
                "The fix addresses the reported error rather than disabling the check.".to_string(),
            ]);
            verification
                .push("Run the project's own build command and paste its output.".to_string());
            (
                "A build failure to be resolved without weakening the build.".to_string(),
                format!(
                    "Diagnose and fix the reported build failure so the project compiles, without disabling checks, downgrading versions blindly, or changing application behaviour. Reported as: {raw}"
                ),
            )
        }
        RequestType::DestructiveRewrite => {
            ambiguities.push(
                "The request uses destructive wording, which almost never means the whole project."
                    .to_string(),
            );
            assumptions
                .push("Project infrastructure is preserved unless you say otherwise.".to_string());
            inferred.extend([
                "Preserve Git history, build configuration, package identity and signing setup."
                    .to_string(),
                "Never run a reset, clean, force-delete or mass deletion.".to_string(),
                "Remove nothing outside the project folder.".to_string(),
            ]);
            acceptance.extend([
                "The replacement features work end to end, exercised in a running build."
                    .to_string(),
                "The project's existing configuration is still valid and the project still builds."
                    .to_string(),
                "Nothing was deleted that the preservation answer said to keep.".to_string(),
            ]);
            verification.extend([
                "Build the project and report the result.".to_string(),
                "List every file removed, and confirm each against the preservation answer."
                    .to_string(),
            ]);
            (
                destructive.likely_user_intent.clone(),
                if confirmed.is_empty() {
                    // Deliberately not an assignment yet. Nothing may be
                    // dispatched from this, and the blocking question says so.
                    format!(
                        "Awaiting confirmation of what must be preserved before this can be planned. Requested as: {raw}"
                    )
                } else {
                    format!(
                        "Replace the application's current features as requested while preserving the project infrastructure, based on what was confirmed: {}. Implement the selected features end to end with local persistence, navigation, empty and first-run states, and deletion behind a confirmation.",
                        confirmed.join(" | ")
                    )
                },
            )
        }
        RequestType::FeatureRedesign | RequestType::FeatureAddition => {
            inferred.extend([
                "Follow the project's existing patterns rather than introducing new ones."
                    .to_string(),
                "Handle the empty, loading and error states, not only the happy path.".to_string(),
                "Persist anything the user creates, using whatever the project already uses."
                    .to_string(),
            ]);
            assumptions.push(
                "No new external service, database or dependency is introduced without asking."
                    .to_string(),
            );
            acceptance.extend([
                "The described capability works end to end, exercised in a running build."
                    .to_string(),
                "Empty and first-run states are present.".to_string(),
                "Anything created by the user survives a restart.".to_string(),
                "Destructive actions in the new feature require a confirmation.".to_string(),
            ]);
            verification.extend([
                "Walk through the feature in a running build and describe each step.".to_string(),
                "Restart the app and confirm the data is still there.".to_string(),
            ]);
            (
                format!("A new capability to be built the way this project already builds things: {raw}"),
                format!(
                    "Implement the requested capability end to end — interface, state and persistence — following the project's existing patterns, with empty and error states handled and nothing unrelated changed. Requested as: {raw}"
                ),
            )
        }
        RequestType::Security => {
            inferred.push("Report findings plainly; do not soften a real one.".to_string());
            acceptance.extend([
                "Each sensitive area named is judged, with the evidence it was judged on."
                    .to_string(),
                "No credential, token or secret is written into the codebase or logs.".to_string(),
            ]);
            verification.push("Show the code that supports each finding.".to_string());
            (
                "Security-sensitive work needing its own evidence.".to_string(),
                format!(
                    "Address the security-sensitive work described, naming what was checked and what was found, without weakening any existing safeguard. Requested as: {raw}"
                ),
            )
        }
        RequestType::Performance => {
            inferred.push("Measure before and after; do not optimise on a hunch.".to_string());
            acceptance.push(
                "A before and after measurement is reported, with how it was taken.".to_string(),
            );
            verification.push("Include the raw measurements, not a summary of them.".to_string());
            (
                "A performance problem needing measurement rather than guesswork.".to_string(),
                format!(
                    "Measure the reported slowness, identify its cause, change what the measurement points at, and report the before and after figures. Requested as: {raw}"
                ),
            )
        }
        RequestType::Testing => {
            acceptance
                .push("Every new test fails without the change and passes with it.".to_string());
            verification.push("Paste the real test output.".to_string());
            (
                "Test work, judged by whether the tests would actually catch the thing.".to_string(),
                format!(
                    "Add or extend tests that fail without the behaviour under test and pass with it, and report their real output. Requested as: {raw}"
                ),
            )
        }
        RequestType::Review => {
            acceptance.push("Every criterion is judged met or not met, with evidence.".to_string());
            verification.push("Quote the code each judgement rests on.".to_string());
            (
                "A review, judged on evidence rather than on the author's account.".to_string(),
                format!(
                    "Review the work described and judge it against its own criteria, naming every risk, regression and missed requirement. Requested as: {raw}"
                ),
            )
        }
        RequestType::ArchitectureChange | RequestType::DataMigration => {
            inferred.extend([
                "Keep existing data readable; a migration that loses data is a failure."
                    .to_string(),
                "Make the change reversible, or say plainly that it is not.".to_string(),
            ]);
            assumptions.push("No data is deleted as part of this change.".to_string());
            acceptance.extend([
                "Existing data is still readable after the change.".to_string(),
                "The project builds and its existing tests still pass.".to_string(),
            ]);
            verification.push(
                "Run the change against realistic existing data and report what happened."
                    .to_string(),
            );
            (
                "A structural change where existing data and behaviour must survive.".to_string(),
                format!(
                    "Carry out the described structural change while keeping existing data readable and existing behaviour intact, in steps that can be checked individually. Requested as: {raw}"
                ),
            )
        }
        RequestType::BehaviorChange => {
            inferred.push(
                "Change only what the request names; leave every other behaviour as it is."
                    .to_string(),
            );
            acceptance.push(
                "The named behaviour does the new thing, and everything around it still does the old thing."
                    .to_string(),
            );
            verification
                .push("Run the project's own tests and report their real output.".to_string());
            (
                "A change to behaviour that already exists, judged by whether it now does the new thing without breaking the old.".to_string(),
                format!(
                    "Change the existing behaviour described so it does what was asked, updating whatever already depends on it — including its tests — and leaving everything else alone. Requested as: {raw}"
                ),
            )
        }
        RequestType::Unclear => {
            ambiguities
                .push("The intended outcome could not be determined from the request.".to_string());
            (
                "Not yet understood well enough to plan.".to_string(),
                format!(
                    "Awaiting a clearer description of the intended outcome. Requested as: {raw}"
                ),
            )
        }
    };

    // Baseline criteria stay, but never on their own.
    acceptance.push("The project still builds and its existing tests still pass.".to_string());

    if files.requires_agent_discovery {
        ambiguities.push(match subject.as_deref() {
            Some(subject) => {
                format!("The file that renders the {subject} was not identified before dispatch.")
            }
            None => "The exact files were not identified before dispatch.".to_string(),
        });
        assumptions.push(
            "The agent locates the right file itself, inside the bounded folders listed."
                .to_string(),
        );
    }
    if stack != UiStack::Unknown && request_type.is_interface() {
        assumptions.push(format!(
            "This project's interface is {}.",
            match stack {
                UiStack::AndroidCompose => "Android with Jetpack Compose",
                UiStack::AndroidXml => "Android with XML layouts",
                UiStack::Web => "a web front end",
                UiStack::Unknown => "unknown",
            }
        ));
    }

    let blocking_outstanding = outstanding.iter().any(|question| question.blocking);
    PromptRefinementResult {
        raw_user_request: raw.to_string(),
        request_type,
        interpreted_intent: intent,
        refined_objective: objective,
        inferred_requirements: inferred,
        assumptions,
        ambiguities,
        destructive_risk: destructive,
        clarification_required: blocking_outstanding,
        clarification_questions: outstanding,
        suggested_acceptance_criteria: acceptance,
        suggested_verification: verification,
        confirmed_requirements: confirmed,
        confidence: if blocking_outstanding {
            0.3
        } else {
            files.confidence.max(0.5)
        },
        files,
    }
}

#[cfg(test)]
mod tests;
