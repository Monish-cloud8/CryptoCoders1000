//! The attack-surface model: the evolving, evidence-backed representation of
//! the application under investigation.
//!
//! This is the first-class model the autonomous adversary loop reasons over.
//! It is *not* a fixed checklist. Discovery creates nodes only for surfaces it
//! actually finds evidence for (a manifest, a route, an upload handler, an
//! external HTTP call), and every node carries the evidence that justified it.
//! Two different applications therefore produce two different models.
//!
//! The model is deliberately optimistic about what it knows: a node starts
//! `Discovered`, moves to `Investigated` once a hypothesis about it has been
//! worked, and to `DeeplyInvestigated` / `RuntimeValidated` only when the
//! investigation earned that depth. `Unresolved` marks a surface the loop
//! could not finish. Coverage is derived from these states, never guessed.

use serde::{Deserialize, Serialize};

/// The kinds of surface an application can expose. Not every application has
/// every kind — discovery only creates the ones it finds evidence for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SurfaceKind {
    Application,
    Frontend,
    Backend,
    Api,
    Authentication,
    Authorization,
    Database,
    Filesystem,
    Uploads,
    ExternalServices,
    AiLlm,
    BackgroundWorkers,
    Queues,
    WebSockets,
    Cli,
    Configuration,
    BuildDeployment,
    Infrastructure,
    UserRoles,
    DataFlows,
    TrustBoundaries,
    InputSurfaces,
    SensitiveOperations,
    RuntimeBehavior,
}

impl SurfaceKind {
    /// Parses the bounded kind label an investigation agent may propose for a
    /// newly discovered branch. Unknown labels are rejected; the model never
    /// creates an invented surface kind from free text.
    pub fn from_label(raw: &str) -> Option<Self> {
        let normalized = raw.trim().to_ascii_lowercase().replace(['-', '_', ' '], "");
        Some(match normalized.as_str() {
            "application" => Self::Application,
            "frontend" => Self::Frontend,
            "backend" => Self::Backend,
            "api" => Self::Api,
            "authentication" | "auth" => Self::Authentication,
            "authorization" | "authz" => Self::Authorization,
            "database" | "db" => Self::Database,
            "filesystem" | "file" => Self::Filesystem,
            "uploads" | "upload" | "download" => Self::Uploads,
            "externalservices" | "external" => Self::ExternalServices,
            "aillm" | "ai" | "llm" => Self::AiLlm,
            "backgroundworkers" | "worker" => Self::BackgroundWorkers,
            "queues" | "queue" => Self::Queues,
            "websockets" | "websocket" => Self::WebSockets,
            "cli" => Self::Cli,
            "configuration" | "config" => Self::Configuration,
            "builddeployment" | "deployment" => Self::BuildDeployment,
            "infrastructure" | "infra" => Self::Infrastructure,
            "userroles" | "roles" => Self::UserRoles,
            "dataflows" | "dataflow" => Self::DataFlows,
            "trustboundaries" | "trustboundary" => Self::TrustBoundaries,
            "inputsurfaces" | "input" => Self::InputSurfaces,
            "sensitiveoperations" | "sensitive" => Self::SensitiveOperations,
            "runtimebehavior" | "runtime" => Self::RuntimeBehavior,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            SurfaceKind::Application => "Application",
            SurfaceKind::Frontend => "Frontend",
            SurfaceKind::Backend => "Backend",
            SurfaceKind::Api => "API",
            SurfaceKind::Authentication => "Authentication",
            SurfaceKind::Authorization => "Authorization",
            SurfaceKind::Database => "Database",
            SurfaceKind::Filesystem => "Filesystem",
            SurfaceKind::Uploads => "Upload / download",
            SurfaceKind::ExternalServices => "External services",
            SurfaceKind::AiLlm => "AI / LLM",
            SurfaceKind::BackgroundWorkers => "Background workers",
            SurfaceKind::Queues => "Queues",
            SurfaceKind::WebSockets => "WebSockets",
            SurfaceKind::Cli => "CLI",
            SurfaceKind::Configuration => "Configuration",
            SurfaceKind::BuildDeployment => "Build / deployment",
            SurfaceKind::Infrastructure => "Infrastructure",
            SurfaceKind::UserRoles => "User roles",
            SurfaceKind::DataFlows => "Data flows",
            SurfaceKind::TrustBoundaries => "Trust boundaries",
            SurfaceKind::InputSurfaces => "Input surfaces",
            SurfaceKind::SensitiveOperations => "Sensitive operations",
            SurfaceKind::RuntimeBehavior => "Runtime behavior",
        }
    }
}

/// How far the loop has taken a surface. Never upgraded without work being
/// done: `Investigated` requires a completed investigation touching the node,
/// `RuntimeValidated` requires evidence captured against a live target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SurfaceStatus {
    /// Seen in the model, nothing investigated yet.
    Discovered,
    /// At least one investigation touched this surface.
    Investigated,
    /// Multiple investigations or a deep trace have covered it.
    DeeplyInvestigated,
    /// Behaviour was validated against an authorized runtime target.
    RuntimeValidated,
    /// The loop tried but could not finish covering it.
    Unresolved,
}

