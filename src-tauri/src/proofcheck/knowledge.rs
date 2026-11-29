//! ProofCheck Security Knowledge Engine.
//!
//! A static, deterministic catalog of software weaknesses and the machinery to
//! reason about them offline. Nothing here reaches the network or the disk: the
//! CWE catalog and the OWASP Top 10 are compiled-in constants, and the only
//! runtime behavior is pure — lookups, mapping between the two taxonomies, and
//! deduplication of vulnerability records that arrive from several feeds
//! (OSV / CVE / NVD / KEV) describing the same underlying flaw.
//!
//! The content is real. CWE ids, names, and the OWASP 2021 categories match the
//! published taxonomies; the 2023 CWE Top 25 is present in full and flagged, and
//! a handful of common web weaknesses are added so wider matching resolves.

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// A single Common Weakness Enumeration entry, enriched for source-review use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CweEntry {
    /// Canonical id, e.g. "CWE-79".
    pub id: String,
    /// Short weakness name.
    pub name: String,
    /// One or two sentences describing the weakness.
    pub description: String,
    /// Coarse bucket, e.g. "Injection", "Memory Safety", "Access Control".
    pub category: String,
    /// Technologies where the weakness commonly appears.
    pub affected_technologies: Vec<String>,
    /// One sentence naming the typical root cause.
    pub common_causes: String,
    /// One sentence on what to look for in source.
    pub detection_guidance: String,
    /// One sentence remediation.
    pub mitigation: String,
    /// True for the 2023 CWE Top 25 Most Dangerous Software Weaknesses.
    pub in_top_25: bool,
    /// Mapped OWASP 2021 category id like "A03:2021", or None when the weakness
    /// falls outside the web-application Top 10 (e.g. pure memory-safety flaws).
    pub owasp: Option<String>,
}

/// An OWASP Top 10 2021 category.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwaspCategory {
    /// Category id, e.g. "A01:2021".
    pub id: String,
    /// Category name.
    pub name: String,
    /// One or two sentences describing the category.
    pub description: String,
    /// A representative sample of CWE ids mapped into this category.
    pub related_cwes: Vec<String>,
}

/// A normalized vulnerability record deduped across sources (OSV/CVE/NVD).
///
/// This and [`normalize`] are the cache/normalization layer of the knowledge
/// engine (spec §20–21). They are implemented and tested, but not yet fed by a
/// live OSV/NVD/KEV refresh writing the on-disk cache — dependency findings
/// today come straight from the scanner adapters. Kept ready for that wiring.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityKnowledgeRecord {
    /// Feed of origin, e.g. "osv" | "nvd" | "kev".
    pub source: String,
    /// Primary id, e.g. "GHSA-..." or "CVE-...".
    pub external_id: String,
    pub title: String,
    pub description: String,
    /// "CRITICAL" | "HIGH" | "MEDIUM" | "LOW" | None.
    pub severity: Option<String>,
    pub cwe_ids: Vec<String>,
    pub cve_ids: Vec<String>,
    pub ecosystems: Vec<String>,
    pub affected_versions: Vec<String>,
    pub fixed_versions: Vec<String>,
    pub references: Vec<String>,
    pub published_at: Option<String>,
    pub modified_at: Option<String>,
}

/// Metadata for a versioned on-disk security dataset cache. Reserved for the
/// OSV/NVD/KEV refresh layer (see [`SecurityKnowledgeRecord`]).
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityCacheMetadata {
    pub source: String,
    pub dataset_version: String,
    /// Epoch milliseconds when the dataset was fetched.
    pub downloaded_at: u64,
    /// Epoch milliseconds after which the dataset is considered stale.
    pub expires_at: u64,
}

impl SecurityCacheMetadata {
    /// True while the cache has not yet reached its expiry instant.
    #[allow(dead_code)]
    pub fn is_fresh(&self, now_millis: u64) -> bool {
        now_millis < self.expires_at
    }
}

// ---------------------------------------------------------------------------
// CWE catalog
// ---------------------------------------------------------------------------

/// The compiled-in CWE catalog: the full 2023 CWE Top 25 plus common web
/// weaknesses. Built once and reused for the life of the process.
pub fn cwe_catalog() -> &'static [CweEntry] {
    static CATALOG: OnceLock<Vec<CweEntry>> = OnceLock::new();
    CATALOG.get_or_init(build_cwe_catalog).as_slice()
}

/// Resolve a CWE by id. Case-insensitive, and a bare number like "79" maps to
/// "CWE-79".
pub fn cwe(id: &str) -> Option<&'static CweEntry> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        format!("CWE-{trimmed}")
    } else {
        trimmed.to_ascii_uppercase()
    };
    cwe_catalog()
        .iter()
        .find(|entry| entry.id.eq_ignore_ascii_case(&normalized))
}

