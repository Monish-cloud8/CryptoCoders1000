//! Small, deterministic source checks that do not depend on optional scanners.
//!
//! These checks are deliberately high-signal and evidence-bound. They never
//! copy a matched secret into a finding, and heuristic matches stay `Likely`
//! until a deeper review confirms them.

use std::collections::BTreeSet;

use super::scan::{Category, Evidence, Finding, FindingStatus, Severity, SeveritySource};

const MAX_FILE_CHARS: usize = 512 * 1024;
const MAX_FINDINGS: usize = 200;
const MAX_LOCAL_TAINT_DISTANCE: u32 = 12;

#[derive(Debug, Clone)]
struct LocalTaint {
    name: String,
    line: u32,
    brace_depth: usize,
}

#[derive(Debug, Default, PartialEq)]
pub struct DetectorReport {
    pub findings: Vec<Finding>,
    pub files_scanned: u32,
    pub files_skipped: u32,
    /// Files read by the bounded symbol/taint pass. Kept separate from the
    /// lexical detector count so coverage cannot label one as the other.
    pub analysis_files_scanned: u32,
    pub analysis_files_skipped: u32,
    pub symbols: u32,
    pub edges: u32,
}

/// Build output is allowed to participate in the separate credential-leak
/// pass, but it is never authored source for data-flow rules. Keep this list
/// in one place so a caller cannot accidentally re-enable SQL/HTML/SSRF
/// heuristics merely by passing a generated path to `scan`.
pub(crate) fn is_generated_artifact_path(path: &str) -> bool {
    path.replace('\\', "/").split('/').any(|part| {
        let lower = part.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "dist"
                | "build"
                | "out"
                | ".next"
                | ".open-next"
                | "target"
                | "coverage"
                | "graphify-out"
                | "node_modules"
                | ".turbo"
                | ".cache"
        ) || lower.starts_with("build-")
            || lower.ends_with(".map")
    })
}

/// Scans the bounded file inventory supplied by the host. The host owns the
/// filesystem boundary; this module only receives relative names and content.
pub fn scan(
    files: &[String],
    read_file: &dyn Fn(&str) -> Option<String>,
    now: u64,
) -> DetectorReport {
    scan_internal(files, read_file, now, true)
}

/// Generated bundles are scanned for credentials, but not for source-level
/// data-flow rules. Framework and language-server internals routinely contain
/// `exec`, `query`, and HTML sink names that are unrelated to this project.
pub fn scan_artifacts(
    files: &[String],
    read_file: &dyn Fn(&str) -> Option<String>,
    now: u64,
) -> DetectorReport {
    scan_internal(files, read_file, now, false)
}