/// One node in the attack-surface model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttackSurfaceNode {
    /// Stable id: `surface-001`, …
    pub id: String,
    pub kind: SurfaceKind,
    /// Short human label, e.g. "auth middleware".
    pub label: String,
    /// The evidence that justified this node: file paths, manifest entries,
    /// scanner names. A node with no evidence should not exist.
    pub evidence: Vec<String>,
    /// 0–100. How sure discovery is the surface is real.
    pub confidence: u8,
    pub status: SurfaceStatus,
    /// Ids of related nodes (trust boundaries, data flows, components).
    #[serde(default)]
    pub related: Vec<String>,
    pub created_at: u64,
}

impl AttackSurfaceNode {
    pub fn is_investigated(&self) -> bool {
        matches!(
            self.status,
            SurfaceStatus::Investigated
                | SurfaceStatus::DeeplyInvestigated
                | SurfaceStatus::RuntimeValidated
        )
    }
}

/// The full model for one investigation. Owned by the investigation state;
/// this module owns the shapes and the pure operations on them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AttackSurfaceModel {
    pub nodes: Vec<AttackSurfaceNode>,
    /// `(from, to)` edges, both node ids. Direction is meaningful where a data
    /// flow or trust boundary crosses it.
    #[serde(default)]
    pub edges: Vec<(String, String)>,
}

impl AttackSurfaceModel {
    /// Adds a node, or returns the existing one with the same `(kind, label)`.
    /// Evidence is unioned onto the existing node so repeated discovery never
    /// duplicates a surface.
    pub fn upsert(
        &mut self,
        kind: SurfaceKind,
        label: &str,
        evidence: &str,
        confidence: u8,
        created_at: u64,
    ) -> String {
        let existing = self
            .nodes
            .iter()
            .position(|n| n.kind == kind && n.label.eq_ignore_ascii_case(label));
        match existing {
            Some(index) => {
                let node = &mut self.nodes[index];
                if !node.evidence.iter().any(|e| e == evidence) {
                    node.evidence.push(evidence.to_string());
                }
                node.confidence = node.confidence.max(confidence);
                node.id.clone()
            }
            None => {
                let id = format!("surface-{:03}", self.nodes.len() + 1);
                self.nodes.push(AttackSurfaceNode {
                    id: id.clone(),
                    kind,
                    label: label.to_string(),
                    evidence: vec![evidence.to_string()],
                    confidence,
                    status: SurfaceStatus::Discovered,
                    related: Vec::new(),
                    created_at,
                });
                id
            }
        }
    }

    /// Adds a directed edge, deduplicated.
    pub fn link(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        if !self.edges.iter().any(|(a, b)| a == from && b == to) {
            self.edges.push((from.to_string(), to.to_string()));
        }
        for (a, b) in [(from, to)] {
            if let Some(node) = self.nodes.iter_mut().find(|n| n.id == *a) {
                if !node.related.contains(&b.to_string()) {
                    node.related.push(b.to_string());
                }
            }
        }
    }

    pub fn node(&self, id: &str) -> Option<&AttackSurfaceNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn node_mut(&mut self, id: &str) -> Option<&mut AttackSurfaceNode> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    /// Marks a surface and everything it links to as investigated. Used when an
    /// investigation resolves a hypothesis tied to `id`.
    pub fn mark_investigated(&mut self, id: &str) {
        if let Some(node) = self.node_mut(id) {
            if node.status == SurfaceStatus::Discovered {
                node.status = SurfaceStatus::Investigated;
            }
        }
    }