/// Compact constructor for a catalog entry.
#[allow(clippy::too_many_arguments)]
fn entry(
    id: &str,
    name: &str,
    description: &str,
    category: &str,
    technologies: &[&str],
    common_causes: &str,
    detection_guidance: &str,
    mitigation: &str,
    in_top_25: bool,
    owasp: Option<&str>,
) -> CweEntry {
    CweEntry {
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        category: category.to_string(),
        affected_technologies: technologies.iter().map(|t| t.to_string()).collect(),
        common_causes: common_causes.to_string(),
        detection_guidance: detection_guidance.to_string(),
        mitigation: mitigation.to_string(),
        in_top_25,
        owasp: owasp.map(str::to_string),
    }
}

fn build_cwe_catalog() -> Vec<CweEntry> {
    vec![
        // ---- 2023 CWE Top 25 (in rank order) ----
        entry(
            "CWE-787",
            "Out-of-bounds Write",
            "The product writes data past the end, or before the beginning, of the intended buffer, corrupting adjacent memory and often enabling code execution.",
            "Memory Safety",
            &["C", "C++", "Assembly"],
            "Missing or incorrect bounds checks when indexing into or copying into a fixed-size buffer.",
            "Look for memcpy/strcpy/sprintf and array writes whose length or index derives from untrusted input without validation.",
            "Validate every index and length against the buffer size and prefer memory-safe APIs or languages.",
            true,
            None,
        ),
        entry(
            "CWE-79",
            "Cross-site Scripting",
            "Untrusted input is placed into web page output without proper encoding, letting an attacker run script in a victim's browser.",
            "Injection",
            &["JavaScript", "HTML", "React", "PHP"],
            "Rendering user-controlled data into HTML, attribute, or JavaScript contexts without contextual output encoding.",
            "Look for user input flowing into innerHTML, document.write, dangerouslySetInnerHTML, or unescaped template output.",
            "Contextually encode output, rely on a framework's auto-escaping, and add a strict Content Security Policy.",
            true,
            Some("A03:2021"),
        ),
        entry(
            "CWE-89",
            "SQL Injection",
            "User input is concatenated into a SQL statement, letting an attacker alter the query's logic to read or modify data.",
            "Injection",
            &["SQL", "PHP", "Java", "Python"],
            "Building SQL by string concatenation or interpolation of untrusted input instead of using bound parameters.",
            "Look for query strings assembled with '+' or interpolation that include request parameters.",
            "Use parameterized queries or an ORM and run under a least-privilege database account.",
            true,
            Some("A03:2021"),
        ),
        entry(
            "CWE-416",
            "Use After Free",
            "Memory is referenced after it has been freed, which can cause crashes or allow arbitrary code execution.",
            "Memory Safety",
            &["C", "C++"],
            "Continuing to use a pointer whose memory was released, often due to unclear ownership or error paths.",
            "Look for pointers used after free()/delete, double frees, and dangling references in error handling.",
            "Null out pointers after freeing, use smart pointers or RAII, and run AddressSanitizer in CI.",
            true,
            None,
        ),
        entry(
            "CWE-78",
            "OS Command Injection",
            "Untrusted input is incorporated into an operating-system command, letting an attacker execute arbitrary commands.",
            "Injection",
            &["Shell", "Python", "Node.js", "PHP"],
            "Passing user input to a shell interpreter via system(), exec, or backticks without sanitization.",
            "Look for shell invocations built from request data, especially system/popen/child_process spawned with a shell.",
            "Avoid the shell, pass arguments as a separated array to exec APIs, and allowlist permitted values.",
            true,
            Some("A03:2021"),
        ),
        entry(
            "CWE-20",
            "Improper Input Validation",
            "The product does not validate, or incorrectly validates, input, allowing malformed data to alter control or data flow.",
            "Input Validation",
            &["Any", "Web"],
            "Accepting input without checking its type, length, range, or format before use.",
            "Look for request parameters consumed without a validation layer or schema check.",
            "Validate all input against a strict allowlist schema at every trust boundary.",
            true,
            Some("A03:2021"),
        ),
        entry(
            "CWE-125",
            "Out-of-bounds Read",
            "The product reads data past the end, or before the beginning, of the intended buffer, leaking memory or crashing.",
            "Memory Safety",
            &["C", "C++"],
            "Indexing or copying from a buffer using an offset or length that is not bounds-checked.",
            "Look for reads indexed by untrusted values and length calculations that can exceed the buffer.",
            "Validate offsets and lengths before access and use memory-safe containers and sanitizers.",
            true,
            None,
        ),
        entry(
            "CWE-22",
            "Improper Limitation of a Pathname to a Restricted Directory (Path Traversal)",
            "User input is used to build a file path without neutralizing traversal sequences, letting an attacker reach files outside the intended directory.",
            "Access Control",
            &["Java", "PHP", "Node.js", "Python"],
            "Concatenating untrusted input into file paths without canonicalization or a containment check.",
            "Look for file operations whose path includes request data, especially with '..' or absolute paths.",
            "Canonicalize the resolved path and verify it stays within an allowlisted base directory.",
            true,
            Some("A01:2021"),
        ),
        entry(
            "CWE-352",
            "Cross-Site Request Forgery (CSRF)",
            "The application cannot verify that a state-changing request was intentionally sent by the user, so an attacker can forge requests from an authenticated victim.",
            "Access Control",
            &["Web", "HTML", "Any"],
            "Relying only on ambient credentials such as cookies to authorize state-changing requests.",
            "Look for state-changing endpoints that accept cookie auth without an anti-CSRF token or SameSite protection.",
            "Require anti-CSRF tokens on state-changing requests and set cookies to SameSite=Lax or Strict.",
            true,
            Some("A01:2021"),
        ),
        entry(
            "CWE-434",
            "Unrestricted Upload of File with Dangerous Type",
            "The application allows uploading files that can be executed or interpreted, enabling code execution or content spoofing.",
            "Input Validation",
            &["PHP", "Java", "Node.js", "Web"],
            "Accepting uploads without validating type or content and storing them in an executable, served location.",
            "Look for upload handlers that trust the client-supplied filename or MIME type and save into a served directory.",
            "Validate file type by content, store uploads outside the web root, and serve them with a fixed non-executable type.",
            true,
            Some("A04:2021"),
        ),
        entry(
            "CWE-862",
            "Missing Authorization",
            "The application does not perform an authorization check before granting access to a resource or action.",
            "Access Control",
            &["Any", "Web"],
            "Omitting an access-control check on an endpoint, assuming the UI already restricts access.",
            "Look for handlers that read or mutate resources without verifying the caller's permission or ownership.",
            "Enforce authorization on every request server-side through a central, tested policy.",
            true,
            Some("A01:2021"),
        ),
        entry(
            "CWE-476",
            "NULL Pointer Dereference",
            "The application dereferences a pointer it expects to be valid but that is null, typically causing a crash.",
            "Memory Safety",
            &["C", "C++", "Java", "C#"],
            "Using a return value or field without checking it for null, often on an error path.",
            "Look for pointer or object usage immediately after an allocation or lookup that can return null.",
            "Check return values for null before use and adopt option types where the language provides them.",
            true,
            None,
        ),
        entry(
            "CWE-287",
            "Improper Authentication",
            "The application does not correctly verify a claimed identity, allowing an attacker to authenticate as another user.",
            "Authentication",
            &["Any", "Web"],
            "Weak, missing, or incorrectly implemented identity-verification logic.",
            "Look for authentication flows that trust client-supplied identity or skip credential verification.",
            "Use a vetted authentication framework and verify credentials and sessions server-side.",
            true,
            Some("A07:2021"),
        ),
        entry(
            "CWE-190",
            "Integer Overflow or Wraparound",
            "An arithmetic operation produces a value that wraps around the integer's range, leading to incorrect sizes or logic.",
            "Numeric Errors",
            &["C", "C++", "Java"],
            "Arithmetic on untrusted values without checking for overflow before using the result in sizes or indices.",
            "Look for size or length calculations, especially multiplications, on attacker-influenced integers.",
            "Use checked arithmetic or wider types and validate results before allocation or indexing.",
            true,
            None,
        ),
        entry(
            "CWE-502",
            "Deserialization of Untrusted Data",
            "The application deserializes untrusted data without sufficient verification, allowing object injection or remote code execution.",
            "Data Integrity",
            &["Java", "Python", "PHP", ".NET"],
            "Deserializing attacker-controlled bytes with a format that can instantiate arbitrary types.",
            "Look for native deserializers such as pickle, ObjectInputStream, unserialize, or unsafe YAML load fed request data.",
            "Avoid native deserialization of untrusted input, use data-only formats, and enforce a type allowlist.",
            true,
            Some("A08:2021"),
        ),
        entry(
            "CWE-77",
            "Improper Neutralization of Special Elements used in a Command (Command Injection)",
            "Untrusted input is incorporated into a command that is later interpreted, letting an attacker inject additional commands.",
            "Injection",
            &["Shell", "Python", "Java", "PHP"],
            "Constructing commands from untrusted input without neutralizing separators and metacharacters.",
            "Look for command strings assembled from request data before being handed to an interpreter.",
            "Use structured APIs with separated arguments and allowlist the permitted inputs.",
            true,
            Some("A03:2021"),
        ),
        entry(
            "CWE-119",
            "Improper Restriction of Operations within the Bounds of a Memory Buffer",
            "The product performs operations on a memory buffer without restricting them to the buffer's bounds, corrupting or leaking memory.",
            "Memory Safety",
            &["C", "C++", "Assembly"],
            "Reading or writing a buffer using indices or lengths that are not constrained to its allocated size.",
            "Look for pointer arithmetic and copy loops whose bounds depend on external input.",
            "Enforce bounds on all buffer accesses and prefer memory-safe languages and libraries.",
            true,
            None,
        ),
        entry(
            "CWE-798",
            "Use of Hard-coded Credentials",
            "The product contains hard-coded credentials such as a password or key that an attacker can extract and reuse.",
            "Authentication",
            &["Any"],
            "Embedding passwords, API keys, or cryptographic keys directly in source or configuration.",
            "Look for literal passwords, tokens, or keys in source, config files, and version-control history.",
            "Store secrets in a secrets manager or environment and rotate anything that was committed.",
            true,
            Some("A07:2021"),
        ),
        entry(
            "CWE-918",
            "Server-Side Request Forgery (SSRF)",
            "The server fetches a URL supplied or influenced by an attacker, giving access to internal systems and metadata endpoints.",
            "Access Control",
            &["Web", "Node.js", "Java", "Python"],
            "Making server-side requests to a user-supplied URL without validating the destination.",
            "Look for HTTP clients whose target host or URL comes from request input.",
            "Allowlist destinations, resolve and validate the address, and block internal ranges and redirects.",
            true,
            Some("A10:2021"),
        ),
        entry(
            "CWE-306",
            "Missing Authentication for Critical Function",
            "A critical function is exposed without requiring authentication, letting anyone invoke it.",
            "Authentication",
            &["Any", "Web"],
            "Exposing an administrative or sensitive endpoint without an authentication check.",
            "Look for privileged routes, admin APIs, or debug endpoints reachable without credentials.",
            "Require authentication and authorization on every sensitive function server-side.",
            true,
            Some("A07:2021"),
        ),
        entry(
            "CWE-362",
            "Concurrent Execution using Shared Resource with Improper Synchronization (Race Condition)",
            "Concurrent operations on a shared resource are improperly synchronized, so timing can produce inconsistent or exploitable states.",
            "Concurrency",
            &["Any", "C", "Java", "Go"],
            "Accessing shared state from multiple threads or processes without atomicity or locking.",
            "Look for check-then-act sequences on shared files, records, or variables without synchronization.",
            "Use atomic operations, locks, or transactions to make critical sections indivisible.",
            true,
            None,
        ),
        entry(
            "CWE-269",
            "Improper Privilege Management",
            "The application does not properly assign, track, or drop privileges, allowing a user to gain unintended rights.",
            "Access Control",
            &["Any", "Web"],
            "Granting excessive privileges or failing to drop them after a privileged operation.",
            "Look for role or privilege assignments that are not re-checked, and processes that stay elevated.",
            "Apply least privilege, re-verify authorization per action, and drop privileges promptly.",
            true,
            Some("A01:2021"),
        ),
        entry(
            "CWE-94",
            "Improper Control of Generation of Code (Code Injection)",
            "Untrusted input is incorporated into code that the application then executes, allowing arbitrary code execution.",
            "Injection",
            &["JavaScript", "Python", "PHP", "Ruby"],
            "Passing untrusted data to eval, dynamic import, or a template engine that executes code.",
            "Look for eval, Function, exec, or server-side template rendering fed with request data.",
            "Avoid dynamic evaluation of input and use safe, data-driven alternatives.",
            true,
            Some("A03:2021"),
        ),
        entry(
            "CWE-863",
            "Incorrect Authorization",
            "The application performs an authorization check but does so incorrectly, granting access it should deny.",
            "Access Control",
            &["Any", "Web"],
            "Flawed authorization logic such as wrong role comparisons or a missing ownership check.",
            "Look for access checks that compare the wrong field, trust client-supplied roles, or omit object-level ownership.",
            "Centralize authorization, enforce object-level checks, and test the negative cases.",
            true,
            Some("A01:2021"),
        ),
        entry(
            "CWE-276",
            "Incorrect Default Permissions",
            "The product installs files or resources with default permissions that are too permissive, exposing them to unauthorized users.",
            "Access Control",
            &["Unix", "Linux", "Any"],
            "Creating files, directories, or objects with overly broad default permissions.",
            "Look for file or resource creation without an explicit restrictive mode or ACL.",
            "Set least-privilege permissions explicitly and tighten the default umask and ACLs.",
            true,
            Some("A01:2021"),
        ),
        // ---- Common web/app weaknesses (not in the Top 25) ----
        entry(
            "CWE-200",
            "Exposure of Sensitive Information to an Unauthorized Actor",
            "The application exposes sensitive information to an actor that is not explicitly authorized to access it.",
            "Access Control",
            &["Web", "Any"],
            "Returning secrets, internal data, or verbose errors in responses reachable by unauthorized users.",
            "Look for responses, logs, or error pages that leak tokens, PII, stack traces, or internal identifiers.",
            "Return only necessary data, scrub error output, and enforce access controls on sensitive fields.",
            false,
            Some("A01:2021"),
        ),
        entry(
            "CWE-256",
            "Plaintext Storage of a Password",
            "The application stores a password in cleartext, so anyone with storage access can read it.",
            "Cryptography",
            &["Any", "Web"],
            "Persisting passwords without hashing, typically in a database column or config file.",
            "Look for user-password columns or files that hold readable password values.",
            "Store only salted hashes produced by a strong password KDF such as Argon2 or bcrypt.",
            false,
            Some("A02:2021"),
        ),
        entry(
            "CWE-311",
            "Missing Encryption of Sensitive Data",
            "The application does not encrypt sensitive data at rest or in transit, exposing it to interception or theft.",
            "Cryptography",
            &["Web", "Any"],
            "Transmitting or storing sensitive data in cleartext without TLS or encryption at rest.",
            "Look for sensitive data sent over HTTP or written to storage without encryption.",
            "Encrypt sensitive data in transit with TLS and at rest with vetted algorithms.",
            false,
            Some("A02:2021"),
        ),
        entry(
            "CWE-327",
            "Use of a Broken or Risky Cryptographic Algorithm",
            "The application uses a cryptographic algorithm that is broken or unsuitable, weakening the protection it provides.",
            "Cryptography",
            &["Any"],
            "Using outdated primitives such as MD5, SHA-1, DES, or ECB mode.",
            "Look for calls to weak hashes or ciphers and homegrown cryptographic routines.",
            "Use current standard algorithms from a vetted library with secure modes.",
            false,
            Some("A02:2021"),
        ),
        entry(
            "CWE-522",
            "Insufficiently Protected Credentials",
            "The application stores or transmits credentials in a way that lets them be intercepted or retrieved by an attacker.",
            "Authentication",
            &["Any", "Web"],
            "Weak hashing, cleartext transmission, or overly accessible storage of credentials.",
            "Look for credentials sent without TLS, stored with weak or no hashing, or written to logs.",
            "Protect credentials with strong hashing, TLS in transit, and restricted storage access.",
            false,
            Some("A07:2021"),
        ),
        entry(
            "CWE-601",
            "URL Redirection to Untrusted Site (Open Redirect)",
            "The application redirects to a URL taken from untrusted input, enabling phishing and token theft.",
            "Access Control",
            &["Web", "Any"],
            "Using a user-supplied URL or path as a redirect target without validation.",
            "Look for redirect responses whose Location derives from a request parameter.",
            "Allowlist redirect targets or map to fixed server-side destinations.",
            false,
            Some("A01:2021"),
        ),
        entry(
            "CWE-732",
            "Incorrect Permission Assignment for Critical Resource",
            "A critical resource is assigned permissions that allow unauthorized actors to read or modify it.",
            "Access Control",
            &["Unix", "Linux", "Any"],
            "Assigning world-readable or world-writable permissions to sensitive files or objects.",
            "Look for sensitive files or resources created with broad permissions or ACLs.",
            "Assign least-privilege permissions and audit access to critical resources.",
            false,
            Some("A01:2021"),
        ),
        entry(
            "CWE-1021",
            "Improper Restriction of Rendered UI Layers or Frames (Clickjacking)",
            "The application can be framed by another site, letting an attacker overlay it and trick users into unintended clicks.",
            "Access Control",
            &["Web", "HTML"],
            "Serving pages without framing protections, allowing them to be embedded in a malicious frame.",
            "Look for pages that lack X-Frame-Options or a frame-ancestors Content Security Policy directive.",
            "Set frame-ancestors in CSP, or X-Frame-Options, to deny untrusted framing.",
            false,
            Some("A04:2021"),
        ),
    ]
}

