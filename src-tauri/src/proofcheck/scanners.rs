//! The security tooling layer. ProofCheck orchestrates real scanners rather
//! than asking a model to invent vulnerabilities: every dependency finding
//! here comes from a scanner's own machine-readable output, parsed as data.
//!
//! Each adapter answers three questions the orchestrator asks — does this
//! project have anything for me to scan, is my tool installed, and what does
//! my output mean — and never spawns a process itself. The orchestrator owns
//! the child process; the adapter owns the command line and the parser, which
//! is what makes the parsers testable against captured fixtures with no tool
//! installed.
//!
//! A tool that is absent is reported as unavailable, never faked. A tool that
//! emits garbage yields no findings rather than a panic.

use std::collections::BTreeSet;
use std::path::Path;

use super::discovery::ProjectProfile;
use super::scan::{
    Category, Evidence, Finding, FindingStatus, Severity, SeveritySource, MAX_EVIDENCE_CHARS,
};

/// What every scanner adapter provides. Deliberately small.
pub trait SecurityToolAdapter: Send + Sync {
    fn name(&self) -> &'static str;
    /// Whether this project has inputs the tool understands.
    fn supported(&self, profile: &ProjectProfile) -> bool;
    /// Whether the tool's binary is installed on this machine.
    fn available(&self) -> bool;
    /// The command line to run in the project directory. `(program, args)`.
    fn command(&self, project_dir: &Path) -> (String, Vec<String>);
    /// Parse the tool's stdout into findings. Pure; tolerates malformed input.
    fn parse(&self, stdout: &str, now: u64) -> Vec<Finding>;
    /// Inputs the scanner itself reports having inspected. Empty means the
    /// output schema did not prove per-input coverage; callers must not infer
    /// coverage merely because the command exited successfully.
    fn inspected_inputs(&self, _stdout: &str) -> Vec<String> {
        Vec::new()
    }
    /// A missing/truncated report is untested, never a clean scan.
    fn valid_output(&self, stdout: &str) -> bool {
        let Ok(root) = serde_json::from_str::<serde_json::Value>(stdout) else {
            return false;
        };
        let key = if self.name() == "trivy" {
            "Results"
        } else {
            "results"
        };
        root.get(key).is_some_and(serde_json::Value::is_array)
    }
}

/// The adapters ProofCheck ships with.
pub fn adapters() -> Vec<Box<dyn SecurityToolAdapter>> {
    vec![Box::new(OsvScanner), Box::new(Trivy)]
}

pub const CISA_KEV_URL: &str =
    "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KevSnapshot {
    pub cves: BTreeSet<String>,
    pub source: String,
}

/// Parse the CISA KEV schema without treating an empty/invalid feed as an
/// empty catalog. The caller can therefore report enrichment as unavailable
/// instead of falsely claiming that no CVE is exploited in the wild.
pub fn parse_kev(json: &str) -> Result<KevSnapshot, String> {
    let root = serde_json::from_str::<serde_json::Value>(json)
        .map_err(|error| format!("KEV feed JSON is invalid: {error}"))?;
    let vulnerabilities = root
        .get("vulnerabilities")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "KEV feed has no vulnerabilities array".to_string())?;
    let mut cves = BTreeSet::new();
    for entry in vulnerabilities {
        if let Some(cve) = entry.get("cveID").and_then(serde_json::Value::as_str) {
            let normalized = cve.trim().to_ascii_uppercase();
            if normalized.starts_with("CVE-") {
                cves.insert(normalized);
            }
        }
    }
    if cves.is_empty() {
        return Err("KEV feed contained no valid CVE identifiers".to_string());
    }
    Ok(KevSnapshot {
        cves,
        source: CISA_KEV_URL.to_string(),
    })
}

/// Fetch KEV only when the caller explicitly requests enrichment. Tests and
/// offline scans can inject a snapshot through `PROOFCHECK_KEV_FILE` without
/// network access; no credentials are read or emitted.
pub fn fetch_kev() -> Result<KevSnapshot, String> {
    if let Ok(path) = std::env::var("PROOFCHECK_KEV_FILE") {
        let contents = std::fs::read_to_string(&path)
            .map_err(|error| format!("could not read KEV override: {error}"))?;
        let mut snapshot = parse_kev(&contents)?;
        snapshot.source = "PROOFCHECK_KEV_FILE".to_string();
        return Ok(snapshot);
    }
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(3))
        .timeout(std::time::Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| format!("could not create KEV client: {error}"))?;
    let response = client
        .get(CISA_KEV_URL)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .map_err(|error| format!("KEV feed request failed: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "KEV feed returned HTTP {}",
            response.status().as_u16()
        ));
    }
    let body = response
        .text()
        .map_err(|error| format!("could not read KEV feed: {error}"))?;
    parse_kev(&body)
}

