//! Turning an already-guarded file's text into a bounded, line-numbered excerpt
//! plus a cheap list of top-level declarations.
//!
//! Nothing here touches the filesystem — callers hand it text that has already
//! passed `context::read_text_file`.

use crate::limits::ContextLimits;
use std::collections::BTreeSet;

pub struct Excerpt {
    /// Line-numbered text, ready to hand to a future planning provider.
    pub text: String,
    /// 1-based, inclusive. Both are 0 when nothing could be included.
    pub start_line: usize,
    pub end_line: usize,
    pub truncated: bool,
    pub warnings: Vec<String>,
}

pub fn language_for(name: &str) -> Option<&'static str> {
    let extension = std::path::Path::new(name)
        .extension()?
        .to_string_lossy()
        .to_lowercase();

    Some(match extension.as_str() {
        "ts" | "tsx" | "mts" | "cts" => "TypeScript",
        "js" | "jsx" | "mjs" | "cjs" => "JavaScript",
        "rs" => "Rust",
        "py" => "Python",
        "swift" => "Swift",
        "java" => "Java",
        "kt" | "kts" => "Kotlin",
        "go" => "Go",
        "rb" => "Ruby",
        "php" => "PHP",
        "c" | "h" => "C",
        "cc" | "cpp" | "hpp" => "C++",
        "cs" => "C#",
        "css" | "scss" | "sass" | "less" => "CSS",
        "html" => "HTML",
        "json" => "JSON",
        "yaml" | "yml" => "YAML",
        "toml" => "TOML",
        "md" | "mdx" => "Markdown",
        "sql" => "SQL",
        "sh" | "bash" | "zsh" => "Shell",
        "vue" => "Vue",
        "svelte" => "Svelte",
        "astro" => "Astro",
        "xml" => "XML",
        "gradle" => "Gradle",
        "graphql" | "gql" => "GraphQL",
        _ => return None,
    })
}

/// Words that may precede a declaration keyword in any supported language.
const MODIFIERS: &[&str] = &[
    "export",
    "default",
    "pub",
    "pub(crate)",
    "pub(super)",
    "async",
    "public",
    "private",
    "protected",
    "internal",
    "static",
    "final",
    "abstract",
    "open",
    "override",
    "unsafe",
    "extern",
    "declare",
];

fn keywords(language: &str) -> &'static [&'static str] {
    match language {
        "TypeScript" | "JavaScript" | "Vue" | "Svelte" | "Astro" => &[
            "function",
            "class",
            "interface",
            "type",
            "enum",
            "const",
            "let",
            "var",
        ],
        "Rust" => &["fn", "struct", "enum", "trait", "type", "impl", "mod"],
        "Swift" => &["func", "class", "struct", "enum", "protocol", "extension"],
        "Python" => &["def", "class"],
        "Java" | "Kotlin" => &["class", "interface", "enum", "record", "fun", "object"],
        _ => &[],
    }
}

fn is_identifier(word: &str) -> bool {
    let mut chars = word.chars();
    matches!(chars.next(), Some(first) if first.is_alphabetic() || first == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
}

fn clean_name(word: &str) -> &str {
    word.trim_matches(|c: char| !(c.is_alphanumeric() || c == '_'))
}

/// Recognises a Java-style `Type name(...)` method without parsing the language.
fn java_method_name(line: &str) -> Option<&str> {
    if !(line.ends_with('{') || line.ends_with(';')) {
        return None;
    }
    let open = line.find('(')?;
    let name = clean_name(line[..open].split_whitespace().last()?);
    is_identifier(name).then_some(name)
}

fn declaration_name(language: &str, line: &str) -> Option<String> {
    let line = line.trim();
    if line.is_empty()
        || line.starts_with("//")
        || line.starts_with('#')
        || line.starts_with('*')
        || line.starts_with("/*")
    {
        return None;
    }

    let mut words = line.split_whitespace().peekable();
    while let Some(word) = words.peek() {
        if MODIFIERS.contains(&word.trim_end_matches(':')) {
            words.next();
        } else {
            break;
        }
    }

    let exported = line.starts_with("export") || line.starts_with("pub");
    let keyword = words.next()?;
    let keyword = keyword.split(['(', '<', '{']).next().unwrap_or(keyword);

    if !keywords(language).contains(&keyword) {
        // Java and Kotlin methods carry no leading keyword.
        return matches!(language, "Java" | "Kotlin")
            .then(|| java_method_name(line))
            .flatten()
            .map(|name| name.to_string());
    }

    // A bare `const x = 1` inside a module is noise; an exported one is not.
    if matches!(keyword, "const" | "let" | "var") && !exported {
        return None;
    }

    let name = clean_name(words.next()?);
    is_identifier(name).then(|| name.to_string())
}

/// Top-level declaration names, in file order, deduplicated and capped.
pub fn declarations(language: &str, content: &str, limits: &ContextLimits) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut names = Vec::new();

    for line in content.lines() {
        if names.len() >= limits.max_declarations_per_file {
            break;
        }
        if line.len() > 200 {
            continue;
        }
        if let Some(name) = declaration_name(language, line) {
            if seen.insert(name.clone()) {
                names.push(name);
            }
        }
    }

    names
}