// ---------------------------------------------------------------------------
// OWASP Top 10 2021
// ---------------------------------------------------------------------------

/// The OWASP Top 10 2021 categories, in order.
pub fn owasp_top_10() -> &'static [OwaspCategory] {
    static TOP_10: OnceLock<Vec<OwaspCategory>> = OnceLock::new();
    TOP_10.get_or_init(build_owasp_top_10).as_slice()
}

/// Resolve an OWASP category by id. Accepts "A01" or "A01:2021", any case.
pub fn owasp(id: &str) -> Option<&'static OwaspCategory> {
    let trimmed = id.trim().to_ascii_uppercase();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if trimmed.contains(':') {
        trimmed
    } else {
        format!("{trimmed}:2021")
    };
    owasp_top_10()
        .iter()
        .find(|category| category.id.eq_ignore_ascii_case(&normalized))
}

/// Resolve the OWASP category a CWE maps to, via the CweEntry's `owasp` field.
pub fn owasp_for_cwe(cwe_id: &str) -> Option<&'static OwaspCategory> {
    let entry = cwe(cwe_id)?;
    let owasp_id = entry.owasp.as_deref()?;
    owasp(owasp_id)
}

fn owasp_category(id: &str, name: &str, description: &str, related: &[&str]) -> OwaspCategory {
    OwaspCategory {
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        related_cwes: related.iter().map(|c| c.to_string()).collect(),
    }
}