    pub fn mark_deeply_investigated(&mut self, id: &str) {
        if let Some(node) = self.node_mut(id) {
            if matches!(
                node.status,
                SurfaceStatus::Discovered | SurfaceStatus::Investigated
            ) {
                node.status = SurfaceStatus::DeeplyInvestigated;
            }
        }
    }

    pub fn mark_runtime_validated(&mut self, id: &str) {
        if let Some(node) = self.node_mut(id) {
            node.status = SurfaceStatus::RuntimeValidated;
        }
    }

    pub fn mark_unresolved(&mut self, id: &str) {
        if let Some(node) = self.node_mut(id) {
            if !node.is_investigated() {
                node.status = SurfaceStatus::Unresolved;
            }
        }
    }

    /// Coverage counts derived from node states — the honest numbers the
    /// report shows. These mean "how much of the discovered surface was
    /// investigated", never "how secure the app is".
    pub fn coverage(&self) -> SurfaceCoverage {
        let discovered = self.nodes.len() as u32;
        let investigated = self.nodes.iter().filter(|n| n.is_investigated()).count() as u32;
        let deeply = self
            .nodes
            .iter()
            .filter(|n| {
                matches!(
                    n.status,
                    SurfaceStatus::DeeplyInvestigated | SurfaceStatus::RuntimeValidated
                )
            })
            .count() as u32;
        let runtime_validated = self
            .nodes
            .iter()
            .filter(|n| n.status == SurfaceStatus::RuntimeValidated)
            .count() as u32;
        let unresolved = self
            .nodes
            .iter()
            .filter(|n| n.status == SurfaceStatus::Unresolved)
            .count() as u32;
        SurfaceCoverage {
            discovered,
            investigated,
            deeply_investigated: deeply,
            runtime_validated,
            unresolved,
        }
    }
}

/// The coverage report. Percentages are derived by the frontend; the raw
/// counts live here so nothing is fabricated.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceCoverage {
    pub discovered: u32,
    pub investigated: u32,
    pub deeply_investigated: u32,
    pub runtime_validated: u32,
    pub unresolved: u32,
}

/// A deterministic signal found in the project: one concrete fact about the
/// codebase that justifies a surface node or seeds a hypothesis. Signals come
/// from pattern-matching real file contents, never from a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Signal {
    /// A stable kind: `route`, `upload`, `auth`, `db`, `external-http`,
    /// `eval`, `file-op`, `websocket`, `worker`, `cli`, `config`, `secret`.
    pub kind: String,
    /// Project-relative file the signal came from.
    pub file: String,
    /// A short, redacted excerpt or description. Bounded.
    pub detail: String,
}

impl Signal {
    /// Which surface kind a signal most directly evidences.
    pub fn surface_kind(&self) -> Option<SurfaceKind> {
        match self.kind.as_str() {
            "route" | "websocket" => Some(SurfaceKind::Api),
            "upload" | "file-op" => Some(SurfaceKind::Uploads),
            "auth" => Some(SurfaceKind::Authentication),
            "db" => Some(SurfaceKind::Database),
            "external-http" => Some(SurfaceKind::ExternalServices),
            "eval" | "exec" | "deserialize" => Some(SurfaceKind::SensitiveOperations),
            "worker" | "queue" => Some(SurfaceKind::BackgroundWorkers),
            "cli" => Some(SurfaceKind::Cli),
            "config" => Some(SurfaceKind::Configuration),
            "secret" => Some(SurfaceKind::Configuration),
            _ => None,
        }
    }

