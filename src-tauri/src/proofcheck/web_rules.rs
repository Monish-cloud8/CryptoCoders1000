//! Deterministic framework-aware web authorization and CSRF candidates.
//!
//! These checks intentionally report a bounded candidate when business
//! authorization cannot be proven from local source. They do not claim that
//! every `:id` route is vulnerable, and they do not flag token-authenticated
//! APIs as cookie-CSRF issues.

use std::collections::BTreeSet;

use super::scan::{
    Category, Evidence, EvidenceKind, Finding, FindingStatus, Severity, SeveritySource,
};

#[derive(Debug, Default, PartialEq)]
pub struct WebRuleReport {
    pub findings: Vec<Finding>,
}

pub fn analyze(
    files: &[String],
    read_file: &dyn Fn(&str) -> Option<String>,
    now: u64,
) -> WebRuleReport {
    let mut report = WebRuleReport::default();
    let mut seen = BTreeSet::new();
    for file in files {
        let normalized = file.replace('\\', "/");
        if !seen.insert(normalized.clone())
            || is_generated(&normalized)
            || super::detectors::is_test_or_fixture_path(&normalized)
            || !is_web_source(&normalized)
        {
            continue;
        }
        let Some(text) = read_file(file) else {
            continue;
        };
        let source_lines = text.lines().collect::<Vec<_>>();
        let code = super::analysis::mask_non_code(&normalized, &text);
        let lines = code.lines().collect::<Vec<_>>();
        for (index, line) in lines.iter().enumerate() {
            let Some(source_line) = source_lines.get(index).copied() else {
                continue;
            };
            let Some((method, path)) = route_method_checked(line, source_line) else {
                continue;
            };
            let route = route_context(&lines, index, method);
            let route_lower = route.to_ascii_lowercase();
            if contains_id_route(&path.to_ascii_lowercase())
                && has_resource_lookup(&route_lower)
                && !has_authorization_relationship(&route_lower)
            {
                report
                    .findings
                    .push(idor_finding(&normalized, index as u32 + 1, line, now));
            }
            if method != "get"
                && is_cookie_authenticated(&route_lower)
                && !has_csrf_protection(&route_lower)
            {
                report
                    .findings
                    .push(csrf_finding(&normalized, index as u32 + 1, line, now));
            }
        }
    }
    report
}

fn is_web_source(path: &str) -> bool {
    matches!(
        std::path::Path::new(path)
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.to_ascii_lowercase())
            .as_deref(),
        Some("js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs")
    )
}

fn route_method_checked(code_line: &str, source_line: &str) -> Option<(&'static str, String)> {
    let lower_code = code_line.to_ascii_lowercase();
    for method in ["get", "post", "put", "patch", "delete"] {
        let needle = format!(".{method}(");
        let Some(position) = lower_code.find(&needle) else {
            continue;
        };
        // The lexical mask preserves character positions while hiding strings
        // and comments. Read the route literal only after confirming the call
        // exists in code.
        let source_offset = lower_code[..position].chars().count() + needle.len();
        let suffix = source_line.chars().skip(source_offset).collect::<String>();
        let mut chars = suffix.trim_start().chars();
        let Some(quote) = chars.next() else {
            continue;
        };
        if quote != char::from(39) && quote != char::from(34) && quote != char::from(96) {
            continue;
        }
        let mut path = String::new();
        let mut escaped = false;
        let mut closed = false;
        for character in chars {
            if escaped {
                path.push(character);
                escaped = false;
            } else if character == char::from(92) {
                escaped = true;
            } else if character == quote {
                closed = true;
                break;
            } else {
                path.push(character);
            }
        }
        if closed && path.starts_with('/') {
            return Some((method, path));
        }
    }
    None
}

/// Keep evidence inside one route call. A cookie, lookup, or guard in a sibling
/// route cannot establish what this route does. Unbalanced/complex syntax is
/// deliberately bounded rather than treating the rest of the file as evidence.
fn route_context(lines: &[&str], start: usize, method: &str) -> String {
    let needle = format!(".{method}(");
    let first = lines[start].to_ascii_lowercase();
    let Some(open) = first
        .find(&needle)
        .map(|position| position + needle.len() - 1)
    else {
        return String::new();
    };
    let mut context = String::new();
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    for (offset, line) in lines.iter().skip(start).take(32).enumerate() {
        let slice = if offset == 0 { &line[open..] } else { line };
        for character in slice.chars() {
            context.push(character);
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
                        return context;
                    }
                }
                _ => {}
            }
        }
        context.push('\n');
    }
    context
}