fn build_owasp_top_10() -> Vec<OwaspCategory> {
    vec![
        owasp_category(
            "A01:2021",
            "Broken Access Control",
            "Restrictions on what authenticated users are allowed to do are not enforced, letting attackers reach unauthorized functionality or data.",
            &["CWE-22", "CWE-352", "CWE-862", "CWE-863", "CWE-200", "CWE-601", "CWE-276", "CWE-732"],
        ),
        owasp_category(
            "A02:2021",
            "Cryptographic Failures",
            "Sensitive data is not adequately protected in transit or at rest because cryptography is missing, weak, or misused.",
            &["CWE-327", "CWE-311", "CWE-256", "CWE-319", "CWE-916"],
        ),
        owasp_category(
            "A03:2021",
            "Injection",
            "Untrusted data is sent to an interpreter as part of a command or query, altering its meaning; includes SQL, OS command, and cross-site scripting.",
            &["CWE-79", "CWE-89", "CWE-78", "CWE-77", "CWE-94", "CWE-20"],
        ),
        owasp_category(
            "A04:2021",
            "Insecure Design",
            "Weaknesses that stem from missing or ineffective security design and threat modeling, which secure implementation alone cannot fix.",
            &["CWE-434", "CWE-1021", "CWE-209", "CWE-73"],
        ),
        owasp_category(
            "A05:2021",
            "Security Misconfiguration",
            "Insecure default settings, incomplete configuration, verbose errors, or unpatched features leave the application exposed.",
            &["CWE-16", "CWE-611", "CWE-614", "CWE-548"],
        ),
        owasp_category(
            "A06:2021",
            "Vulnerable and Outdated Components",
            "The application depends on components with known vulnerabilities, or that are unsupported or out of date.",
            &["CWE-1104", "CWE-937", "CWE-1035"],
        ),
        owasp_category(
            "A07:2021",
            "Identification and Authentication Failures",
            "Weaknesses in confirming user identity, authentication, and session management allow attackers to assume other identities.",
            &["CWE-287", "CWE-306", "CWE-798", "CWE-522", "CWE-307"],
        ),
        owasp_category(
            "A08:2021",
            "Software and Data Integrity Failures",
            "Code and infrastructure fail to protect against integrity violations, such as unverified updates or unsafe deserialization.",
            &["CWE-502", "CWE-829", "CWE-494", "CWE-345"],
        ),
        owasp_category(
            "A09:2021",
            "Security Logging and Monitoring Failures",
            "Insufficient logging, detection, and response lets breaches go unnoticed and hampers forensic investigation.",
            &["CWE-778", "CWE-117", "CWE-223", "CWE-532"],
        ),
        owasp_category(
            "A10:2021",
            "Server-Side Request Forgery (SSRF)",
            "The application fetches a remote resource from a user-supplied URL without validating it, reaching systems the attacker could not otherwise access.",
            &["CWE-918"],
        ),
    ]
}