fn scan_internal(
    files: &[String],
    read_file: &dyn Fn(&str) -> Option<String>,
    now: u64,
    include_vulnerability_rules: bool,
) -> DetectorReport {
    let mut report = DetectorReport::default();
    let mut seen_files = BTreeSet::new();
    for file in files {
        if report.findings.len() >= MAX_FINDINGS {
            break;
        }
        if !seen_files.insert(normalize_scan_path(file)) {
            continue;
        }
        let Some(text) = read_file(file) else {
            report.files_skipped += 1;
            continue;
        };
        if text.len() > MAX_FILE_CHARS {
            report.files_skipped += 1;
            continue;
        }
        if text.contains('\0') {
            report.files_skipped += 1;
            continue;
        }
        report.files_scanned += 1;
        let include_vulnerability_rules =
            include_vulnerability_rules && !is_generated_artifact_path(file);
        if include_vulnerability_rules
            && matches!(
                std::path::Path::new(file)
                    .file_name()
                    .and_then(|name| name.to_str()),
                Some("package.json" | "tauri.conf.json")
            )
            && serde_json::from_str::<serde_json::Value>(&text).is_err()
        {
            let error = serde_json::from_str::<serde_json::Value>(&text).unwrap_err();
            let mut finding = make_finding(file, error.line() as u32, "invalid-json-config", Category::Configuration,
                "Configuration is not valid JSON", "The application cannot parse this configuration file. A missing comma, quote, or bracket can prevent tools from starting.",
                Severity::High, 100, None, "A05:2021", "Correct the JSON syntax at the reported line, then run the project's configuration or build check.", now);
            finding.status = FindingStatus::Confirmed;
            finding.evidence[0].detail = format!(
                "JSON parser rejected this file at line {}, column {}. Contents omitted.",
                error.line(),
                error.column()
            );
            report.findings.push(finding);
        }
        let mut test_block_depth: Option<usize> = None;
        let mut block_comment = false;
        let mut brace_depth = 0usize;
        let mut local_taints: Vec<LocalTaint> = Vec::new();
        for (index, line) in text.lines().enumerate() {
            if report.findings.len() >= MAX_FINDINGS {
                break;
            }
            let line_number = index as u32 + 1;
            let trimmed = line.trim_start();
            if block_comment {
                if trimmed.contains("*/") {
                    block_comment = false;
                }
                continue;
            }
            if trimmed.starts_with("/*") {
                block_comment = !trimmed.contains("*/");
                continue;
            }
            if test_block_depth.is_some() {
                let (opens, closes) = brace_counts(line);
                let depth = test_block_depth.unwrap_or_default();
                let next = depth.saturating_add(opens).saturating_sub(closes);
                test_block_depth = (next > 0).then_some(next);
                continue;
            }
            if trimmed.starts_with("#[cfg(test)]") || trimmed.starts_with("#[test]") {
                let (opens, closes) = brace_counts(line);
                let depth = opens.saturating_sub(closes);
                test_block_depth = if depth == 0 && line.contains(';') {
                    None
                } else {
                    Some(depth)
                };
                continue;
            }
            // Comments and test fixtures are context, not production evidence.
            if is_comment_line(line)
                || is_test_or_fixture_path(file)
                || is_detector_implementation_path(file)
            {
                continue;
            }
            local_taints.retain(|taint| {
                line_number.saturating_sub(taint.line) <= MAX_LOCAL_TAINT_DISTANCE
                    && brace_depth >= taint.brace_depth
            });

            if include_vulnerability_rules && supports_local_taint(file) {
                if let Some(name) = direct_input_assignment(line) {
                    local_taints.retain(|taint| taint.name != name);
                    local_taints.push(LocalTaint {
                        name,
                        line: line_number,
                        brace_depth,
                    });
                } else if let Some(name) = simple_reassignment_target(line) {
                    // A later assignment that is not itself a direct input source
                    // invalidates our tiny local-flow fact. This intentionally
                    // sacrifices recall instead of claiming a stale taint.
                    local_taints.retain(|taint| taint.name != name);
                }
            }
            if let Some(rule) = secret_rule(file, line) {
                report.findings.push(make_finding(
                    file,
                    line_number,
                    rule,
                    Category::Secret,
                    secret_title(rule),
                    secret_description(rule),
                    Severity::High,
                    82,
                    cwe_for(rule),
                    "A07:2021",
                    secret_recommendation(),
                    now,
                ));
            }
            if report.findings.len() >= MAX_FINDINGS {
                break;
            }
            if include_vulnerability_rules {
                if let Some(rule) = vulnerability_rule(line) {
                    let (title, description, severity, confidence, cwe, owasp, recommendation) =
                        vulnerability_text(rule);
                    report.findings.push(make_finding(
                        file,
                        line_number,
                        rule,
                        Category::StaticSecurity,
                        title,
                        description,
                        severity,
                        confidence,
                        cwe,
                        owasp,
                        recommendation,
                        now,
                    ));
                } else if let Some(source_line) = local_taints
                    .iter()
                    .filter(|taint| taint.brace_depth <= brace_depth)
                    .find_map(|taint| {
                        local_sql_sink_uses_taint(line, &taint.name).then_some(taint.line)
                    })
                {
                    let (title, description, severity, _confidence, cwe, owasp, recommendation) =
                        vulnerability_text("sql-injection");
                    let mut finding = make_finding(
                        file,
                        line_number,
                        "sql-injection-local-flow",
                        Category::StaticSecurity,
                        title,
                        description,
                        severity,
                        68,
                        cwe,
                        owasp,
                        recommendation,
                        now,
                    );
                    finding.start_line = Some(source_line);
                    finding.end_line = Some(line_number);
                    finding.evidence[0].source =
                        format!("{}:{}-{}", safe_path(file), source_line, line_number);
                    finding.evidence[0].detail = "A direct request/input assignment and a string-built SQL sink were found within the same bounded local block. This is a conservative local-flow heuristic, not proof of exploitability.".to_string();
                    report.findings.push(finding);
                }
            }

            let (opens, closes) = brace_counts(line);
            brace_depth = brace_depth.saturating_add(opens).saturating_sub(closes);
        }
    }
    if include_vulnerability_rules && report.findings.len() < MAX_FINDINGS {
        // The lexical rules above remain intentionally cheap and conservative.
        // Add the bounded symbol/taint pass as a separate layer so cross-file
        // aliases and call boundaries do not depend on adjacent lines.
        let analysis = super::analysis::analyze(files, read_file, now);
        report.analysis_files_scanned = analysis.files_scanned;
        report.analysis_files_skipped = analysis.files_skipped;
        report.symbols = analysis.symbols;
        report.edges = analysis.edges;
        for finding in analysis.findings {
            if report.findings.len() >= MAX_FINDINGS {
                break;
            }
            if !report.findings.iter().any(|existing| {
                existing.code == finding.code
                    && existing.file == finding.file
                    && existing.start_line == finding.start_line
            }) {
                report.findings.push(finding);
            }
        }
        let tauri = super::tauri_analyzer::analyze(files, read_file, now);
        report.symbols = report.symbols.saturating_add(tauri.symbols);
        report.edges = report.edges.saturating_add(tauri.edges);
        for finding in tauri.findings {
            if report.findings.len() >= MAX_FINDINGS {
                break;
            }
            if !report.findings.iter().any(|existing| {
                existing.code == finding.code
                    && existing.file == finding.file
                    && existing.start_line == finding.start_line
            }) {
                report.findings.push(finding);
            }
        }
        let web = super::web_rules::analyze(files, read_file, now);
        for finding in web.findings {
            if report.findings.len() >= MAX_FINDINGS {
                break;
            }
            if !report.findings.iter().any(|existing| {
                existing.code == finding.code
                    && existing.file == finding.file
                    && existing.start_line == finding.start_line
            }) {
                report.findings.push(finding);
            }
        }
    }
    report
}

