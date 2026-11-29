//! The specialized ProofCheck agents: what each is told, and how its answer is
//! read back. Prompts are scoped — an agent receives only the context its role
//! needs, never the whole repository — and every security agent carries the
//! same non-negotiable instruction. The parser turns an agent's JSON answer
//! into [`Finding`]s, structuring what it reported and inventing nothing: a
//! finding with no evidence is dropped, and line numbers are used only when the
//! agent supplied them.

use super::hypothesis::ProposedHypothesis;
use super::plan::StageKind;
use super::scan::{
    Category, Evidence, Finding, FindingStatus, Severity, SeveritySource, MAX_EVIDENCE_CHARS,
    MAX_EVIDENCE_PER_FINDING,
};

/// The instruction every ProofCheck security agent receives, verbatim. It is
/// what keeps the swarm defensive and evidence-bound.
pub const SECURITY_AGENT_RULE: &str = "\
You are performing defensive security analysis on the project selected by its owner. \
Your task is to identify weaknesses and provide evidence and remediation guidance. \
Do not perform destructive actions. Do not attack unrelated or external systems. \
Do not claim a vulnerability exists without evidence. Prefer deterministic tool output \
and direct source evidence over speculation. If evidence is insufficient, classify the \
finding as unconfirmed. Never fabricate CVE, CWE, CVSS, package, version, file, route, \
or line-number information.";

/// The strict output contract every agent must follow. The parser rejects
/// anything that does not fit, so a prose answer scores nothing.
pub const OUTPUT_CONTRACT: &str = "\
Respond with a single JSON object and nothing else, of the form: \
{\"findings\":[{\"code\":\"stable-kebab-id\",\"category\":\"one of the listed categories\",\
\"title\":\"short\",\"description\":\"what is wrong and why it matters\",\
\"severity\":\"critical|high|medium|low|info\",\"confidence\":0-100,\
\"file\":\"path/relative/to/project or null\",\"startLine\":number-or-null,\
\"cweId\":\"CWE-NNN or null\",\"owaspCategory\":\"A0N:2021 or null\",\
\"recommendation\":\"how to fix it\",\
\"evidence\":[{\"kind\":\"source|config|dataflow|runtime\",\"source\":\"file or command\",\"detail\":\"the exact excerpt or observation\"}]}]}. \
Every finding MUST include at least one evidence item quoting the real source. \
If you find nothing you can support with evidence, return {\"findings\":[]}.";

/// The role behind each agent stage, its human label, and its finding default
/// category. Not every stage runs an agent — the deterministic ones are handled
/// by the orchestrator without this. The fixed security checklist stages
/// (Secret, StaticSecurity, Auth, AiSecurity, RedTeam) no longer exist as
/// stages; the autonomous investigation engine drives those surfaces with
/// hypothesis-driven investigation agents instead.
pub fn role_for(kind: StageKind) -> Option<AgentRole> {
    let role = match kind {
        StageKind::Discovery => AgentRole {
            label: "Coordinator Agent",
            default_category: Category::Configuration,
            is_security: false,
        },
        StageKind::Runtime => AgentRole {
            label: "Runtime Agent",
            default_category: Category::Runtime,
            is_security: false,
        },
        StageKind::FrontendQa => AgentRole {
            label: "Frontend QA Agent",
            default_category: Category::Frontend,
            is_security: false,
        },
        StageKind::Backend => AgentRole {
            label: "Backend Agent",
            default_category: Category::Backend,
            is_security: false,
        },
        _ => return None,
    };
    Some(role)
}

#[derive(Debug, Clone, Copy)]
pub struct AgentRole {
    pub label: &'static str,
    pub default_category: Category,
    pub is_security: bool,
}

/// Builds the scoped prompt for one agent stage. `context` is the short,
/// role-relevant slice the orchestrator assembled (file list, dependency list,
/// runtime log tail) — never the whole repository.
pub fn build_prompt(
    kind: StageKind,
    role: &AgentRole,
    project_summary: &str,
    context: &str,
) -> String {
    let mut prompt = String::new();
    if role.is_security {
        prompt.push_str(SECURITY_AGENT_RULE);
        prompt.push_str("\n\n");
    }
    prompt.push_str(&format!(
        "You are the {} in an automated launch-readiness review.\n",
        role.label
    ));
    prompt.push_str(&format!("Project: {project_summary}\n\n"));
    prompt.push_str(role_task(kind));
    prompt.push_str("\n\nScope for this task (inspect these, read files as needed with your read-only tools):\n");
    prompt.push_str(context);
    prompt.push_str("\n\nYou have read-only tools (read, list, search). Do not modify any file. ");
    prompt.push_str(OUTPUT_CONTRACT);
    prompt
}