// ---------------------------------------------------------------------------
// Record normalization / deduplication
// ---------------------------------------------------------------------------

/// Deduplicate vulnerability records across feeds. Two records that share any
/// CVE id, or share a non-empty external id, describe the same vulnerability and
/// are merged: their id / ecosystem / version / reference lists are unioned, the
/// highest severity (CRITICAL > HIGH > MEDIUM > LOW) is kept, and the first
/// non-empty title / description / timestamp wins. Output order is stable on the
/// first appearance of each vulnerability.
#[allow(dead_code)]
pub fn normalize(records: Vec<SecurityKnowledgeRecord>) -> Vec<SecurityKnowledgeRecord> {
    let mut groups: Vec<SecurityKnowledgeRecord> = Vec::new();

    for record in records {
        let matched: Vec<usize> = groups
            .iter()
            .enumerate()
            .filter(|(_, group)| records_match(group, &record))
            .map(|(idx, _)| idx)
            .collect();

        match matched.split_first() {
            None => groups.push(record),
            Some((&target, extras)) => {
                let mut merged = groups[target].clone();
                merge_into(&mut merged, &record);
                // A record can bridge several previously distinct groups; fold
                // those into the first match, then drop them.
                for &idx in extras {
                    let other = groups[idx].clone();
                    merge_into(&mut merged, &other);
                }
                groups[target] = merged;
                for &idx in extras.iter().rev() {
                    groups.remove(idx);
                }
            }
        }
    }

    groups
}