fn contains_id_route(line: &str) -> bool {
    [":id", ":userid", ":user_id", ":resourceid", "{id}", "[id]"]
        .iter()
        .any(|needle| line.contains(needle))
}

fn has_resource_lookup(text: &str) -> bool {
    [
        "findbyid(",
        "find_one(",
        "findone(",
        "where id",
        "where user_id",
        "select * from",
        "query(",
        "get_by_id(",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn has_authorization_relationship(text: &str) -> bool {
    [
        "authorize(",
        "isauthorized",
        "canaccess(",
        "can_access(",
        "assertowned",
        "assert_owned",
        "ownerid",
        "owner_id",
        "user.id ===",
        "user_id ===",
        "isadmin",
        "permission",
        "ability.can",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn is_cookie_authenticated(text: &str) -> bool {
    [
        "req.cookies",
        "request.cookies",
        "session(",
        "express-session",
        "cookie-session",
        "credentials: 'include'",
        "credentials: \"include\"",
        "http-only",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn has_csrf_protection(text: &str) -> bool {
    [
        "csrf",
        "xsrf",
        "sameSite",
        "samesite",
        "origin ===",
        "checkorigin",
        "sec-fetch-site",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn idor_finding(file: &str, line: u32, _route: &str, now: u64) -> Finding {
    let mut finding = base_finding(
        "auth:idor-candidate",
        "Potential authorization / IDOR gap",
        "A stateful route exposes a resource identifier and performs a resource lookup, but no relationship between the authenticated principal and requested resource was found in the bounded source model.",
        Severity::High,
        72,
        "CWE-639",
        "A01:2021",
        "Enforce ownership or an explicit authorization policy before returning or mutating the resource, then verify with two-user runtime tests.",
        file,
        line,
        now,
    );
    finding.evidence.push(Evidence {
        kind: EvidenceKind::DataFlow.as_str().into(),
        source: format!("{file}:{line}"),
        detail: "A route identifier and resource lookup appear in the same route body; source text is omitted because it may contain sensitive values.".into(),
        at: now,
    });
    finding.status = FindingStatus::Likely;
    finding
}

fn csrf_finding(file: &str, line: u32, _route: &str, now: u64) -> Finding {
    let mut finding = base_finding(
        "web:csrf-candidate",
        "State-changing cookie-authenticated route lacks visible CSRF protection",
        "A POST/PUT/PATCH/DELETE operation appears to rely on ambient cookies or a session, while no framework CSRF middleware, SameSite boundary, or origin check was found in the bounded source model.",
        Severity::Medium,
        67,
        "CWE-352",
        "A01:2021",
        "Use the framework's CSRF middleware or a proven SameSite/origin strategy; verify API authentication is not actually bearer-only.",
        file,
        line,
        now,
    );
    finding.evidence.push(Evidence {
        kind: EvidenceKind::Configuration.as_str().into(),
        source: format!("{file}:{line}"),
        detail: "A state-changing route contains cookie or session indicators; source text is omitted because it may contain sensitive values.".into(),
        at: now,
    });
    finding.status = FindingStatus::NeedsReview;
    finding
}

fn base_finding(
    code: &str,
    title: &str,
    description: &str,
    severity: Severity,
    confidence: u8,
    cwe: &str,
    owasp: &str,
    recommendation: &str,
    file: &str,
    line: u32,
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
        confidence,
        status: FindingStatus::Detected,
        triage: Default::default(),
        file: Some(file.into()),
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
        detected_by: "Deterministic web authorization analyzer".into(),
        verification: None,
        evidence: vec![Evidence {
            kind: EvidenceKind::StaticCode.as_str().into(),
            source: format!("{file}:{line}"),
            detail: "route and related application behavior were parsed without copying user data"
                .into(),
            at: now,
        }],
        created_at: now,
    }
}

fn is_generated(path: &str) -> bool {
    path.split('/').any(|part| {
        matches!(
            part.to_ascii_lowercase().as_str(),
            "dist" | "build" | "out" | "target" | "node_modules" | ".next"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn scan(text: &str) -> WebRuleReport {
        scan_files(&[("src/routes.ts", text)])
    }

    fn scan_files(entries: &[(&str, &str)]) -> WebRuleReport {
        let values = entries
            .iter()
            .map(|(path, text)| ((*path).to_string(), (*text).to_string()))
            .collect::<HashMap<_, _>>();
        let files = values.keys().cloned().collect::<Vec<_>>();
        analyze(&files, &|path| values.get(path).cloned(), 1)
    }

    #[test]
    fn reports_idor_candidate_without_relationship_check() {
        let report = scan("app.get('/users/:id', async (req, res) => res.json(await db.findById(req.params.id)));\nreq.cookies.session;");
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.code == "auth:idor-candidate"));
    }

    #[test]
    fn does_not_report_idor_when_owner_relationship_is_visible() {
        let report = scan("app.get('/users/:id', async (req, res) => {\nconst row = await db.findById(req.params.id);\nif (row.owner_id !== user.id) return res.sendStatus(403);\nreturn res.json(row);\n});");
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code == "auth:idor-candidate"));
    }

    #[test]
    fn reports_cookie_csrf_candidate_but_not_bearer_api() {
        let cookie = scan(
            "app.post('/settings', (req, res) => { req.cookies.session; update(req.body); });",
        );
        assert!(cookie
            .findings
            .iter()
            .any(|finding| finding.code == "web:csrf-candidate"));
        let bearer = scan("app.post('/settings', (req, res) => { req.headers.authorization; update(req.body); });");
        assert!(!bearer
            .findings
            .iter()
            .any(|finding| finding.code == "web:csrf-candidate"));
    }

    #[test]
    fn cookie_authenticated_get_is_not_a_csrf_candidate() {
        let report = scan(
            "app.get('/settings', (req, res) => { req.cookies.session; res.json(settings); });",
        );
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.code == "web:csrf-candidate"));
    }

    #[test]
    fn sibling_route_does_not_supply_lookup_or_authentication_evidence() {
        let report = scan("app.get('/users/:id', (req, res) => res.json({ id: req.params.id }));\napp.get('/lookup', (req, res) => { const row = db.findById('fixed'); if (row.owner_id !== user.id) return res.sendStatus(403); return res.json(row); });\napp.post('/settings', (req, res) => update(req.body));\napp.get('/session', (req, res) => res.json(req.cookies.session));");
        assert!(report.findings.is_empty());
    }

    #[test]
    fn sibling_authorization_does_not_hide_an_unprotected_route() {
        let report = scan("app.get('/users/:id', (req, res) => res.json(db.findById(req.params.id)));\napp.get('/owned/:id', (req, res) => { const row = db.findById(req.params.id); if (row.owner_id !== user.id) return res.sendStatus(403); return res.json(row); });");
        assert_eq!(
            report
                .findings
                .iter()
                .filter(|finding| finding.code == "auth:idor-candidate")
                .count(),
            1
        );
    }

    #[test]
    fn ordinary_map_get_is_not_treated_as_a_web_route() {
        let report = scan("const value = map.get('/users/:id');\nconst row = db.findById(id);\nreq.cookies.session;");
        assert!(report.findings.is_empty());
    }

    #[test]
    fn mixed_cookie_and_bearer_indicators_remain_reviewable() {
        let report = scan("app.post('/settings', (req, res) => { req.cookies.session; req.headers.authorization; update(req.body); });");
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.code == "web:csrf-candidate"));
    }

    #[test]
    fn route_evidence_does_not_copy_source_literals() {
        let report = scan("app.post('/settings', (req, res) => { req.cookies.session; const secret = 'fixture-sensitive-value'; update(req.body); });");
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.code == "web:csrf-candidate"));
        let serialized = serde_json::to_string(&report.findings).unwrap();
        assert!(!serialized.contains("fixture-sensitive-value"));
    }

    #[test]
    fn ignores_rust_analyzer_and_benchmark_fixtures() {
        let fixture = "app.post('/users/:id', (req, res) => { req.cookies.session; db.findById(req.params.id); update(req.body); });";
        let report = scan_files(&[
            ("src-tauri/src/proofcheck/web_rules.rs", fixture),
            ("src-tauri/src/proofcheck/benchmark.rs", fixture),
        ]);
        assert!(report.findings.is_empty());
    }

    #[test]
    fn ignores_route_examples_in_comments_and_strings() {
        let report = scan(
            r#"const example = "app.post('/settings', (req, res) => { req.cookies.session; update(req.body); });";
// app.get('/users/:id', (req, res) => res.json(db.findById(req.params.id)));"#,
        );
        assert!(report.findings.is_empty());
    }
}