/// The verification prompt: a second agent is asked to refute a specific
/// finding. Default-to-skeptical is deliberate.
pub fn build_verification_prompt(finding: &Finding, project_summary: &str) -> String {
    let evidence = finding
        .evidence
        .iter()
        .map(|e| format!("- [{}] {}: {}", e.kind, e.source, e.detail))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{rule}\n\nYou are the Verification Agent. Project: {summary}\n\n\
A prior agent reported this finding. Independently review it against the real source using your read-only tools, and try to REFUTE it. \
Only confirm if the evidence genuinely supports it.\n\n\
Finding: {title}\nCategory: {category:?}\nSeverity claimed: {severity:?}\n\
File: {file}\nRecommendation: {rec}\nEvidence:\n{evidence}\n\n\
Respond with a single JSON object: {{\"decision\":\"confirmed|likely|unconfirmed|falsePositive\",\"confidence\":0-100,\"rationale\":\"one sentence citing what you checked\"}}. \
Default to unconfirmed or falsePositive when the evidence does not clearly hold.",
        rule = SECURITY_AGENT_RULE,
        summary = project_summary,
        title = finding.title,
        category = finding.category,
        severity = finding.severity,
        file = finding.file.clone().unwrap_or_else(|| "n/a".to_string()),
        rec = finding.recommendation,
        evidence = evidence,
    )
}

fn role_task(kind: StageKind) -> &'static str {
    match kind {
        StageKind::Discovery => "Confirm the project's structure and entry points, and flag missing required files or obviously broken configuration.",
        StageKind::Runtime => "Review how the application starts and its error handling. Report startup failures, crashes, unhandled errors and failed network calls you can evidence from logs or code.",
        StageKind::FrontendQa => "Review the frontend routes, components and client-side error handling for broken navigation, unhandled states, failed forms and missing assets. Prioritise the major user flows.",
        StageKind::Backend => "Review server startup, API routes, database access, input validation, error handling and production configuration for failures and weaknesses.",
        _ => "Review this area and report evidence-backed findings.",
    }
}

