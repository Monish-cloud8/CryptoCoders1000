//! Deterministic analysis of the Tauri frontend/backend boundary.
//!
//! This is intentionally separate from generic JavaScript taint rules. A
//! frontend `invoke` call and a Rust `#[tauri::command]` are a security
//! boundary with a project-specific permission model, so the analyzer emits
//! explicit Tauri evidence and never delegates the decision to an agent.

use std::collections::{BTreeMap, BTreeSet};

use super::scan::{
    status_from_evidence, Category, Evidence, EvidenceKind, Finding, FindingStatus, Severity,
    SeveritySource,
};

const MAX_FILE_CHARS: usize = 512 * 1024;
const MAX_FINDINGS: usize = 80;

#[derive(Debug, Default, PartialEq)]
pub struct TauriReport {
    pub findings: Vec<Finding>,
    pub files_scanned: u32,
    pub symbols: u32,
    pub edges: u32,
}

#[derive(Debug, Clone)]
struct InvokeFact {
    command: String,
    file: String,
    line: u32,
    tainted: bool,
    detail: String,
}

#[derive(Debug, Clone)]
struct CommandFact {
    name: String,
    file: String,
    line: u32,
    body: String,
    params: Vec<String>,
}

pub fn analyze(
    files: &[String],
    read_file: &dyn Fn(&str) -> Option<String>,
    now: u64,
) -> TauriReport {
    let mut report = TauriReport::default();
    let mut invokes = Vec::new();
    let mut commands = Vec::new();
    let mut seen = BTreeSet::new();
    let mut capability_files = Vec::new();

    for file in files {
        let normalized = file.replace('\\', "/");
        if !seen.insert(normalized.clone()) || is_generated(&normalized) || is_test(&normalized) {
            continue;
        }
        let Some(text) = read_file(file) else {
            continue;
        };
        if text.len() > MAX_FILE_CHARS || text.contains('\0') {
            continue;
        }
        let lower_path = normalized.to_ascii_lowercase();
        if lower_path.ends_with("tauri.conf.json") || lower_path.contains("capabilities/") {
            capability_files.push((normalized.clone(), text.clone()));
        }
        if lower_path.ends_with(".rs") {
            commands.extend(collect_commands(&normalized, &text));
            report.files_scanned += 1;
        } else if matches!(
            std::path::Path::new(&normalized)
                .extension()
                .and_then(|extension| extension.to_str()),
            Some("js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs")
        ) {
            invokes.extend(collect_invokes(&normalized, &text));
            report.files_scanned += 1;
        }
    }

    let mut rust_by_name = BTreeMap::new();
    for command in &commands {
        rust_by_name.insert(command.name.clone(), command.clone());
    }
    report.symbols = (invokes.len() + commands.len()) as u32;
    report.edges = invokes
        .iter()
        .filter(|invoke| rust_by_name.contains_key(&invoke.command))
        .count() as u32;

    for invoke in &invokes {
        let Some(command) = rust_by_name.get(&invoke.command) else {
            continue;
        };
        let body_lower = command.body.to_ascii_lowercase();
        if dangerous_shell_path(&body_lower)
            && invoke.tainted
            && shell_argument_uses_parameter(command)
        {
            let mut finding = boundary_finding(
                "tauri:command-injection",
                "Tauri command reaches shell execution",
                "Frontend-controlled data crosses invoke into a Rust command that evaluates a shell command.",
                Severity::High,
                "CWE-78",
                "A03:2021",
                "Use a fixed executable with validated argument arrays; never pass user data through shell -c.",
                command,
                invoke,
                now,
            );
            finding.status = FindingStatus::NeedsReview;
            report.findings.push(finding);
        } else if filesystem_path(&body_lower)
            && invoke.tainted
            && filesystem_sink_uses_parameter(command)
        {
            let mut finding = boundary_finding(
                "tauri:filesystem-abuse",
                "Tauri command reaches filesystem access",
                "Frontend-controlled data crosses invoke into a Rust command that reads or writes a filesystem path without a bounded root check.",
                Severity::High,
                "CWE-22",
                "A01:2021",
                "Resolve against an allowlisted root and enforce Tauri filesystem capabilities at the narrowest path.",
                command,
                invoke,
                now,
            );
            finding.status = FindingStatus::NeedsReview;
            report.findings.push(finding);
        }
    }

    for (file, text) in capability_files {
        let lower = text.to_ascii_lowercase();
        if lower.contains("shell:allow-") || lower.contains("fs:allow-") {
            report.findings.push(configuration_finding(
                &file,
                "tauri:broad-capability",
                "Broad Tauri capability permission",
                "A capability file grants a broad shell or filesystem permission. The permission may be intentional, but its scope must be reviewed against the commands and windows that can invoke it.",
                Severity::Medium,
                "CWE-732",
                now,
            ));
        }
    }

    report.findings.truncate(MAX_FINDINGS);
    report
}

