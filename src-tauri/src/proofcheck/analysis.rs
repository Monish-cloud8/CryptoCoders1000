//! Deterministic, bounded symbol and taint analysis.
//!
//! This is intentionally small enough to run in a desktop scan without a
//! language-server process, but it is materially stronger than a line-local
//! pattern matcher: aliases, imports/exports, function parameters, returns,
//! reachable branches, sanitization boundaries and several language families
//! are represented in one fixed-point graph. The output is evidence, not a
//! claim that every framework convention has been understood.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use super::scan::{
    Category, Evidence, EvidenceKind, Finding, FindingStatus, Severity, SeveritySource,
};

const MAX_FILE_CHARS: usize = 512 * 1024;
const MAX_FINDINGS: usize = 160;
const MAX_ITERATIONS: usize = 8;
const MAX_PARSED_FILE_CACHE: usize = 128;

static PARSED_FILE_CACHE: OnceLock<Mutex<BTreeMap<String, (u64, FileFact)>>> = OnceLock::new();

#[derive(Debug, Default, PartialEq)]
pub struct AnalysisReport {
    pub findings: Vec<Finding>,
    pub files_scanned: u32,
    pub files_skipped: u32,
    pub symbols: u32,
    pub edges: u32,
}

#[derive(Debug, Clone)]
struct SourceFact {
    line: u32,
}

#[derive(Debug, Clone)]
struct FunctionFact {
    name: String,
    file: String,
    params: Vec<String>,
    body_start: u32,
    body_end: u32,
    body: String,
}

#[derive(Debug, Clone)]
struct FileFact {
    path: String,
    lines: Vec<String>,
    code_lines: Vec<String>,
    functions: Vec<FunctionFact>,
    exports: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
struct TaintFact {
    source: SourceFact,
    chain: Vec<String>,
    sanitized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct SymbolKey(String);

impl SymbolKey {
    fn local(file: &str, name: &str) -> Self {
        Self(format!("{file}::{name}"))
    }

    fn parameter(function: &FunctionFact, name: &str) -> Self {
        Self(format!(
            "{}::{}::{}::param:{name}",
            function.file, function.name, function.body_start
        ))
    }