/// True when two records describe the same vulnerability.
fn records_match(a: &SecurityKnowledgeRecord, b: &SecurityKnowledgeRecord) -> bool {
    if !a.external_id.is_empty() && a.external_id.eq_ignore_ascii_case(&b.external_id) {
        return true;
    }
    a.cve_ids.iter().any(|cve| {
        b.cve_ids
            .iter()
            .any(|other| cve.eq_ignore_ascii_case(other))
    })
}

/// Fold `other` into `base`, unioning lists and keeping the strongest metadata.
fn merge_into(base: &mut SecurityKnowledgeRecord, other: &SecurityKnowledgeRecord) {
    if base.source.is_empty() {
        base.source = other.source.clone();
    }
    if base.external_id.is_empty() {
        base.external_id = other.external_id.clone();
    }
    if base.title.is_empty() {
        base.title = other.title.clone();
    }
    if base.description.is_empty() {
        base.description = other.description.clone();
    }
    base.severity = higher_severity(base.severity.as_deref(), other.severity.as_deref());
    union_extend(&mut base.cwe_ids, &other.cwe_ids);
    union_extend(&mut base.cve_ids, &other.cve_ids);
    union_extend(&mut base.ecosystems, &other.ecosystems);
    union_extend(&mut base.affected_versions, &other.affected_versions);
    union_extend(&mut base.fixed_versions, &other.fixed_versions);
    union_extend(&mut base.references, &other.references);
    if base.published_at.is_none() {
        base.published_at = other.published_at.clone();
    }
    if base.modified_at.is_none() {
        base.modified_at = other.modified_at.clone();
    }
}