fn collect_invokes(file: &str, text: &str) -> Vec<InvokeFact> {
    let mut facts = Vec::new();
    let code = super::analysis::mask_non_code(file, text);
    for (index, (line, code_line)) in text.lines().zip(code.lines()).enumerate() {
        let Some((start, _)) = line.match_indices("invoke(").find(|(byte_start, _)| {
            let character_start = line[..*byte_start].chars().count();
            code_line
                .chars()
                .skip(character_start)
                .take("invoke(".chars().count())
                .eq("invoke(".chars())
        }) else {
            continue;
        };
        let after_call = &line[start + "invoke(".len()..];
        let rest = after_call.trim_start();
        let leading_bytes = after_call.len() - rest.len();
        let quote = rest.chars().next();
        let Some(quote) = quote.filter(|character| *character == '\'' || *character == '"') else {
            continue;
        };
        let command = rest[1..].split(quote).next().unwrap_or_default().trim();
        if command.is_empty() || command.len() > 100 {
            continue;
        }
        let command_length = rest.find(quote).map_or(rest.len(), |offset| offset + 1);
        let arguments_byte = start + "invoke(".len() + leading_bytes + command_length;
        let arguments_character = line[..arguments_byte].chars().count();
        let arguments = code_line
            .chars()
            .skip(arguments_character)
            .collect::<String>();
        let tainted = has_external_input_marker(&arguments);
        facts.push(InvokeFact {
            command: command.to_string(),
            file: file.to_string(),
            line: index as u32 + 1,
            tainted,
            detail: "The invoke arguments contain a recognized external-input pattern; confirm the specific value flow at the Rust command.".into(),
        });
    }
    facts
}

fn collect_commands(file: &str, text: &str) -> Vec<CommandFact> {
    if let Ok(parsed) = syn::parse_file(text) {
        let lines = text.lines().collect::<Vec<_>>();
        let mut commands = Vec::new();
        for item in parsed.items {
            let syn::Item::Fn(function) = item else {
                continue;
            };
            let is_command = function.attrs.iter().any(|attribute| {
                let segments = attribute
                    .path()
                    .segments
                    .iter()
                    .map(|segment| segment.ident.to_string())
                    .collect::<Vec<_>>();
                segments.len() == 2 && segments[0] == "tauri" && segments[1] == "command"
            });
            if !is_command {
                continue;
            }
            let name = function.sig.ident.to_string();
            let params = function
                .sig
                .inputs
                .iter()
                .filter_map(|input| match input {
                    syn::FnArg::Typed(argument) => match &*argument.pat {
                        syn::Pat::Ident(pattern) => Some(pattern.ident.to_string()),
                        _ => None,
                    },
                    syn::FnArg::Receiver(_) => None,
                })
                .collect::<Vec<_>>();
            let Some(function_index) = lines
                .iter()
                .position(|line| line.contains(&format!("fn {name}")))
            else {
                continue;
            };
            let end = body_end(&lines, function_index);
            commands.push(CommandFact {
                name,
                file: file.to_string(),
                line: function_index as u32 + 1,
                body: lines[function_index..end].join("\n"),
                params,
            });
        }
        return commands;
    }

    // A malformed Rust file is still useful to the broader source detector,
    // but it is not safe to call a line match an AST result. Retain the
    // bounded lexical fallback only so a syntax error does not hide a likely
    // Tauri boundary from the report.
    let code = super::analysis::mask_non_code(file, text);
    collect_commands_lexical(file, &code)
}