fn supports_local_taint(path: &str) -> bool {
    matches!(
        std::path::Path::new(path)
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.to_ascii_lowercase())
            .as_deref(),
        Some("js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs")
    )
}

fn direct_input_assignment(line: &str) -> Option<String> {
    let stripped = line.trim();
    let rest = ["const ", "let ", "var "]
        .iter()
        .find_map(|prefix| stripped.strip_prefix(prefix))?;
    let (left, right) = rest.split_once('=')?;
    let name = left.trim();
    if !is_identifier(name) || !contains_direct_input(right) {
        return None;
    }
    Some(name.to_string())
}

fn simple_reassignment_target(line: &str) -> Option<String> {
    let stripped = line.trim();
    if stripped.starts_with("const ")
        || stripped.starts_with("let ")
        || stripped.starts_with("var ")
    {
        return None;
    }
    let (left, _right) = stripped.split_once('=')?;
    let name = left.trim();
    is_identifier(name).then(|| name.to_string())
}

fn contains_direct_input(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "req.query.",
        "req.params.",
        "req.body.",
        "request.query.",
        "request.params.",
        "request.body.",
        "req[",
        "request[",
        "searchparams.get(",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn is_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_' || first == '$')
        && chars.all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '$'
        })
}

fn local_sql_sink_uses_taint(line: &str, name: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if !(lower.contains(".query(") || lower.contains(".execute(")) {
        return false;
    }
    let plus_forms = [
        format!("+ {name}"),
        format!("+{name}"),
        format!("{name} +"),
        format!("{name}+"),
    ];
    let template = format!("${{{name}}}");
    plus_forms.iter().any(|needle| line.contains(needle)) || line.contains(&template)
}

fn is_comment_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
        || trimmed.starts_with("*/")
        || trimmed.starts_with('#')
}

fn brace_counts(line: &str) -> (usize, usize) {
    let mut opens = 0;
    let mut closes = 0;
    let mut quote = None;
    let mut escaped = false;
    for character in line.chars() {
        if let Some(active_quote) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == active_quote {
                quote = None;
            }
            continue;
        }
        if matches!(character, '"' | '\'' | '`') {
            quote = Some(character);
        } else if character == '{' {
            opens += 1;
        } else if character == '}' {
            closes += 1;
        }
    }
    (opens, closes)
}

pub(crate) fn is_test_or_fixture_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    lower.starts_with("__tests__/")
        || lower.starts_with("tests/")
        || lower.starts_with("test/")
        || lower.starts_with("fixtures/")
        || lower.starts_with("fixture/")
        || lower.starts_with("mocks/")
        || lower.contains("/__tests__/")
        || lower.contains("/tests/")
        || lower.contains("/test/")
        || lower.contains("/fixtures/")
        || lower.contains("/fixture/")
        || lower.contains("/mocks/")
        || lower.contains("/benchmark/")
        || lower.contains("/benchmarks/")
        || lower.ends_with(".test.ts")
        || lower.ends_with(".test.tsx")
        || lower.ends_with(".test.js")
        || lower.ends_with(".test.jsx")
        || lower.ends_with(".test.mjs")
        || lower.ends_with(".test.cjs")
        || lower.ends_with(".spec.ts")
        || lower.ends_with(".spec.tsx")
        || lower.ends_with(".spec.js")
        || lower.ends_with(".spec.jsx")
        || lower.ends_with(".spec.mjs")
        || lower.ends_with(".spec.cjs")
        || lower.contains(".fixture.")
        || file == "benchmark.rs"
        || lower.ends_with("/tests.rs")
        || lower == "tests.rs"
        || lower.ends_with("_tests.rs")
        || lower.ends_with("_test.rs")
        || lower.ends_with("_test.go")
}

fn is_detector_implementation_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower == "src-tauri/src/proofcheck/detectors.rs" || lower.ends_with("/proofcheck/detectors.rs")
}

fn normalize_scan_path(path: &str) -> String {
    let mut normalized = path.trim().replace('\\', "/");
    while normalized.starts_with("./") {
        normalized.drain(..2);
    }
    normalized
}