/// The freestyle brief. Deliberately NOT a checklist: the baseline below is only
/// the floor — the agent is told to keep going after every attack surface it
/// can map, chain weaknesses the way a real adversary would, and report
/// anything the baseline never named. Every claim still needs file-level
/// evidence, and the engagement is strictly read-only within this directory.
///
/// Kept for reference: the autonomous investigation loop now carries this
/// adversarial mandate into every hypothesis-driven investigation agent.
#[allow(dead_code)]
const RED_TEAM_TASK: &str = "You are the Red Team Agent: think and operate like a real adversary \
trying to break into this application, with one hard constraint — this engagement is strictly \
read-only: read, list and search only; never create, modify or delete any file; never run \
destructive or state-changing commands; never touch systems outside this directory; never output \
a full secret value (mask it, e.g. 'sk_live_****'); and never claim a vulnerability you cannot \
point to in the source.\n\n\
First, map the whole attack surface like an attacker would: every entry point (HTTP routes, forms, \
API endpoints, CLI commands, webhooks, scheduled jobs, message consumers, file uploads, deep links), \
every trust boundary (client vs server, service vs service, app vs database, user content vs \
templates), every credential and key the app holds, every third-party call it makes, everything an \
attacker could reach without authentication, and anything recoverable from git history, build output, \
committed configuration or the client bundle.\n\n\
Then hunt for every exploitable weakness you can find — do not stop at any list. The owner's \
baseline controls below are the FLOOR, not the ceiling. Start by establishing for each one whether \
it is done, partially done, or missing (a control that exists in name only — enforced only in the \
UI, commented out, or bypassable — counts as missing and is itself a finding). Then go beyond it and \
follow every lead the code gives you:\n\
- Baseline controls to verify: API keys and secrets hidden from client code and git history; no \
secrets in version control (including recoverable from history); no public write or overly broad \
database keys; row-level security / ownership enforcement on every table; encryption of sensitive \
data at rest and in transit; authentication enforced server-side on every sensitive route; record \
access blocked across users (IDOR); mass-assignment and field tampering blocked; session cookies \
secure, HttpOnly, SameSite and properly invalidated; passwords hashed with a strong adaptive \
algorithm (never plaintext/MD5/SHA1); rate limiting on login and credential endpoints; bot and \
abuse protection on public endpoints; parameterized queries everywhere (no string-built SQL); \
all input validated and typed; all user content escaped at render time (XSS); file uploads \
restricted by type, size and storage location; API responses trimmed to the fields the client \
needs (no over-exposure of internal data); security headers set (CSP, XSS protection, \
HSTS/strict transport, frame and content-type options); HTTPS forced with no plaintext fallback; \
dependencies scanned for known vulnerabilities.\n\
- Beyond the baseline, pursue at minimum: broken access control chains, authentication bypasses, \
session fixation and weaknesses, business-logic abuse (negative amounts, race conditions, replayed \
requests, parameter manipulation), SSRF and internal network access, unsafe deserialization, \
path traversal and local file inclusion, command and code injection of every kind, template \
injection, open redirects, CORS and CSRF misconfigurations, verbose errors and stack traces \
leaking internals, debug endpoints and admin routes left reachable, default credentials, weak \
randomness or token generation, timing side channels, insecure direct object references, \
information disclosure in responses/errors/git/metadata files, unsafe use of crypto, dangerous \
patterns in any framework the project uses, weaknesses specific to its runtime (mobile, desktop, \
serverless, containers, AI tooling), supply-chain risks, and any weakness this codebase has that \
no list could have anticipated. If you find one weakness, look for the class of it everywhere \
else in the project before moving on.\n\
Work systematically, be creative, and report EVERY evidence-backed weakness you find — the goal \
is that a real attacker finds nothing you did not already surface. For each finding, cite the \
exact file and line, show the vulnerable code path in the evidence, and give a concrete fix.";

/* --- parsing agent answers --- */

fn map_category(text: &str, default: Category) -> Category {
    match text
        .trim()
        .to_ascii_lowercase()
        .replace([' ', '_', '-'], "")
        .as_str()
    {
        "build" => Category::Build,
        "tests" | "test" => Category::Tests,
        "runtime" => Category::Runtime,
        "frontend" => Category::Frontend,
        "backend" => Category::Backend,
        "api" => Category::Api,
        "database" | "db" => Category::Database,
        "configuration" | "config" => Category::Configuration,
        "dependency" | "dependencies" => Category::Dependency,
        "deployment" => Category::Deployment,
        "secret" | "secrets" => Category::Secret,
        "authentication" | "auth" => Category::Authentication,
        "authorization" | "authz" => Category::Authorization,
        "staticsecurity" | "static" => Category::StaticSecurity,
        "infrastructure" | "infra" => Category::Infrastructure,
        "supplychain" => Category::SupplyChain,
        "aisecurity" | "ai" | "llm" => Category::AiSecurity,
        _ => default,
    }
}

fn clamp(text: &str) -> String {
    let mut out: String = text.chars().take(MAX_EVIDENCE_CHARS).collect();
    if text.chars().count() > MAX_EVIDENCE_CHARS {
        out.push('…');
    }
    out
}

/// Turns an agent's JSON answer into findings. Tolerant of surrounding prose
/// (extracts the first JSON object), strict about evidence: a finding with no
/// evidence item is dropped. Findings arrive `Detected`; the orchestrator's
/// verification pass promotes the serious ones. Redaction is applied so a
/// leaked secret in the agent's own text never reaches a record.
#[allow(dead_code)]
pub fn parse_findings(raw: &str, role: &AgentRole, now: u64) -> Vec<Finding> {
    parse_findings_checked(raw, role, now).unwrap_or_default()
}

/// Strict stage-agent parser used by the orchestrator to distinguish a valid
/// empty result from malformed output. The legacy `parse_findings` wrapper
/// keeps its tolerant return type for callers that only need findings.
pub fn parse_findings_checked(raw: &str, role: &AgentRole, now: u64) -> Option<Vec<Finding>> {
    let value = extract_json(raw)?;
    let object = value.as_object()?;
    let items = object.get("findings")?.as_array()?;
    Some(parse_finding_items(items, role, now))
}