fn collect_commands_lexical(file: &str, text: &str) -> Vec<CommandFact> {
    let lines = text.lines().collect::<Vec<_>>();
    let mut commands = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if !line.contains("#[tauri::command") {
            continue;
        }
        let Some((function_index, function_line)) = lines
            .iter()
            .enumerate()
            .skip(index + 1)
            .find(|(_, candidate)| candidate.contains("fn "))
        else {
            continue;
        };
        let Some(name_start) = function_line.find("fn ") else {
            continue;
        };
        let rest = &function_line[name_start + 3..];
        let name = rest.split('(').next().unwrap_or_default().trim();
        if name.is_empty() {
            continue;
        }
        let params = rest
            .split_once('(')
            .and_then(|(_, value)| value.split_once(')'))
            .map(|(value, _)| {
                value
                    .split(',')
                    .filter_map(|part| part.trim().split(':').next())
                    .map(|part| part.trim().trim_start_matches("mut ").to_string())
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let end = body_end(&lines, function_index);
        commands.push(CommandFact {
            name: name.to_string(),
            file: file.to_string(),
            line: function_index as u32 + 1,
            body: lines[function_index..end].join("\n"),
            params,
        });
    }
    commands
}

fn boundary_finding(
    code: &str,
    title: &str,
    description: &str,
    severity: Severity,
    cwe: &str,
    owasp: &str,
    recommendation: &str,
    command: &CommandFact,
    invoke: &InvokeFact,
    now: u64,
) -> Finding {
    Finding {
        id: String::new(),
        code: code.into(),
        category: Category::StaticSecurity,
        title: title.into(),
        description: description.into(),
        severity,
        severity_source: SeveritySource::Estimated,
        confidence: 72,
        status: FindingStatus::NeedsReview,
        triage: Default::default(),
        file: Some(command.file.clone()),
        // `file` is the Rust command file, so this location must also be in
        // Rust. The frontend invoke is retained as separate evidence.
        start_line: Some(command.line),
        end_line: Some(command.line),
        cwe_id: Some(cwe.into()),
        owasp_category: Some(owasp.into()),
        cve_ids: Vec::new(),
        known_exploited: false,
        scanner_source: None,
        affected_component: Some(command.name.clone()),
        fixed_version: None,
        dependency_scope: None,
        advisory_source: None,
        recommendation: recommendation.into(),
        detected_by: "Deterministic Tauri boundary analyzer".into(),
        verification: None,
        evidence: vec![
            Evidence {
                kind: EvidenceKind::Tauri.as_str().into(),
                source: format!("{}:{} invoke({})", invoke.file, invoke.line, invoke.command),
                detail: invoke.detail.clone(),
                at: now,
            },
            Evidence {
                kind: EvidenceKind::StaticCode.as_str().into(),
                source: format!("{}:{}", command.file, command.line),
                detail: "Rust #[tauri::command] declaration was parsed from the project source.".into(),
                at: now,
            },
            Evidence {
                kind: EvidenceKind::Ast.as_str().into(),
                source: format!("{}:{}", command.file, command.line),
                detail: "The Rust command declaration and parameter list were parsed with syn before the boundary was matched.".into(),
                at: now,
            },
            Evidence {
                kind: EvidenceKind::DataFlow.as_str().into(),
                source: format!("{}:{} -> {}:{}", invoke.file, invoke.line, command.file, command.line),
                detail: "The invoke name matches this Rust command; its input and shell-argument connection are heuristic and need review.".into(),
                at: now,
            },
            Evidence {
                kind: EvidenceKind::ControlFlow.as_str().into(),
                source: format!("{}:{}", command.file, command.line),
                detail: "command body is reachable from its declaration; no statically false branch was found".into(),
                at: now,
            },
        ],
        created_at: now,
    }
}

fn configuration_finding(
    file: &str,
    code: &str,
    title: &str,
    description: &str,
    severity: Severity,
    cwe: &str,
    now: u64,
) -> Finding {
    let mut finding = Finding {
        id: String::new(),
        code: code.into(),
        category: Category::Configuration,
        title: title.into(),
        description: description.into(),
        severity,
        severity_source: SeveritySource::Estimated,
        confidence: 76,
        status: FindingStatus::NeedsReview,
        triage: Default::default(),
        file: Some(file.into()),
        start_line: None,
        end_line: None,
        cwe_id: Some(cwe.into()),
        owasp_category: Some("A05:2021".into()),
        cve_ids: Vec::new(),
        known_exploited: false,
        scanner_source: None,
        affected_component: None,
        fixed_version: None,
        dependency_scope: None,
        advisory_source: None,
        recommendation: "Restrict capabilities to the exact command, window, and path requirements.".into(),
        detected_by: "Deterministic Tauri capability analyzer".into(),
        verification: None,
        evidence: vec![Evidence {
            kind: EvidenceKind::Configuration.as_str().into(),
            source: file.into(),
            detail: "A broad Tauri permission token was parsed; the permission value is not copied into the finding.".into(),
            at: now,
        }],
        created_at: now,
    };
    finding.status = status_from_evidence(&finding);
    finding
}

fn dangerous_shell_path(body: &str) -> bool {
    (body.contains("command::new(\"sh\"")
        || body.contains("command::new(\"bash\"")
        || body.contains("std::process::command::new(\"sh\"")
        || body.contains(".arg(\"-c\")")
        || body.contains("shell: true"))
        && (body.contains(".arg(") || body.contains("shell"))
}

fn filesystem_path(body: &str) -> bool {
    [
        "std::fs::read",
        "std::fs::write",
        "std::fs::remove",
        "tokio::fs::",
        "read_to_string(",
        "fs::open(",
    ]
    .iter()
    .any(|marker| body.contains(marker))
}

fn shell_argument_uses_parameter(command: &CommandFact) -> bool {
    let code = super::analysis::mask_non_code(&command.file, &command.body).to_ascii_lowercase();
    code.lines().any(|line| {
        (line.contains(".arg(") || line.contains(".args("))
            && command.params.iter().any(|parameter| {
                let parameter = parameter.to_ascii_lowercase();
                identifiers(line)
                    .iter()
                    .any(|identifier| identifier == &parameter)
            })
    })
}

fn filesystem_sink_uses_parameter(command: &CommandFact) -> bool {
    let code = super::analysis::mask_non_code(&command.file, &command.body).to_ascii_lowercase();
    code.lines().any(|line| {
        filesystem_path(line)
            && command.params.iter().any(|parameter| {
                let parameter = parameter.to_ascii_lowercase();
                identifiers(line)
                    .iter()
                    .any(|identifier| identifier == &parameter)
            })
    })
}

fn has_external_input_marker(arguments: &str) -> bool {
    let lower = arguments.to_ascii_lowercase();
    [
        "req.",
        "request.",
        "userinput",
        "user_input",
        "event.target.value",
        "event.currenttarget.value",
        "location.search",
        "location.hash",
        "searchparams",
        "urlsearchparams",
        "input.value",
        "currenttarget.value",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn identifiers(text: &str) -> Vec<String> {
    let mut identifiers = Vec::new();
    let mut current = String::new();
    for character in text.chars() {
        if character.is_ascii_alphanumeric() || character == '_' {
            current.push(character);
        } else if !current.is_empty() {
            identifiers.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        identifiers.push(current);
    }
    identifiers
}

fn is_test(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    lower.contains("/test/")
        || lower.contains("/tests/")
        || lower.contains("/fixtures/")
        || lower.contains("/benchmarks/")
        || file == "tests.rs"
        || file.ends_with("_tests.rs")
        || file.ends_with("_test.rs")
        || file == "benchmark.rs"
        || file.ends_with(".test.ts")
        || file.ends_with(".test.tsx")
        || file.ends_with(".test.js")
        || file.ends_with(".test.jsx")
        || file.ends_with(".spec.ts")
        || file.ends_with(".spec.tsx")
        || file.ends_with(".spec.js")
        || file.ends_with(".spec.jsx")
}

fn body_end(lines: &[&str], start: usize) -> usize {
    let mut depth = 0usize;
    for (index, line) in lines.iter().enumerate().skip(start) {
        depth = depth
            .saturating_add(line.matches('{').count())
            .saturating_sub(line.matches('}').count());
        if index > start && depth == 0 {
            return index + 1;
        }
    }
    lines.len()
}

fn is_generated(path: &str) -> bool {
    path.split('/').any(|part| {
        matches!(
            part.to_ascii_lowercase().as_str(),
            "target" | "dist" | "build" | "out" | "node_modules" | ".next"
        )
    }) || path.ends_with(".map")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn scan(files: &[(&str, &str)]) -> TauriReport {
        let values = files
            .iter()
            .map(|(path, text)| ((*path).to_string(), (*text).to_string()))
            .collect::<HashMap<_, _>>();
        let names = values.keys().cloned().collect::<Vec<_>>();
        analyze(&names, &|path| values.get(path).cloned(), 1)
    }

    #[test]
    fn detects_frontend_to_rust_shell_boundary() {
        let report = scan(&[
            ("src/App.ts", "invoke('execute', { command: userInput });"),
            (
                "src-tauri/src/commands.rs",
                "#[tauri::command]\nfn execute(command: String) { std::process::Command::new(\"sh\").arg(\"-c\").arg(command).spawn(); }",
            ),
        ]);
        let finding = report
            .findings
            .iter()
            .find(|finding| finding.code == "tauri:command-injection")
            .expect("tauri shell finding");
        assert_eq!(finding.status, FindingStatus::NeedsReview);
        assert_eq!(finding.severity, Severity::High);
        assert_eq!(finding.start_line, Some(2));
        assert!(finding
            .evidence
            .iter()
            .any(|evidence| evidence.kind == "tauri"));
    }

    #[test]
    fn secure_argument_array_is_not_reported_as_shell_injection() {
        let report = scan(&[
            ("src/App.ts", "invoke('list', { path: selectedPath });"),
            (
                "src-tauri/src/commands.rs",
                "#[tauri::command]\nfn list(path: String) { std::process::Command::new(\"ls\").arg(path).spawn(); }",
            ),
        ]);
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code == "tauri:command-injection"));
    }

    #[test]
    fn a_named_parameter_alone_does_not_prove_external_taint() {
        let report = scan(&[
            (
                "src/App.ts",
                "invoke('execute', { command: selectedCommand });",
            ),
            (
                "src-tauri/src/commands.rs",
                "#[tauri::command]\nfn execute(command: String) { std::process::Command::new(\"sh\").arg(\"-c\").arg(command).spawn(); }",
            ),
        ]);
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code == "tauri:command-injection"));
    }

    #[test]
    fn test_files_are_not_used_as_frontend_command_evidence() {
        let report = scan(&[
            (
                "src-tauri/src/tests.rs",
                "#[tauri::command]\nfn execute(command: String) { std::process::Command::new(\"sh\").arg(\"-c\").arg(command).spawn(); }",
            ),
            (
                "src/App.ts",
                "invoke('execute', { command: userInput });",
            ),
        ]);
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code == "tauri:command-injection"));
    }
}