    /// A short hypothesis seed derived from the signal, or `None` when the
    /// signal alone does not warrant one. These are seeds, not a checklist:
    /// the loop is free to pursue, drop, or deepen them from evidence.
    pub fn hypothesis_seed(&self) -> Option<&'static str> {
        match self.kind.as_str() {
            "upload" => Some(
                "The upload path may not validate file type, size or storage location, exposing an unsafe trust boundary.",
            ),
            "auth" => Some(
                "Authentication logic may be missing, bypassable, or enforced only in the client.",
            ),
            "db" => Some(
                "Database access may concatenate untrusted input into queries instead of using bound parameters.",
            ),
            "external-http" => Some(
                "A server-side request to a user-influenced destination may allow SSRF or reach internal services.",
            ),
            "eval" => Some(
                "Untrusted input may reach a dynamic code evaluation sink.",
            ),
            "exec" => Some(
                "Untrusted input may be incorporated into an OS command.",
            ),
            "deserialize" => Some(
                "Untrusted data may be deserialized without a type allowlist.",
            ),
            "file-op" => Some(
                "A file path built from untrusted input may escape its intended directory.",
            ),
            "secret" => Some(
                "A value matching a secret pattern is committed to the project and may be live.",
            ),
            _ => None,
        }
    }
}

/// Deterministic signal detection over a bounded set of source files.
///
/// `read` returns a file's text (or `None` when it cannot be read). The scan
/// is pattern-based and bounded per file; it is a *seed* for the autonomous
/// loop, never a verdict. Everything it reports is a real substring match on
/// real file contents.
pub fn detect_signals(files: &[String], read: &dyn Fn(&str) -> Option<String>) -> Vec<Signal> {
    let mut signals = Vec::new();
    for file in files {
        let Some(text) = read(file) else {
            continue;
        };
        // Bound the text we inspect per file.
        let capped: String = text.chars().take(64_000).collect();
        let lower = capped.to_ascii_lowercase();
        collect_signals(file, &lower, &mut signals);
    }
    signals
}

fn collect_signals(file: &str, lower: &str, out: &mut Vec<Signal>) {
    // Routes / endpoints.
    for needle in [
        "app.get(",
        "app.post(",
        "app.put(",
        "app.delete(",
        "app.patch(",
        "router.get(",
        "router.post(",
        "router.put(",
        "router.delete(",
        "@app.route(",
        "@router.",
        "@get(",
        "@post(",
        "route(",
        "handler(",
        "endpoint(",
    ] {
        if lower.contains(needle) {
            push_signal(out, "route", file, needle);
            break;
        }
    }
    // Uploads.
    for needle in [
        "multer",
        "multipart",
        "upload",
        "formidable",
        "file.filename",
        "writefile",
    ] {
        if lower.contains(needle) {
            push_signal(out, "upload", file, needle);
            break;
        }
    }
    // Authentication.
    for needle in [
        "passport",
        "next-auth",
        "authrequired",
        "requireauth",
        "requirelogin",
        "@login_required",
        "verifytoken",
        "jwt.verify",
        "session",
        "authorization",
    ] {
        if lower.contains(needle) {
            push_signal(out, "auth", file, needle);
            break;
        }
    }
    // Database access.
    for needle in [
        "connection.query",
        "db.query",
        "pool.query",
        "query(",
        "execute(",
        "cursor.execute",
        "select * from",
        "insert into",
        "update ",
        "delete from",
        "orm",
        "prisma",
        "sequelize",
        "sqlalchemy",
    ] {
        if lower.contains(needle) {
            push_signal(out, "db", file, needle);
            break;
        }
    }
    // External HTTP.
    for needle in [
        "fetch(",
        "axios.",
        "https.get",
        "http.get",
        "requests.get",
        "requests.post",
        "urllib",
        "httpx",
        "superagent",
        "got(",
    ] {
        if lower.contains(needle) {
            push_signal(out, "external-http", file, needle);
            break;
        }
    }
    // Dynamic evaluation.
    for needle in [
        "eval(",
        "new function(",
        "child_process",
        "exec(",
        "spawn(",
        "system(",
        "popen",
    ] {
        if lower.contains(needle) {
            let kind = if lower.contains("eval(") || lower.contains("new function(") {
                "eval"
            } else {
                "exec"
            };
            push_signal(out, kind, file, needle);
            break;
        }
    }
    // Deserialization.
    for needle in [
        "pickle.",
        "unserialize",
        "objectinputstream",
        "yaml.load",
        "json.loads",
    ] {
        if lower.contains(needle) {
            push_signal(out, "deserialize", file, needle);
            break;
        }
    }
    // File operations.
    for needle in [
        "readfile",
        "writefile",
        "open(",
        "path.join",
        "path.resolve",
        "fs.read",
        "fs.write",
    ] {
        if lower.contains(needle) {
            push_signal(out, "file-op", file, needle);
            break;
        }
    }
    // WebSockets.
    for needle in ["websocket", "socket.io", "ws://", "wss://", "onmessage"] {
        if lower.contains(needle) {
            push_signal(out, "websocket", file, needle);
            break;
        }
    }
    // Background workers / queues.
    for needle in [
        "bull",
        "queue",
        "celery",
        "sidekiq",
        "worker",
        "cron",
        "setinterval",
        "job(",
    ] {
        if lower.contains(needle) {
            push_signal(out, "worker", file, needle);
            break;
        }
    }
    // CLI entrypoints.
    for needle in [
        "argparse",
        "clap",
        "commander",
        "yargs",
        "process.argv",
        "sys.argv",
    ] {
        if lower.contains(needle) {
            push_signal(out, "cli", file, needle);
            break;
        }
    }
    // Secret-looking values.
    if lower.contains("sk-")
        || lower.contains("api_key")
        || lower.contains("api-key")
        || lower.contains("secret")
        || lower.contains("password")
        || lower.contains("token")
    {
        push_signal(out, "secret", file, "secret-like token");
    }
}