fn numbered(index: usize, line: &str, limits: &ContextLimits) -> String {
    let mut text = line.to_string();
    if text.chars().count() > limits.max_line_chars {
        let kept: String = text.chars().take(limits.max_line_chars).collect();
        text = format!("{kept} … (line truncated)");
    }
    format!("{:>5} | {}\n", index + 1, text)
}

/// Builds a contiguous excerpt centred on the first line that mentions the
/// request, with surrounding lines for context, inside both budgets.
pub fn build(
    content: &str,
    tokens: &BTreeSet<String>,
    limits: &ContextLimits,
    remaining_total: usize,
) -> Excerpt {
    let lines: Vec<&str> = content.lines().collect();
    let budget = limits.max_excerpt_chars.min(remaining_total);

    if lines.is_empty() {
        return Excerpt {
            text: String::new(),
            start_line: 0,
            end_line: 0,
            truncated: false,
            warnings: vec!["This file is empty.".to_string()],
        };
    }
    if budget == 0 {
        return Excerpt {
            text: String::new(),
            start_line: 0,
            end_line: 0,
            truncated: true,
            warnings: vec![
                "The combined context limit was reached before this file was read.".to_string(),
            ],
        };
    }

    let first_hit = lines.iter().position(|line| {
        let lower = line.to_lowercase();
        tokens.iter().any(|token| lower.contains(token.as_str()))
    });

    let start = first_hit
        .map(|hit| hit.saturating_sub(limits.excerpt_context_lines))
        .unwrap_or(0);

    let mut text = String::new();
    let mut end = start;
    for (offset, line) in lines.iter().enumerate().skip(start) {
        let rendered = numbered(offset, line, limits);
        // Never overshoot: the combined budget is a hard ceiling, so a file that
        // does not fit contributes nothing rather than a line too many.
        if text.len() + rendered.len() > budget {
            break;
        }
        text.push_str(&rendered);
        end = offset;
    }

    if text.is_empty() {
        return Excerpt {
            text,
            start_line: 0,
            end_line: 0,
            truncated: true,
            warnings: vec!["The remaining context budget left no room for this file.".to_string()],
        };
    }

    let truncated = start > 0 || end + 1 < lines.len();
    let mut warnings = Vec::new();
    if truncated {
        warnings.push(format!(
            "Showing lines {}-{} of {}.",
            start + 1,
            end + 1,
            lines.len()
        ));
    }
    if first_hit.is_none() && !tokens.is_empty() {
        warnings.push(
            "No line matched your request, so the excerpt starts at the top of the file."
                .to_string(),
        );
    }

    Excerpt {
        text,
        start_line: start + 1,
        end_line: end + 1,
        truncated,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(words: &[&str]) -> BTreeSet<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn detects_the_language_from_the_extension() {
        assert_eq!(language_for("App.tsx"), Some("TypeScript"));
        assert_eq!(language_for("main.rs"), Some("Rust"));
        assert_eq!(language_for("Package.swift"), Some("Swift"));
        assert_eq!(language_for("app.py"), Some("Python"));
        assert_eq!(language_for("Main.java"), Some("Java"));
        assert_eq!(language_for("mystery"), None);
    }

    #[test]
    fn finds_typescript_declarations() {
        let source = r#"
import { useState } from "react";
const internalOnly = 1;
export const TIER_LABELS = {};
export function createPlan() {}
export class PlanBuilder {}
export interface TaskPlan {}
export type ModelTier = "economy";
function localHelper() {}
"#;
        let found = declarations("TypeScript", source, &ContextLimits::default());

        assert!(found.contains(&"TIER_LABELS".to_string()));
        assert!(found.contains(&"createPlan".to_string()));
        assert!(found.contains(&"PlanBuilder".to_string()));
        assert!(found.contains(&"TaskPlan".to_string()));
        assert!(found.contains(&"ModelTier".to_string()));
        assert!(found.contains(&"localHelper".to_string()));
        assert!(!found.contains(&"internalOnly".to_string()));
    }

    #[test]
    fn finds_rust_swift_python_and_java_declarations() {
        assert!(declarations(
            "Rust",
            "pub struct ProjectContext {}\npub enum Tier {}\ntrait Planner {}\nfn build() {}",
            &ContextLimits::default()
        )
        .contains(&"ProjectContext".to_string()));

        assert!(declarations(
            "Swift",
            "public struct SettingsView {}\nfunc reload() {}",
            &ContextLimits::default()
        )
        .contains(&"SettingsView".to_string()));

        assert!(declarations(
            "Python",
            "class Planner:\n    def run(self):\n        pass",
            &ContextLimits::default()
        )
        .contains(&"Planner".to_string()));

        let java = declarations(
            "Java",
            "public class Settings {\n  public void reload() {\n  }\n}",
            &ContextLimits::default(),
        );
        assert!(java.contains(&"Settings".to_string()));
        assert!(java.contains(&"reload".to_string()));
    }

    #[test]
    fn declaration_count_is_capped() {
        let source: String = (0..100)
            .map(|i| format!("export function fn{i}() {{}}\n"))
            .collect();
        let limits = ContextLimits {
            max_declarations_per_file: 5,
            ..ContextLimits::default()
        };

        assert_eq!(declarations("TypeScript", &source, &limits).len(), 5);
    }

    #[test]
    fn the_excerpt_centres_on_the_first_matching_line() {
        let source: String = (1..=60).map(|i| format!("line {i}\n")).collect();
        let source = source.replace("line 30", "the settings toggle lives here");

        let excerpt = build(
            &source,
            &tokens(&["settings"]),
            &ContextLimits::default(),
            60_000,
        );

        assert_eq!(excerpt.start_line, 24); // 30 - 6 context lines
        assert!(excerpt.text.contains("settings toggle"));
        assert!(excerpt.text.starts_with("   24 | "));
        assert!(excerpt.truncated);
    }

    #[test]
    fn line_numbers_are_one_based_and_the_range_matches_the_text() {
        let source = "alpha\nbravo\ncharlie\n";

        let excerpt = build(
            source,
            &tokens(&["alpha"]),
            &ContextLimits::default(),
            60_000,
        );

        assert_eq!((excerpt.start_line, excerpt.end_line), (1, 3));
        assert!(!excerpt.truncated);
        assert_eq!(
            excerpt.text,
            "    1 | alpha\n    2 | bravo\n    3 | charlie\n"
        );
    }

    #[test]
    fn the_per_file_budget_is_respected() {
        let source: String = (1..=500).map(|i| format!("line {i}\n")).collect();
        let limits = ContextLimits {
            max_excerpt_chars: 200,
            ..ContextLimits::default()
        };

        let excerpt = build(&source, &BTreeSet::new(), &limits, 60_000);

        assert!(excerpt.text.len() <= 200 + 32);
        assert!(excerpt.truncated);
        assert!(excerpt.end_line < 500);
    }

    #[test]
    fn an_exhausted_combined_budget_returns_no_content() {
        let excerpt = build("alpha\n", &BTreeSet::new(), &ContextLimits::default(), 0);

        assert!(excerpt.text.is_empty());
        assert!(excerpt.truncated);
        assert_eq!((excerpt.start_line, excerpt.end_line), (0, 0));
        assert!(excerpt.warnings[0].contains("combined context limit"));
    }

    #[test]
    fn very_long_lines_are_elided() {
        let long = "x".repeat(1000);
        let limits = ContextLimits {
            max_line_chars: 50,
            ..ContextLimits::default()
        };

        let excerpt = build(&long, &BTreeSet::new(), &limits, 60_000);

        assert!(excerpt.text.contains("(line truncated)"));
        assert!(excerpt.text.len() < 200);
    }

    #[test]
    fn multibyte_text_is_handled_without_panicking() {
        let source = "// héllo wörld 🙂\nconst emoji = \"日本語のテキスト\";\n";

        let excerpt = build(
            source,
            &tokens(&["emoji"]),
            &ContextLimits::default(),
            60_000,
        );

        assert!(excerpt.text.contains("日本語"));
        assert_eq!(excerpt.start_line, 1);
    }

    #[test]
    fn an_empty_file_is_reported_rather_than_excerpted() {
        let excerpt = build("", &BTreeSet::new(), &ContextLimits::default(), 60_000);

        assert!(excerpt.text.is_empty());
        assert_eq!((excerpt.start_line, excerpt.end_line), (0, 0));
        assert!(excerpt.warnings[0].contains("empty"));
    }
}