/// Checks a binary is on `PATH` by asking it to print its version. A bounded
/// two-second ceiling prevents a broken wrapper from turning capability
/// detection into a scan stall; a still-running process is unavailable, not
/// optimistically treated as installed.
fn binary_available(program: &str, version_arg: &str) -> bool {
    let Ok(mut child) = crate::process::command(program)
        .arg(version_arg)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if started.elapsed() < std::time::Duration::from_secs(2) => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn clamp(text: &str) -> String {
    let mut out: String = text.chars().take(MAX_EVIDENCE_CHARS).collect();
    if text.chars().count() > MAX_EVIDENCE_CHARS {
        out.push('…');
    }
    out
}

/* --- OSV-Scanner --- */

pub struct OsvScanner;

impl SecurityToolAdapter for OsvScanner {
    fn name(&self) -> &'static str {
        "osv-scanner"
    }

    fn supported(&self, profile: &ProjectProfile) -> bool {
        !profile.manifests.is_empty()
    }

    fn available(&self) -> bool {
        binary_available("osv-scanner", "--version")
    }

    fn command(&self, project_dir: &Path) -> (String, Vec<String>) {
        (
            "osv-scanner".to_string(),
            vec![
                "--format".to_string(),
                "json".to_string(),
                "--recursive".to_string(),
                project_dir.to_string_lossy().into_owned(),
            ],
        )
    }

    fn parse(&self, stdout: &str, now: u64) -> Vec<Finding> {
        let Ok(root) = serde_json::from_str::<serde_json::Value>(stdout) else {
            return Vec::new();
        };
        let mut findings = Vec::new();
        let results = root.get("results").and_then(|v| v.as_array());
        for result in results.into_iter().flatten() {
            let source = result
                .get("source")
                .and_then(|s| s.get("path"))
                .and_then(|p| p.as_str())
                .map(|s| s.to_string());
            for package in result
                .get("packages")
                .and_then(|p| p.as_array())
                .into_iter()
                .flatten()
            {
                let pkg = package.get("package");
                let name = pkg
                    .and_then(|p| p.get("name"))
                    .and_then(|n| n.as_str())
                    .unwrap_or("unknown package");
                let version = pkg
                    .and_then(|p| p.get("version"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let ecosystem = pkg
                    .and_then(|p| p.get("ecosystem"))
                    .and_then(|e| e.as_str())
                    .unwrap_or("");
                for vuln in package
                    .get("vulnerabilities")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                {
                    let id = vuln.get("id").and_then(|i| i.as_str()).unwrap_or("");
                    if id.is_empty() {
                        continue;
                    }
                    let aliases: Vec<String> = vuln
                        .get("aliases")
                        .and_then(|a| a.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default();
                    let cve_ids: Vec<String> = aliases
                        .iter()
                        .filter(|a| a.starts_with("CVE-"))
                        .cloned()
                        .collect();
                    let summary = vuln
                        .get("summary")
                        .and_then(|s| s.as_str())
                        .unwrap_or("Known vulnerability in a dependency");
                    let details = vuln
                        .get("details")
                        .and_then(|d| d.as_str())
                        .unwrap_or(summary);
                    let severity = osv_severity(vuln, name, ecosystem).unwrap_or(Severity::Unknown);
                    let fixed = osv_fixed_version(vuln, name, ecosystem, version);
                    let cwe_id = vuln
                        .get("database_specific")
                        .and_then(|d| d.get("cwe_ids"))
                        .and_then(|c| c.as_array())
                        .and_then(|arr| arr.first())
                        .and_then(|x| x.as_str())
                        .map(String::from);

                    findings.push(Finding {
                        id: String::new(),
                        code: format!("osv:{id}:{name}"),
                        category: Category::Dependency,
                        title: format!("{name} {version}: {}", short(summary)),
                        description: clamp(details),
                        severity,
                        severity_source: SeveritySource::External,
                        // The advisory/version match is high-confidence evidence
                        // that the dependency is affected. It is not proof that
                        // the vulnerable functionality is reachable in this app.
                        confidence: 95,
                        status: FindingStatus::HighConfidence,
                        triage: Default::default(),
                        file: source.clone(),
                        start_line: None,
                        end_line: None,
                        cwe_id,
                        owasp_category: Some("A06:2021".to_string()),
                        cve_ids,
                        known_exploited: false,
                        scanner_source: Some("osv-scanner".to_string()),
                        affected_component: Some(format!("{name}@{version} ({ecosystem})")),
                        fixed_version: fixed.clone(),
                        dependency_scope: Some("unknown".to_string()),
                        advisory_source: Some("OSV".to_string()),
                        recommendation: match &fixed {
                            Some(v) => format!("Upgrade {name} to {v} or later."),
                            None => format!("ProofCheck could not verify an applicable fixed version for {name}; review the advisory before choosing an upgrade."),
                        },
                        detected_by: "Dependency Security Agent".to_string(),
                        verification: None,
                        evidence: vec![Evidence {
                            kind: "scanner".to_string(),
                            source: "osv-scanner".to_string(),
                            detail: clamp(&format!(
                                "{id} affects {name}@{version} ({ecosystem}). {summary}"
                            )),
                            at: now,
                        }],
                        created_at: now,
                    });
                }
            }
        }
        findings
    }

    fn inspected_inputs(&self, stdout: &str) -> Vec<String> {
        let Ok(root) = serde_json::from_str::<serde_json::Value>(stdout) else {
            return Vec::new();
        };
        let mut inputs = root
            .get("results")
            .and_then(|value| value.as_array())
            .into_iter()
            .flatten()
            .filter_map(|result| {
                result
                    .get("source")
                    .and_then(|source| source.get("path"))
                    .and_then(|path| path.as_str())
                    .map(str::to_string)
            })
            .collect::<Vec<_>>();
        inputs.sort();
        inputs.dedup();
        inputs
    }
}

fn short(text: &str) -> String {
    text.chars().take(90).collect()
}

fn osv_severity(vuln: &serde_json::Value, name: &str, ecosystem: &str) -> Option<Severity> {
    // OSV permits severity on a matching affected package when impact differs
    // across packages. A global score must not override that narrower fact.
    for affected in vuln
        .get("affected")
        .and_then(|value| value.as_array())
        .into_iter()
        .flatten()
        .filter(|affected| affected_package_matches(affected, name, ecosystem))
    {
        if let Some(entries) = affected.get("severity").and_then(|value| value.as_array()) {
            return severity_entries(entries);
        }
    }
    // Prefer an explicit advisory label; fall back to a CVSS score band.
    if let Some(label) = vuln
        .get("database_specific")
        .and_then(|d| d.get("severity"))
        .and_then(|s| s.as_str())
    {
        if let Some(sev) = Severity::from_label(label) {
            return Some(sev);
        }
    }
    vuln.get("severity")
        .and_then(|value| value.as_array())
        .and_then(|entries| severity_entries(entries))
}

fn severity_entries(entries: &[serde_json::Value]) -> Option<Severity> {
    for entry in entries {
        let Some(score) = entry.get("score").and_then(|value| value.as_str()) else {
            continue;
        };
        if let Ok(num) = score.parse::<f64>() {
            if (0.0..=10.0).contains(&num) {
                return Some(cvss_band(num));
            }
        }
        let kind = entry
            .get("type")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        if kind.eq_ignore_ascii_case("CVSS_V3") || score.starts_with("CVSS:3.") {
            if let Some(num) = cvss_v3_base_score(score) {
                return Some(cvss_band(num));
            }
        }
    }
    None
}

fn affected_package_matches(affected: &serde_json::Value, name: &str, ecosystem: &str) -> bool {
    let package = affected.get("package");
    let affected_name = package
        .and_then(|value| value.get("name"))
        .and_then(|value| value.as_str());
    let affected_ecosystem = package
        .and_then(|value| value.get("ecosystem"))
        .and_then(|value| value.as_str());
    affected_name == Some(name)
        && affected_ecosystem.is_some_and(|value| value.eq_ignore_ascii_case(ecosystem))
}

fn cvss_band(score: f64) -> Severity {
    if score >= 9.0 {
        Severity::Critical
    } else if score >= 7.0 {
        Severity::High
    } else if score >= 4.0 {
        Severity::Medium
    } else if score > 0.0 {
        Severity::Low
    } else {
        Severity::Info
    }
}

fn osv_fixed_version(
    vuln: &serde_json::Value,
    name: &str,
    ecosystem: &str,
    installed: &str,
) -> Option<String> {
    // Only compare plain numeric versions in ecosystems where an ordered
    // dotted version is meaningful. Pre-releases and other schemes require an
    // ecosystem-specific comparator; guessing an upgrade target is worse than
    // leaving the advisory for review.
    if !matches!(ecosystem.to_ascii_lowercase().as_str(), "npm" | "crates.io") {
        return None;
    }
    let installed = numeric_version(installed)?;
    let mut fixes = std::collections::BTreeSet::new();
    for affected in vuln
        .get("affected")
        .and_then(|value| value.as_array())
        .into_iter()
        .flatten()
    {
        // A remediation is only trustworthy when the advisory explicitly ties
        // the affected entry to the package OSV-Scanner says is installed.
        if !affected_package_matches(affected, name, ecosystem) {
            continue;
        }

        for range in affected
            .get("ranges")
            .and_then(|value| value.as_array())
            .into_iter()
            .flatten()
        {
            if range
                .get("type")
                .and_then(|value| value.as_str())
                .is_none_or(|kind| kind != "ECOSYSTEM" && kind != "SEMVER")
            {
                continue;
            }
            let mut introduced: Option<Vec<u64>> = None;
            for event in range
                .get("events")
                .and_then(|value| value.as_array())
                .into_iter()
                .flatten()
            {
                if let Some(start) = event.get("introduced").and_then(|value| value.as_str()) {
                    introduced = if start == "0" {
                        Some(vec![0])
                    } else {
                        numeric_version(start)
                    };
                }
                if let Some(fixed) = event.get("fixed").and_then(|value| value.as_str()) {
                    if let (Some(start), Some(end)) = (introduced.take(), numeric_version(fixed)) {
                        if version_cmp(&installed, &start).is_ge()
                            && version_cmp(&installed, &end).is_lt()
                        {
                            fixes.insert(fixed.to_string());
                        }
                    }
                }
                if event.get("last_affected").is_some() || event.get("limit").is_some() {
                    introduced = None;
                }
            }
        }
    }
    (fixes.len() == 1).then(|| fixes.into_iter().next().unwrap())
}

fn numeric_version(version: &str) -> Option<Vec<u64>> {
    if version.is_empty()
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return None;
    }
    version
        .split('.')
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()
}

fn version_cmp(left: &[u64], right: &[u64]) -> std::cmp::Ordering {
    (0..left.len().max(right.len()))
        .map(|index| {
            left.get(index)
                .copied()
                .unwrap_or(0)
                .cmp(&right.get(index).copied().unwrap_or(0))
        })
        .find(|ordering| !ordering.is_eq())
        .unwrap_or(std::cmp::Ordering::Equal)
}

fn cvss_v3_base_score(vector: &str) -> Option<f64> {
    let mut av = None;
    let mut ac = None;
    let mut pr_label = None::<&str>;
    let mut ui = None;
    let mut scope = None::<&str>;
    let mut confidentiality = None;
    let mut integrity = None;
    let mut availability = None;

    let mut parts = vector.split('/');
    let header = parts.next()?;
    if !matches!(header, "CVSS:3.0" | "CVSS:3.1") {
        return None;
    }
    for metric in parts {
        let (key, value) = metric.split_once(':')?;
        match key {
            "AV" => {
                av = match value {
                    "N" => Some(0.85),
                    "A" => Some(0.62),
                    "L" => Some(0.55),
                    "P" => Some(0.20),
                    _ => return None,
                }
            }
            "AC" => {
                ac = match value {
                    "L" => Some(0.77),
                    "H" => Some(0.44),
                    _ => return None,
                }
            }
            "PR" => pr_label = Some(value),
            "UI" => {
                ui = match value {
                    "N" => Some(0.85),
                    "R" => Some(0.62),
                    _ => return None,
                }
            }
            "S" => {
                if !matches!(value, "U" | "C") {
                    return None;
                }
                scope = Some(value);
            }
            "C" => confidentiality = cvss_v3_impact_metric(value),
            "I" => integrity = cvss_v3_impact_metric(value),
            "A" => availability = cvss_v3_impact_metric(value),
            _ => {}
        }
    }

    let scope = scope?;
    let pr = match (scope, pr_label?) {
        (_, "N") => 0.85,
        ("U", "L") => 0.62,
        ("U", "H") => 0.27,
        ("C", "L") => 0.68,
        ("C", "H") => 0.50,
        _ => return None,
    };
    let isc = 1.0 - (1.0 - confidentiality?) * (1.0 - integrity?) * (1.0 - availability?);
    let impact = if scope == "U" {
        6.42 * isc
    } else {
        7.52 * (isc - 0.029) - 3.25 * (isc - 0.02).powf(15.0)
    };
    if impact <= 0.0 {
        return Some(0.0);
    }
    let exploitability = 8.22 * av? * ac? * pr * ui?;
    let raw = if scope == "U" {
        (impact + exploitability).min(10.0)
    } else {
        (1.08 * (impact + exploitability)).min(10.0)
    };
    Some(((raw * 10.0 - 1e-10).ceil()) / 10.0)
}

fn cvss_v3_impact_metric(value: &str) -> Option<f64> {
    match value {
        "H" => Some(0.56),
        "L" => Some(0.22),
        "N" => Some(0.0),
        _ => None,
    }
}

/* --- Trivy --- */

pub struct Trivy;

impl SecurityToolAdapter for Trivy {
    fn name(&self) -> &'static str {
        "trivy"
    }

    fn supported(&self, _profile: &ProjectProfile) -> bool {
        // Filesystem scanning applies to any project — deps, misconfig, secrets.
        true
    }

    fn available(&self) -> bool {
        binary_available("trivy", "--version")
    }

    fn command(&self, project_dir: &Path) -> (String, Vec<String>) {
        (
            "trivy".to_string(),
            vec![
                "fs".to_string(),
                "--quiet".to_string(),
                "--format".to_string(),
                "json".to_string(),
                "--scanners".to_string(),
                "vuln,misconfig,secret".to_string(),
                project_dir.to_string_lossy().into_owned(),
            ],
        )
    }

    fn parse(&self, stdout: &str, now: u64) -> Vec<Finding> {
        let Ok(root) = serde_json::from_str::<serde_json::Value>(stdout) else {
            return Vec::new();
        };
        let mut findings = Vec::new();
        for result in root
            .get("Results")
            .and_then(|r| r.as_array())
            .into_iter()
            .flatten()
        {
            let target = result.get("Target").and_then(|t| t.as_str()).unwrap_or("");

            // Dependency vulnerabilities.
            for vuln in result
                .get("Vulnerabilities")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                let id = vuln
                    .get("VulnerabilityID")
                    .and_then(|i| i.as_str())
                    .unwrap_or("");
                if id.is_empty() {
                    continue;
                }
                let pkg = vuln.get("PkgName").and_then(|p| p.as_str()).unwrap_or("");
                let installed = vuln
                    .get("InstalledVersion")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let fixed = vuln
                    .get("FixedVersion")
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let severity = vuln
                    .get("Severity")
                    .and_then(|s| s.as_str())
                    .and_then(Severity::from_label)
                    .unwrap_or(Severity::Unknown);
                let title = vuln
                    .get("Title")
                    .and_then(|t| t.as_str())
                    .unwrap_or("Known vulnerability");
                let description = vuln
                    .get("Description")
                    .and_then(|d| d.as_str())
                    .unwrap_or(title);
                let cwe_id = vuln
                    .get("CweIDs")
                    .and_then(|c| c.as_array())
                    .and_then(|arr| arr.first())
                    .and_then(|x| x.as_str())
                    .map(String::from);
                let cve_ids = if id.starts_with("CVE-") {
                    vec![id.to_string()]
                } else {
                    vec![]
                };

                findings.push(Finding {
                    id: String::new(),
                    code: format!("trivy:{id}:{pkg}"),
                    category: Category::Dependency,
                    title: format!("{pkg} {installed}: {}", short(title)),
                    description: clamp(description),
                    severity,
                    severity_source: SeveritySource::External,
                    confidence: 95,
                    status: FindingStatus::HighConfidence,
                    triage: Default::default(),
                    file: Some(target.to_string()),
                    start_line: None,
                    end_line: None,
                    cwe_id,
                    owasp_category: Some("A06:2021".to_string()),
                    cve_ids,
                    known_exploited: false,
                    scanner_source: Some("trivy".to_string()),
                    affected_component: Some(format!("{pkg}@{installed}")),
                    fixed_version: fixed.clone(),
                    dependency_scope: Some("unknown".to_string()),
                    advisory_source: Some("Trivy".to_string()),
                    recommendation: match &fixed {
                        Some(v) => format!("Upgrade {pkg} to {v} or later."),
                        None => format!("Trivy did not provide a fixed version for {pkg}; review the advisory before choosing an upgrade."),
                    },
                    detected_by: "Dependency Security Agent".to_string(),
                    verification: None,
                    evidence: vec![Evidence {
                        kind: "scanner".to_string(),
                        source: "trivy".to_string(),
                        detail: clamp(&format!("{id} in {pkg}@{installed} ({target})")),
                        at: now,
                    }],
                    created_at: now,
                });
            }

            // Secrets — reported without ever echoing the secret itself.
            for secret in result
                .get("Secrets")
                .and_then(|s| s.as_array())
                .into_iter()
                .flatten()
            {
                let rule = secret
                    .get("RuleID")
                    .and_then(|r| r.as_str())
                    .unwrap_or("secret");
                let title = secret
                    .get("Title")
                    .and_then(|t| t.as_str())
                    .unwrap_or("Potential secret");
                let line = secret
                    .get("StartLine")
                    .and_then(|l| l.as_u64())
                    .map(|n| n as u32);
                let severity = secret
                    .get("Severity")
                    .and_then(|s| s.as_str())
                    .and_then(Severity::from_label)
                    .unwrap_or(Severity::Unknown);
                findings.push(Finding {
                    id: String::new(),
                    code: format!("trivy-secret:{rule}:{target}"),
                    category: Category::Secret,
                    title: format!("{title} in {target}"),
                    description: "A value matching a secret pattern was found committed to the project. The value itself is never displayed.".to_string(),
                    severity,
                    severity_source: SeveritySource::External,
                    // A pattern match is not proof the value is live; the
                    // verification agent confirms before it scores.
                    confidence: 70,
                    status: FindingStatus::Likely,
                    triage: Default::default(),
                    file: Some(target.to_string()),
                    start_line: line,
                    end_line: None,
                    cwe_id: Some("CWE-798".to_string()),
                    owasp_category: Some("A07:2021".to_string()),
                    cve_ids: vec![],
                    known_exploited: false,
                    scanner_source: Some("trivy".to_string()),
                    affected_component: Some(target.to_string()),
                    fixed_version: None,
                    dependency_scope: None,
                    advisory_source: Some("Trivy".to_string()),
                    recommendation: "Rotate the exposed credential and move it to a secret store or an untracked environment file.".to_string(),
                    detected_by: "Secret & Configuration Agent".to_string(),
                    verification: None,
                    evidence: vec![Evidence {
                        kind: "scanner".to_string(),
                        source: "trivy".to_string(),
                        detail: clamp(&format!("Rule {rule} matched in {target}")),
                        at: now,
                    }],
                    created_at: now,
                });
            }

            // Infrastructure / config misconfigurations.
            for misc in result
                .get("Misconfigurations")
                .and_then(|m| m.as_array())
                .into_iter()
                .flatten()
            {
                let id = misc
                    .get("ID")
                    .and_then(|i| i.as_str())
                    .unwrap_or("misconfig");
                let status = misc.get("Status").and_then(|s| s.as_str()).unwrap_or("");
                if status.eq_ignore_ascii_case("PASS") {
                    continue;
                }
                let title = misc
                    .get("Title")
                    .and_then(|t| t.as_str())
                    .unwrap_or("Misconfiguration");
                let message = misc
                    .get("Message")
                    .and_then(|m| m.as_str())
                    .unwrap_or(title);
                let severity = misc
                    .get("Severity")
                    .and_then(|s| s.as_str())
                    .and_then(Severity::from_label)
                    .unwrap_or(Severity::Unknown);
                findings.push(Finding {
                    id: String::new(),
                    code: format!("trivy-misconfig:{id}:{target}"),
                    category: Category::Infrastructure,
                    title: format!("{title} ({target})"),
                    description: clamp(message),
                    severity,
                    severity_source: SeveritySource::External,
                    confidence: 80,
                    status: FindingStatus::Likely,
                    triage: Default::default(),
                    file: Some(target.to_string()),
                    start_line: misc
                        .get("CauseMetadata")
                        .and_then(|c| c.get("StartLine"))
                        .and_then(|l| l.as_u64())
                        .map(|n| n as u32),
                    end_line: None,
                    cwe_id: None,
                    owasp_category: Some("A05:2021".to_string()),
                    cve_ids: vec![],
                    known_exploited: false,
                    scanner_source: Some("trivy".to_string()),
                    affected_component: Some(target.to_string()),
                    fixed_version: None,
                    dependency_scope: None,
                    advisory_source: Some("Trivy".to_string()),
                    recommendation: misc
                        .get("Resolution")
                        .and_then(|r| r.as_str())
                        .unwrap_or("Apply the hardened configuration this check recommends.")
                        .to_string(),
                    detected_by: "Infrastructure Agent".to_string(),
                    verification: None,
                    evidence: vec![Evidence {
                        kind: "scanner".to_string(),
                        source: "trivy".to_string(),
                        detail: clamp(&format!("{id}: {message}")),
                        at: now,
                    }],
                    created_at: now,
                });
            }
        }
        findings
    }

    fn inspected_inputs(&self, stdout: &str) -> Vec<String> {
        let Ok(root) = serde_json::from_str::<serde_json::Value>(stdout) else {
            return Vec::new();
        };
        let mut inputs = root
            .get("Results")
            .and_then(|value| value.as_array())
            .into_iter()
            .flatten()
            .filter_map(|result| {
                result
                    .get("Target")
                    .and_then(|target| target.as_str())
                    .map(str::to_string)
            })
            .collect::<Vec<_>>();
        inputs.sort();
        inputs.dedup();
        inputs
    }
}