#[allow(clippy::too_many_arguments)]
fn make_finding(
    file: &str,
    line: u32,
    rule: &str,
    category: Category,
    title: &str,
    description: &str,
    severity: Severity,
    confidence: u8,
    cwe: Option<&str>,
    owasp: &str,
    recommendation: &str,
    now: u64,
) -> Finding {
    let file = safe_path(file);
    let location = format!("{file}:{line}");
    Finding {
        id: String::new(),
        code: format!("source:{rule}"),
        category,
        title: title.to_string(),
        description: format!(
            "{description} This is a line-local deterministic heuristic, not proof of end-to-end data flow or exploitability; treat it as review-only unless independently verified."
        ),
        severity,
        severity_source: SeveritySource::Estimated,
        confidence,
        status: FindingStatus::Likely,
        triage: Default::default(),
        file: Some(file),
        start_line: Some(line),
        end_line: Some(line),
        cwe_id: cwe.map(str::to_string),
        owasp_category: Some(owasp.to_string()),
        cve_ids: Vec::new(),
        known_exploited: false,
        scanner_source: None,
        affected_component: None,
        fixed_version: None,
        dependency_scope: None,
        advisory_source: None,
        recommendation: recommendation.to_string(),
        detected_by: "Deterministic source detector".to_string(),
        verification: None,
        evidence: vec![Evidence {
            kind: "source".to_string(),
            source: location,
            detail: "A line-local source heuristic matched. The sensitive value/source line is redacted; this evidence proves only that the pattern matched, not exploitability or cross-function data flow.".to_string(),
            at: now,
        }],
        created_at: now,
    }
}

fn safe_path(path: &str) -> String {
    let mut safe: String = path
        .chars()
        .filter(|character| !character.is_control())
        .take(240)
        .collect();
    if safe.is_empty() {
        safe.push_str("unknown-file");
    }
    safe
}

fn secret_rule(file: &str, line: &str) -> Option<&'static str> {
    let lower = line.to_ascii_lowercase();
    if line.contains("-----BEGIN ") && lower.contains("private key-----") {
        return Some("private-key");
    }
    if has_provider_token(line) {
        return Some("provider-token");
    }
    if has_aws_access_key(line) {
        return Some("aws-access-key");
    }
    if has_sensitive_assignment(
        line,
        is_dotenv_like_path(file),
        is_generated_artifact_path(file),
    ) {
        return Some("sensitive-assignment");
    }
    if looks_like_jwt(line) {
        return Some("jwt");
    }
    None
}

fn is_dotenv_like_path(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(lower.as_str());
    name == ".env"
        || name.starts_with(".env.")
        || matches!(
            std::path::Path::new(name)
                .extension()
                .and_then(|extension| extension.to_str()),
            Some("env" | "ini" | "conf" | "properties")
        )
}

fn has_sensitive_assignment(
    original: &str,
    dotenv_like_path: bool,
    generated_artifact: bool,
) -> bool {
    let sensitive = [
        "apikey",
        "clientsecret",
        "secretkey",
        "password",
        "token",
        "accesstoken",
        "privatekey",
    ];
    let separator = original.find('=').or_else(|| original.find(':'));
    let Some(separator) = separator else {
        return false;
    };
    let left = original[..separator].trim();
    // A route such as `forgot-password/page` is a path, not a credential key.
    // Rejecting path-like keys prevents generated route manifests from being
    // reported as hard-coded passwords while retaining real JSON properties
    // such as `"password": "..."`.
    if left.contains('/') || left.contains('\\') {
        return false;
    }
    let left = left
        .strip_prefix("const ")
        .or_else(|| left.strip_prefix("let "))
        .or_else(|| left.strip_prefix("var "))
        .or_else(|| left.strip_prefix("pub "))
        .or_else(|| left.strip_prefix("static "))
        .unwrap_or(left)
        .trim();
    let left = left.split(':').next().unwrap_or(left).trim();
    let key = left
        .rsplit(|character: char| matches!(character, '{' | '[' | ','))
        .next()
        .unwrap_or(left)
        .trim()
        .trim_matches(['"', '\'']);
    if key.is_empty()
        || key.contains(['(', ')', '?', '!', ';'])
        || key.split_whitespace().count() > 1
    {
        return false;
    }
    let key = key.to_ascii_lowercase().replace(['-', '_'], "");
    let key_is_sensitive = sensitive
        .iter()
        .any(|name| key == *name || (key.ends_with(name) && key.len() <= name.len() + 20));
    if !key_is_sensitive {
        return false;
    }
    let value = original[separator + 1..]
        .trim()
        .trim_end_matches([',', ';'])
        .trim();
    let quoted = matches!(value.chars().next(), Some('"' | '\'' | '`'));
    // In source code a non-quoted right-hand side is normally a variable or a
    // function call (`let token = keychain.read(...)`), not a pasted secret.
    // Bare values are retained for dotenv-style files only.
    let dotenv_assignment = original.as_bytes().get(separator) == Some(&b'=');
    if !quoted && (!dotenv_like_path || !dotenv_assignment) {
        return false;
    }
    let value = if let Some(quote) = value.chars().next() {
        if matches!(quote, '"' | '\'' | '`') {
            let rest = &value[quote.len_utf8()..];
            let Some(end) = rest.find(quote) else {
                return false;
            };
            &rest[..end]
        } else {
            value.split_whitespace().next().unwrap_or_default()
        }
    } else {
        return false;
    };
    value.len() >= 12
        && !value.chars().any(char::is_whitespace)
        && (quoted
            || value
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "_./+=-".contains(character)))
        && !is_placeholder(value)
        && (!generated_artifact || looks_like_credential_literal(value))
}