/// Parses a `findings` array (the shared item parser behind both the stage
/// agents and the investigation agents). Strict about evidence: a finding with
/// no evidence item is dropped. Findings arrive `Detected`.
fn parse_finding_items(items: &[serde_json::Value], role: &AgentRole, now: u64) -> Vec<Finding> {
    let mut findings = Vec::new();
    for item in items {
        let title = item
            .get("title")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() {
            continue;
        }
        let evidence: Vec<Evidence> = item
            .get("evidence")
            .and_then(|e| e.as_array())
            .map(|arr| {
                arr.iter()
                    .take(MAX_EVIDENCE_PER_FINDING)
                    .filter_map(|ev| {
                        let detail = ev.get("detail").and_then(|d| d.as_str())?.trim();
                        if detail.is_empty() {
                            return None;
                        }
                        Some(Evidence {
                            kind: ev
                                .get("kind")
                                .and_then(|k| k.as_str())
                                .unwrap_or("source")
                                .to_string(),
                            source: ev
                                .get("source")
                                .and_then(|s| s.as_str())
                                .unwrap_or("")
                                .to_string(),
                            detail: crate::credentials::redact(&clamp(detail)),
                            at: now,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        // The evidence rule: no evidence, no finding.
        if evidence.is_empty() {
            continue;
        }

        let severity = item
            .get("severity")
            .and_then(|s| s.as_str())
            .and_then(Severity::from_label)
            .unwrap_or(Severity::Unknown);
        let confidence = item
            .get("confidence")
            .and_then(|c| c.as_u64())
            .map(|n| n.min(100) as u8)
            .unwrap_or(0);
        let category = item
            .get("category")
            .and_then(|c| c.as_str())
            .map(|c| map_category(c, role.default_category))
            .unwrap_or(role.default_category);
        let code = item
            .get("code")
            .and_then(|c| c.as_str())
            .filter(|c| !c.trim().is_empty())
            .map(|c| c.trim().to_string())
            .unwrap_or_else(|| format!("agent:{}", slug(&title)));

        findings.push(Finding {
            id: String::new(),
            code,
            category,
            title: crate::credentials::redact(&title),
            description: crate::credentials::redact(
                item.get("description")
                    .and_then(|d| d.as_str())
                    .unwrap_or("")
                    .trim(),
            ),
            severity,
            severity_source: SeveritySource::Estimated,
            confidence,
            status: FindingStatus::Detected,
            triage: Default::default(),
            file: item
                .get("file")
                .and_then(|f| f.as_str())
                .filter(|s| !s.is_empty())
                .map(String::from),
            start_line: item
                .get("startLine")
                .and_then(|l| l.as_u64())
                .map(|n| n as u32),
            end_line: item
                .get("endLine")
                .and_then(|l| l.as_u64())
                .map(|n| n as u32),
            cwe_id: normalize_cwe(item.get("cweId").and_then(|c| c.as_str())),
            owasp_category: item
                .get("owaspCategory")
                .and_then(|c| c.as_str())
                .filter(|s| !s.is_empty())
                .map(String::from),
            cve_ids: vec![],
            known_exploited: false,
            scanner_source: None,
            affected_component: None,
            fixed_version: None,
            dependency_scope: None,
            advisory_source: None,
            recommendation: crate::credentials::redact(
                item.get("recommendation")
                    .and_then(|r| r.as_str())
                    .unwrap_or("")
                    .trim(),
            ),
            detected_by: role.label.to_string(),
            verification: None,
            evidence,
            created_at: now,
        });
    }
    findings
}

/// The verification agent's decision.
#[derive(Debug, Clone, PartialEq)]
pub struct VerificationDecision {
    pub status: FindingStatus,
    pub confidence: u8,
    pub rationale: String,
}

pub fn parse_verification(raw: &str) -> Option<VerificationDecision> {
    let value = extract_json(raw)?;
    let decision = value.get("decision").and_then(|d| d.as_str())?;
    let status = match decision
        .trim()
        .to_ascii_lowercase()
        .replace([' ', '_', '-'], "")
        .as_str()
    {
        "confirmed" => FindingStatus::Confirmed,
        "likely" => FindingStatus::Likely,
        "unconfirmed" => FindingStatus::Unconfirmed,
        "falsepositive" => FindingStatus::FalsePositive,
        _ => return None,
    };
    Some(VerificationDecision {
        status,
        confidence: value
            .get("confidence")
            .and_then(|c| c.as_u64())
            .map(|n| n.min(100) as u8)
            .unwrap_or(60),
        rationale: crate::credentials::redact(
            value
                .get("rationale")
                .and_then(|r| r.as_str())
                .unwrap_or("")
                .trim(),
        ),
    })
}

fn normalize_cwe(raw: Option<&str>) -> Option<String> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    let upper = text.to_ascii_uppercase();
    if upper.starts_with("CWE-") {
        Some(upper)
    } else if let Ok(n) = text.parse::<u32>() {
        Some(format!("CWE-{n}"))
    } else {
        None
    }
}

fn slug(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .take(6)
        .collect::<Vec<_>>()
        .join("-")
}

/* --- the autonomous investigation contracts --- */

/// The conclusion an investigation agent reaches about a hypothesis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvestigationConclusion {
    /// The evidence supports the hypothesis.
    Confirmed,
    /// The evidence refutes it.
    Rejected,
    /// Neither — the investigation could not settle it.
    Unresolved,
}

/// What an investigation agent reports back: observations, findings, new
/// hypotheses, and a conclusion. Everything is evidence-bound; a finding with
/// no evidence is dropped, exactly like the stage agents.
#[derive(Debug, Clone)]
pub struct InvestigationResult {
    pub observations: Vec<InvestigationObservation>,
    pub findings: Vec<Finding>,
    pub new_hypotheses: Vec<ProposedHypothesis>,
    pub conclusion: Option<InvestigationConclusion>,
    pub rationale: String,
}

/// One observation from an investigation agent, tied to a surface.
#[derive(Debug, Clone)]
pub struct InvestigationObservation {
    pub summary: String,
    pub surface_id: Option<String>,
    pub source: String,
}

/// The prompt an investigation agent receives: the hypothesis, the surface
/// context, and the evidence the loop already gathered with its own tools.
/// It is told to confirm or refute, never to fabricate.
pub fn build_investigation_prompt(
    hypothesis: &super::hypothesis::Hypothesis,
    surface_label: &str,
    context: &str,
) -> String {
    format!(
        "{rule}\n\n\
You are the Investigator in an autonomous adversarial security investigation of the project \
selected by its owner. You are investigating ONE hypothesis about ONE attack surface, and you \
must try to CONFIRM or REFUTE it with real evidence. Do not perform destructive actions. Do not \
attack unrelated or external systems. Never fabricate CVE, CWE, file, route, or line-number \
information. Never output a full secret value; mask it.\n\n\
Surface under investigation: {surface_label}\n\
Hypothesis: {statement}\n\n\
Evidence and context already gathered (read-only):\n{context}\n\n\
Use your read-only tools to trace the relevant code paths and gather evidence. Where a safe \
authorized local target exists, you may probe it, but never touch anything outside the project \
or the authorized target.\n\n\
Respond with a single JSON object and nothing else:\n\
{{\"observations\":[{{\"summary\":\"one sentence\",\"surfaceId\":\"surface id or null\",\"source\":\"file or command\"}}],\n\"findings\":[{{\"code\":\"stable-kebab-id\",\"category\":\"one of the listed categories\",\"title\":\"short\",\"description\":\"what is wrong and why\",\"severity\":\"critical|high|medium|low|info\",\"confidence\":0-100,\"file\":\"path/relative/to/project or null\",\"startLine\":number-or-null,\"cweId\":\"CWE-NNN or null\",\"owaspCategory\":\"A0N:2021 or null\",\"recommendation\":\"how to fix it\",\"evidence\":[{{\"kind\":\"source|config|dataflow|runtime\",\"source\":\"file or command\",\"detail\":\"the exact excerpt or observation\"}}]}}],\n\"newHypotheses\":[{{\"statement\":\"falsifiable claim\",\"surfaceId\":\"known surface id or empty\",\"surfaceKind\":\"optional known surface kind for a newly discovered branch\",\"confidence\":0-100,\"severity\":\"critical|high|medium|low\"}}],\n\"conclusion\":\"confirmed|rejected|unresolved\",\n\"rationale\":\"one sentence citing what you checked\"}}\n\n\
The top-level object MUST contain observations, findings, newHypotheses arrays and a conclusion. Every finding MUST include at least one evidence item quoting the real source. If you find nothing you can support with evidence, return {{\"conclusion\":\"rejected\",\"observations\":[],\"findings\":[],\"newHypotheses\":[],\"rationale\":\"...\"}}.",
        rule = SECURITY_AGENT_RULE,
        surface_label = surface_label,
        statement = hypothesis.statement,
        context = context,
    )
}

/// Parses an investigation agent's answer into the structured result. Tolerant
/// of surrounding prose; strict about evidence. A malformed answer yields
/// `None` so the loop records the investigation as failed rather than trusting
/// arbitrary text.
pub fn parse_investigation(raw: &str, now: u64) -> Option<InvestigationResult> {
    let value = extract_json(raw)?;
    let object = value.as_object()?;
    let has_array = |names: &[&str]| {
        names.iter().any(|name| {
            object
                .get(*name)
                .and_then(|value| value.as_array())
                .is_some()
        })
    };
    let conclusion = object
        .get("conclusion")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_ascii_lowercase());
    if !has_array(&["observations"])
        || !has_array(&["findings"])
        || !has_array(&["newHypotheses", "new_hypotheses"])
        || !matches!(
            conclusion.as_deref(),
            Some("confirmed" | "rejected" | "refuted" | "unresolved" | "inconclusive")
        )
    {
        return None;
    }
    let role = AgentRole {
        label: "Investigator",
        default_category: Category::StaticSecurity,
        is_security: true,
    };
    let findings = value
        .get("findings")
        .and_then(|f| f.as_array())
        .map(|arr| parse_finding_items(arr, &role, now))
        .unwrap_or_default();
    let observations = value
        .get("observations")
        .and_then(|o| o.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let summary = item.get("summary")?.as_str()?.trim();
                    if summary.is_empty() {
                        return None;
                    }
                    Some(InvestigationObservation {
                        summary: crate::credentials::redact(&clamp(summary)),
                        surface_id: item
                            .get("surfaceId")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(String::from),
                        source: item
                            .get("source")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let new_hypotheses = value
        .get("newHypotheses")
        .or_else(|| value.get("new_hypotheses"))
        .and_then(|h| h.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let statement = item.get("statement")?.as_str()?.trim();
                    if statement.is_empty() {
                        return None;
                    }
                    Some(ProposedHypothesis {
                        statement: crate::credentials::redact(&clamp(statement)),
                        surface_id: item
                            .get("surfaceId")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                        surface_kind: item
                            .get("surfaceKind")
                            .and_then(|v| v.as_str())
                            .and_then(super::surface::SurfaceKind::from_label),
                        confidence: item
                            .get("confidence")
                            .and_then(|c| c.as_u64())
                            .map(|n| n.min(100) as u8)
                            .unwrap_or(50),
                        severity: item
                            .get("severity")
                            .and_then(|v| v.as_str())
                            .unwrap_or("medium")
                            .to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let conclusion = value
        .get("conclusion")
        .and_then(|c| c.as_str())
        .and_then(|c| match c.trim().to_ascii_lowercase().as_str() {
            "confirmed" => Some(InvestigationConclusion::Confirmed),
            "rejected" | "refuted" => Some(InvestigationConclusion::Rejected),
            "unresolved" | "inconclusive" => Some(InvestigationConclusion::Unresolved),
            _ => None,
        });
    let rationale = crate::credentials::redact(
        value
            .get("rationale")
            .and_then(|r| r.as_str())
            .unwrap_or("")
            .trim(),
    );
    Some(InvestigationResult {
        observations,
        findings,
        new_hypotheses,
        conclusion,
        rationale,
    })
}

/// Extracts the first balanced JSON object from a possibly-noisy answer.
fn extract_json(raw: &str) -> Option<serde_json::Value> {
    let start = raw.find('{')?;
    // Find the matching close by depth, ignoring braces inside strings.
    let bytes = raw.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, &byte) in bytes.iter().enumerate().skip(start) {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return serde_json::from_str(&raw[start..=offset]).ok();
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role() -> AgentRole {
        AgentRole {
            label: "Static Security Agent",
            default_category: Category::StaticSecurity,
            is_security: true,
        }
    }

    #[test]
    fn parses_a_well_formed_finding() {
        let raw = r#"Here is my analysis:
        {"findings":[{"code":"sqli-users","category":"backend","title":"SQL injection in user lookup",
          "description":"User id is concatenated into a query.","severity":"high","confidence":85,
          "file":"src/db.ts","startLine":42,"cweId":"89","owaspCategory":"A03:2021",
          "recommendation":"Use a parameterized query.",
          "evidence":[{"kind":"dataflow","source":"src/db.ts:42","detail":"query('SELECT * FROM users WHERE id='+req.params.id)"}]}]}"#;
        let findings = parse_findings(raw, &role(), 10);
        assert_eq!(findings.len(), 1);
        let f = &findings[0];
        assert_eq!(f.category, Category::Backend);
        assert_eq!(f.severity, Severity::High);
        assert_eq!(f.confidence, 85);
        assert_eq!(f.cwe_id.as_deref(), Some("CWE-89"));
        assert_eq!(f.start_line, Some(42));
        assert_eq!(f.status, FindingStatus::Detected);
        assert_eq!(f.detected_by, "Static Security Agent");
    }

    #[test]
    fn drops_findings_without_evidence() {
        let raw = r#"{"findings":[{"title":"Vague worry","severity":"critical","evidence":[]}]}"#;
        assert!(parse_findings(raw, &role(), 1).is_empty());
    }

    #[test]
    fn drops_findings_without_title() {
        let raw = r#"{"findings":[{"severity":"high","evidence":[{"detail":"x"}]}]}"#;
        assert!(parse_findings(raw, &role(), 1).is_empty());
    }

    #[test]
    fn prose_only_answer_yields_nothing() {
        assert!(parse_findings("The application looks fine to me.", &role(), 1).is_empty());
    }

    #[test]
    fn empty_findings_array_is_respected() {
        assert!(parse_findings(r#"{"findings":[]}"#, &role(), 1).is_empty());
    }

    #[test]
    fn extracts_json_with_braces_in_strings() {
        let raw = r#"prefix {"findings":[{"title":"t","evidence":[{"detail":"code with } brace"}]}]} suffix"#;
        let findings = parse_findings(raw, &role(), 1);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].evidence[0].detail.contains('}'));
    }

    #[test]
    fn verification_parses_a_refutation() {
        let raw = r#"{"decision":"falsePositive","confidence":90,"rationale":"The input is validated upstream."}"#;
        let decision = parse_verification(raw).unwrap();
        assert_eq!(decision.status, FindingStatus::FalsePositive);
        assert_eq!(decision.confidence, 90);
    }

    #[test]
    fn verification_parses_a_confirmation() {
        let raw = r#"{"decision":"confirmed","confidence":80,"rationale":"Reached the sink."}"#;
        assert_eq!(
            parse_verification(raw).unwrap().status,
            FindingStatus::Confirmed
        );
    }

    #[test]
    fn security_prompt_carries_the_rule_and_contract() {
        let r = role();
        let prompt = build_prompt(StageKind::Backend, &r, "React web app", "src/db.ts");
        assert!(prompt.contains("defensive security analysis"));
        assert!(prompt.contains("Never fabricate"));
        assert!(prompt.contains("\"findings\""));
    }

    #[test]
    fn non_security_prompt_omits_the_rule_but_keeps_contract() {
        let r = AgentRole {
            label: "Runtime Agent",
            default_category: Category::Runtime,
            is_security: false,
        };
        let prompt = build_prompt(StageKind::Runtime, &r, "app", "logs");
        assert!(!prompt.contains("defensive security analysis"));
        assert!(prompt.contains("\"findings\""));
    }

    /* --- autonomous investigation contracts --- */

    fn hypothesis() -> super::super::hypothesis::Hypothesis {
        super::super::hypothesis::Hypothesis {
            id: "H-001".into(),
            statement: "The upload path may not validate file type.".into(),
            surface_id: "surface-003".into(),
            from_observations: vec!["obs-001".into()],
            priority: 80,
            potential_severity: Severity::High,
            status: super::super::hypothesis::HypothesisStatus::Proposed,
            resolution: None,
            created_at: 1,
        }
    }

    #[test]
    fn investigation_prompt_carries_hypothesis_and_contract() {
        let prompt = build_investigation_prompt(&hypothesis(), "Uploads", "src/upload.ts");
        assert!(prompt.contains("upload path"));
        assert!(prompt.contains("\"conclusion\""));
        assert!(prompt.contains("defensive security analysis"));
    }

    #[test]
    fn parses_a_confirmed_investigation_with_findings_and_new_hypotheses() {
        let raw = r#"{"observations":[{"summary":"Upload stores to /tmp","surfaceId":"surface-003","source":"src/upload.ts"}],
          "findings":[{"code":"upload-unsafe-store","category":"backend","title":"Unsafe upload storage",
            "description":"Files are stored to /tmp and served directly.","severity":"high","confidence":80,
            "file":"src/upload.ts","startLine":12,"recommendation":"Validate type and store outside web root.",
            "evidence":[{"kind":"source","source":"src/upload.ts:12","detail":"multer({ dest: '/tmp' })"}]}],
          "newHypotheses":[{"statement":"Served uploads may allow path traversal","surfaceId":"surface-004","confidence":70,"severity":"high"}],
          "conclusion":"confirmed","rationale":"Storage path is attacker-influenced and served."}"#;
        let result = parse_investigation(raw, 10).expect("parses");
        assert_eq!(result.conclusion, Some(InvestigationConclusion::Confirmed));
        assert_eq!(result.observations.len(), 1);
        assert_eq!(result.findings.len(), 1);
        assert_eq!(result.findings[0].status, FindingStatus::Detected);
        assert_eq!(result.new_hypotheses.len(), 1);
        assert_eq!(result.new_hypotheses[0].confidence, 70);
    }

    #[test]
    fn parses_a_rejection_with_no_findings() {
        let raw = r#"{"conclusion":"rejected","observations":[],"findings":[],"newHypotheses":[],"rationale":"Input is validated upstream."}"#;
        let result = parse_investigation(raw, 1).expect("parses");
        assert_eq!(result.conclusion, Some(InvestigationConclusion::Rejected));
        assert!(result.findings.is_empty());
    }

    #[test]
    fn parses_title_case_conclusions_and_snake_case_hypotheses() {
        let raw = r#"{"conclusion":"Confirmed","observations":[],"findings":[],"new_hypotheses":[],"rationale":"The route was checked."}"#;
        let result = parse_investigation(raw, 1).expect("valid response variants");
        assert_eq!(result.conclusion, Some(InvestigationConclusion::Confirmed));
        assert!(result.new_hypotheses.is_empty());
    }

    #[test]
    fn parses_unresolved_conclusion() {
        let raw = r#"{"conclusion":"unresolved","observations":[],"findings":[],"newHypotheses":[],"rationale":"No runtime target to confirm."}"#;
        let result = parse_investigation(raw, 1).expect("parses");
        assert_eq!(result.conclusion, Some(InvestigationConclusion::Unresolved));
    }

    #[test]
    fn malformed_investigation_yields_none() {
        assert!(parse_investigation("The code looks fine.", 1).is_none());
        assert!(parse_investigation("", 1).is_none());
        assert!(parse_investigation("not json at all", 1).is_none());
        assert!(parse_investigation("{}", 1).is_none());
        assert!(
            parse_investigation(r#"{"findings":[],"observations":[],"newHypotheses":[]}"#, 1)
                .is_none()
        );
    }

    #[test]
    fn stage_parser_distinguishes_malformed_from_a_valid_empty_result() {
        let role = role();
        assert!(parse_findings_checked(r#"{"findings":[]}"#, &role, 1).is_some());
        assert!(parse_findings_checked("not json", &role, 1).is_none());
    }

    #[test]
    fn new_surface_kind_is_allowlisted_and_parsed() {
        let result = parse_investigation(
            r#"{"observations":[],"findings":[],"newHypotheses":[{"statement":"A queue consumer may trust message fields","surfaceId":"","surfaceKind":"queues","confidence":70,"severity":"high"}],"conclusion":"rejected","rationale":"The request path is protected."}"#,
            1,
        )
        .expect("valid contract");
        assert_eq!(
            result.new_hypotheses[0].surface_kind,
            Some(super::super::surface::SurfaceKind::Queues)
        );
    }

    #[test]
    fn investigation_drops_findings_without_evidence() {
        let raw = r#"{"conclusion":"confirmed","findings":[{"title":"Vague","severity":"critical","evidence":[]}],"observations":[],"newHypotheses":[],"rationale":"x"}"#;
        let result = parse_investigation(raw, 1).expect("parses");
        assert!(result.findings.is_empty());
    }
}
