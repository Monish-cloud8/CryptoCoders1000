//! Small, reproducible detector benchmark.
//!
//! The benchmark is intentionally kept in the product repository so changes
//! to deterministic rules can be measured before they are described as an
//! accuracy improvement. Metrics are case-level proxies: each planted issue
//! counts once, and any actionable alert on a paired safe example counts as
//! one false-positive case. This is not a production corpus, and these numbers
//! must not be presented as production precision/recall.

use std::collections::{BTreeMap, HashMap};

use super::detectors;
use super::scan::Finding;
use super::scanners::{OsvScanner, SecurityToolAdapter};
use super::tauri_analyzer;

#[derive(Debug, Clone, PartialEq)]
pub struct BenchmarkMetric {
    pub true_positives: u32,
    pub false_positives: u32,
    pub false_negatives: u32,
    pub precision: f64,
    pub recall: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BenchmarkReport {
    pub total_cases: u32,
    pub true_positives: u32,
    pub false_positives: u32,
    pub false_negatives: u32,
    pub precision: f64,
    pub recall: f64,
    pub by_domain: BTreeMap<String, BenchmarkMetric>,
}

#[derive(Debug, Clone, Copy)]
enum CaseKind {
    Source,
    Tauri,
    Dependency,
}

struct Case {
    name: &'static str,
    domain: &'static str,
    kind: CaseKind,
    file: &'static str,
    vulnerable: &'static str,
    secure: &'static str,
    expected_code: &'static str,
}

const CASES: &[Case] = &[
    Case {
        name: "sql injection",
        domain: "Security",
        kind: CaseKind::Source,
        file: "src/db.ts",
        vulnerable: "export function lookup(req) { const id = req.query.id; return db.query('SELECT * FROM users WHERE id=' + id); }",
        secure: "export function lookup(req) { const id = req.query.id; return db.query('SELECT * FROM users WHERE id = $1', [id]); }",
        expected_code: "taint:sql-injection",
    },
    Case {
        name: "command injection",
        domain: "Security",
        kind: CaseKind::Source,
        file: "src/command.ts",
        vulnerable: "export function run(req) { const command = req.query.command; return child_process.exec(command); }",
        secure: "export function run(req) { const command = req.query.command; return child_process.spawn('git', [command]); }",
        expected_code: "taint:command-injection",
    },
    Case {
        name: "xss",
        domain: "Security",
        kind: CaseKind::Source,
        file: "src/render.ts",
        vulnerable: "export function render(req) { const value = req.query.value; element.innerHTML = value; }",
        secure: "export function render(req) { const value = req.query.value; element.textContent = value; }",
        expected_code: "taint:xss",
    },
    Case {
        name: "ssrf",
        domain: "Security",
        kind: CaseKind::Source,
        file: "src/fetch.ts",
        vulnerable: "export async function load(req) { const url = req.query.url; return fetch(url); }",
        secure: "export async function load(req) { const url = req.query.url; const safe = allowlist(url); return fetch(safe); }",
        expected_code: "taint:ssrf",
    },
    Case {
        name: "path traversal",
        domain: "Security",
        kind: CaseKind::Source,
        file: "src/files.ts",
        vulnerable: "export function read(req) { const name = req.query.name; return readFile(path.join('/srv/files', name)); }",
        secure: "export function read(req) { const name = req.query.name; const safe = validatePath(name); return readFile(safe); }",
        expected_code: "taint:path-traversal",
    },
    Case {
        name: "unsafe deserialization",
        domain: "Security",
        kind: CaseKind::Source,
        file: "src/parse.py",
        vulnerable: "def parse(req):\n    value = req.body\n    return pickle.loads(value)",
        secure: "def parse(req):\n    value = req.body\n    return json.loads(value)",
        expected_code: "taint:deserialization",
    },
    Case {
        name: "idor candidate",
        domain: "Authorization",
        kind: CaseKind::Source,
        file: "src/routes.ts",
        vulnerable: "app.get('/users/:id', async (req, res) => res.json(await db.findById(req.params.id)));",
        secure: "app.get('/users/:id', async (req, res) => { const row = await db.findById(req.params.id); if (row.owner_id !== user.id) return res.sendStatus(403); return res.json(row); });",
        expected_code: "auth:idor-candidate",
    },
    Case {
        name: "csrf candidate",
        domain: "Authorization",
        kind: CaseKind::Source,
        file: "src/routes.ts",
        vulnerable: "app.post('/settings', (req, res) => { req.cookies.session; update(req.body); });",
        secure: "app.post('/settings', csrfProtection, (req, res) => { req.cookies.session; update(req.body); });",
        expected_code: "web:csrf-candidate",
    },
    Case {
        name: "hard-coded secret",
        domain: "Security",
        kind: CaseKind::Source,
        file: "src/config.ts",
        vulnerable: "export const API_KEY = 'sk-live-1234567890';",
        secure: "export const API_KEY = process.env.API_KEY;",
        expected_code: "source:provider-token",
    },
    Case {
        name: "tauri command injection",
        domain: "Tauri",
        kind: CaseKind::Tauri,
        file: "src/App.ts",
        vulnerable: "invoke('execute', { command: userInput });\n",
        secure: "invoke('list', { path: selectedPath });\n",
        expected_code: "tauri:command-injection",
    },
    Case {
        name: "dependency vulnerability",
        domain: "Dependencies",
        kind: CaseKind::Dependency,
        file: "package-lock.json",
        vulnerable: r#"{"results":[{"source":{"path":"package-lock.json"},"packages":[{"package":{"name":"lodash","version":"4.17.11","ecosystem":"npm"},"vulnerabilities":[{"id":"GHSA-test","aliases":["CVE-2024-0001"],"summary":"test advisory","database_specific":{"severity":"HIGH"},"affected":[{"package":{"name":"lodash","ecosystem":"npm"},"ranges":[{"type":"ECOSYSTEM","events":[{"introduced":"0"},{"fixed":"4.17.12"}]}]}]}]}]}]}"#,
        secure: r#"{"results":[]}"#,
        expected_code: "osv:GHSA-test:lodash",
    },
    // These are deliberately included as known gaps. A benchmark that hides
    // unsupported bug classes by omitting them would overstate recall.
    Case {
        name: "null dereference gap",
        domain: "Bugs",
        kind: CaseKind::Source,
        file: "src/bug.ts",
        vulnerable: "export function read(value) { return value.user.name; }\nread(null);",
        secure: "export function read(value) { return value?.user?.name ?? ''; }",
        expected_code: "bug:null-dereference",
    },
    Case {
        name: "race condition gap",
        domain: "Bugs",
        kind: CaseKind::Source,
        file: "src/race.ts",
        vulnerable: "let balance = 0; async function add(value) { const before = balance; await Promise.resolve(); balance = before + value; }",
        secure: "let balance = 0; const lock = new Mutex(); async function add(value) { await lock.runExclusive(async () => { const before = balance; await Promise.resolve(); balance = before + value; }); }",
        expected_code: "bug:race-condition",
    },
];

pub fn run() -> BenchmarkReport {
    let mut totals = BenchmarkMetric {
        true_positives: 0,
        false_positives: 0,
        false_negatives: 0,
        precision: 0.0,
        recall: 0.0,
    };
    let mut by_domain = BTreeMap::<String, BenchmarkMetric>::new();

    for case in CASES {
        let vulnerable = findings_for(case, case.vulnerable);
        let secure = findings_for(case, case.secure);
        let vulnerable_hit = vulnerable
            .iter()
            .any(|finding| finding.code == case.expected_code);
        // A safe variant is labeled free of actionable findings. Counting only
        // the expected rule would conceal a different false alarm emitted by
        // another detector on the same control case.
        let secure_hit = secure
            .iter()
            .any(|finding| finding.status != super::scan::FindingStatus::Informational);
        let metric = by_domain
            .entry(case.domain.to_string())
            .or_insert_with(empty_metric);
        if vulnerable_hit {
            metric.true_positives += 1;
            totals.true_positives += 1;
        } else {
            metric.false_negatives += 1;
            totals.false_negatives += 1;
        }
        if secure_hit {
            metric.false_positives += 1;
            totals.false_positives += 1;
        }
    }
    for metric in by_domain.values_mut() {
        finish_metric(metric);
    }
    finish_metric(&mut totals);
    BenchmarkReport {
        total_cases: CASES.len() as u32,
        true_positives: totals.true_positives,
        false_positives: totals.false_positives,
        false_negatives: totals.false_negatives,
        precision: totals.precision,
        recall: totals.recall,
        by_domain,
    }
}

fn empty_metric() -> BenchmarkMetric {
    BenchmarkMetric {
        true_positives: 0,
        false_positives: 0,
        false_negatives: 0,
        precision: 0.0,
        recall: 0.0,
    }
}

fn finish_metric(metric: &mut BenchmarkMetric) {
    let predicted = metric.true_positives + metric.false_positives;
    let actual = metric.true_positives + metric.false_negatives;
    metric.precision = if predicted == 0 {
        1.0
    } else {
        f64::from(metric.true_positives) / f64::from(predicted)
    };
    metric.recall = if actual == 0 {
        1.0
    } else {
        f64::from(metric.true_positives) / f64::from(actual)
    };
}

fn findings_for(case: &Case, text: &str) -> Vec<Finding> {
    match case.kind {
        CaseKind::Source => {
            let files = vec![case.file.to_string()];
            detectors::scan(&files, &|_| Some(text.to_string()), 1).findings
        }
        CaseKind::Tauri => {
            let frontend = case.file.to_string();
            let rust = "src-tauri/src/commands.rs".to_string();
            let rust_text = if text.contains("execute") {
                "#[tauri::command]\nfn execute(command: String) { std::process::Command::new(\"sh\").arg(\"-c\").arg(command).spawn(); }"
            } else {
                "#[tauri::command]\nfn list(path: String) { std::process::Command::new(\"ls\").arg(path).spawn(); }"
            };
            let values = HashMap::from([
                (frontend.clone(), text.to_string()),
                (rust, rust_text.to_string()),
            ]);
            let files = values.keys().cloned().collect::<Vec<_>>();
            tauri_analyzer::analyze(&files, &|path| values.get(path).cloned(), 1).findings
        }
        CaseKind::Dependency => OsvScanner.parse(text, 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn benchmark_reports_measurable_precision_recall_by_domain() {
        let report = run();
        for case in CASES {
            let alerts = findings_for(case, case.secure)
                .into_iter()
                .filter(|finding| {
                    finding.status != super::super::scan::FindingStatus::Informational
                })
                .map(|finding| finding.code)
                .collect::<Vec<_>>();
            if !alerts.is_empty() {
                eprintln!("Safe benchmark case '{}': {}", case.name, alerts.join(", "));
            }
        }
        assert_eq!(report.total_cases, CASES.len() as u32);
        assert!(report.by_domain.contains_key("Security"));
        assert!(report.by_domain.contains_key("Bugs"));
        // The unsupported bug cases are intentional false negatives. Keeping
        // them visible proves the benchmark is measuring recall rather than
        // only collecting passing examples.
        assert!(report.false_negatives > 0);
        assert_eq!(report.false_positives, 0);
        assert!(report.precision >= 0.0 && report.precision <= 1.0);
        assert!(report.recall >= 0.0 && report.recall <= 1.0);
        eprintln!(
            "ProofCheck benchmark: cases={} TP={} FP={} FN={} precision={:.3} recall={:.3}",
            report.total_cases,
            report.true_positives,
            report.false_positives,
            report.false_negatives,
            report.precision,
            report.recall
        );
    }
}