fn push_signal(out: &mut Vec<Signal>, kind: &str, file: &str, detail: &str) {
    // Keep the signal list bounded: one signal per (kind, file).
    if out.iter().any(|s| s.kind == kind && s.file == file) {
        return;
    }
    out.push(Signal {
        kind: kind.to_string(),
        file: file.to_string(),
        detail: detail.to_string(),
    });
}

/// Builds the initial attack-surface model from the deterministic project
/// profile and a set of signals. The profile provides the coarse component
/// model; signals add specific surfaces (uploads, external services, …) with
/// file-level evidence.
pub fn model_from_profile(
    profile: &super::discovery::ProjectProfile,
    signals: &[Signal],
    created_at: u64,
) -> AttackSurfaceModel {
    let mut model = AttackSurfaceModel::default();
    let mut app = model.upsert(
        SurfaceKind::Application,
        "Application",
        "project root",
        100,
        created_at,
    );

    if profile.has_frontend {
        let id = model.upsert(
            SurfaceKind::Frontend,
            "Frontend",
            "frontend framework detected",
            90,
            created_at,
        );
        model.link(&app, &id);
    }
    if profile.has_backend || profile.has_api {
        let id = model.upsert(
            SurfaceKind::Backend,
            "Backend",
            "server framework detected",
            90,
            created_at,
        );
        model.link(&app, &id);
    }
    if profile.has_api {
        let id = model.upsert(
            SurfaceKind::Api,
            "API",
            "API framework detected",
            90,
            created_at,
        );
        model.link(&app, &id);
    }
    if profile.has_authentication {
        let id = model.upsert(
            SurfaceKind::Authentication,
            "Authentication",
            "auth dependency detected",
            90,
            created_at,
        );
        model.link(&app, &id);
        // Authentication almost always implies authorization and user roles.
        let authz = model.upsert(
            SurfaceKind::Authorization,
            "Authorization",
            "auth dependency detected",
            70,
            created_at,
        );
        model.link(&id, &authz);
        let roles = model.upsert(
            SurfaceKind::UserRoles,
            "User roles",
            "auth dependency detected",
            60,
            created_at,
        );
        model.link(&id, &roles);
    }
    if profile.has_database {
        let id = model.upsert(
            SurfaceKind::Database,
            "Database",
            "database dependency detected",
            90,
            created_at,
        );
        model.link(&app, &id);
    }
    if profile.has_ai {
        let id = model.upsert(
            SurfaceKind::AiLlm,
            "AI / LLM",
            "AI SDK dependency detected",
            90,
            created_at,
        );
        model.link(&app, &id);
    }
    if profile.has_containers || profile.has_infrastructure {
        let id = model.upsert(
            SurfaceKind::Infrastructure,
            "Infrastructure",
            "containers or IaC detected",
            90,
            created_at,
        );
        model.link(&app, &id);
    }
    if profile.has_mobile {
        let id = model.upsert(
            SurfaceKind::RuntimeBehavior,
            "Mobile runtime",
            "mobile project files detected",
            70,
            created_at,
        );
        model.link(&app, &id);
    }

    // Signal-driven surfaces.
    for signal in signals {
        if let Some(kind) = signal.surface_kind() {
            let node_id = model.upsert(kind, kind.label(), &signal.file, 80, created_at);
            // Trust boundary / data flow edges to the component that holds it.
            let component = model
                .nodes
                .iter()
                .find(|n| n.id == node_id || n.related.contains(&node_id))
                .map(|n| n.id.clone())
                .unwrap_or_else(|| app.clone());
            model.link(&app, &node_id);
            if node_id != component {
                model.link(&node_id, &component);
            }
        }
    }

    // Every application has input surfaces and a trust boundary at the edge.
    if !model
        .nodes
        .iter()
        .any(|n| n.kind == SurfaceKind::InputSurfaces)
    {
        let inputs = model.upsert(
            SurfaceKind::InputSurfaces,
            "Input surfaces",
            "any application accepts input",
            50,
            created_at,
        );
        model.link(&app, &inputs);
    }
    if !model
        .nodes
        .iter()
        .any(|n| n.kind == SurfaceKind::TrustBoundaries)
    {
        let boundary = model.upsert(
            SurfaceKind::TrustBoundaries,
            "Trust boundaries",
            "client/server and service boundaries",
            50,
            created_at,
        );
        model.link(&app, &boundary);
    }

    let _ = &mut app;
    model
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proofcheck::discovery::{ProjectProfile, ProjectType};

    fn profile() -> ProjectProfile {
        ProjectProfile {
            project_type: ProjectType::ApiService,
            frameworks: vec!["Express".into()],
            languages: vec!["TypeScript".into()],
            package_managers: vec!["npm".into()],
            has_backend: true,
            has_frontend: false,
            has_database: true,
            has_api: true,
            has_authentication: true,
            has_ai: false,
            has_containers: false,
            has_infrastructure: false,
            has_mobile: false,
            is_git_repo: true,
            is_empty: false,
            manifests: vec!["package.json".into()],
            evidence: vec![],
            discovery: Default::default(),
        }
    }

    fn empty_profile() -> ProjectProfile {
        ProjectProfile {
            project_type: ProjectType::Unknown,
            frameworks: vec![],
            languages: vec![],
            package_managers: vec![],
            has_backend: false,
            has_frontend: false,
            has_database: false,
            has_api: false,
            has_authentication: false,
            has_ai: false,
            has_containers: false,
            has_infrastructure: false,
            has_mobile: false,
            is_git_repo: false,
            is_empty: true,
            manifests: vec![],
            evidence: vec![],
            discovery: Default::default(),
        }
    }

    #[test]
    fn model_reflects_the_profile() {
        let model = model_from_profile(&profile(), &[], 1);
        assert!(model.nodes.iter().any(|n| n.kind == SurfaceKind::Backend));
        assert!(model.nodes.iter().any(|n| n.kind == SurfaceKind::Database));
        assert!(model
            .nodes
            .iter()
            .any(|n| n.kind == SurfaceKind::Authentication));
        assert!(model
            .nodes
            .iter()
            .any(|n| n.kind == SurfaceKind::Authorization));
        // An application without AI has no AI node.
        assert!(!model.nodes.iter().any(|n| n.kind == SurfaceKind::AiLlm));
        // Input surfaces and trust boundaries are universal.
        assert!(model
            .nodes
            .iter()
            .any(|n| n.kind == SurfaceKind::InputSurfaces));
        assert!(model
            .nodes
            .iter()
            .any(|n| n.kind == SurfaceKind::TrustBoundaries));
    }

    #[test]
    fn empty_project_gets_only_universal_surfaces() {
        let model = model_from_profile(&empty_profile(), &[], 1);
        // No component nodes beyond the universal ones.
        assert!(!model.nodes.iter().any(|n| n.kind == SurfaceKind::Backend));
        assert!(!model.nodes.iter().any(|n| n.kind == SurfaceKind::Database));
        assert!(model
            .nodes
            .iter()
            .any(|n| n.kind == SurfaceKind::Application));
    }

    #[test]
    fn signals_add_specific_surfaces_with_evidence() {
        let signals = vec![
            Signal {
                kind: "upload".into(),
                file: "src/upload.ts".into(),
                detail: "multer".into(),
            },
            Signal {
                kind: "external-http".into(),
                file: "src/proxy.ts".into(),
                detail: "fetch(".into(),
            },
        ];
        let model = model_from_profile(&profile(), &signals, 5);
        let uploads = model
            .nodes
            .iter()
            .find(|n| n.kind == SurfaceKind::Uploads)
            .expect("uploads surface from signal");
        assert!(uploads.evidence.iter().any(|e| e == "src/upload.ts"));
        let external = model
            .nodes
            .iter()
            .find(|n| n.kind == SurfaceKind::ExternalServices)
            .expect("external services surface from signal");
        assert!(external.evidence.iter().any(|e| e == "src/proxy.ts"));
    }

    #[test]
    fn upsert_deduplicates_by_kind_and_label() {
        let mut model = AttackSurfaceModel::default();
        let a = model.upsert(SurfaceKind::Api, "API", "file-a", 80, 1);
        let b = model.upsert(SurfaceKind::Api, "API", "file-b", 90, 2);
        assert_eq!(a, b, "same kind+label reuses the node");
        assert_eq!(model.nodes.len(), 1);
        assert_eq!(model.nodes[0].evidence.len(), 2, "evidence is unioned");
        assert_eq!(model.nodes[0].confidence, 90, "confidence is maxed");
    }

    #[test]
    fn coverage_counts_by_state() {
        let mut model = AttackSurfaceModel::default();
        let a = model.upsert(SurfaceKind::Api, "API", "x", 80, 1);
        let b = model.upsert(SurfaceKind::Database, "DB", "y", 80, 1);
        let c = model.upsert(SurfaceKind::Uploads, "Uploads", "z", 80, 1);
        model.mark_investigated(&a);
        model.mark_deeply_investigated(&b);
        model.mark_unresolved(&c);
        let cov = model.coverage();
        assert_eq!(cov.discovered, 3);
        assert_eq!(cov.investigated, 2, "a and b are investigated");
        assert_eq!(cov.deeply_investigated, 1);
        assert_eq!(cov.unresolved, 1);
        assert_eq!(cov.runtime_validated, 0);
    }

    #[test]
    fn detect_signals_finds_routes_uploads_and_secrets() {
        let files = vec![
            "src/server.ts".to_string(),
            "src/upload.ts".to_string(),
            "src/config.ts".to_string(),
        ];
        let read = |path: &str| -> Option<String> {
            match path {
                "src/server.ts" => Some("app.get('/users', handler)".to_string()),
                "src/upload.ts" => Some("multer({ dest: '/tmp' })".to_string()),
                "src/config.ts" => Some("const key = 'sk-1234567890abcdef'".to_string()),
                _ => None,
            }
        };
        let signals = detect_signals(&files, &read);
        assert!(signals
            .iter()
            .any(|s| s.kind == "route" && s.file == "src/server.ts"));
        assert!(signals
            .iter()
            .any(|s| s.kind == "upload" && s.file == "src/upload.ts"));
        assert!(signals
            .iter()
            .any(|s| s.kind == "secret" && s.file == "src/config.ts"));
    }

    #[test]
    fn signals_are_deduped_per_kind_and_file() {
        let files = vec!["src/server.ts".to_string()];
        let read = |_: &str| -> Option<String> {
            Some("app.get('/a');\napp.post('/b');\napp.put('/c');".to_string())
        };
        let signals = detect_signals(&files, &read);
        let routes: Vec<&Signal> = signals.iter().filter(|s| s.kind == "route").collect();
        assert_eq!(routes.len(), 1, "one route signal per file");
    }

    #[test]
    fn hypothesis_seeds_exist_for_high_value_signals() {
        assert!(Signal {
            kind: "upload".into(),
            file: "x".into(),
            detail: "y".into()
        }
        .hypothesis_seed()
        .is_some());
        assert!(Signal {
            kind: "eval".into(),
            file: "x".into(),
            detail: "y".into()
        }
        .hypothesis_seed()
        .is_some());
        // A route alone is not a weakness — no seed.
        assert!(Signal {
            kind: "route".into(),
            file: "x".into(),
            detail: "y".into()
        }
        .hypothesis_seed()
        .is_none());
    }
}