/// Append items from `src` to `dst`, skipping values already present.
fn union_extend(dst: &mut Vec<String>, src: &[String]) {
    for item in src {
        if !dst.iter().any(|existing| existing == item) {
            dst.push(item.clone());
        }
    }
}

/// Rank a severity label; unknown or absent severities rank lowest.
fn severity_rank(severity: Option<&str>) -> u8 {
    match severity.map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("CRITICAL") => 4,
        Some(s) if s.eq_ignore_ascii_case("HIGH") => 3,
        Some(s) if s.eq_ignore_ascii_case("MEDIUM") => 2,
        Some(s) if s.eq_ignore_ascii_case("LOW") => 1,
        _ => 0,
    }
}

/// Return the higher of two severities, normalized to upper case, or None when
/// neither is a recognized level.
fn higher_severity(a: Option<&str>, b: Option<&str>) -> Option<String> {
    let rank_a = severity_rank(a);
    let rank_b = severity_rank(b);
    let winner = if rank_a >= rank_b { a } else { b };
    match winner {
        Some(s) if severity_rank(Some(s)) > 0 => Some(s.trim().to_ascii_uppercase()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a record with only the fields a test cares about set.
    fn record(external_id: &str, cve_ids: &[&str]) -> SecurityKnowledgeRecord {
        SecurityKnowledgeRecord {
            source: "osv".to_string(),
            external_id: external_id.to_string(),
            title: String::new(),
            description: String::new(),
            severity: None,
            cwe_ids: Vec::new(),
            cve_ids: cve_ids.iter().map(|c| c.to_string()).collect(),
            ecosystems: Vec::new(),
            affected_versions: Vec::new(),
            fixed_versions: Vec::new(),
            references: Vec::new(),
            published_at: None,
            modified_at: None,
        }
    }

    #[test]
    fn catalog_has_exactly_25_top25_entries() {
        let top25 = cwe_catalog().iter().filter(|e| e.in_top_25).count();
        assert_eq!(top25, 25, "expected the full 2023 CWE Top 25");
    }

    #[test]
    fn catalog_includes_extra_non_top25_entries() {
        let extras = cwe_catalog().iter().filter(|e| !e.in_top_25).count();
        assert!(
            extras >= 8,
            "expected at least 8 wider-matching entries, got {extras}"
        );
    }

    #[test]
    fn catalog_ids_are_unique() {
        let mut ids: Vec<&str> = cwe_catalog().iter().map(|e| e.id.as_str()).collect();
        ids.sort_unstable();
        let before = ids.len();
        ids.dedup();
        assert_eq!(before, ids.len(), "duplicate CWE ids in the catalog");
    }

    #[test]
    fn cwe_lookup_resolves_xss_all_forms() {
        for form in ["cwe-79", "79", "CWE-79", "Cwe-79", "  79  "] {
            let hit = cwe(form).unwrap_or_else(|| panic!("{form} did not resolve"));
            assert_eq!(hit.id, "CWE-79");
            assert_eq!(hit.name, "Cross-site Scripting");
        }
    }

    #[test]
    fn cwe_lookup_rejects_unknown_and_empty() {
        assert!(cwe("").is_none());
        assert!(cwe("   ").is_none());
        assert!(cwe("CWE-999999").is_none());
        assert!(cwe("999999").is_none());
    }

    #[test]
    fn owasp_a03_is_injection() {
        let category = owasp("A03").expect("A03 should resolve");
        assert_eq!(category.id, "A03:2021");
        assert_eq!(category.name, "Injection");
        // Full-id form resolves identically.
        assert_eq!(owasp("A03:2021"), Some(category));
        assert_eq!(owasp("a03"), Some(category));
    }

    #[test]
    fn owasp_top_10_is_complete() {
        assert_eq!(owasp_top_10().len(), 10);
        for n in 1..=10 {
            let id = format!("A{n:02}");
            assert!(owasp(&id).is_some(), "{id} missing from the Top 10");
        }
    }

    #[test]
    fn owasp_for_cwe_resolves_sql_injection() {
        let category = owasp_for_cwe("CWE-89").expect("CWE-89 should map to an OWASP category");
        assert_eq!(category.id, "A03:2021");
        assert_eq!(category.name, "Injection");
    }

    #[test]
    fn every_mapped_owasp_id_resolves() {
        for e in cwe_catalog() {
            if let Some(id) = e.owasp.as_deref() {
                assert!(
                    owasp(id).is_some(),
                    "{} maps to unknown OWASP id {id}",
                    e.id
                );
            }
        }
    }

    #[test]
    fn normalize_merges_records_sharing_a_cve_alias() {
        let mut a = record("GHSA-aaaa", &["CVE-2024-0001"]);
        a.severity = Some("HIGH".to_string());
        a.fixed_versions = vec!["1.2.3".to_string()];
        a.title = "Prototype pollution".to_string();

        let mut b = record("GHSA-bbbb", &["CVE-2024-0001"]);
        b.severity = Some("CRITICAL".to_string());
        b.fixed_versions = vec!["1.2.4".to_string()];
        b.title = "Prototype pollution in lib".to_string();

        let merged = normalize(vec![a, b]);
        assert_eq!(merged.len(), 1, "records sharing a CVE must merge");

        let only = &merged[0];
        assert_eq!(
            only.severity.as_deref(),
            Some("CRITICAL"),
            "highest severity wins"
        );
        assert_eq!(
            only.fixed_versions,
            vec!["1.2.3", "1.2.4"],
            "fixed versions are unioned"
        );
        assert_eq!(
            only.title, "Prototype pollution",
            "first non-empty title is kept"
        );
        assert_eq!(only.external_id, "GHSA-aaaa");
    }

    #[test]
    fn normalize_merges_records_sharing_external_id() {
        let a = record("GHSA-same", &["CVE-2024-1000"]);
        let b = record("GHSA-same", &["CVE-2024-2000"]);
        let merged = normalize(vec![a, b]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].cve_ids, vec!["CVE-2024-1000", "CVE-2024-2000"]);
    }

    #[test]
    fn normalize_keeps_unrelated_records_separate_and_ordered() {
        let a = record("GHSA-1", &["CVE-2024-0001"]);
        let b = record("GHSA-2", &["CVE-2024-0002"]);
        let merged = normalize(vec![a, b]);
        assert_eq!(merged.len(), 2, "unrelated records stay separate");
        assert_eq!(merged[0].external_id, "GHSA-1");
        assert_eq!(merged[1].external_id, "GHSA-2");
    }

    #[test]
    fn normalize_bridges_transitively_via_a_connecting_record() {
        // A shares CVE-X, B shares CVE-Y; C carries both and should fold all three.
        let a = record("GHSA-a", &["CVE-X"]);
        let b = record("GHSA-b", &["CVE-Y"]);
        let c = record("GHSA-c", &["CVE-X", "CVE-Y"]);
        let merged = normalize(vec![a, b, c]);
        assert_eq!(merged.len(), 1, "the connecting record unifies both groups");
        assert_eq!(merged[0].external_id, "GHSA-a");
        assert_eq!(merged[0].cve_ids, vec!["CVE-X", "CVE-Y"]);
    }

    #[test]
    fn is_fresh_boundary() {
        let meta = SecurityCacheMetadata {
            source: "osv".to_string(),
            dataset_version: "2024.10".to_string(),
            downloaded_at: 1_000,
            expires_at: 2_000,
        };
        assert!(meta.is_fresh(1_999), "just before expiry is fresh");
        assert!(!meta.is_fresh(2_000), "at the expiry instant is stale");
        assert!(!meta.is_fresh(2_001), "past expiry is stale");
    }

    #[test]
    fn records_serialize_camel_case() {
        let rec = record("GHSA-x", &["CVE-2024-0001"]);
        let json = serde_json::to_string(&rec).expect("serialize");
        assert!(
            json.contains("\"externalId\""),
            "field renamed to camelCase"
        );
        assert!(json.contains("\"cveIds\""));
        let round: SecurityKnowledgeRecord = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(round, rec);
    }

    #[test]
    fn cwe_entry_serializes_camel_case() {
        let entry = cwe("CWE-79").unwrap();
        let json = serde_json::to_string(entry).expect("serialize");
        assert!(json.contains("\"affectedTechnologies\""));
        assert!(json.contains("\"inTop25\""));
    }
}