    fn scoped_local(function: &FunctionFact, name: &str) -> Self {
        Self(format!(
            "{}::{}::{}::local:{name}",
            function.file, function.name, function.body_start
        ))
    }
}

/// Analyze authored files. Generated roots and test fixtures are intentionally
/// excluded by the caller's same policy as the deterministic source scanner.
pub fn analyze(
    files: &[String],
    read_file: &dyn Fn(&str) -> Option<String>,
    now: u64,
) -> AnalysisReport {
    let mut report = AnalysisReport::default();
    let mut models = Vec::new();
    let mut seen = BTreeSet::new();

    for path in files {
        let normalized = normalize_path(path);
        if !seen.insert(normalized.clone()) || is_generated(&normalized) || is_test(&normalized) {
            continue;
        }
        let Some(text) = read_file(path) else {
            report.files_skipped += 1;
            continue;
        };
        if text.len() > MAX_FILE_CHARS || text.contains('\0') {
            report.files_skipped += 1;
            continue;
        }
        models.push(cached_file_model(&normalized, text));
        report.files_scanned += 1;
    }

    if models.is_empty() {
        return report;
    }

    let mut taint: BTreeMap<SymbolKey, TaintFact> = BTreeMap::new();
    let mut source_facts = Vec::new();
    let mut functions = BTreeMap::<String, FunctionFact>::new();
    for model in &models {
        for function in &model.functions {
            functions.insert(
                format!("{}::{}", model.path, function.name),
                function.clone(),
            );
        }
        for (export, expression) in &model.exports {
            if let Some(fact) = direct_source_fact(&model.path, 1, expression) {
                let key = SymbolKey::local(&model.path, export);
                taint.insert(
                    key,
                    TaintFact {
                        source: fact.clone(),
                        chain: vec![format!("{}:export:{export}", model.path)],
                        sanitized: false,
                    },
                );
                source_facts.push(fact);
            }
        }
    }

    // Fixed point: aliases and calls can cross a module boundary in either
    // order, so one pass would miss `import -> alias -> helper -> sink`.
    for _ in 0..MAX_ITERATIONS {
        let mut changed = false;
        for model in &models {
            let imports = collect_imports(model, &models, &taint);
            for (name, fact) in imports {
                changed |= insert_taint(&mut taint, SymbolKey::local(&model.path, &name), fact);
            }

            let mut module_local = BTreeMap::<String, TaintFact>::new();
            for (key, fact) in taint.iter() {
                if let Some((file, name)) = split_local(&key.0) {
                    if file == model.path {
                        module_local.insert(name, fact.clone());
                    }
                }
            }
            let mut local = module_local.clone();
            let mut active_function: Option<String> = None;
            let mut dead_depth = 0usize;
            let mut brace_depth = 0usize;
            for (index, line) in model.code_lines.iter().enumerate() {
                let line_number = index as u32 + 1;
                let trimmed = line.trim();
                let current_function = model
                    .functions
                    .iter()
                    .filter(|function| {
                        line_number >= function.body_start && line_number <= function.body_end
                    })
                    .max_by_key(|function| function.body_start);
                let function_key = current_function
                    .map(|function| format!("{}::{}", function.name, function.body_start));
                if function_key != active_function {
                    local = module_local.clone();
                    if let Some(function) = current_function {
                        for parameter in &function.params {
                            if let Some(fact) =
                                taint.get(&SymbolKey::parameter(function, parameter))
                            {
                                local.insert(parameter.clone(), fact.clone());
                            }
                        }
                        let prefix = format!(
                            "{}::{}::{}::local:",
                            function.file, function.name, function.body_start
                        );
                        for (key, fact) in &taint {
                            if let Some(name) = key.0.strip_prefix(&prefix) {
                                local.insert(name.to_string(), fact.clone());
                            }
                        }
                    }
                    active_function = function_key;
                }
                if is_dead_branch_start(trimmed) {
                    dead_depth = dead_depth.saturating_add(1);
                }
                let reachable = dead_depth == 0;
                if reachable {
                    for (name, expression) in assignments(line) {
                        if let Some(fact) = expression_taint(
                            &expression,
                            &local,
                            &taint,
                            model,
                            line_number,
                            &functions,
                        ) {
                            let key = current_function
                                .map(|function| SymbolKey::scoped_local(function, &name))
                                .unwrap_or_else(|| SymbolKey::local(&model.path, &name));
                            let mut fact = fact;
                            fact.chain
                                .push(format!("{}:{line_number} {name}", model.path));
                            changed |= insert_taint(&mut taint, key, fact.clone());
                            local.insert(name, fact);
                        } else if brace_depth == usize::from(current_function.is_some()) {
                            let key = current_function
                                .map(|function| SymbolKey::scoped_local(function, &name))
                                .unwrap_or_else(|| SymbolKey::local(&model.path, &name));
                            taint.remove(&key);
                            local.remove(&name);
                        }
                    }

                    // Destructuring and object-property aliases are common in
                    // request handlers and otherwise disappear from lexical
                    // detectors.
                    for (name, expression) in destructured_assignments(line) {
                        if let Some(fact) = expression_taint(
                            &expression,
                            &local,
                            &taint,
                            model,
                            line_number,
                            &functions,
                        ) {
                            let key = current_function
                                .map(|function| SymbolKey::scoped_local(function, &name))
                                .unwrap_or_else(|| SymbolKey::local(&model.path, &name));
                            changed |= insert_taint(&mut taint, key, fact.clone());
                            local.insert(name, fact);
                        }
                    }

                    for function in model.functions.iter().filter(|function| {
                        line_number >= function.body_start && line_number <= function.body_end
                    }) {
                        if let Some(call) = call_name_and_args(line) {
                            if let Some(callee) = functions.values().find(|candidate| {
                                candidate.file == model.path && candidate.name == call.0
                            }) {
                                for (index, argument) in call.1.iter().enumerate() {
                                    let Some(parameter) = callee.params.get(index) else {
                                        continue;
                                    };
                                    let Some(fact) = expression_taint(
                                        argument,
                                        &local,
                                        &taint,
                                        model,
                                        line_number,
                                        &functions,
                                    ) else {
                                        continue;
                                    };
                                    changed |= insert_taint(
                                        &mut taint,
                                        SymbolKey::parameter(callee, parameter),
                                        fact,
                                    );
                                }
                            }
                        }
                        let _ = function;
                    }

                    if let Some((kind, sink_expression)) =
                        sink_on_line(line, &model.lines[index], &model.path)
                    {
                        if let Some(finding) = make_sink_finding(
                            model,
                            line_number,
                            kind,
                            &sink_expression,
                            &model.lines[index],
                            &local,
                            &taint,
                            &functions,
                            reachable,
                            brace_depth,
                            now,
                        ) {
                            if report.findings.len() < MAX_FINDINGS
                                && !report.findings.iter().any(|existing| {
                                    existing.code == finding.code
                                        && existing.file == finding.file
                                        && existing.start_line == finding.start_line
                                })
                            {
                                report.findings.push(finding);
                            }
                        }
                    }
                }
                let (opens, closes) = braces(line);
                brace_depth = brace_depth.saturating_add(opens).saturating_sub(closes);
                if dead_depth > 0 && closes > 0 {
                    dead_depth = dead_depth.saturating_sub(closes);
                }
            }
        }
        if !changed {
            break;
        }
    }

    report.symbols = taint.len() as u32 + functions.len() as u32;
    report.edges = taint.values().map(|fact| fact.chain.len()).sum::<usize>() as u32;
    let _ = source_facts;
    report
}

/// Reuses the bounded parsed symbol model when a file's content hash has not
/// changed. Taint facts remain per-scan, so cached syntax/line data cannot
/// leak findings between projects or stale analysis results into a scan.
fn cached_file_model(path: &str, text: String) -> FileFact {
    let hash = content_hash(&text);
    let cache = PARSED_FILE_CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Ok(entries) = cache.lock() {
        if let Some((cached_hash, model)) = entries.get(path) {
            if *cached_hash == hash {
                return model.clone();
            }
        }
    }

    let lines = text.lines().map(str::to_string).collect::<Vec<_>>();
    let code_lines = mask_non_code(path, &text)
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    let model = FileFact {
        path: path.to_string(),
        functions: collect_functions(path, &code_lines),
        exports: collect_exports(path, &code_lines),
        lines,
        code_lines,
    };
    if let Ok(mut entries) = cache.lock() {
        entries.insert(path.to_string(), (hash, model.clone()));
        while entries.len() > MAX_PARSED_FILE_CACHE {
            let Some(oldest) = entries.keys().next().cloned() else {
                break;
            };
            entries.remove(&oldest);
        }
    }
    model
}

/// Removes comments and literal contents from lexical source analysis while
/// preserving line breaks and code tokens. A string containing a rule example
/// such as `exec(req.query.command)` is data, not an executed source-to-sink
/// path. The original lines remain available for parameterized-query checks.
pub(crate) fn mask_non_code(path: &str, text: &str) -> String {
    let extension = Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let rust = extension == "rs";
    let python = matches!(extension.as_str(), "py" | "pyi");
    let javascript = matches!(
        extension.as_str(),
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs"
    );
    let chars = text.chars().collect::<Vec<_>>();
    let mut output = chars.clone();
    let mut index = 0usize;
    let mut quote: Option<char> = None;
    let mut triple_quote = false;
    let mut escaped = false;
    let mut raw_hashes: Option<usize> = None;
    let mut block_comment_depth = 0usize;
    let mut templates = Vec::<(bool, usize)>::new();

    while index < chars.len() {
        let current = chars[index];
        if javascript
            && templates
                .last()
                .is_some_and(|(in_expression, _)| !in_expression)
        {
            output[index] = mask_char(current);
            if escaped {
                escaped = false;
            } else if current == '\\' {
                escaped = true;
            } else if current == '`' {
                templates.pop();
            } else if current == '$' && chars.get(index + 1) == Some(&'{') {
                output[index + 1] = '{';
                if let Some((in_expression, depth)) = templates.last_mut() {
                    *in_expression = true;
                    *depth = 1;
                }
                escaped = false;
                index += 1;
            }
            index += 1;
            continue;
        }
        if let Some(hashes) = raw_hashes {
            output[index] = mask_char(current);
            if current == '"'
                && (0..hashes).all(|offset| chars.get(index + 1 + offset) == Some(&'#'))
            {
                let end = index + hashes;
                for position in index + 1..=end {
                    if position < output.len() {
                        output[position] = mask_char(chars[position]);
                    }
                }
                index = end;
                raw_hashes = None;
            }
            index += 1;
            continue;
        }
        if block_comment_depth > 0 {
            output[index] = mask_char(current);
            if current == '/' && index > 0 && chars[index - 1] == '*' {
                block_comment_depth = block_comment_depth.saturating_sub(1);
            } else if rust && current == '/' && chars.get(index + 1) == Some(&'*') {
                block_comment_depth = block_comment_depth.saturating_add(1);
                output[index + 1] = ' ';
                index += 1;
            }
            index += 1;
            continue;
        }
        if let Some(active_quote) = quote {
            output[index] = mask_char(current);
            if escaped {
                escaped = false;
            } else if current == '\\' {
                escaped = true;
            } else if current == active_quote {
                if triple_quote
                    && chars.get(index + 1) == Some(&active_quote)
                    && chars.get(index + 2) == Some(&active_quote)
                {
                    output[index + 1] = mask_char(chars[index + 1]);
                    output[index + 2] = mask_char(chars[index + 2]);
                    index += 2;
                }
                quote = None;
                triple_quote = false;
            }
            index += 1;
            continue;
        }

        if current == '\n' {
            index += 1;
            continue;
        }
        if javascript && !templates.is_empty() {
            if current == '{' {
                if let Some((true, depth)) = templates.last_mut() {
                    *depth = depth.saturating_add(1);
                }
            } else if current == '}' {
                if let Some((true, depth)) = templates.last_mut() {
                    *depth = depth.saturating_sub(1);
                    if *depth == 0 {
                        output[index] = mask_char(current);
                        if let Some((in_expression, _)) = templates.last_mut() {
                            *in_expression = false;
                        }
                        index += 1;
                        continue;
                    }
                }
            }
        }
        if current == '/' && chars.get(index + 1) == Some(&'/') {
            while index < chars.len() && chars[index] != '\n' {
                output[index] = mask_char(chars[index]);
                index += 1;
            }
            continue;
        }
        if current == '/' && chars.get(index + 1) == Some(&'*') {
            output[index] = ' ';
            output[index + 1] = ' ';
            block_comment_depth = 1;
            index += 2;
            continue;
        }
        if python && current == '#' {
            while index < chars.len() && chars[index] != '\n' {
                output[index] = mask_char(chars[index]);
                index += 1;
            }
            continue;
        }

        if rust {
            let prefix_len = if current == 'b' && chars.get(index + 1) == Some(&'r') {
                1
            } else {
                0
            };
            let raw_index = index + prefix_len;
            if chars.get(raw_index) == Some(&'r') {
                let mut delimiter = raw_index + 1;
                while chars.get(delimiter) == Some(&'#') {
                    delimiter += 1;
                }
                if chars.get(delimiter) == Some(&'"') {
                    raw_hashes = Some(delimiter - raw_index - 1);
                    for position in index..=delimiter {
                        output[position] = mask_char(chars[position]);
                    }
                    index = delimiter + 1;
                    continue;
                }
            }
        }

        if javascript && current == '`' {
            output[index] = mask_char(current);
            templates.push((false, 0));
            escaped = false;
            index += 1;
            continue;
        }

        let opens_quote = current == '"'
            || ((python || !rust) && current == '\'')
            || (rust && current == '\'' && rust_char_literal(&chars, index));
        if opens_quote {
            let is_triple = python
                && current != '`'
                && chars.get(index + 1) == Some(&current)
                && chars.get(index + 2) == Some(&current);
            output[index] = mask_char(current);
            if is_triple {
                output[index + 1] = mask_char(chars[index + 1]);
                output[index + 2] = mask_char(chars[index + 2]);
                index += 2;
            }
            quote = Some(current);
            triple_quote = is_triple;
        }
        index += 1;
    }

    output.into_iter().collect()
}

fn mask_char(character: char) -> char {
    if character == '\n' || character == '\r' {
        character
    } else {
        ' '
    }
}

fn rust_char_literal(chars: &[char], start: usize) -> bool {
    let end = (start + 1..chars.len().min(start + 18))
        .find(|index| chars[*index] == '\'' || chars[*index] == '\n');
    end.is_some_and(|index| chars[index] == '\'')
}

fn content_hash(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn make_sink_finding(
    model: &FileFact,
    line: u32,
    kind: &str,
    expression: &str,
    original_expression: &str,
    local: &BTreeMap<String, TaintFact>,
    all_taint: &BTreeMap<SymbolKey, TaintFact>,
    functions: &BTreeMap<String, FunctionFact>,
    reachable: bool,
    _brace_depth: usize,
    now: u64,
) -> Option<Finding> {
    if is_safe_boundary(kind, original_expression, model, functions) {
        return None;
    }
    let fact = expression_taint(expression, local, all_taint, model, line, functions)?;
    if fact.sanitized {
        return None;
    }
    let (title, description, severity, cwe, owasp, recommendation) = sink_text(kind);
    let mut evidence = vec![
        Evidence {
            kind: EvidenceKind::StaticCode.as_str().to_string(),
            source: format!("{}:{line}", model.path),
            detail: "A parsed source statement contains an input-sensitive sink; sensitive values are omitted.".into(),
            at: now,
        },
        Evidence {
            kind: EvidenceKind::DataFlow.as_str().to_string(),
            source: format!("{}:{}", model.path, fact.source.line),
            detail: format!("{} -> {} -> {kind} sink", fact.chain.join(" -> "), model.path),
            at: now,
        },
        Evidence {
            kind: EvidenceKind::Taint.as_str().to_string(),
            source: format!("{}:{line}", model.path),
            detail: "The value remains tainted at the sink and no behavior-backed sanitizer boundary was found.".into(),
            at: now,
        },
    ];
    evidence.push(Evidence {
        kind: EvidenceKind::ControlFlow.as_str().to_string(),
        source: format!("{}:{line}", model.path),
        detail: if reachable {
            "The sink is on a reachable branch in the bounded control-flow model.".into()
        } else {
            "The sink is in a statically false branch.".into()
        },
        at: now,
    });
    let mut confidence = 84u8;
    if fact.chain.len() > 2 {
        confidence = confidence.saturating_add(5);
    }
    if !reachable {
        confidence = confidence.saturating_sub(35);
    }
    let mut finding = Finding {
        id: String::new(),
        code: format!("taint:{kind}"),
        category: Category::StaticSecurity,
        title: title.into(),
        description: description.into(),
        severity,
        severity_source: SeveritySource::Estimated,
        confidence,
        status: FindingStatus::Detected,
        triage: Default::default(),
        file: Some(model.path.clone()),
        start_line: Some(line),
        end_line: Some(line),
        cwe_id: Some(cwe.into()),
        owasp_category: Some(owasp.into()),
        cve_ids: Vec::new(),
        known_exploited: false,
        scanner_source: None,
        affected_component: None,
        fixed_version: None,
        dependency_scope: None,
        advisory_source: None,
        recommendation: recommendation.into(),
        detected_by: "Deterministic cross-file taint analyzer".into(),
        verification: None,
        evidence,
        created_at: now,
    };
    // The lexical analyzer's source, sink, and control-flow evidence come
    // from the same bounded static pass. That is enough to ask for review,
    // not enough to claim an independently verified high-confidence issue.
    finding.status = FindingStatus::NeedsReview;
    Some(finding)
}

fn sink_text(
    kind: &str,
) -> (
    &'static str,
    &'static str,
    Severity,
    &'static str,
    &'static str,
    &'static str,
) {
    match kind {
        "sql-injection" => (
            "Tainted data reaches dynamic SQL",
            "A request or IPC-controlled value flows through aliases or calls into a dynamically constructed database query.",
            Severity::High,
            "CWE-89",
            "A03:2021",
            "Use a parameterized query or a typed query builder and keep identifiers on an explicit allowlist.",
        ),
        "command-injection" => (
            "Possible shell command injection",
            "A value may reach a shell-evaluated command. Confirm the source and shell invocation; ordinary argument-array process launches are not shell injection.",
            Severity::High,
            "CWE-78",
            "A03:2021",
            "Remove shell evaluation and pass validated arguments to a fixed executable.",
        ),
        "xss" => (
            "Tainted data reaches an HTML sink",
            "Untrusted data reaches raw HTML rendering without a behavior-backed escaping boundary.",
            Severity::High,
            "CWE-79",
            "A03:2021",
            "Render text by default or sanitize/encode for the actual HTML context.",
        ),
        "ssrf" => (
            "Tainted data reaches a server-side request",
            "A user-controlled URL reaches an outbound request without a proven host allowlist and private-network check.",
            Severity::High,
            "CWE-918",
            "A10:2021",
            "Allowlist destinations, block private address ranges, and validate redirects.",
        ),
        "path-traversal" => (
            "Tainted data reaches filesystem access",
            "Untrusted data reaches a file path without proof that resolution stays inside the intended root.",
            Severity::High,
            "CWE-22",
            "A01:2021",
            "Canonicalize against an allowed root and reject paths that escape it.",
        ),
        "deserialization" => (
            "Possible unsafe deserialization",
            "Serialized input may reach a deserializer that can construct unsafe object types. Review the parser and the input boundary.",
            Severity::High,
            "CWE-502",
            "A08:2021",
            "Use a safe data-only parser with an explicit schema and bounded input.",
        ),
        _ => (
            "Tainted data reaches a sensitive sink",
            "A source-to-sink path was found by the deterministic analyzer.",
            Severity::Medium,
            "CWE-20",
            "A03:2021",
            "Validate the value at the boundary and use a safe API for the operation.",
        ),
    }
}

fn sink_on_line(line: &str, original_line: &str, path: &str) -> Option<(&'static str, String)> {
    let lower = line.to_ascii_lowercase();
    let original = original_line.to_ascii_lowercase();
    let rust_shell_builder = lower.contains("command::new(")
        && (original.contains("command::new(\"sh\"")
            || original.contains("command::new(\"bash\"")
            || original.contains("command::new('sh'")
            || original.contains("command::new('bash'"))
        && (original.contains(".arg(\"-c\")")
            || original.contains(".arg('-c')")
            || original.contains(".args([\"-c\"")
            || original.contains(".args(['-c'"));
    let python_shell_option =
        lower.contains("shell=true") && (lower.contains("subprocess.") || lower.contains("popen("));
    if rust_shell_builder || python_shell_option {
        return Some(("command-injection", line.to_string()));
    }
    let extension = Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if (matches!(extension.as_str(), "c" | "cc" | "cpp" | "h" | "hpp") && lower.contains("system("))
        || lower.contains("os.system(")
    {
        return Some(("command-injection", line.to_string()));
    }
    let checks: &[(&str, &[&str])] = &[
        (
            "xss",
            &["innerhtml", "dangerouslysetinnerhtml", "insertadjacenthtml"],
        ),
        (
            "sql-injection",
            &[".query(", ".execute(", "cursor.execute(", "prepare("],
        ),
        (
            "ssrf",
            &["fetch(", "axios.", "http.request(", "reqwest::get("],
        ),
        (
            "path-traversal",
            &["readfile(", "read_to_string(", "sendfile(", "fs.open("],
        ),
        (
            "command-injection",
            &["child_process.exec(", "execsync(", "sh -c", "shell: true"],
        ),
        (
            "deserialization",
            &[
                "pickle.loads(",
                "yaml.load(",
                "objectinputstream",
                "unsafe_unpickle(",
            ],
        ),
    ];
    for (kind, needles) in checks {
        if needles.iter().any(|needle| lower.contains(needle)) {
            return Some((kind, line.to_string()));
        }
    }
    None
}

fn is_safe_boundary(
    kind: &str,
    expression: &str,
    model: &FileFact,
    functions: &BTreeMap<String, FunctionFact>,
) -> bool {
    let lower = expression.to_ascii_lowercase();
    match kind {
        "sql-injection" => {
            (lower.contains("?") || lower.contains("$1") || lower.contains("$2"))
                && !lower.contains(" + ")
                && !lower.contains("${")
        }
        "command-injection" => false,
        "xss" => {
            lower.contains("textcontent")
                || lower.contains("dompurify.sanitize")
                || lower.contains("escapehtml")
                || lower.contains("encodeuricomponent")
        }
        "ssrf" => has_behavior_backed_helper(
            &lower,
            model,
            functions,
            &[
                "allowlist",
                "allowed_hosts",
                "is_private",
                "validate_url",
                "validated_url",
            ],
        ),
        "path-traversal" => has_behavior_backed_helper(
            &lower,
            model,
            functions,
            &[
                "canonicalize",
                "starts_with(root",
                "resolve_within",
                "safe_path",
                "allowlist",
            ],
        ),
        "deserialization" => {
            lower.contains("json.parse(") || lower.contains("serde_json::from_str::<safe")
        }
        _ => false,
    }
}

fn has_behavior_backed_helper(
    expression: &str,
    model: &FileFact,
    functions: &BTreeMap<String, FunctionFact>,
    markers: &[&str],
) -> bool {
    if markers.iter().any(|marker| expression.contains(marker)) {
        return true;
    }
    functions.values().any(|function| {
        function.file == model.path
            && function.body.to_ascii_lowercase().contains("return")
            && markers
                .iter()
                .any(|marker| function.body.to_ascii_lowercase().contains(marker))
    })
}

fn expression_taint(
    expression: &str,
    local: &BTreeMap<String, TaintFact>,
    all_taint: &BTreeMap<SymbolKey, TaintFact>,
    model: &FileFact,
    line: u32,
    functions: &BTreeMap<String, FunctionFact>,
) -> Option<TaintFact> {
    let mut best = direct_source_fact(&model.path, line, expression).map(|source| TaintFact {
        source,
        chain: vec![format!("{}:{line} source", model.path)],
        sanitized: false,
    });
    for token in identifiers(expression) {
        let candidate = local
            .get(&token)
            .cloned()
            .or_else(|| {
                all_taint
                    .get(&SymbolKey::local(&model.path, &token))
                    .cloned()
            })
            .or_else(|| {
                functions
                    .values()
                    .find(|function| function.name == token)
                    .and_then(|function| {
                        all_taint
                            .get(&SymbolKey::parameter(function, function.params.first()?))
                            .cloned()
                    })
            });
        if let Some(candidate) = candidate {
            if best
                .as_ref()
                .is_none_or(|current| candidate.chain.len() > current.chain.len())
            {
                best = Some(candidate);
            }
        }
    }
    if let Some(function_name) = call_name_and_args(expression).map(|call| call.0) {
        if let Some(function) = functions
            .values()
            .find(|function| function.name == function_name)
        {
            if let Some(parameter) = function.params.first() {
                if let Some(candidate) = all_taint.get(&SymbolKey::parameter(function, parameter)) {
                    best = Some(candidate.clone());
                }
            }
        }
    }
    if let Some(mut fact) = best {
        if is_safe_transform(expression, model, functions) {
            fact.sanitized = true;
        }
        Some(fact)
    } else {
        None
    }
}

fn is_safe_transform(
    expression: &str,
    model: &FileFact,
    functions: &BTreeMap<String, FunctionFact>,
) -> bool {
    let lower = expression.to_ascii_lowercase();
    if lower.contains("dompurify.sanitize")
        || lower.contains("escapehtml(")
        || lower.contains("encodeuricomponent(")
        || lower.contains("validatepath(")
        || lower.contains("parameterizedquery(")
    {
        return true;
    }
    call_name_and_args(expression)
        .and_then(|call| functions.values().find(|function| function.name == call.0))
        .is_some_and(|function| {
            function.file == model.path
                && function.body.to_ascii_lowercase().contains("return")
                && [
                    "dompurify",
                    "escapehtml",
                    "encodeuricomponent",
                    "canonicalize",
                    "starts_with",
                    "allowlist",
                    "parameter",
                ]
                .iter()
                .any(|marker| function.body.to_ascii_lowercase().contains(marker))
        })
}

fn direct_source_fact(_file: &str, line: u32, expression: &str) -> Option<SourceFact> {
    let lower = expression.to_ascii_lowercase();
    let patterns = [
        "req.query",
        "req.params",
        "req.body",
        "request.query",
        "request.params",
        "request.body",
        "request.headers",
        "request.cookies",
        "searchparams.get(",
        "process.env",
        "import.meta.env",
        "invoke(",
        "tauri::command",
        "websocket",
        "url.search",
        "location.search",
        "file_upload",
        "argv",
        "r.url.query(",
        "r#\"",
        "std::env::var(",
    ];
    patterns
        .iter()
        .find(|pattern| lower.contains(**pattern))
        .map(|_| SourceFact { line })
}

fn assignments(line: &str) -> Vec<(String, String)> {
    let trimmed = line.trim();
    let mut rest = trimmed;
    for prefix in ["const ", "let ", "var ", "pub ", "let mut "] {
        if let Some(stripped) = rest.strip_prefix(prefix) {
            rest = stripped;
            break;
        }
    }
    let Some((left, right)) = rest.split_once('=') else {
        return Vec::new();
    };
    let name = left
        .trim()
        .trim_start_matches("mut ")
        .split(':')
        .next()
        .unwrap_or_default()
        .trim();
    if is_identifier(name) {
        vec![(
            name.to_string(),
            right.trim().trim_end_matches(';').to_string(),
        )]
    } else {
        Vec::new()
    }
}

fn destructured_assignments(line: &str) -> Vec<(String, String)> {
    let trimmed = line.trim();
    let Some((left, right)) = trimmed.split_once('=') else {
        return Vec::new();
    };
    let left = left
        .trim()
        .trim_start_matches("const ")
        .trim_start_matches("let ")
        .trim_start_matches("var ");
    if left.starts_with('{') && left.ends_with('}') {
        return left[1..left.len() - 1]
            .split(',')
            .filter_map(|part| {
                let mut pieces = part.trim().split(':').map(str::trim);
                let source = pieces.next()?;
                let alias = pieces.next().unwrap_or(source);
                is_identifier(alias)
                    .then(|| (alias.to_string(), format!("{}.{}", right.trim(), source)))
            })
            .collect();
    }
    if left.starts_with('[') && left.ends_with(']') {
        return left[1..left.len() - 1]
            .split(',')
            .enumerate()
            .filter_map(|(index, name)| {
                let name = name.trim();
                is_identifier(name)
                    .then(|| (name.to_string(), format!("{}[{index}]", right.trim())))
            })
            .collect();
    }
    Vec::new()
}

fn collect_imports(
    model: &FileFact,
    models: &[FileFact],
    all_taint: &BTreeMap<SymbolKey, TaintFact>,
) -> Vec<(String, TaintFact)> {
    let mut imports = Vec::new();
    for (line, code_line) in model.lines.iter().zip(&model.code_lines) {
        let code_lower = code_line.to_ascii_lowercase();
        if !code_lower.contains("import") || !code_lower.contains("from") {
            continue;
        }
        let Some(module) = quoted_after(line, "from") else {
            continue;
        };
        let target = resolve_module(&model.path, module, models);
        if line.contains('{') {
            if let (Some(start), Some(end)) = (line.find('{'), line.find('}')) {
                for item in line[start + 1..end].split(',') {
                    let mut parts = item.trim().split_whitespace();
                    let exported = parts.next().unwrap_or_default();
                    let alias = if parts.next().is_some() {
                        parts.next().unwrap_or(exported)
                    } else {
                        exported
                    };
                    if let Some(fact) = all_taint.get(&SymbolKey::local(&target, exported)) {
                        imports.push((alias.to_string(), fact.clone()));
                    }
                }
            }
        } else if let Some(alias) = line
            .trim()
            .strip_prefix("import ")
            .and_then(|rest| rest.split_whitespace().next())
        {
            if let Some(fact) = all_taint.get(&SymbolKey::local(&target, "default")) {
                imports.push((alias.to_string(), fact.clone()));
            }
        }
    }
    imports
}

fn collect_exports(file: &str, lines: &[String]) -> BTreeMap<String, String> {
    let mut exports = BTreeMap::new();
    for line in lines {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("export default ") {
            exports.insert("default".into(), rest.trim_end_matches(';').to_string());
        } else if let Some(rest) = trimmed.strip_prefix("export const ") {
            if let Some((name, expression)) = rest.split_once('=') {
                exports.insert(
                    name.trim().to_string(),
                    expression.trim().trim_end_matches(';').into(),
                );
            }
        } else if let Some(rest) = trimmed.strip_prefix("module.exports") {
            if let Some((name, expression)) = rest.split_once('=') {
                exports.insert(
                    name.trim_matches(|c| c == '.' || c == ' ').to_string(),
                    expression.trim().into(),
                );
            }
        }
    }
    let _ = file;
    exports
}

fn collect_functions(file: &str, lines: &[String]) -> Vec<FunctionFact> {
    let mut functions = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let (name, params) = if let Some(rest) = trimmed.strip_prefix("function ") {
            parse_function_header(rest)
        } else if let Some(rest) = trimmed.strip_prefix("export function ") {
            parse_function_header(rest)
        } else if let Some(rest) = trimmed.strip_prefix("async function ") {
            parse_function_header(rest)
        } else if let Some(rest) = trimmed.strip_prefix("export async function ") {
            parse_function_header(rest)
        } else if let Some((left, _right)) = trimmed.split_once("=>") {
            let name = left
                .split('=')
                .next()
                .unwrap_or(left)
                .trim()
                .trim_start_matches("const ")
                .trim_start_matches("let ");
            (name.to_string(), parse_params(left))
        } else if trimmed.contains("fn ") {
            let rest = trimmed.split("fn ").nth(1).unwrap_or_default();
            parse_function_header(rest)
        } else {
            continue;
        };
        if !is_identifier(&name) {
            continue;
        }
        let body_start = index as u32 + 1;
        let body_end = find_body_end(lines, index);
        let body = lines[index..body_end.min(lines.len())].join("\n");
        functions.push(FunctionFact {
            name,
            file: file.to_string(),
            params,
            body_start,
            body_end: body_end as u32,
            body,
        });
    }
    functions
}

fn parse_function_header(rest: &str) -> (String, Vec<String>) {
    let name = rest
        .split('(')
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    (name, parse_params(rest))
}

fn parse_params(text: &str) -> Vec<String> {
    let Some(start) = text.find('(') else {
        return Vec::new();
    };
    let Some(end) = text[start + 1..].find(')') else {
        return Vec::new();
    };
    text[start + 1..start + 1 + end]
        .split(',')
        .filter_map(|part| {
            let name = part
                .trim()
                .trim_start_matches("mut ")
                .split(':')
                .next()
                .unwrap_or_default()
                .split('=')
                .next()
                .unwrap_or_default()
                .trim();
            is_identifier(name).then(|| name.to_string())
        })
        .collect()
}

fn find_body_end(lines: &[String], start: usize) -> usize {
    let mut depth = 0usize;
    for (index, line) in lines.iter().enumerate().skip(start) {
        let (opens, closes) = braces(line);
        depth = depth.saturating_add(opens).saturating_sub(closes);
        if index > start && depth == 0 {
            return index + 1;
        }
    }
    lines.len()
}

fn call_name_and_args(line: &str) -> Option<(String, Vec<String>)> {
    let open = line.find('(')?;
    let name = line[..open]
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != ':')
        .filter(|part| !part.is_empty())
        .next_back()?
        .to_string();
    let close = line[open + 1..].find(')')? + open + 1;
    let args = split_args(&line[open + 1..close]);
    Some((name, args))
}

fn split_args(text: &str) -> Vec<String> {
    text.split(',')
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

fn quoted_after<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let start = line.find(marker)? + marker.len();
    let rest = line[start..].trim();
    let quote = rest.chars().next()?;
    let end = rest[1..].find(quote)? + 1;
    Some(&rest[1..end])
}

fn resolve_module(file: &str, module: &str, models: &[FileFact]) -> String {
    let base = Path::new(file).parent().unwrap_or_else(|| Path::new(""));
    let mut candidate = base.join(module);
    if candidate.extension().is_none() {
        candidate.set_extension("ts");
    }
    let candidate = normalize_path(&candidate.to_string_lossy());
    models
        .iter()
        .find(|model| {
            model.path == candidate
                || model.path == candidate.trim_end_matches(".ts").to_string() + ".js"
        })
        .map(|model| model.path.clone())
        .unwrap_or(candidate)
}

fn insert_taint(map: &mut BTreeMap<SymbolKey, TaintFact>, key: SymbolKey, fact: TaintFact) -> bool {
    if fact.sanitized {
        return false;
    }
    match map.get(&key) {
        Some(existing) if existing.chain.len() >= fact.chain.len() => false,
        _ => {
            map.insert(key, fact);
            true
        }
    }
}

fn split_local(value: &str) -> Option<(String, String)> {
    let (file, name) = value.split_once("::")?;
    if name.contains("::") || file.is_empty() || name.is_empty() {
        return None;
    }
    Some((file.to_string(), name.to_string()))
}

fn identifiers(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    for character in text.chars() {
        if character.is_ascii_alphanumeric() || character == '_' || character == '$' {
            current.push(character);
        } else if !current.is_empty() {
            if !result.contains(&current) {
                result.push(current.clone());
            }
            current.clear();
        }
    }
    if !current.is_empty() && !result.contains(&current) {
        result.push(current);
    }
    result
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

fn is_dead_branch_start(line: &str) -> bool {
    let lower = line.to_ascii_lowercase().replace(' ', "");
    lower.contains("if(false)") || lower.contains("if(0)") || lower.contains("if(false){")
}

fn braces(line: &str) -> (usize, usize) {
    (
        line.chars().filter(|c| *c == '{').count(),
        line.chars().filter(|c| *c == '}').count(),
    )
}

fn normalize_path(path: &str) -> String {
    let mut value = path.replace('\\', "/");
    while value.starts_with("./") {
        value.drain(..2);
    }
    while value.contains("/./") {
        value = value.replace("/./", "/");
    }
    value
}

fn is_generated(path: &str) -> bool {
    path.split('/').any(|part| {
        matches!(
            part.to_ascii_lowercase().as_str(),
            "dist"
                | "build"
                | "out"
                | ".next"
                | ".open-next"
                | "target"
                | "coverage"
                | "node_modules"
        )
    }) || path.ends_with(".map")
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
        || file.ends_with(".test.mjs")
        || file.ends_with(".test.cjs")
        || file.ends_with(".spec.ts")
        || file.ends_with(".spec.tsx")
        || file.ends_with(".spec.js")
        || file.ends_with(".spec.jsx")
        || file.ends_with(".spec.mjs")
        || file.ends_with(".spec.cjs")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn scan(files: &[(&str, &str)]) -> AnalysisReport {
        let values = files
            .iter()
            .map(|(path, text)| ((*path).to_string(), (*text).to_string()))
            .collect::<HashMap<_, _>>();
        let names = values.keys().cloned().collect::<Vec<_>>();
        analyze(&names, &|path| values.get(path).cloned(), 1)
    }

    #[test]
    fn follows_aliases_across_files_into_sql() {
        let report = scan(&[
            ("src/input.ts", "export const userId = req.query.id;"),
            ("src/db.ts", "import { userId as id } from './input';\nexport function load() { return db.query('select ' + id); }"),
        ]);
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.code == "taint:sql-injection"));
        assert!(report.edges > 0);
    }