/// Raises the priority of any finding whose CVE appears in the CISA Known
/// Exploited Vulnerabilities set. We flag the external exploitation evidence;
/// when a source supplied a real severity, a lower one is raised to High for
/// prioritization. An *unknown* source severity remains unknown rather than
/// being silently relabelled.
pub fn apply_kev(findings: &mut [Finding], kev_cves: &std::collections::BTreeSet<String>) {
    for finding in findings.iter_mut() {
        if finding
            .cve_ids
            .iter()
            .any(|cve| kev_cves.contains(&cve.trim().to_ascii_uppercase()))
        {
            finding.known_exploited = true;
            if matches!(
                finding.severity,
                Severity::Medium | Severity::Low | Severity::Info
            ) {
                finding.severity = Severity::High;
            }
            if !finding.evidence.iter().any(|evidence| {
                evidence.source == "CISA KEV" && evidence.detail.contains("known exploited")
            }) {
                finding.evidence.push(Evidence {
                    kind: "dependency".to_string(),
                    source: "CISA KEV".to_string(),
                    detail: "CVE is listed in the known exploited vulnerabilities catalog; this adds prioritization context and does not prove application reachability.".to_string(),
                    at: finding.created_at,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osv_parses_a_vulnerability() {
        let json = r#"{
          "results": [{
            "source": {"path": "package-lock.json"},
            "packages": [{
              "package": {"name": "lodash", "version": "4.17.11", "ecosystem": "npm"},
              "vulnerabilities": [{
                "id": "GHSA-jf85-cpcp-j695",
                "aliases": ["CVE-2019-10744"],
                "summary": "Prototype Pollution in lodash",
                "details": "Versions of lodash prior to 4.17.12 are vulnerable to Prototype Pollution.",
                "database_specific": {"severity": "HIGH", "cwe_ids": ["CWE-1321"]},
                "affected": [{
                  "package": {"name": "lodash", "ecosystem": "npm"},
                  "ranges": [{"type":"ECOSYSTEM","events": [{"introduced": "0"}, {"fixed": "4.17.12"}]}]
                }]
              }]
            }]
          }]
        }"#;
        let findings = OsvScanner.parse(json, 100);
        assert_eq!(findings.len(), 1);
        let f = &findings[0];
        assert_eq!(f.category, Category::Dependency);
        assert_eq!(f.severity, Severity::High);
        assert_eq!(f.status, FindingStatus::HighConfidence);
        assert_eq!(f.cve_ids, vec!["CVE-2019-10744"]);
        assert_eq!(f.fixed_version.as_deref(), Some("4.17.12"));
        assert_eq!(f.scanner_source.as_deref(), Some("osv-scanner"));
        assert!(f.recommendation.contains("4.17.12"));
    }

    #[test]
    fn osv_malformed_json_yields_nothing() {
        assert!(OsvScanner.parse("{ not json", 1).is_empty());
        assert!(OsvScanner.parse("", 1).is_empty());
        assert!(OsvScanner.parse("{}", 1).is_empty());
    }

    #[test]
    fn osv_cvss_v3_vector_is_scored_from_the_vector_not_defaulted_to_medium() {
        let json = r#"{
          "results": [{"source":{"path":"package-lock.json"},"packages":[{
            "package":{"name":"actual-package","version":"2.4.0","ecosystem":"npm"},
            "vulnerabilities":[{
              "id":"OSV-CRITICAL",
              "summary":"critical vector",
              "severity":[{"type":"CVSS_V3","score":"CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"}],
              "affected":[{"package":{"name":"actual-package","ecosystem":"npm"},"ranges":[{"type":"ECOSYSTEM","events":[{"introduced":"0"},{"fixed":"2.4.1"}]}]}]
            }]
          }]}]
        }"#;
        let findings = OsvScanner.parse(json, 1);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].severity, Severity::Critical);
    }

    #[test]
    fn osv_uses_severity_for_the_reported_package() {
        let advisory = serde_json::json!({
            "affected": [
                {"package": {"name": "first", "ecosystem": "npm"},
                    "severity": [{"type": "CVSS_V3", "score": "9.8"}]},
                {"package": {"name": "second", "ecosystem": "npm"},
                    "severity": [{"type": "CVSS_V3", "score": "3.1"}]}
            ]
        });
        assert_eq!(
            osv_severity(&advisory, "first", "npm"),
            Some(Severity::Critical)
        );
        assert_eq!(
            osv_severity(&advisory, "second", "npm"),
            Some(Severity::Low)
        );
        assert_eq!(osv_severity(&advisory, "other", "npm"), None);
    }

    #[test]
    fn osv_fix_is_selected_only_from_the_matching_affected_package() {
        let json = r#"{
          "results": [{"source":{"path":"package-lock.json"},"packages":[{
            "package":{"name":"actual-package","version":"2.4.0","ecosystem":"npm"},
            "vulnerabilities":[{
              "id":"OSV-FIX",
              "summary":"package-specific fix",
              "database_specific":{"severity":"HIGH"},
              "affected":[
                {"package":{"name":"other-package","ecosystem":"npm"},"ranges":[{"type":"ECOSYSTEM","events":[{"introduced":"0"},{"fixed":"1.0.1"}]}]},
                {"package":{"name":"actual-package","ecosystem":"npm"},"ranges":[{"type":"ECOSYSTEM","events":[{"introduced":"2.0.0"},{"fixed":"2.4.1"}]}]}
              ]
            }]
          }]}]
        }"#;
        let findings = OsvScanner.parse(json, 1);
        assert_eq!(findings[0].fixed_version.as_deref(), Some("2.4.1"));
        assert!(findings[0].recommendation.contains("2.4.1"));
        assert!(!findings[0].recommendation.contains("1.0.1"));
    }

    #[test]
    fn osv_fix_must_match_the_installed_version_range() {
        let json = r#"{
          "results": [{"source":{"path":"package-lock.json"},"packages":[{
            "package":{"name":"actual-package","version":"2.4.0","ecosystem":"npm"},
            "vulnerabilities":[{
              "id":"OSV-RANGES", "summary":"multiple affected ranges",
              "affected":[{"package":{"name":"actual-package","ecosystem":"npm"},"ranges":[
                {"type":"ECOSYSTEM","events":[{"introduced":"1.0.0"},{"fixed":"1.0.1"}]},
                {"type":"ECOSYSTEM","events":[{"introduced":"2.0.0"},{"fixed":"2.4.1"}]}
              ]}]
            }]
          }]}]
        }"#;
        let findings = OsvScanner.parse(json, 1);
        assert_eq!(findings[0].fixed_version.as_deref(), Some("2.4.1"));
        assert!(!findings[0].recommendation.contains("1.0.1"));
    }

    #[test]
    fn osv_does_not_invent_a_fix_for_unmatched_or_unsupported_versions() {
        let advisory = serde_json::json!({
            "affected": [{"package": {"name": "actual-package", "ecosystem": "npm"},
                "ranges": [{"type": "ECOSYSTEM", "events": [
                    {"introduced": "1.0.0"}, {"fixed": "1.0.1"}
                ]}]}]
        });
        assert_eq!(
            osv_fixed_version(&advisory, "actual-package", "npm", "2.4.0"),
            None
        );
        assert_eq!(
            osv_fixed_version(&advisory, "actual-package", "npm", "1.0.0-beta"),
            None
        );
        assert_eq!(
            osv_fixed_version(&advisory, "actual-package", "PyPI", "1.0.0"),
            None
        );
    }

    #[test]
    fn osv_unknown_severity_stays_unknown_instead_of_guessing_medium() {
        let json = r#"{
          "results": [{"source":{"path":"package-lock.json"},"packages":[{
            "package":{"name":"x","version":"1.0.0","ecosystem":"npm"},
            "vulnerabilities":[{"id":"OSV-UNRATED","summary":"unrated","severity":[{"type":"CVSS_V4","score":"CVSS:4.0/AV:N"}]}]
          }]}]
        }"#;
        let findings = OsvScanner.parse(json, 1);
        assert_eq!(findings[0].severity, Severity::Unknown);
    }

    #[test]
    fn trivy_parses_vuln_secret_and_misconfig() {
        let json = r#"{
          "Results": [
            {
              "Target": "package-lock.json",
              "Vulnerabilities": [
                {"VulnerabilityID": "CVE-2021-1234", "PkgName": "axios", "InstalledVersion": "0.19.0",
                 "FixedVersion": "0.21.1", "Severity": "CRITICAL", "Title": "SSRF in axios",
                 "Description": "axios is vulnerable to SSRF", "CweIDs": ["CWE-918"]}
              ]
            },
            {
              "Target": ".env",
              "Secrets": [
                {"RuleID": "aws-access-key-id", "Title": "AWS Access Key", "Severity": "CRITICAL", "StartLine": 3}
              ]
            },
            {
              "Target": "Dockerfile",
              "Misconfigurations": [
                {"ID": "DS002", "Title": "Root user", "Severity": "HIGH", "Status": "FAIL",
                 "Message": "Specify a non-root USER", "Resolution": "Add a USER instruction"}
              ]
            }
          ]
        }"#;
        let findings = Trivy.parse(json, 200);
        assert_eq!(findings.len(), 3);

        let vuln = findings
            .iter()
            .find(|f| f.category == Category::Dependency)
            .unwrap();
        assert_eq!(vuln.severity, Severity::Critical);
        assert_eq!(vuln.cve_ids, vec!["CVE-2021-1234"]);
        assert_eq!(vuln.cwe_id.as_deref(), Some("CWE-918"));

        let secret = findings
            .iter()
            .find(|f| f.category == Category::Secret)
            .unwrap();
        assert_eq!(secret.status, FindingStatus::Likely); // not auto-confirmed
        assert!(!secret.description.contains("AKIA")); // never echoes the value
        assert_eq!(secret.cwe_id.as_deref(), Some("CWE-798"));

        let misc = findings
            .iter()
            .find(|f| f.category == Category::Infrastructure)
            .unwrap();
        assert_eq!(misc.severity, Severity::High);
    }

    #[test]
    fn trivy_skips_passing_misconfigurations() {
        let json = r#"{"Results":[{"Target":"Dockerfile","Misconfigurations":[
          {"ID":"DS001","Title":"ok","Severity":"LOW","Status":"PASS","Message":"fine"}]}]}"#;
        assert!(Trivy.parse(json, 1).is_empty());
    }

    #[test]
    fn kev_raises_priority() {
        let mut findings = OsvScanner.parse(
            r#"{"results":[{"source":{"path":"p"},"packages":[{"package":{"name":"x","version":"1","ecosystem":"npm"},
              "vulnerabilities":[{"id":"G1","aliases":["CVE-2020-1"],"summary":"s","database_specific":{"severity":"LOW"}}]}]}]}"#,
            1,
        );
        assert_eq!(findings[0].severity, Severity::Low);
        let mut kev = std::collections::BTreeSet::new();
        kev.insert("CVE-2020-1".to_string());
        apply_kev(&mut findings, &kev);
        assert!(findings[0].known_exploited);
        assert_eq!(findings[0].severity, Severity::High);
    }

    #[test]
    fn kev_parser_rejects_empty_or_malformed_catalogs() {
        assert!(parse_kev("{}").is_err());
        assert!(parse_kev(r#"{"vulnerabilities":[]}"#).is_err());
        let snapshot =
            parse_kev(r#"{"vulnerabilities":[{"cveID":"cve-2024-0001"},{"cveID":"not-a-cve"}]}"#)
                .expect("valid KEV snapshot");
        assert!(snapshot.cves.contains("CVE-2024-0001"));
        assert_eq!(snapshot.cves.len(), 1);
    }

    #[test]
    fn kev_never_downgrades_a_critical_finding() {
        let mut findings = OsvScanner.parse(
            r#"{"results":[{"source":{"path":"p"},"packages":[{"package":{"name":"x","version":"1","ecosystem":"npm"},
              "vulnerabilities":[{"id":"G2","aliases":["CVE-2020-2"],"summary":"s","database_specific":{"severity":"CRITICAL"}}]}]}]}"#,
            1,
        );
        apply_kev(
            &mut findings,
            &std::collections::BTreeSet::from(["CVE-2020-2".to_string()]),
        );
        assert_eq!(findings[0].severity, Severity::Critical);
        assert!(findings[0].known_exploited);
    }

    #[test]
    fn adapters_have_stable_names() {
        let names: Vec<&str> = adapters().iter().map(|a| a.name()).collect();
        assert!(names.contains(&"osv-scanner"));
        assert!(names.contains(&"trivy"));
    }
}