/// Generated bundles contain many strings under names such as `password` and
/// `token` that are routes, form metadata, HTML, or human-readable labels. A
/// generated-artifact secret finding must therefore have a compact,
/// credential-shaped literal in addition to the sensitive key name.
fn looks_like_credential_literal(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if value.starts_with('/')
        || value.starts_with("./")
        || value.starts_with("../")
        || lower.starts_with("http:")
        || lower.starts_with("https:")
        || lower.starts_with("data:")
        || lower.contains("://")
        || value.contains('<')
        || value.contains('>')
    {
        return false;
    }

    let has_digit = value.chars().any(|character| character.is_ascii_digit());
    let has_upper = value
        .chars()
        .any(|character| character.is_ascii_uppercase());
    let symbol_count = value
        .chars()
        .filter(|character| !character.is_ascii_alphanumeric())
        .count();
    value.chars().count() >= 16 && (has_digit || has_upper || symbol_count >= 2)
}

fn is_placeholder(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    [
        "process.env",
        "import.meta.env",
        "env::var",
        "getenv(",
        "example",
        "placeholder",
        "changeme",
        "dummy",
        "your_",
        "your-",
        "redacted",
        "<secret>",
        "xxx",
        "masked",
        "test-secret",
        "test-token",
        "test_secret",
        "test_token",
        "publishable-test",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || (value.starts_with("__") && value.ends_with("__"))
        || value
            .chars()
            .next()
            .is_some_and(|first| value.chars().all(|character| character == first))
        || value.contains('•')
        || value.contains("...")
        || value.contains('…')
}

fn has_provider_token(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    [
        "sk-", "sk_live_", "ghp_", "gho_", "glpat-", "xoxb-", "xoxp-", "AIza",
    ]
    .iter()
    .any(|prefix| {
        lower
            .match_indices(&prefix.to_ascii_lowercase())
            .any(|(index, _)| {
                let boundary = index == 0
                    || line[..index].chars().next_back().is_some_and(|character| {
                        !(character.is_ascii_alphanumeric() || character == '_' || character == '-')
                    });
                if !boundary {
                    return false;
                }
                let candidate = lower[index + prefix.len()..]
                    .split(|character: char| {
                        character.is_whitespace()
                            || matches!(character, '"' | '\'' | '`' | ')' | '}' | ',' | ';')
                    })
                    .next()
                    .unwrap_or_default();
                candidate.chars().take(8).count() >= 8
                    && candidate.chars().take(8).all(|character| {
                        character.is_ascii_alphanumeric() || "_-".contains(character)
                    })
                    && !is_placeholder(candidate)
            })
    })
}

fn has_aws_access_key(line: &str) -> bool {
    ["AKIA", "ASIA"].iter().any(|prefix| {
        line.match_indices(prefix).any(|(index, _)| {
            let boundary = index == 0
                || line[..index].chars().next_back().is_some_and(|character| {
                    !(character.is_ascii_alphanumeric() || character == '_')
                });
            if !boundary {
                return false;
            }
            line[index + prefix.len()..].chars().take(16).count() == 16
                && line[index + prefix.len()..]
                    .chars()
                    .take(16)
                    .all(|character| character.is_ascii_uppercase() || character.is_ascii_digit())
        })
    })
}

fn looks_like_jwt(line: &str) -> bool {
    line.split_whitespace()
        .any(|word| word.starts_with("eyJ") && word.matches('.').count() == 2 && word.len() > 40)
}

fn vulnerability_rule(line: &str) -> Option<&'static str> {
    let lower = line.to_ascii_lowercase();
    let input = contains_input_marker(&lower);
    if (lower.contains("innerhtml") || lower.contains("dangerouslysetinnerhtml")) && input {
        return Some("xss-sink");
    }
    if (lower.contains("eval(") || lower.contains("new function(")) && input {
        return Some("code-injection");
    }
    if (lower.contains(".query(") || lower.contains(".execute("))
        && (line.contains('+') || line.contains("${"))
        && input
    {
        return Some("sql-injection");
    }
    if sink_arguments_contain_input(
        &lower,
        &[
            "child_process.exec(",
            "execsync(",
            "system(",
            "command::new(",
        ],
    ) {
        return Some("command-injection");
    }
    if sink_arguments_contain_input(&lower, &["readfile(", "sendfile(", "fs.open("]) {
        return Some("path-traversal");
    }
    if sink_arguments_contain_input(
        &lower,
        &["fetch(", "axios.get(", "axios.request(", "http.request("],
    ) {
        return Some("ssrf");
    }
    if lower.contains("access-control-allow-origin") && lower.contains("*") {
        return Some("permissive-cors");
    }
    None
}