    #[test]
    fn preserves_secure_parameterized_queries() {
        let report = scan(&[(
            "src/db.ts",
            "const id = req.query.id;\ndb.query('select * from users where id = $1', [id]);",
        )]);
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code == "taint:sql-injection"));
    }

    #[test]
    fn argument_array_process_launch_is_not_shell_injection() {
        let report = scan(&[(
            "src/command.rs",
            "fn run(input: String) {\n    std::process::Command::new(\"git\").arg(input).spawn();\n}",
        )]);
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code == "taint:command-injection"));
    }

    #[test]
    fn system_named_rust_method_is_not_treated_as_a_shell_sink() {
        let report = scan(&[(
            "src/process.rs",
            "fn run() {\n  let command = argv[1];\n  system(command);\n}",
        )]);
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code == "taint:command-injection"));
    }

    #[test]
    fn c_system_command_sink_remains_detected() {
        let report = scan(&[("src/process.c", "command = argv[1];\nsystem(command);\n")]);
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.code == "taint:command-injection"));
    }

    #[test]
    fn shell_command_injection_points_to_the_sink_and_needs_review() {
        let report = scan(&[(
            "src/command.rs",
            "fn run(req: Request) {\n    let command = req.query.command;\n    std::process::Command::new(\"sh\").arg(\"-c\").arg(command).spawn();\n}",
        )]);
        let finding = report
            .findings
            .iter()
            .find(|finding| finding.code == "taint:command-injection")
            .expect("the shell invocation should be reported");
        assert_eq!(finding.start_line, Some(3));
        assert_eq!(finding.end_line, Some(3));
        assert_eq!(finding.status, FindingStatus::NeedsReview);
        assert_eq!(finding.severity, Severity::High);
    }

    #[test]
    fn taint_does_not_leak_between_functions_with_same_local_name() {
        let report = scan(&[(
            "src/render.ts",
            "function read(req) {\n  const value = req.query.value;\n}\nfunction render() {\n  element.innerHTML = value;\n}",
        )]);
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code == "taint:xss"));
    }

    #[test]
    fn literals_and_comments_are_not_taint_sources_or_sinks() {
        let report = scan(&[
            (
                "src/examples.rs",
                "// exec(req.query.command)\nconst EXAMPLE: &str = r#\"db.query(req.query.id); child_process.exec(command);\"#;",
            ),
            (
                "src/examples.ts",
                "const help = `req.query.command child_process.exec(command)`;",
            ),
        ]);
        assert!(report.findings.is_empty());
    }

    #[test]
    fn template_interpolations_preserve_real_data_flow() {
        let report = scan(&[(
            "src/query.ts",
            "function lookup(req) {\n  const id = req.query.id;\n  const query = `select * from users where id = ${id}`;\n  return db.query(query);\n}",
        )]);
        let finding = report
            .findings
            .iter()
            .find(|finding| finding.code == "taint:sql-injection")
            .expect("dynamic template interpolation should preserve taint");
        assert_eq!(finding.start_line, Some(4));
        assert_eq!(finding.status, FindingStatus::NeedsReview);
    }

    #[test]
    fn test_fixture_files_and_json_parsing_are_not_unsafe_deserialization() {
        let report = scan(&[
            (
                "src/tests.rs",
                "fn test_parse(req: Request) { let raw = req.body; let value = serde_json::from_str::<Payload>(&raw); }",
            ),
            (
                "src/parser.rs",
                "fn parse(req: Request) { let raw = req.body; let value = serde_json::from_str::<Payload>(&raw); }",
            ),
        ]);
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code == "taint:deserialization"));
    }

    #[test]
    fn aliases_and_destructuring_reach_ssrf() {
        let report = scan(&[(
            "src/server.ts",
            "const { url: requested } = req.query;\nconst destination = requested;\nfetch(destination);",
        )]);
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.code == "taint:ssrf"));
    }

    #[test]
    fn follows_taint_through_a_function_parameter_and_return_call() {
        let report = scan(&[
            (
                "src/route.ts",
                "const id = req.query.id;\nfunction load(value) { return db.query('select ' + value); }\nload(id);",
            ),
        ]);
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.code == "taint:sql-injection"));
    }

    #[test]
    fn false_branch_is_not_reported_as_a_reachable_finding() {
        let report = scan(&[(
            "src/server.ts",
            "if (false) {\n  db.query('select ' + req.query.id);\n}",
        )]);
        assert!(report.findings.is_empty());
    }

    #[test]
    fn parsed_model_cache_invalidates_when_content_changes() {
        let first = cached_file_model("src/cache-check.ts", "function first() {}".into());
        let second = cached_file_model("src/cache-check.ts", "function second() {}".into());
        assert_eq!(first.functions[0].name, "first");
        assert_eq!(second.functions[0].name, "second");
    }
}