fn contains_input_marker(text: &str) -> bool {
    [
        "req.",
        "request.",
        "req[",
        "request[",
        "params.",
        "params[",
        "query.",
        "query[",
        "body.",
        "body[",
        "location.",
        "searchparams",
        "user_input",
        "userinput",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn sink_arguments_contain_input(line: &str, sinks: &[&str]) -> bool {
    sinks.iter().any(|sink| {
        line.match_indices(sink).any(|(position, _)| {
            let open = position + sink.len() - 1;
            call_arguments(&line[open..]).is_some_and(contains_input_marker)
        })
    })
}

fn call_arguments(call: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    for (index, character) in call.char_indices() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' | '`' => quote = Some(character),
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&call[1..index]);
                }
            }
            _ => {}
        }
    }
    None
}

fn secret_title(rule: &str) -> &'static str {
    match rule {
        "private-key" => "Private key appears in project files",
        "provider-token" => "Provider API token appears in project files",
        "aws-access-key" => "AWS access key appears in project files",
        "jwt" => "JWT-like token appears in project files",
        _ => "Potential hard-coded secret appears in project files",
    }
}

fn secret_description(rule: &str) -> &'static str {
    match rule {
        "private-key" => "A private-key header was found in project content. The key material is never displayed.",
        "provider-token" => "A provider token pattern was found in project content. The token value is never displayed.",
        "aws-access-key" => "An AWS access-key pattern was found in project content. The key value is never displayed.",
        "jwt" => "A JWT-like value was found in project content. The token value is never displayed.",
        _ => "A sensitive assignment contains a non-placeholder value. The value is never displayed.",
    }
}

fn secret_recommendation() -> &'static str {
    "Rotate the credential if it is real, remove it from tracked files, and load it from a secret manager or runtime environment."
}

fn cwe_for(rule: &str) -> Option<&'static str> {
    match rule {
        "private-key" | "provider-token" | "aws-access-key" | "sensitive-assignment" | "jwt" => {
            Some("CWE-798")
        }
        _ => None,
    }
}

fn vulnerability_text(
    rule: &str,
) -> (
    &'static str,
    &'static str,
    Severity,
    u8,
    Option<&'static str>,
    &'static str,
    &'static str,
) {
    match rule {
        "xss-sink" => (
            "User-controlled data reaches an HTML sink",
            "A source line combines user-controlled input with an HTML rendering sink, which can enable cross-site scripting.",
            Severity::High,
            78,
            Some("CWE-79"),
            "A03:2021",
            "Encode untrusted output for its context and avoid raw HTML sinks for user-controlled data.",
        ),
        "code-injection" => (
            "User-controlled data reaches dynamic code execution",
            "A source line combines user-controlled input with dynamic code execution, which can enable arbitrary code execution.",
            Severity::Critical,
            76,
            Some("CWE-95"),
            "A03:2021",
            "Remove dynamic evaluation and use a constrained parser or an allowlisted operation instead.",
        ),
        "sql-injection" => (
            "User-controlled data is combined into a database query",
            "A query or execute call is built with user-controlled data instead of a clearly parameterized statement.",
            Severity::High,
            78,
            Some("CWE-89"),
            "A03:2021",
            "Use parameterized queries or the database client’s query builder and validate identifiers separately.",
        ),
        "command-injection" => (
            "User-controlled data reaches a command runner",
            "This code places user-controlled text into a command runner. A malicious value could cause an unintended command to run; review the surrounding validation before treating it as confirmed.",
            Severity::Critical,
            76,
            Some("CWE-78"),
            "A03:2021",
            "Avoid shell evaluation, use an argument-array API, and allowlist commands and arguments.",
        ),
        "path-traversal" => (
            "User-controlled data reaches a filesystem path",
            "This code uses user-controlled text to choose a file. Without a check that the resolved path stays inside the allowed folder, someone could read or change files outside it.",
            Severity::High,
            72,
            Some("CWE-22"),
            "A01:2021",
            "Resolve against an allowed root, canonicalize before access, and reject traversal outside that root.",
        ),
        "ssrf" => (
            "User-controlled data reaches an outbound request",
            "An outbound request uses user-controlled data without visible host validation, which may enable server-side request forgery.",
            Severity::High,
            72,
            Some("CWE-918"),
            "A10:2021",
            "Use an explicit host allowlist, block private address ranges, and validate redirects as well as the initial URL.",
        ),
        _ => (
            "Permissive cross-origin policy detected",
            "A wildcard cross-origin policy can allow unintended origins to read responses when credentials or sensitive data are present.",
            Severity::Medium,
            70,
            Some("CWE-942"),
            "A05:2021",
            "Allowlist trusted origins and keep credentialed cross-origin access disabled unless it is required.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_and_redacts_common_api_keys() {
        let files = vec!["src/config.ts".to_string(), ".env".to_string()];
        let report = scan(
            &files,
            &|file| match file {
                "src/config.ts" => Some("export const API_KEY = 'sk-live-1234567890';".into()),
                ".env" => Some("AWS_ACCESS_KEY_ID=AKIA1234567890ABCDEF".into()),
                _ => None,
            },
            10,
        );
        assert_eq!(report.files_scanned, 2);
        assert!(report.findings.iter().any(|finding| {
            finding.category == Category::Secret && finding.code == "source:provider-token"
        }));
        assert!(report.findings.iter().any(|finding| {
            finding.category == Category::Secret && finding.code == "source:aws-access-key"
        }));
        let serialized = serde_json::to_string(&report.findings).expect("findings serialize");
        assert!(!serialized.contains("1234567890"));
        assert!(!serialized.contains("AKIA"));
    }

    #[test]
    fn ignores_environment_references_and_placeholders() {
        let files = vec!["src/config.ts".to_string()];
        let report = scan(
            &files,
            &|_| {
                Some(
                    "const API_KEY = process.env.API_KEY;\nconst token = 'placeholder-value';\nlet token = keychain.read_credential(provider);"
                        .into(),
                )
            },
            10,
        );
        assert!(report.findings.is_empty());
    }

    #[test]
    fn does_not_report_benchmark_cases_as_application_vulnerabilities() {
        let files = vec!["src-tauri/src/proofcheck/benchmark.rs".to_string()];
        let source = "const id = req.query.id;\ndb.query('SELECT * FROM users WHERE id=' + id);\nexport const API_KEY = 'sk-live-1234567890';\napp.post('/users/:id', (req, res) => { req.cookies.session; db.findById(req.params.id); update(req.body); });";
        let report = scan(&files, &|_| Some(source.to_string()), 10);
        assert!(report.findings.iter().all(|finding| {
            !matches!(
                finding.code.as_str(),
                "source:provider-token"
                    | "source:sql-injection"
                    | "taint:sql-injection"
                    | "auth:idor-candidate"
                    | "web:csrf-candidate"
            )
        }));
    }

    #[test]
    fn source_rule_requires_input_inside_the_relevant_sink() {
        assert_eq!(
            vulnerability_rule("const url = req.query.url; return fetch(allowlist(url));"),
            None
        );
        assert_eq!(
            vulnerability_rule("const name = req.query.name; return readFile(validatePath(name));"),
            None
        );
        assert_eq!(
            vulnerability_rule(
                "const command = req.query.command; return child_process.spawn('git', [command]);"
            ),
            None
        );
        assert_eq!(
            vulnerability_rule("return fetch(req.query.url);"),
            Some("ssrf")
        );
        assert_eq!(
            vulnerability_rule("return readFile(path.join('/srv', req.params.name));"),
            Some("path-traversal")
        );
        assert_eq!(
            vulnerability_rule("return child_process.exec(req.body.command);"),
            Some("command-injection")
        );
    }

    #[test]
    fn does_not_treat_variables_route_keys_or_placeholders_as_secrets() {
        let files = vec![
            "src/SecuritySettings.tsx".to_string(),
            ".next/server/app-paths-manifest.json".to_string(),
            ".next/server/chunks/ssr/app.js".to_string(),
            "lib/stripe-checkout.test.mjs".to_string(),
        ];
        let report = scan(
            &files,
            &|file| match file {
                "src/SecuritySettings.tsx" => {
                    Some("if (hasPassword) attributes.current_password = currentPassword;".into())
                }
                ".next/server/app-paths-manifest.json" => {
                    Some("{\"forgot-password/page\":\"/forgot-password\"}".into())
                }
                ".next/server/chunks/ssr/app.js" => {
                    Some("const demo = 'sk_live_123456789abcdef...';".into())
                }
                "lib/stripe-checkout.test.mjs" => {
                    Some("const fixture = { client_secret: \"cs_test_secret\" };".into())
                }
                _ => None,
            },
            10,
        );
        assert!(report.findings.is_empty());
    }

    #[test]
    fn detects_literal_secrets_but_not_source_identifiers() {
        let files = vec!["src/config.ts".to_string(), ".env.local".to_string()];
        let report = scan(
            &files,
            &|file| match file {
                "src/config.ts" => Some(
                    "const API_KEY = \"a-real-looking-secret-value\";\nconst token = currentToken;"
                        .into(),
                ),
                ".env.local" => Some("SERVICE_PASSWORD=secret-value-that-is-long".into()),
                _ => None,
            },
            10,
        );
        assert_eq!(
            report
                .findings
                .iter()
                .filter(|finding| finding.code == "source:sensitive-assignment")
                .count(),
            2
        );
    }

    #[test]
    fn detects_typed_sensitive_literals() {
        let files = vec!["src/config.ts".to_string()];
        let report = scan(
            &files,
            &|_| Some("const PASSWORD: string = \"passphrase-that-is-secret\";".into()),
            10,
        );
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.code == "source:sensitive-assignment"));
    }

    #[test]
    fn reports_high_signal_injection_patterns_without_source_contents() {
        let files = vec!["src/server.ts".to_string()];
        let report = scan(
            &files,
            &|_| Some("db.query(`SELECT * FROM users WHERE id=${req.query.id}`);".into()),
            10,
        );
        let finding = report
            .findings
            .iter()
            .find(|finding| finding.code == "source:sql-injection")
            .expect("SQL injection heuristic");
        assert_eq!(finding.status, FindingStatus::Likely);
        assert!(!finding.evidence[0].detail.contains("SELECT"));
    }

    #[test]
    fn detects_bounded_multiline_sql_flow_without_claiming_confirmation() {
        let files = vec!["src/server.ts".to_string()];
        let report = scan(
            &files,
            &|_| {
                Some(
                    "const id = req.query.id;\nconst prefix = 'SELECT * FROM users WHERE id=';\ndb.query(prefix + id);"
                        .into(),
                )
            },
            10,
        );
        let finding = report
            .findings
            .iter()
            .find(|finding| finding.code == "source:sql-injection-local-flow")
            .expect("bounded local SQL flow heuristic");
        assert_eq!(finding.status, FindingStatus::Likely);
        assert_eq!(finding.start_line, Some(1));
        assert_eq!(finding.end_line, Some(3));
        assert_eq!(finding.confidence, 68);
        assert!(finding.evidence[0].detail.contains("heuristic"));
    }

    #[test]
    fn multiline_sql_flow_does_not_flag_parameterized_query() {
        let files = vec!["src/server.ts".to_string()];
        let report = scan(
            &files,
            &|_| {
                Some(
                    "const id = req.query.id;\ndb.query('SELECT * FROM users WHERE id = $1', [id]);"
                        .into(),
                )
            },
            10,
        );
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code == "source:sql-injection-local-flow"));
    }

    #[test]
    fn multiline_sql_flow_drops_taint_after_reassignment() {
        let files = vec!["src/server.ts".to_string()];
        let report = scan(
            &files,
            &|_| {
                Some(
                    "let id = req.query.id;\nid = sanitizeIdentifier(id);\ndb.query('SELECT * FROM users WHERE id=' + id);"
                        .into(),
                )
            },
            10,
        );
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code == "source:sql-injection-local-flow"));
    }

    #[test]
    fn ignores_comments_prose_and_token_like_substrings() {
        let files = vec!["src/styles.css".to_string(), ".env.example".to_string()];
        let report = scan(
            &files,
            &|file| {
                match file {
                "src/styles.css" => Some(
                    "src: url(\"./fonts/CabinetGrotesk-Variable.woff2\");\nconst label = \"Access token\";\nconst className = \"task-prompt__input\";"
                        .into(),
                ),
                ".env.example" => Some("# API_KEY= # only for local development".into()),
                _ => None,
            }
            },
            10,
        );
        assert!(report.findings.is_empty());
    }

    #[test]
    fn generated_bundles_do_not_produce_data_flow_findings() {
        let files = vec!["dist/assets/vendor.js".to_string()];
        let report = scan_artifacts(
            &files,
            &|_| Some("new Function(req.query.q); db.query(`SELECT ${params.id}`);".into()),
            10,
        );
        assert!(report.findings.is_empty());
    }

    #[test]
    fn generated_paths_keep_only_the_redacted_credential_pass() {
        let files = vec![".open-next/server/default/app.html".to_string()];
        let content = "-----BEGIN PRIVATE KEY-----\nnew Function(req.query.q); db.query(`SELECT ${params.id}`); fetch(req.query.url);";
        let report = scan(&files, &|_| Some(content.into()), 10);
        assert_eq!(
            report
                .findings
                .iter()
                .filter(|finding| finding.category == Category::Secret)
                .count(),
            1
        );
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code.contains("sql") || finding.code.contains("ssrf")));
        let serialized = serde_json::to_string(&report.findings).expect("findings serialize");
        assert!(!serialized.contains("PRIVATE KEY"));
    }

    #[test]
    fn generated_route_values_are_not_described_as_credentials() {
        let files = vec![".open-next/server/route-manifest.json".to_string()];
        let report = scan_artifacts(
            &files,
            &|_| {
                Some(
                    "{\"password\":\"/forgot-password/page\"}\n{\"token\":\"outbound-flow\"}\n{\"password\":\"current-password\"}".into(),
                )
            },
            10,
        );
        assert!(report.findings.is_empty());
    }

    #[test]
    fn repeated_file_inventory_entries_produce_one_finding() {
        let files = vec!["src/config.ts".to_string(), "./src/config.ts".to_string()];
        let report = scan(&files, &|_| Some("-----BEGIN PRIVATE KEY-----".into()), 10);
        assert_eq!(report.files_scanned, 1);
        assert_eq!(report.findings.len(), 1);
    }

    #[test]
    fn mcp_request_parameters_are_not_reported_as_ssrf() {
        let files = vec!["src-tauri/src/tools.rs".to_string()];
        let report = scan(
            &files,
            &|_| Some("session.request(\"tools/call\", params)".into()),
            10,
        );
        assert!(report.findings.is_empty());
    }

    #[test]
    fn skips_embedded_rust_test_modules_but_keeps_production_code() {
        let files = vec!["src-tauri/src/session.rs".to_string()];
        let report = scan(
            &files,
            &|_| {
                Some(
                    "#[cfg(test)]\nmod tests {\n    const TOKEN: &str = \"sk-test-secret\";\n}\nconst API_KEY: &str = \"sk-live-1234567890\";"
                        .into(),
                )
            },
            10,
        );
        assert_eq!(
            report
                .findings
                .iter()
                .filter(|finding| finding.code == "source:provider-token")
                .count(),
            1
        );
    }
}
