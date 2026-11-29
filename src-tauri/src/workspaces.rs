//! Saved workspace configurations: a terminal grid and the runtime assigned to
//! each pane.
//!
//! A configuration describes *what could be launched*, never anything running.
//! It holds no process id, no PTY handle, no transcript, no terminal output and
//! no credential — `assert_no_runtime_state` is the test that keeps it that way.
//! `auto_start` exists so the shape is stable when parallel sessions arrive; it
//! is forced to false here and the renderer cannot set it.
//!
//! Everything lives in FlagForge AI's own app data, beside the rest of the
//! workspace. Nothing is ever written into a user's project folder.

use crate::records::Workspace;
use crate::runtime;
use crate::store::{now_millis, unique_id};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Bumped when the saved shape changes. Read back through `serde(default)`, so
/// a configuration written by an older build still loads. 2 added the
/// concurrency policy; a version-1 record loads with [`legacy_policy`].
pub const SETUP_VERSION: u32 = 3;

/// Conservative fallback while native capacity is unavailable. The effective
/// limit is computed per machine from the session manager's capacity estimate.
pub const MAX_TERMINALS: u32 = 16;
pub const MAX_ROWS: u32 = 64;
pub const MAX_COLUMNS: u32 = 64;

fn terminal_capacity() -> u32 {
    crate::session::machine_session_capacity()
}

pub fn max_terminals() -> u32 {
    MAX_TERMINALS.max(terminal_capacity())
}

const MAX_NAME_CHARS: usize = 80;

/// Optional and purely descriptive: nothing routes work by role yet.
const ROLES: &[&str] = &["planner", "builder", "tester", "reviewer", "general"];

/// How many sessions a workspace may run at once, and whether it starts them.
///
/// A saved workspace from before this existed gets [`legacy_policy`]: one
/// session, no automatic start. That is what those workspaces actually ran
/// under, so loading one changes nothing about how it behaves.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceConcurrencyPolicy {
    pub maximum_concurrent_sessions: u32,
    /// Whether Create-and-start was chosen. Never acted on at app launch — a
    /// reopened workspace always waits for a click.
    pub auto_start_assigned_terminals: bool,
    pub startup_mode: StartupMode,
    pub startup_delay_ms: u32,
    pub stop_all_on_workspace_close: bool,
    pub isolation_mode: IsolationMode,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StartupMode {
    Manual,
    Sequential,
    Parallel,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum IsolationMode {
    /// Every session runs in the selected project folder. Agents can edit the
    /// same files; FlagForge AI says so rather than implying isolation.
    SharedProjectFolder,
    /// Reserved. Refused by [`validate_policy`] until it actually exists.
    GitWorktree,
}

/// Longest stagger accepted between launches, so a draft cannot ask FlagForge AI
/// to sit in a startup loop for minutes.
const MAX_STARTUP_DELAY_MS: u32 = 5_000;

/// What a workspace saved before concurrency existed was really running under.
fn legacy_policy() -> WorkspaceConcurrencyPolicy {
    WorkspaceConcurrencyPolicy {
        maximum_concurrent_sessions: 1,
        auto_start_assigned_terminals: false,
        startup_mode: StartupMode::Manual,
        startup_delay_ms: 0,
        stop_all_on_workspace_close: false,
        isolation_mode: IsolationMode::SharedProjectFolder,
    }
}

fn validate_policy(policy: &WorkspaceConcurrencyPolicy, terminal_count: u32) -> Result<(), String> {
    if policy.maximum_concurrent_sessions == 0 {
        return Err("A workspace must allow at least one session.".to_string());
    }
    if policy.maximum_concurrent_sessions > max_terminals() {
        return Err(format!(
            "This computer supports at most {} terminal sessions at once.",
            max_terminals()
        ));
    }
    if policy.maximum_concurrent_sessions > terminal_count {
        return Err("A workspace cannot allow more sessions than it has panes.".to_string());
    }
    if policy.startup_delay_ms > MAX_STARTUP_DELAY_MS {
        return Err(format!(
            "The startup stagger may be at most {MAX_STARTUP_DELAY_MS} ms."
        ));
    }
    if policy.isolation_mode == IsolationMode::GitWorktree {
        return Err(
            "Git worktree isolation is coming in the next isolation milestone.".to_string(),
        );
    }
    // A workspace that starts nothing automatically has nothing to order.
    if policy.auto_start_assigned_terminals && policy.startup_mode == StartupMode::Manual {
        return Err("Choose sequential or parallel startup to start terminals.".to_string());
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceLayoutConfiguration {
    /// The preset the user picked, or `custom`. Descriptive only — `rows`,
    /// `columns` and `terminal_count` are what the grid is built from.
    pub preset_id: String,
    pub rows: u32,
    pub columns: u32,
    pub terminal_count: u32,
    pub custom: bool,
    /// Pane width fractions, or empty for an even split.
    #[serde(default)]
    pub pane_sizes: Vec<f64>,
}

/// One pane of the saved grid. `runtime_id` is `None` for an unassigned pane.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TerminalConfiguration {
    pub id: String,
    pub pane_id: String,
    pub position: u32,
    pub runtime_id: Option<String>,
    pub role: Option<String>,
    pub display_name: String,
    /// Always false in this milestone. Never taken from the renderer.
    pub auto_start: bool,
    /// The folder this pane starts in. `None` means the project root. Saved
    /// panes from before this existed load as `None`, which is where they
    /// always started.
    #[serde(default)]
    pub working_dir: Option<String>,
    pub created_at: u64,
}

/// Product surface that owns a persisted workspace.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProductMode {
    #[default]
    ProofSpace,
    ProofSwarm,
}

/// Worker capabilities remain exclusive to ProofSpace until ProofSwarm's
/// execution milestone exists.
pub fn supports_worker_execution(mode: ProductMode) -> bool {
    mode == ProductMode::ProofSpace
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceConfiguration {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub last_opened_at: u64,
    /// Legacy workspaces predate dual mode and therefore belong to ProofSpace.
    #[serde(default)]
    pub product_mode: ProductMode,
    pub layout: WorkspaceLayoutConfiguration,
    pub terminals: Vec<TerminalConfiguration>,
    pub setup_version: u32,
    /// Absent in workspaces saved before concurrency existed: those load as
    /// one session, manual start, which is exactly what they ran under.
    #[serde(default = "legacy_policy")]
    pub concurrency: WorkspaceConcurrencyPolicy,
}

/* --- what the renderer may send --- */

/// Untrusted. Every field is re-checked in [`create`]; `auto_start` and every id
/// are deliberately absent, so neither can be chosen from the renderer.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDraft {
    pub name: String,
    pub layout: WorkspaceLayoutConfiguration,
    pub terminals: Vec<TerminalDraft>,
    /// Omitted by an older renderer, which had no concurrency to describe.
    #[serde(default = "legacy_policy")]
    pub concurrency: WorkspaceConcurrencyPolicy,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalDraft {
    #[serde(default)]
    pub runtime_id: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    /// Omitted by a renderer that never asked: the pane starts in the project.
    #[serde(default)]
    pub working_dir: Option<String>,
}

fn clean_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("A workspace needs a name.".to_string());
    }
    if trimmed.chars().count() > MAX_NAME_CHARS {
        return Err(format!(
            "A workspace name may be at most {MAX_NAME_CHARS} characters."
        ));
    }
    Ok(trimmed.to_string())
}

/// Whether FlagForge AI knows how to launch this runtime *at all*. Readiness is
/// deliberately not checked here: a saved configuration outlives an install, and
/// `session::plan_launch` re-checks readiness at the moment a session starts.
fn is_known_runtime(runtime_id: &str) -> bool {
    runtime::launch_args(runtime_id).is_some()
}

/// Whether `claimed` is an existing, readable directory inside `project_root`.
///
/// Returns the canonical absolute path. Both sides are canonicalized first, so
/// a symlink pointing out of the project is caught here, not at launch.
pub fn validate_inside_project(project_root: &Path, claimed: &str) -> Result<String, String> {
    let trimmed = claimed.trim();
    if trimmed.is_empty() {
        return Err("No folder was selected.".to_string());
    }
    let claimed_path = Path::new(trimmed);
    if !claimed_path.is_absolute() {
        return Err("The folder must be named by its full path.".to_string());
    }
    let canonical_root = std::fs::canonicalize(project_root)
        .map_err(|_| "The project folder no longer exists or cannot be reached.".to_string())?;
    let canonical = std::fs::canonicalize(claimed_path)
        .map_err(|_| "That folder no longer exists or cannot be reached.".to_string())?;
    if !canonical.is_dir() {
        return Err("That path is not a folder.".to_string());
    }
    std::fs::read_dir(&canonical)
        .map_err(|_| "FlagForge AI does not have permission to read that folder.".to_string())?;
    if !canonical.starts_with(&canonical_root) {
        return Err("That folder is not inside this workspace's project.".to_string());
    }
    Ok(canonical.to_string_lossy().into_owned())
}

/// Normalizes a renderer-supplied directory: empty means the project root.
fn normalize_working_dir(
    project_root: &Path,
    working_dir: Option<&str>,
) -> Result<Option<String>, String> {
    match working_dir.map(str::trim) {
        None | Some("") => Ok(None),
        Some(claimed) => Ok(Some(validate_inside_project(project_root, claimed)?)),
    }
}

fn validate_layout(layout: &WorkspaceLayoutConfiguration, terminals: usize) -> Result<(), String> {
    if layout.rows == 0 || layout.rows > MAX_ROWS {
        return Err(format!("A workspace may have 1 to {MAX_ROWS} rows."));
    }
    if layout.columns == 0 || layout.columns > MAX_COLUMNS {
        return Err(format!("A workspace may have 1 to {MAX_COLUMNS} columns."));
    }
    if layout.terminal_count == 0 || layout.terminal_count > max_terminals() {
        return Err(format!(
            "A workspace runs 1 to {} terminals. This one asks for {}.",
            max_terminals(),
            layout.terminal_count
        ));
    }
    if layout.terminal_count as usize != terminals {
        return Err("The terminal count does not match the panes described.".to_string());
    }
    if layout.terminal_count > layout.rows * layout.columns {
        return Err("The grid is too small for that many terminal panes.".to_string());
    }
    if !layout.pane_sizes.is_empty() {
        if layout.pane_sizes.len() != terminals {
            return Err("Pane sizes must cover every terminal pane.".to_string());
        }
        if !layout
            .pane_sizes
            .iter()
            .all(|size| size.is_finite() && *size > 0.0)
        {
            return Err("Pane sizes must be positive numbers.".to_string());
        }
    }
    Ok(())
}

/// Builds the saved panes. Ids are minted once, here, and never regenerated.
fn build_terminals(
    drafts: &[TerminalDraft],
    workspace_id: &str,
    project_root: &Path,
    now: u64,
) -> Result<Vec<TerminalConfiguration>, String> {
    drafts
        .iter()
        .enumerate()
        .map(|(index, draft)| {
            let runtime_id = match draft.runtime_id.as_deref().map(str::trim) {
                None | Some("") => None,
                Some(id) if is_known_runtime(id) => Some(id.to_string()),
                Some(id) => return Err(format!("`{id}` is not a supported runtime.")),
            };
            let role = match draft.role.as_deref().map(str::trim) {
                None | Some("") => None,
                Some(role) if ROLES.contains(&role) => Some(role.to_string()),
                Some(role) => return Err(format!("`{role}` is not a supported agent role.")),
            };
            let display_name = draft
                .display_name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(clean_name)
                .transpose()?
                .unwrap_or_else(|| format!("Terminal {}", index + 1));
            let working_dir = normalize_working_dir(project_root, draft.working_dir.as_deref())?;

            Ok(TerminalConfiguration {
                id: format!("trm_{workspace_id}_{index}"),
                pane_id: format!("pane_{index}"),
                position: index as u32,
                runtime_id,
                role,
                display_name,
                // Never from the draft: this milestone starts nothing by itself.
                auto_start: false,
                working_dir,
                created_at: now,
            })
        })
        .collect()
}

/// Saves a new configuration. Creates no process, reads no project file and
/// writes nothing outside FlagForge AI's own app data.
pub fn create(
    workspace: &mut Workspace,
    project_id: &str,
    draft: &WorkspaceDraft,
) -> Result<WorkspaceConfiguration, String> {
    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == project_id)
        .ok_or_else(|| "That project is not in this workspace.".to_string())?;
    let project_root = PathBuf::from(&project.canonical_path);

    let name = clean_name(&draft.name)?;
    validate_layout(&draft.layout, draft.terminals.len())?;
    validate_policy(&draft.concurrency, draft.layout.terminal_count)?;

    let now = now_millis();
    let id = unique_id("wsc");
    let terminals = build_terminals(&draft.terminals, &id, &project_root, now)?;

    let configuration = WorkspaceConfiguration {
        id,
        project_id: project_id.to_string(),
        name,
        created_at: now,
        updated_at: now,
        last_opened_at: now,
        product_mode: ProductMode::ProofSpace,
        layout: draft.layout.clone(),
        terminals,
        setup_version: SETUP_VERSION,
        concurrency: draft.concurrency.clone(),
    };

    workspace
        .workspace_configurations
        .push(configuration.clone());
    Ok(configuration)
}

/// Creates one independent ProofSwarm workspace for a project.
///
/// It deliberately has no terminal panes. The concurrency value is only the
/// upper bound the planner uses while sizing a future team; this foundation
/// never allocates a pane or starts a worker process.
pub fn open_proofswarm(
    workspace: &mut Workspace,
    project_id: &str,
) -> Result<WorkspaceConfiguration, String> {
    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == project_id)
        .ok_or_else(|| "That project is not in this workspace.".to_string())?;

    let now = now_millis();
    let id = unique_id("sww");
    let existing_names: BTreeSet<_> = workspace
        .workspace_configurations
        .iter()
        .filter(|entry| {
            entry.project_id == project_id && entry.product_mode == ProductMode::ProofSwarm
        })
        .map(|entry| entry.name.as_str())
        .collect();
    let base_name = format!("{} ProofSwarm", project.name);
    let name = if !existing_names.contains(base_name.as_str()) {
        base_name
    } else {
        let ordinal = (2..)
            .find(|ordinal| !existing_names.contains(format!("{base_name} {ordinal}").as_str()))
            .expect("the finite workspace list always has a free display suffix");
        format!("{base_name} {ordinal}")
    };
    let configuration = WorkspaceConfiguration {
        id,
        project_id: project_id.to_string(),
        name,
        created_at: now,
        updated_at: now,
        last_opened_at: now,
        product_mode: ProductMode::ProofSwarm,
        layout: WorkspaceLayoutConfiguration {
            preset_id: "proofswarm-planning".to_string(),
            rows: 0,
            columns: 0,
            terminal_count: 0,
            custom: false,
            pane_sizes: Vec::new(),
        },
        terminals: Vec::new(),
        setup_version: SETUP_VERSION,
        concurrency: WorkspaceConcurrencyPolicy {
            maximum_concurrent_sessions: max_terminals(),
            auto_start_assigned_terminals: false,
            startup_mode: StartupMode::Manual,
            startup_delay_ms: 0,
            stop_all_on_workspace_close: false,
            isolation_mode: IsolationMode::SharedProjectFolder,
        },
    };
    workspace
        .workspace_configurations
        .push(configuration.clone());
    Ok(configuration)
}

/// Brings saved workspace policies up to the current ceiling without changing
/// the number, runtime, or ownership of any existing pane.
///
/// ProofSwarm planning workspaces written by older builds carried the old
/// six/eight-session service limit even though session admission is global.
/// The migration is idempotent and reports whether the caller must persist it.
pub fn migrate_saved_configurations(workspace: &mut Workspace) -> bool {
    let mut changed = false;
    for configuration in &mut workspace.workspace_configurations {
        let previous_setup_version = configuration.setup_version;
        if configuration.setup_version < SETUP_VERSION {
            configuration.setup_version = SETUP_VERSION;
            changed = true;
        }
        // Version 2's renderer silently clamped every grid to eight even when
        // it saved 9–16 panes. No concurrency preference was exposed, so this
        // exact shape is always the stale clamp rather than user intent.
        if previous_setup_version == 2
            && configuration.layout.terminal_count > 8
            && configuration.concurrency.maximum_concurrent_sessions == 8
        {
            configuration.concurrency.maximum_concurrent_sessions =
                configuration.layout.terminal_count.min(max_terminals());
            changed = true;
        }
        if configuration.product_mode == ProductMode::ProofSwarm
            && configuration.concurrency.maximum_concurrent_sessions != max_terminals()
        {
            configuration.concurrency.maximum_concurrent_sessions = max_terminals();
            changed = true;
        }
    }
    changed
}

/// The grid that holds `count` panes, growing the one the user chose as little
/// as possible.
///
/// A grid that already fits is left exactly as it is: adding a seventh pane to
/// a 3×3 must not rearrange the six that are already on screen. When it does
/// not fit, a column is added before a row, because a terminal reads better
/// wide than tall — so 2×3 becomes 2×4 rather than 3×3.
fn fit_grid(rows: u32, columns: u32, count: u32) -> (u32, u32) {
    // A saved grid can be 0×0 (a ProofSwarm planning workspace), and one pane
    // still needs a cell to live in.
    let mut rows = rows.clamp(1, MAX_ROWS);
    let mut columns = columns.clamp(1, MAX_COLUMNS);
    while rows * columns < count {
        if columns < MAX_COLUMNS {
            columns += 1;
        } else if rows < MAX_ROWS {
            rows += 1;
        } else {
            // `count` is capped at MAX_TERMINALS = MAX_ROWS × MAX_COLUMNS, so
            // this is unreachable; breaking beats looping forever if that
            // relationship ever changes.
            break;
        }
    }
    (rows, columns)
}

/// Shrinks a grid to the smallest usable shape without making it taller or
/// wider than the shape the user already chose. Empty cells are removed first;
/// when several shapes fit equally well, the more balanced, wider shape wins.
fn compact_grid(rows: u32, columns: u32, count: u32) -> (u32, u32) {
    let rows = rows.clamp(1, MAX_ROWS);
    let columns = columns.clamp(1, MAX_COLUMNS);
    let mut best = (rows, columns);

    for candidate_rows in 1..=rows {
        for candidate_columns in 1..=columns {
            let capacity = candidate_rows * candidate_columns;
            let best_capacity = best.0 * best.1;
            if capacity < count || capacity > best_capacity {
                continue;
            }

            let balanced = candidate_rows.abs_diff(candidate_columns);
            let best_balanced = best.0.abs_diff(best.1);
            let wider = candidate_columns >= candidate_rows;
            let best_wider = best.1 >= best.0;
            if capacity < best_capacity
                || (capacity == best_capacity
                    && (balanced < best_balanced
                        || (balanced == best_balanced && wider && !best_wider)))
            {
                best = (candidate_rows, candidate_columns);
            }
        }
    }

    best
}

/// The lowest unused `Terminal N`, so a pane added after another was renamed
/// never collides with a name already on screen.
fn next_terminal_name(terminals: &[TerminalConfiguration]) -> String {
    let taken: BTreeSet<&str> = terminals
        .iter()
        .map(|terminal| terminal.display_name.as_str())
        .collect();
    (1..)
        .map(|ordinal| format!("Terminal {ordinal}"))
        .find(|name| !taken.contains(name.as_str()))
        .expect("a finite pane list always leaves a free default name")
}

/// Adds one pane to a saved grid.
///
/// The renderer names the workspace and, at most, the agent that pane should
/// offer. Everything else — the id, the position, the pane name, the grid it
/// grows into — is decided here, which is what keeps "add a pane" from becoming
/// a way to describe an arbitrary terminal from the webview.
///
/// Saving the pane does not start it itself; the open-workspace flow launches
/// an assigned pane immediately after this save succeeds.
pub fn add_terminal(
    workspace: &mut Workspace,
    id: &str,
    runtime_id: Option<&str>,
) -> Result<WorkspaceConfiguration, String> {
    let runtime_id = match runtime_id.map(str::trim) {
        None | Some("") => None,
        Some(runtime) if is_known_runtime(runtime) => Some(runtime.to_string()),
        Some(runtime) => return Err(format!("`{runtime}` is not a supported runtime.")),
    };

    let configuration = workspace
        .workspace_configurations
        .iter_mut()
        .find(|configuration| configuration.id == id)
        .ok_or_else(|| "That workspace is no longer saved.".to_string())?;

    if configuration.product_mode != ProductMode::ProofSpace {
        return Err(
            "A ProofSwarm workspace allocates its own panes when a plan is approved.".to_string(),
        );
    }

    let previous = configuration.terminals.len() as u32;
    if previous >= max_terminals() {
        return Err(format!(
            "This workspace already has {} panes, which is this computer's current terminal capacity.",
            max_terminals()
        ));
    }
    let count = previous + 1;

    let now = now_millis();
    let display_name = next_terminal_name(&configuration.terminals);
    configuration.terminals.push(TerminalConfiguration {
        id: unique_id("trm"),
        pane_id: format!("pane_{previous}"),
        position: previous,
        runtime_id,
        role: None,
        display_name,
        // The open-workspace flow starts assigned panes after this save.
        auto_start: false,
        // A pane added later starts in the project root, like the rest.
        working_dir: None,
        created_at: now,
    });

    let (rows, columns) = fit_grid(
        configuration.layout.rows,
        configuration.layout.columns,
        count,
    );
    configuration.layout.rows = rows;
    configuration.layout.columns = columns;
    configuration.layout.terminal_count = count;
    // No preset describes a grid a pane was added to by hand, and saying one
    // does would send the wizard's "edit this workspace" path back to a shape
    // this grid no longer has.
    configuration.layout.preset_id = "custom".to_string();
    configuration.layout.custom = true;
    // Sizes cover every pane or none. An even share keeps that true without
    // resizing anything the user set.
    if !configuration.layout.pane_sizes.is_empty() {
        let sizes = &configuration.layout.pane_sizes;
        let share = sizes.iter().sum::<f64>() / sizes.len() as f64;
        configuration.layout.pane_sizes.push(share);
    }

    // A limit that was "as many sessions as there are panes" still means that.
    // A lower one the user chose is left alone: adding a pane is not consent to
    // run more agents at once.
    if configuration.concurrency.maximum_concurrent_sessions == previous {
        configuration.concurrency.maximum_concurrent_sessions = count;
    }

    configuration.updated_at = now;
    Ok(configuration.clone())
}

/// Removes one pane from a saved ProofSpace grid.
///
/// The last pane stays in place so a workspace can never be saved with a
/// broken, unstartable grid. Remaining panes are compacted so their persisted
/// positions continue to match the renderer's auto-placed grid.
pub fn delete_terminal(
    workspace: &mut Workspace,
    id: &str,
    terminal_configuration_id: &str,
) -> Result<WorkspaceConfiguration, String> {
    let configuration = workspace
        .workspace_configurations
        .iter_mut()
        .find(|configuration| configuration.id == id)
        .ok_or_else(|| "That workspace is no longer saved.".to_string())?;

    if configuration.product_mode != ProductMode::ProofSpace {
        return Err("A ProofSwarm workspace owns its panes through its run.".to_string());
    }
    if configuration.terminals.len() <= 1 {
        return Err("A workspace must keep at least one terminal.".to_string());
    }

    let removed = configuration
        .terminals
        .iter()
        .position(|terminal| terminal.id == terminal_configuration_id)
        .ok_or_else(|| "That terminal is not part of this workspace.".to_string())?;
    configuration.terminals.remove(removed);

    for (position, terminal) in configuration.terminals.iter_mut().enumerate() {
        terminal.position = position as u32;
        terminal.pane_id = format!("pane_{position}");
    }

    let count = configuration.terminals.len() as u32;
    let (rows, columns) = compact_grid(
        configuration.layout.rows,
        configuration.layout.columns,
        count,
    );
    configuration.layout.rows = rows;
    configuration.layout.columns = columns;
    configuration.layout.terminal_count = count;
    configuration.layout.preset_id = "custom".to_string();
    configuration.layout.custom = true;
    if removed < configuration.layout.pane_sizes.len() {
        configuration.layout.pane_sizes.remove(removed);
    }
    if configuration.concurrency.maximum_concurrent_sessions > count {
        configuration.concurrency.maximum_concurrent_sessions = count;
    }
    configuration.updated_at = now_millis();
    Ok(configuration.clone())
}

pub fn rename(
    workspace: &mut Workspace,
    id: &str,
    name: &str,
) -> Result<WorkspaceConfiguration, String> {
    let name = clean_name(name)?;
    let configuration = workspace
        .workspace_configurations
        .iter_mut()
        .find(|configuration| configuration.id == id)
        .ok_or_else(|| "That workspace is no longer saved.".to_string())?;

    configuration.name = name;
    configuration.updated_at = now_millis();
    Ok(configuration.clone())
}

/// Sets the folder one pane starts in.
///
/// `working_dir` is `None` for "the project root", the way every pane used to
/// start. A named folder is validated against the workspace's project: it must
/// be an existing, readable directory inside it, and is stored as the canonical
/// absolute path — nothing relative or outside ever lands in the record.
///
/// The change applies to the pane's *next* session. A process already running
/// keeps the directory it was spawned in; the pane's header says so.
pub fn set_working_dir(
    workspace: &mut Workspace,
    id: &str,
    terminal_configuration_id: &str,
    working_dir: Option<&str>,
) -> Result<WorkspaceConfiguration, String> {
    let project_root = workspace
        .workspace_configurations
        .iter()
        .find(|configuration| configuration.id == id)
        .map(|configuration| configuration.project_id.clone())
        .and_then(|project_id| {
            workspace
                .projects
                .iter()
                .find(|project| project.id == project_id)
                .map(|project| PathBuf::from(&project.canonical_path))
        })
        .ok_or_else(|| "That workspace is no longer saved.".to_string())?;

    // Checked against the real folder, now.
    let normalized = normalize_working_dir(&project_root, working_dir)?;

    let configuration = workspace
        .workspace_configurations
        .iter_mut()
        .find(|configuration| configuration.id == id)
        .ok_or_else(|| "That workspace is no longer saved.".to_string())?;

    if configuration.product_mode != ProductMode::ProofSpace {
        return Err("A ProofSwarm pane runs where its own run placed it.".to_string());
    }

    let terminal = configuration
        .terminals
        .iter_mut()
        .find(|terminal| terminal.id == terminal_configuration_id)
        .ok_or_else(|| "That terminal is not part of this workspace.".to_string())?;

    terminal.working_dir = normalized;
    configuration.updated_at = now_millis();
    Ok(configuration.clone())
}

#[derive(Debug, Clone)]
pub(crate) struct ProofSwarmDeleteOwnership {
    pub(crate) request_ids: BTreeSet<String>,
    pub(crate) conversation_ids: BTreeSet<String>,
    pub(crate) swarm_ids: BTreeSet<String>,
    pub(crate) agent_run_ids: BTreeSet<String>,
}

pub(crate) fn proofswarm_delete_ownership(
    workspace: &Workspace,
    id: &str,
) -> Result<ProofSwarmDeleteOwnership, String> {
    let mut request_ids: BTreeSet<String> = workspace
        .manager_requests
        .iter()
        .filter(|entry| entry.workspace_configuration_id == id)
        .map(|entry| entry.id.clone())
        .collect();
    request_ids.extend(
        workspace
            .swarm_proposals
            .iter()
            .filter(|entry| entry.workspace_configuration_id == id)
            .map(|entry| entry.manager_request_id.clone()),
    );
    request_ids.extend(
        workspace
            .manager_brain_sessions
            .iter()
            .filter(|entry| entry.workspace_configuration_id == id)
            .map(|entry| entry.manager_request_id.clone()),
    );
    request_ids.extend(
        workspace
            .manager_conversations
            .iter()
            .filter(|entry| entry.workspace_configuration_id == id)
            .filter_map(|entry| entry.active_request_id.clone()),
    );
    request_ids.extend(
        workspace
            .swarm_runs
            .iter()
            .filter(|entry| entry.workspace_configuration_id == id)
            .map(|entry| entry.manager_request_id.clone())
            .filter(|entry| !entry.is_empty()),
    );
    request_ids.remove("");

    let mut conversation_ids: BTreeSet<String> = workspace
        .manager_conversations
        .iter()
        .filter(|entry| entry.workspace_configuration_id == id)
        .map(|entry| entry.id.clone())
        .collect();
    // The id is deterministic, so this also catches orphaned messages whose
    // conversation root was lost by an interrupted older write.
    conversation_ids.insert(crate::conversation::conversation_id(id));
    let swarm_ids: BTreeSet<String> = workspace
        .swarm_runs
        .iter()
        .filter(|entry| entry.workspace_configuration_id == id)
        .map(|entry| entry.id.clone())
        .collect();
    let agent_run_ids: BTreeSet<String> = workspace
        .agent_runs
        .iter()
        .filter(|entry| entry.workspace_configuration_id.as_deref() == Some(id))
        .map(|entry| entry.id.clone())
        .collect();

    let shared_request = |request_id: &str| {
        workspace
            .manager_requests
            .iter()
            .any(|entry| entry.workspace_configuration_id != id && entry.id == request_id)
            || workspace.swarm_proposals.iter().any(|entry| {
                entry.workspace_configuration_id != id && entry.manager_request_id == request_id
            })
            || workspace.manager_brain_sessions.iter().any(|entry| {
                entry.workspace_configuration_id != id && entry.manager_request_id == request_id
            })
            || workspace.manager_conversations.iter().any(|entry| {
                entry.workspace_configuration_id != id
                    && entry.active_request_id.as_deref() == Some(request_id)
            })
            || workspace.swarm_runs.iter().any(|entry| {
                entry.workspace_configuration_id != id && entry.manager_request_id == request_id
            })
    };
    if request_ids.iter().any(|entry| shared_request(entry)) {
        return Err(
            "This saved swarm shares a legacy Manager identity with another workspace. Nothing was deleted; reopen both workspaces before retrying."
                .to_string(),
        );
    }
    if workspace
        .swarm_runs
        .iter()
        .any(|entry| entry.workspace_configuration_id != id && swarm_ids.contains(&entry.id))
    {
        return Err(
            "This saved swarm shares a legacy run identity with another workspace. Nothing was deleted."
                .to_string(),
        );
    }
    if workspace
        .manager_conversations
        .iter()
        .any(|entry| entry.workspace_configuration_id != id && conversation_ids.contains(&entry.id))
    {
        return Err(
            "This saved swarm shares a legacy conversation identity with another workspace. Nothing was deleted."
                .to_string(),
        );
    }
    if workspace.agent_runs.iter().any(|entry| {
        entry.workspace_configuration_id.as_deref() != Some(id) && agent_run_ids.contains(&entry.id)
    }) {
        return Err(
            "This saved swarm shares a legacy agent-run identity with another workspace. Nothing was deleted."
                .to_string(),
        );
    }

    Ok(ProofSwarmDeleteOwnership {
        request_ids,
        conversation_ids,
        swarm_ids,
        agent_run_ids,
    })
}

/// Validates that a ProofSwarm configuration's indirect identities are not
/// shared by another saved workspace. Disk cleanup calls this before touching
/// any artifact, and [`delete`] repeats it inside the final transaction.
pub fn validate_proofswarm_delete(workspace: &Workspace, id: &str) -> Result<(), String> {
    let configuration = workspace
        .workspace_configurations
        .iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| "That workspace is no longer saved.".to_string())?;
    if configuration.product_mode != ProductMode::ProofSwarm {
        return Err("That workspace belongs to ProofSpace.".to_string());
    }
    proofswarm_delete_ownership(workspace, id).map(|_| ())
}

/// Removes one saved workspace. ProofSpace keeps its historical config-only
/// behavior; deleting ProofSwarm also removes every persisted child owned by
/// that configuration while retaining the shared project, tasks, and plans.
pub fn delete(workspace: &mut Workspace, id: &str) -> Result<(), String> {
    let Some(mode) = workspace
        .workspace_configurations
        .iter()
        .find(|configuration| configuration.id == id)
        .map(|configuration| configuration.product_mode)
    else {
        return Ok(());
    };
    if mode == ProductMode::ProofSpace {
        workspace
            .workspace_configurations
            .retain(|configuration| configuration.id != id);
        return Ok(());
    }

    let owned = proofswarm_delete_ownership(workspace, id)?;
    workspace
        .workspace_configurations
        .retain(|configuration| configuration.id != id);
    workspace
        .manager_requests
        .retain(|entry| !owned.request_ids.contains(&entry.id));
    workspace
        .manager_task_graphs
        .retain(|entry| !owned.request_ids.contains(&entry.manager_request_id));
    workspace
        .swarm_proposals
        .retain(|entry| entry.workspace_configuration_id != id);
    workspace
        .swarm_worktrees
        .retain(|entry| entry.workspace_configuration_id != id);
    workspace
        .swarm_dirty_acknowledgements
        .retain(|entry| entry.workspace_configuration_id != id);
    workspace
        .swarm_runs
        .retain(|entry| entry.workspace_configuration_id != id);
    workspace
        .swarm_tasks
        .retain(|entry| !owned.swarm_ids.contains(&entry.swarm_id));
    workspace
        .swarm_agents
        .retain(|entry| !owned.swarm_ids.contains(&entry.swarm_id));
    workspace
        .swarm_messages
        .retain(|entry| !owned.swarm_ids.contains(&entry.swarm_id));
    workspace
        .swarm_completion_reports
        .retain(|entry| !owned.swarm_ids.contains(&entry.swarm_id));
    workspace
        .swarm_verification_criteria
        .retain(|entry| !owned.swarm_ids.contains(&entry.swarm_id));
    workspace
        .swarm_user_confirmations
        .retain(|entry| !owned.swarm_ids.contains(&entry.swarm_id));
    workspace
        .swarm_merges
        .retain(|entry| !owned.swarm_ids.contains(&entry.swarm_id));
    workspace
        .swarm_proof_packages
        .retain(|entry| !owned.swarm_ids.contains(&entry.swarm_id));
    workspace
        .manager_dispatches
        .retain(|entry| !owned.request_ids.contains(&entry.manager_request_id));
    workspace
        .manager_events
        .retain(|entry| !owned.request_ids.contains(&entry.manager_request_id));
    workspace.manager_brain_sessions.retain(|entry| {
        entry.workspace_configuration_id != id
            && !owned.request_ids.contains(&entry.manager_request_id)
    });
    workspace
        .manager_context_metadata
        .retain(|entry| !owned.request_ids.contains(&entry.manager_request_id));
    workspace
        .manager_proposal_versions
        .retain(|entry| !owned.request_ids.contains(&entry.manager_request_id));
    workspace
        .manager_brain_events
        .retain(|entry| !owned.request_ids.contains(&entry.manager_request_id));
    workspace
        .manager_answers
        .retain(|entry| !owned.request_ids.contains(&entry.manager_request_id));
    workspace
        .manager_conversations
        .retain(|entry| entry.workspace_configuration_id != id);
    workspace.manager_conversation_messages.retain(|entry| {
        !owned.conversation_ids.contains(&entry.conversation_id)
            && !entry
                .request_id
                .as_ref()
                .is_some_and(|request_id| owned.request_ids.contains(request_id))
    });
    workspace.manager_clarifications.retain(|entry| {
        !owned.conversation_ids.contains(&entry.conversation_id)
            && !owned.request_ids.contains(&entry.request_id)
    });
    workspace
        .agent_completion_reports
        .retain(|entry| !owned.request_ids.contains(&entry.manager_request_id));
    workspace
        .verification_results
        .retain(|entry| !owned.request_ids.contains(&entry.manager_request_id));
    workspace
        .agent_runs
        .retain(|entry| !owned.agent_run_ids.contains(&entry.id));
    workspace
        .agent_events
        .retain(|entry| !owned.agent_run_ids.contains(&entry.agent_run_id));
    workspace.evidence.retain(|entry| {
        !entry
            .agent_run_id
            .as_ref()
            .is_some_and(|run_id| owned.agent_run_ids.contains(run_id))
    });
    workspace.review_results.retain(|entry| {
        !entry
            .reviewer_run_id
            .as_ref()
            .is_some_and(|run_id| owned.agent_run_ids.contains(run_id))
    });
    Ok(())
}

/// Records that a saved workspace was reopened.
pub fn touch_opened(workspace: &mut Workspace, id: &str) -> Result<WorkspaceConfiguration, String> {
    let configuration = workspace
        .workspace_configurations
        .iter_mut()
        .find(|configuration| configuration.id == id)
        .ok_or_else(|| "That workspace is no longer saved.".to_string())?;

    configuration.last_opened_at = now_millis();
    Ok(configuration.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::{ManagerConstraints, ManagerRequest, ManagerRequestStatus, ManagerRole};
    use crate::records::{
        self, AgentEventRecord, AgentRole, AgentRunRecord, EvidenceRecord, ProjectDetection,
        ReviewResultRecord, RunStatus,
    };
    use crate::swarm::{
        AgentMessage, AgentMessageType, MessagePriority, ProofPackageRecord, SwarmAgentRecord,
        SwarmAgentStatus, SwarmRunRecord, SwarmRunStatus, SwarmTaskRecord, SwarmTaskStatus,
    };
    use crate::worktrees::{DirtyCheckoutAcknowledgement, WorktreeRecord, WorktreeState};

    fn workspace_with_project() -> (Workspace, String) {
        let mut workspace = Workspace::default();
        let id = records::touch_project(
            &mut workspace,
            "/projects/alpha",
            "alpha",
            Some(ProjectDetection {
                languages: vec!["Rust".to_string()],
                frameworks: Vec::new(),
                is_git_repository: true,
                detection_warnings: Vec::new(),
                folder_accessible: true,
            }),
        );
        (workspace, id)
    }

    /// A workspace whose project is a real folder on this machine, so the
    /// working-directory checks have a directory to check against. The caller
    /// keeps the `TempDir` alive for as long as the workspace is used.
    fn workspace_with_real_project() -> (Workspace, String, crate::testutil::TempDir) {
        let root = crate::testutil::TempDir::new("wsc-wd");
        let path = root.path().to_string_lossy().into_owned();
        let mut workspace = Workspace::default();
        let id = records::touch_project(
            &mut workspace,
            &path,
            "alpha",
            Some(ProjectDetection {
                languages: Vec::new(),
                frameworks: Vec::new(),
                is_git_repository: false,
                detection_warnings: Vec::new(),
                folder_accessible: true,
            }),
        );
        (workspace, id, root)
    }

    fn layout(count: u32, rows: u32, columns: u32) -> WorkspaceLayoutConfiguration {
        WorkspaceLayoutConfiguration {
            preset_id: "dual-runtime-team".to_string(),
            rows,
            columns,
            terminal_count: count,
            custom: false,
            pane_sizes: Vec::new(),
        }
    }

    /// What a workspace created today defaults to: every pane may run, started
    /// in parallel once the user confirms.
    fn policy(terminal_count: u32) -> WorkspaceConcurrencyPolicy {
        WorkspaceConcurrencyPolicy {
            maximum_concurrent_sessions: terminal_count.min(max_terminals()),
            auto_start_assigned_terminals: true,
            startup_mode: StartupMode::Parallel,
            startup_delay_ms: 200,
            stop_all_on_workspace_close: false,
            isolation_mode: IsolationMode::SharedProjectFolder,
        }
    }

    fn draft(runtimes: &[Option<&str>], rows: u32, columns: u32) -> WorkspaceDraft {
        WorkspaceDraft {
            name: "Eight-pane build".to_string(),
            layout: layout(runtimes.len() as u32, rows, columns),
            concurrency: policy(runtimes.len() as u32),
            terminals: runtimes
                .iter()
                .map(|runtime_id| TerminalDraft {
                    runtime_id: runtime_id.map(str::to_string),
                    role: None,
                    display_name: None,
                    working_dir: None,
                })
                .collect(),
        }
    }

    fn eight() -> WorkspaceDraft {
        draft(
            &[
                Some("claude-code"),
                Some("claude-code"),
                Some("claude-code"),
                Some("claude-code"),
                Some("codex-cli"),
                Some("codex-cli"),
                Some("codex-cli"),
                Some("codex-cli"),
            ],
            2,
            4,
        )
    }

    #[test]
    fn a_four_and_four_workspace_is_saved_with_stable_ids() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(&mut workspace, &project_id, &eight()).unwrap();

        assert_eq!(created.terminals.len(), 8);
        assert_eq!(created.setup_version, SETUP_VERSION);
        assert_eq!(
            created
                .terminals
                .iter()
                .filter(|terminal| terminal.runtime_id.as_deref() == Some("claude-code"))
                .count(),
            4
        );
        assert_eq!(
            created
                .terminals
                .iter()
                .filter(|terminal| terminal.runtime_id.as_deref() == Some("codex-cli"))
                .count(),
            4
        );

        // Positions and ids are dense, ordered and unique.
        for (index, terminal) in created.terminals.iter().enumerate() {
            assert_eq!(terminal.position, index as u32);
            assert_eq!(terminal.pane_id, format!("pane_{index}"));
            assert!(terminal.id.starts_with(&format!("trm_{}", created.id)));
        }

        // Round trip: what was saved is what comes back.
        let json = serde_json::to_string(&created).unwrap();
        let parsed: WorkspaceConfiguration = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, created);
    }

    #[test]
    fn adding_a_pane_grows_the_grid_and_starts_nothing() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(
            &mut workspace,
            &project_id,
            &draft(&[Some("claude-code"); 6], 2, 3),
        )
        .unwrap();

        let grown = add_terminal(&mut workspace, &created.id, Some("codex-cli")).unwrap();

        assert_eq!(grown.terminals.len(), 7);
        assert_eq!(grown.layout.terminal_count, 7);
        // A 2×3 held six. The seventh takes a column, not a row: terminals read
        // better wide than tall.
        assert_eq!((grown.layout.rows, grown.layout.columns), (2, 4));
        assert!(grown.layout.custom);
        assert_eq!(grown.layout.preset_id, "custom");

        let added = grown.terminals.last().unwrap();
        assert_eq!(added.runtime_id.as_deref(), Some("codex-cli"));
        assert_eq!(added.position, 6);
        assert_eq!(added.pane_id, "pane_6");
        assert_eq!(added.display_name, "Terminal 7");
        assert!(!added.auto_start);
        assert!(grown.terminals.iter().all(|pane| !pane.auto_start));
        // Every pane could run before; that is still what the workspace means.
        assert_eq!(grown.concurrency.maximum_concurrent_sessions, 7);
        // The panes that were already there are untouched.
        assert_eq!(&grown.terminals[..6], &created.terminals[..]);
    }

    #[test]
    fn adding_a_pane_keeps_a_grid_that_already_fits_and_a_chosen_session_limit() {
        let (mut workspace, project_id) = workspace_with_project();
        let mut start = draft(&[Some("claude-code"); 2], 2, 2);
        // Two panes in a 2×2, and a user who allows only one session at a time.
        start.concurrency.maximum_concurrent_sessions = 1;
        let created = create(&mut workspace, &project_id, &start).unwrap();

        let grown = add_terminal(&mut workspace, &created.id, None).unwrap();

        assert_eq!((grown.layout.rows, grown.layout.columns), (2, 2));
        assert_eq!(grown.terminals.last().unwrap().runtime_id, None);
        assert_eq!(grown.concurrency.maximum_concurrent_sessions, 1);
        assert!(grown.updated_at >= created.updated_at);
    }

    #[test]
    fn deleting_a_pane_shrinks_a_grid_back_to_the_remaining_capacity() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(
            &mut workspace,
            &project_id,
            &draft(&[Some("claude-code"); 7], 2, 4),
        )
        .unwrap();

        let smaller =
            delete_terminal(&mut workspace, &created.id, &created.terminals[6].id).unwrap();

        assert_eq!(smaller.terminals.len(), 6);
        assert_eq!((smaller.layout.rows, smaller.layout.columns), (2, 3));
        assert_eq!(smaller.layout.terminal_count, 6);
    }

    #[test]
    fn deleting_a_pane_compacts_the_grid_and_keeps_the_remaining_panes() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(
            &mut workspace,
            &project_id,
            &draft(
                &[
                    Some("claude-code"),
                    Some("codex-cli"),
                    None,
                    Some("claude-code"),
                ],
                2,
                2,
            ),
        )
        .unwrap();
        let removed_id = created.terminals[1].id.clone();
        let remaining_ids = vec![
            created.terminals[0].id.clone(),
            created.terminals[2].id.clone(),
            created.terminals[3].id.clone(),
        ];

        let smaller = delete_terminal(&mut workspace, &created.id, &removed_id).unwrap();

        assert_eq!(smaller.terminals.len(), 3);
        assert_eq!(smaller.layout.terminal_count, 3);
        assert_eq!((smaller.layout.rows, smaller.layout.columns), (2, 2));
        assert!(smaller.layout.custom);
        assert_eq!(smaller.layout.preset_id, "custom");
        assert_eq!(smaller.concurrency.maximum_concurrent_sessions, 3);
        assert_eq!(
            smaller
                .terminals
                .iter()
                .map(|terminal| terminal.id.clone())
                .collect::<Vec<_>>(),
            remaining_ids
        );
        for (position, terminal) in smaller.terminals.iter().enumerate() {
            assert_eq!(terminal.position, position as u32);
            assert_eq!(terminal.pane_id, format!("pane_{position}"));
        }
    }

    #[test]
    fn deleting_the_last_pane_or_a_swarm_pane_is_refused() {
        let (mut workspace, project_id) = workspace_with_project();
        let one = create(&mut workspace, &project_id, &draft(&[None], 1, 1)).unwrap();
        let error = delete_terminal(&mut workspace, &one.id, &one.terminals[0].id).unwrap_err();
        assert!(error.contains("at least one terminal"), "{error}");

        let swarm = open_proofswarm(&mut workspace, &project_id).unwrap();
        assert!(delete_terminal(&mut workspace, &swarm.id, "missing").is_err());
    }

    #[test]
    fn a_pane_cannot_be_added_past_the_ceiling_to_an_unknown_runtime_or_to_a_swarm() {
        let (mut workspace, project_id) = workspace_with_project();
        let limit = max_terminals();
        let columns = 8;
        let rows = limit.div_ceil(columns);
        let full = create(
            &mut workspace,
            &project_id,
            &draft(&vec![Some("claude-code"); limit as usize], rows, columns),
        )
        .unwrap();
        let error = add_terminal(&mut workspace, &full.id, Some("claude-code")).unwrap_err();
        assert!(error.contains(&limit.to_string()), "{error}");

        let small = create(&mut workspace, &project_id, &draft(&[None], 1, 1)).unwrap();
        assert!(add_terminal(&mut workspace, &small.id, Some("not-an-agent")).is_err());
        // The refused call left the grid exactly as it was.
        assert_eq!(
            workspace
                .workspace_configurations
                .iter()
                .find(|entry| entry.id == small.id)
                .unwrap()
                .terminals
                .len(),
            1
        );

        let swarm = open_proofswarm(&mut workspace, &project_id).unwrap();
        assert!(add_terminal(&mut workspace, &swarm.id, Some("claude-code")).is_err());
        assert!(add_terminal(&mut workspace, "wsc_missing", None).is_err());
    }

    #[test]
    fn a_default_pane_name_never_collides_with_one_already_on_screen() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(&mut workspace, &project_id, &draft(&[None, None], 1, 2)).unwrap();
        // The Manager renames a pane it allocates, freeing "Terminal 2".
        workspace.workspace_configurations[0].terminals[1].display_name =
            "Reviewer · Codex".to_string();

        let grown = add_terminal(&mut workspace, &created.id, None).unwrap();

        assert_eq!(grown.terminals.last().unwrap().display_name, "Terminal 2");
    }

    #[test]
    fn proofswarm_creates_independent_terminal_free_workspaces_per_project() {
        let (mut workspace, project_id) = workspace_with_project();
        let first = open_proofswarm(&mut workspace, &project_id).unwrap();
        let second = open_proofswarm(&mut workspace, &project_id).unwrap();

        assert_ne!(first.id, second.id);
        assert_ne!(first.name, second.name);
        assert_eq!(first.product_mode, ProductMode::ProofSwarm);
        assert!(first.terminals.is_empty());
        assert_eq!(first.layout.terminal_count, 0);
        assert_eq!(
            first.concurrency.maximum_concurrent_sessions,
            max_terminals()
        );
        assert!(!first.concurrency.auto_start_assigned_terminals);
        assert_eq!(workspace.workspace_configurations.len(), 2);
    }

    #[test]
    fn a_generated_proofswarm_name_is_still_unique_after_a_deletion() {
        // Numbering from "how many exist" produced a second "… ProofSwarm 2"
        // as soon as anything in the middle was deleted, and two identically
        // named entries in the sidebar are two the operator cannot tell apart.
        let (mut workspace, project_id) = workspace_with_project();
        let first = open_proofswarm(&mut workspace, &project_id).unwrap();
        let second = open_proofswarm(&mut workspace, &project_id).unwrap();
        let third = open_proofswarm(&mut workspace, &project_id).unwrap();

        delete(&mut workspace, &second.id).unwrap();
        let replacement = open_proofswarm(&mut workspace, &project_id).unwrap();

        // The freed name is reused rather than skipped, and nothing collides.
        assert_eq!(replacement.name, second.name);
        let names: Vec<_> = [&first, &third, &replacement]
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        let unique: BTreeSet<_> = names.iter().collect();
        assert_eq!(unique.len(), names.len(), "duplicate names: {names:?}");
    }

    #[test]
    fn proofspace_and_proofswarm_configs_are_isolated() {
        let (mut workspace, project_id) = workspace_with_project();
        let proofspace = create(&mut workspace, &project_id, &draft(&[None], 1, 1)).unwrap();
        let proofswarm = open_proofswarm(&mut workspace, &project_id).unwrap();

        assert_eq!(proofspace.product_mode, ProductMode::ProofSpace);
        assert_ne!(proofspace.id, proofswarm.id);
        assert_eq!(workspace.workspace_configurations.len(), 2);
    }

    #[test]
    fn only_proofspace_has_worker_execution_capability() {
        assert!(supports_worker_execution(ProductMode::ProofSpace));
        assert!(!supports_worker_execution(ProductMode::ProofSwarm));
    }

    #[test]
    fn auto_start_is_false_for_every_pane_and_cannot_be_asked_for() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(&mut workspace, &project_id, &eight()).unwrap();
        assert!(created
            .terminals
            .iter()
            .all(|terminal| !terminal.auto_start));

        // The draft shape has no `autoStart`, so sending one changes nothing.
        let raw = serde_json::json!({
            "name": "Sneaky",
            "layout": {
                "presetId": "solo-builder", "rows": 1, "columns": 1,
                "terminalCount": 1, "custom": false, "paneSizes": []
            },
            "terminals": [{ "runtimeId": "claude-code", "autoStart": true }]
        });
        let sneaky: WorkspaceDraft = serde_json::from_value(raw).unwrap();
        let created = create(&mut workspace, &project_id, &sneaky).unwrap();
        assert!(!created.terminals[0].auto_start);
    }

    /// The record may only ever describe a layout. Anything that could carry a
    /// secret, a live handle or CLI output has no field to live in.
    #[test]
    fn a_configuration_holds_no_credential_and_no_runtime_state() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(&mut workspace, &project_id, &eight()).unwrap();
        let json = serde_json::to_value(&created).unwrap();

        // Sorted, because a JSON object's keys are a set — the point is that
        // this is the *whole* set, so nothing else can ever be along for the ride.
        let keys = |value: &serde_json::Value| -> Vec<String> {
            let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
            keys.sort();
            keys
        };

        assert_eq!(
            keys(&json),
            [
                "concurrency",
                "createdAt",
                "id",
                "lastOpenedAt",
                "layout",
                "name",
                "productMode",
                "projectId",
                "setupVersion",
                "terminals",
                "updatedAt"
            ]
        );
        assert_eq!(
            keys(&json["concurrency"]),
            [
                "autoStartAssignedTerminals",
                "isolationMode",
                "maximumConcurrentSessions",
                "startupDelayMs",
                "startupMode",
                "stopAllOnWorkspaceClose"
            ]
        );
        assert_eq!(
            keys(&json["terminals"][0]),
            [
                "autoStart",
                "createdAt",
                "displayName",
                "id",
                "paneId",
                "position",
                "role",
                "runtimeId",
                "workingDir"
            ]
        );
        assert_eq!(
            keys(&json["layout"]),
            [
                "columns",
                "custom",
                "paneSizes",
                "presetId",
                "rows",
                "terminalCount"
            ]
        );

        let text = serde_json::to_string(&created).unwrap().to_lowercase();
        for forbidden in [
            "token",
            "secret",
            "apikey",
            "api_key",
            "password",
            "credential",
            "processid",
            "pid",
            "transcript",
            "output",
            "executable",
            "env",
        ] {
            assert!(!text.contains(forbidden), "{forbidden} leaked into {text}");
        }
    }

    #[test]
    fn only_supported_runtimes_and_roles_are_accepted() {
        let (mut workspace, project_id) = workspace_with_project();

        let mut bad = draft(&[Some("rm -rf /")], 1, 1);
        assert!(create(&mut workspace, &project_id, &bad).is_err());

        bad = draft(&[Some("claude-code")], 1, 1);
        bad.terminals[0].role = Some("root".to_string());
        assert!(create(&mut workspace, &project_id, &bad).is_err());

        bad.terminals[0].role = Some("reviewer".to_string());
        assert!(create(&mut workspace, &project_id, &bad).is_ok());
    }

    /// A saved configuration outlives an install. Readiness belongs to launch
    /// time — `session::plan_launch` refuses a runtime that is not Ready — so
    /// saving one is allowed whatever the detector currently says.
    #[test]
    fn saving_does_not_require_a_runtime_to_be_ready_now() {
        let (mut workspace, project_id) = workspace_with_project();
        assert!(create(
            &mut workspace,
            &project_id,
            &draft(&[Some("codex-cli")], 1, 1)
        )
        .is_ok());
    }

    #[test]
    fn unassigned_panes_are_saved_as_unassigned() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(
            &mut workspace,
            &project_id,
            &draft(&[Some("claude-code"), None], 1, 2),
        )
        .unwrap();

        assert_eq!(created.terminals[1].runtime_id, None);
        assert_eq!(created.terminals[1].display_name, "Terminal 2");
    }

    #[test]
    fn a_draft_without_working_dirs_saves_every_pane_at_the_project_root() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(&mut workspace, &project_id, &eight()).unwrap();
        assert!(created
            .terminals
            .iter()
            .all(|pane| pane.working_dir.is_none()));
    }

    #[test]
    fn a_valid_working_dir_is_saved_and_an_outside_one_is_refused() {
        let (mut workspace, project_id, root) = workspace_with_real_project();
        let subdir = root.path().join("apps/web");
        std::fs::create_dir_all(&subdir).unwrap();
        // The record holds canonical paths, so compare against one.
        let canonical_subdir = std::fs::canonicalize(&subdir).unwrap();

        // Two named folders, one omitted: each pane remembers its own.
        let mut payload = draft(&[Some("claude-code"), None, None], 1, 3);
        payload.terminals[1].working_dir = Some(subdir.to_string_lossy().into_owned());

        let created = create(&mut workspace, &project_id, &payload).unwrap();

        // The named folder lands on the pane that named it, and only there.
        assert_eq!(created.terminals[0].working_dir, None);
        assert_eq!(
            created.terminals[1].working_dir,
            Some(canonical_subdir.to_string_lossy().into_owned())
        );
        // Nothing is saved for a pane the draft left in the project.
        assert_eq!(created.terminals[2].working_dir, None);

        // A folder outside the project is refused outright.
        let mut outside = draft(&[None], 1, 1);
        outside.terminals[0].working_dir =
            Some("/tmp/definitely-not-inside-the-project".to_string());
        assert!(create(&mut workspace, &project_id, &outside).is_err());
    }

    /// The renderer sends what the picker returned; what lands in the record is
    /// the canonical absolute path — relative and outside are both refused.
    #[test]
    fn a_working_dir_cannot_escape_the_project() {
        let (_workspace, _project_id, root) = workspace_with_real_project();

        let outside =
            validate_inside_project(root.path(), "/tmp/definitely-not-inside-the-project");
        assert!(outside.is_err());

        let relative = validate_inside_project(root.path(), "apps/web");
        assert!(relative.is_err());

        let nonexistent = validate_inside_project(
            root.path(),
            &root.path().join("does-not-exist").to_string_lossy(),
        );
        assert!(nonexistent.is_err());

        let empty = validate_inside_project(root.path(), "   ");
        assert!(empty.is_err());
    }

    #[test]
    fn set_working_dir_points_one_pane_elsewhere_and_its_back() {
        let (mut workspace, project_id, root) = workspace_with_real_project();
        let subdir = root.path().join("api");
        std::fs::create_dir_all(&subdir).unwrap();
        let canonical_subdir = std::fs::canonicalize(&subdir).unwrap();
        let created = create(&mut workspace, &project_id, &draft(&[None, None], 1, 2)).unwrap();

        // One pane named, the other kept at the root.
        let pointed = set_working_dir(
            &mut workspace,
            &created.id,
            &created.terminals[0].id,
            Some(&subdir.to_string_lossy()),
        )
        .unwrap();
        assert_eq!(
            pointed.terminals[0].working_dir,
            Some(canonical_subdir.to_string_lossy().into_owned())
        );
        assert_eq!(pointed.terminals[1].working_dir, None);
        assert!(pointed.updated_at >= created.updated_at);

        // And back again: `None` is the project root.
        let restored =
            set_working_dir(&mut workspace, &created.id, &created.terminals[0].id, None).unwrap();
        assert_eq!(restored.terminals[0].working_dir, None);
    }

    #[test]
    fn set_working_dir_refuses_a_foreign_or_missing_pane_and_an_illegal_folder() {
        let (mut workspace, project_id, root) = workspace_with_real_project();
        let created = create(&mut workspace, &project_id, &draft(&[None], 1, 1)).unwrap();
        let subdir = root.path().join("web");
        std::fs::create_dir_all(&subdir).unwrap();

        // Not this workspace.
        assert!(set_working_dir(
            &mut workspace,
            "wsc_missing",
            &created.terminals[0].id,
            Some(&subdir.to_string_lossy()),
        )
        .is_err());
        // Not a pane of this workspace.
        assert!(set_working_dir(
            &mut workspace,
            &created.id,
            "trm_something_else",
            Some(&subdir.to_string_lossy()),
        )
        .is_err());
        // Not inside the project.
        assert!(set_working_dir(
            &mut workspace,
            &created.id,
            &created.terminals[0].id,
            Some("/tmp/definitely-not-inside-the-project"),
        )
        .is_err());

        // Every refusal left the pane exactly as it was.
        assert_eq!(
            workspace
                .workspace_configurations
                .iter()
                .find(|entry| entry.id == created.id)
                .unwrap()
                .terminals[0]
                .working_dir,
            None
        );
    }

    #[test]
    fn set_working_dir_is_refused_for_a_proofswarm_workspace() {
        let (mut workspace, project_id) = workspace_with_project();
        let swarm = open_proofswarm(&mut workspace, &project_id).unwrap();
        workspace
            .workspace_configurations
            .iter_mut()
            .find(|entry| entry.id == swarm.id)
            .unwrap()
            .terminals
            .push(TerminalConfiguration {
                id: "trm_swarm_0".to_string(),
                pane_id: "pane_0".to_string(),
                position: 0,
                runtime_id: Some("claude-code".to_string()),
                role: None,
                display_name: "builder-1".to_string(),
                auto_start: false,
                working_dir: None,
                created_at: 1,
            });

        assert!(set_working_dir(
            &mut workspace,
            &swarm.id,
            "trm_swarm_0",
            Some("/projects/alpha/somewhere"),
        )
        .is_err());
    }

    #[test]
    fn a_draft_working_dir_is_not_remembered_when_the_pane_returns_to_the_root() {
        let (mut workspace, project_id, root) = workspace_with_real_project();
        let subdir = root.path().join("api");
        std::fs::create_dir_all(&subdir).unwrap();

        let mut payload = draft(&[Some("claude-code")], 1, 1);
        payload.terminals[0].working_dir = Some(subdir.to_string_lossy().into_owned());
        let created = create(&mut workspace, &project_id, &payload).unwrap();
        assert!(created.terminals[0].working_dir.is_some());

        // Clearing it through the same path the UI uses returns the pane home.
        let restored =
            set_working_dir(&mut workspace, &created.id, &created.terminals[0].id, None).unwrap();
        assert_eq!(restored.terminals[0].working_dir, None);
    }

    #[test]
    fn a_grid_larger_than_the_terminal_limit_is_refused() {
        let (mut workspace, project_id) = workspace_with_project();
        let limit = max_terminals();
        let columns = 8;
        let rows = limit.div_ceil(columns);
        let full: Vec<Option<&str>> = vec![Some("claude-code"); limit as usize];
        let over: Vec<Option<&str>> = vec![Some("claude-code"); limit as usize + 1];

        // The whole machine-capacity grid is allowed; one more pane than that is not, and the
        // refusal says the limit rather than only that something was wrong.
        assert!(create(&mut workspace, &project_id, &draft(&full, rows, columns)).is_ok());
        let refused =
            create(&mut workspace, &project_id, &draft(&over, rows, columns)).unwrap_err();
        assert!(
            refused.contains(&limit.to_string()) || refused.contains("grid is too small"),
            "the refusal did not explain the limit: {refused}"
        );
        // More rows than the native grid supports is refused, whatever the count.
        assert!(create(
            &mut workspace,
            &project_id,
            &draft(&[Some("claude-code")], MAX_ROWS + 1, 1)
        )
        .is_err());
        // More panes than cells.
        assert!(create(
            &mut workspace,
            &project_id,
            &draft(&[Some("claude-code"), None, None], 1, 2)
        )
        .is_err());
    }

    #[test]
    fn a_count_that_disagrees_with_the_panes_is_refused() {
        let (mut workspace, project_id) = workspace_with_project();
        let mut mismatched = draft(&[Some("claude-code")], 2, 2);
        mismatched.layout.terminal_count = 4;
        assert!(create(&mut workspace, &project_id, &mismatched).is_err());
    }

    #[test]
    fn a_workspace_needs_a_name_and_a_project_that_exists() {
        let (mut workspace, project_id) = workspace_with_project();

        let mut nameless = eight();
        nameless.name = "   ".to_string();
        assert!(create(&mut workspace, &project_id, &nameless).is_err());

        let mut long = eight();
        long.name = "n".repeat(MAX_NAME_CHARS + 1);
        assert!(create(&mut workspace, &project_id, &long).is_err());

        assert!(create(&mut workspace, "prj_missing", &eight()).is_err());
    }

    #[test]
    fn one_project_may_have_several_workspaces() {
        let (mut workspace, project_id) = workspace_with_project();

        let mut solo = draft(&[Some("claude-code")], 1, 1);
        solo.name = "alpha — Solo".to_string();
        let solo = create(&mut workspace, &project_id, &solo).unwrap();
        let team = create(&mut workspace, &project_id, &eight()).unwrap();

        assert_ne!(solo.id, team.id);
        assert_eq!(
            workspace
                .workspace_configurations
                .iter()
                .filter(|configuration| configuration.project_id == project_id)
                .count(),
            2
        );
    }

    #[test]
    fn renaming_keeps_the_id_the_layout_and_the_panes() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(&mut workspace, &project_id, &eight()).unwrap();

        let renamed = rename(&mut workspace, &created.id, "  Review team  ").unwrap();
        assert_eq!(renamed.name, "Review team");
        assert_eq!(renamed.id, created.id);
        assert_eq!(renamed.terminals, created.terminals);
        assert_eq!(renamed.layout, created.layout);

        assert!(rename(&mut workspace, &created.id, " ").is_err());
        assert!(rename(&mut workspace, "wsc_missing", "Anything").is_err());
    }

    /// Deleting a saved workspace is a ProofStack-only change. The project, its
    /// tasks, its plans and its runs all survive — and no folder is touched,
    /// because this function never sees a path.
    #[test]
    fn deleting_a_workspace_keeps_the_project_and_its_history() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(&mut workspace, &project_id, &eight()).unwrap();
        let before = workspace.projects.clone();

        delete(&mut workspace, &created.id).unwrap();

        assert!(workspace.workspace_configurations.is_empty());
        assert_eq!(workspace.projects, before);
        assert!(delete_is_idempotent(&mut workspace, &created.id));
    }

    #[test]
    fn deleting_one_proofswarm_cascades_owned_records_and_preserves_its_sibling() {
        let (mut workspace, project_id) = workspace_with_project();
        let first = open_proofswarm(&mut workspace, &project_id).unwrap();
        let second = open_proofswarm(&mut workspace, &project_id).unwrap();
        let request = |id: &str, configuration_id: &str| ManagerRequest {
            id: id.into(),
            workspace_configuration_id: configuration_id.into(),
            project_id: project_id.clone(),
            user_request: "ship".into(),
            created_at: 1,
            updated_at: 1,
            status: ManagerRequestStatus::Running,
            constraints: ManagerConstraints::default(),
            maximum_agents: None,
            user_budget_preference: Default::default(),
            shared_folder_acknowledged: false,
            approved_at: None,
        };
        workspace.manager_requests =
            vec![request("req_a", &first.id), request("req_b", &second.id)];
        let run = |id: &str, configuration_id: &str, request_id: &str| SwarmRunRecord {
            id: id.into(),
            workspace_configuration_id: configuration_id.into(),
            project_id: project_id.clone(),
            proposal_id: String::new(),
            proposal_version: 0,
            manager_request_id: request_id.into(),
            original_request: "ship".into(),
            name: id.into(),
            status: SwarmRunStatus::Running,
            permission_mode: crate::swarm::SwarmPermissionMode::Auto,
            target_branch: String::new(),
            base_commit: String::new(),
            approved_prompt_versions: Default::default(),
            cwd: String::new(),
            boards_root: String::new(),
            mission: "ship".into(),
            context_items: Vec::new(),
            created_at: 1,
            updated_at: 1,
            closed_at: None,
        };
        workspace.swarm_runs = vec![
            run("swarm_a", &first.id, "req_a"),
            run("swarm_b", &second.id, "req_b"),
        ];
        let task = |id: &str, swarm_id: &str| SwarmTaskRecord {
            id: id.into(),
            swarm_id: swarm_id.into(),
            manager_task_id: id.into(),
            title: id.into(),
            role: ManagerRole::GeneralBuilder,
            dependencies: Vec::new(),
            status: SwarmTaskStatus::InProgress,
            prompt_version: 1,
            retry_count: 0,
            worktree_id: None,
            verified_commit: None,
            status_history: Vec::new(),
            updated_at: 1,
        };
        workspace.swarm_tasks = vec![task("task_a", "swarm_a"), task("task_b", "swarm_b")];
        let agent = |id: &str, swarm_id: &str, task_id: &str| SwarmAgentRecord {
            id: id.into(),
            swarm_id: swarm_id.into(),
            task_id: task_id.into(),
            role: ManagerRole::GeneralBuilder,
            handle: id.into(),
            board_dir: String::new(),
            runtime_id: "codex-cli".into(),
            model_id: None,
            terminal_configuration_id: id.into(),
            runtime_session_id: None,
            worktree_id: None,
            branch: None,
            prompt_version: 1,
            prompt_hash: id.into(),
            prompt_dispatched_at: None,
            status: SwarmAgentStatus::Working,
            blocked_since: None,
            accumulated_blocked_ms: 0,
            last_activity_at: 1,
            output_cursor: 0,
            pinned: false,
        };
        workspace.swarm_agents = vec![
            agent("agent_a", "swarm_a", "task_a"),
            agent("agent_b", "swarm_b", "task_b"),
        ];
        let message = |id: &str, swarm_id: &str| AgentMessage {
            id: id.into(),
            swarm_id: swarm_id.into(),
            sender_agent_id: None,
            user_origin: true,
            recipient_agent_ids: Vec::new(),
            message_type: AgentMessageType::StatusUpdate,
            subject: id.into(),
            content: id.into(),
            related_task_ids: Vec::new(),
            related_criterion_ids: Vec::new(),
            priority: MessagePriority::Normal,
            created_at: 1,
            acknowledged_at: None,
            version: 1,
            content_hash: id.into(),
            hop_count: 0,
            delivery_state: "recorded".into(),
            delivered_recipient_ids: Vec::new(),
        };
        workspace.swarm_messages = vec![
            message("message_a", "swarm_a"),
            message("message_b", "swarm_b"),
        ];
        let worktree = |id: &str, configuration_id: &str| WorktreeRecord {
            id: id.into(),
            workspace_configuration_id: configuration_id.into(),
            proposal_id: id.into(),
            proposal_version: 1,
            task_id: id.into(),
            path: format!("/managed/{id}"),
            branch: id.into(),
            base_commit: "base".into(),
            head_commit: "head".into(),
            state: WorktreeState::Removed,
            created_at: 1,
        };
        workspace.swarm_worktrees = vec![
            worktree("worktree_a", &first.id),
            worktree("worktree_b", &second.id),
        ];
        workspace.swarm_dirty_acknowledgements = vec![
            DirtyCheckoutAcknowledgement {
                workspace_configuration_id: first.id.clone(),
                proposal_id: "proposal_a".into(),
                proposal_version: 1,
                base_commit: "base".into(),
                dirty_files: Vec::new(),
                acknowledged_at: 1,
            },
            DirtyCheckoutAcknowledgement {
                workspace_configuration_id: second.id.clone(),
                proposal_id: "proposal_b".into(),
                proposal_version: 1,
                base_commit: "base".into(),
                dirty_files: Vec::new(),
                acknowledged_at: 1,
            },
        ];
        workspace.swarm_proof_packages = vec![
            ProofPackageRecord {
                id: "proof_a".into(),
                swarm_id: "swarm_a".into(),
                folder: "/proofs/swarm_a".into(),
                summary_file: String::new(),
                data_file: String::new(),
                redaction_log: Vec::new(),
                created_at: 1,
            },
            ProofPackageRecord {
                id: "proof_b".into(),
                swarm_id: "swarm_b".into(),
                folder: "/proofs/swarm_b".into(),
                summary_file: String::new(),
                data_file: String::new(),
                redaction_log: Vec::new(),
                created_at: 1,
            },
        ];
        let generic_run = |id: &str, configuration_id: &str| AgentRunRecord {
            id: id.into(),
            project_id: project_id.clone(),
            task_id: id.into(),
            role: AgentRole::Builder,
            status: RunStatus::Running,
            selected_model_tier: None,
            provider_id: "local".into(),
            model_id: "default".into(),
            started_at: 1,
            completed_at: None,
            duration_ms: None,
            estimated_cost_usd: 0.0,
            parent_run_id: None,
            error_summary: None,
            workspace_configuration_id: Some(configuration_id.into()),
            terminal_configuration_id: None,
        };
        workspace.agent_runs = vec![
            generic_run("generic_a", &first.id),
            generic_run("generic_b", &second.id),
        ];
        workspace.agent_events = vec![
            AgentEventRecord {
                id: "event_a".into(),
                project_id: project_id.clone(),
                task_id: "task_a".into(),
                agent_run_id: "generic_a".into(),
                sequence: 1,
                event_type: "status".into(),
                message: "a".into(),
                created_at: 1,
                metadata: serde_json::json!({}),
            },
            AgentEventRecord {
                id: "event_b".into(),
                project_id: project_id.clone(),
                task_id: "task_b".into(),
                agent_run_id: "generic_b".into(),
                sequence: 1,
                event_type: "status".into(),
                message: "b".into(),
                created_at: 1,
                metadata: serde_json::json!({}),
            },
        ];
        workspace.evidence = vec![
            EvidenceRecord {
                id: "evidence_a".into(),
                task_id: "task_a".into(),
                agent_run_id: Some("generic_a".into()),
                evidence_type: "test".into(),
                status: "passed".into(),
                summary: "a".into(),
                created_at: 1,
            },
            EvidenceRecord {
                id: "evidence_shared".into(),
                task_id: "shared".into(),
                agent_run_id: None,
                evidence_type: "note".into(),
                status: "recorded".into(),
                summary: "shared".into(),
                created_at: 1,
            },
        ];
        workspace.review_results = vec![ReviewResultRecord {
            id: "review_a".into(),
            task_id: "task_a".into(),
            reviewer_run_id: Some("generic_a".into()),
            status: "passed".into(),
            findings: Vec::new(),
            created_at: 1,
        }];

        let projects_before = workspace.projects.clone();
        delete(&mut workspace, &first.id).unwrap();

        assert_eq!(workspace.projects, projects_before);
        assert!(workspace
            .workspace_configurations
            .iter()
            .all(|entry| entry.id != first.id));
        assert!(workspace
            .workspace_configurations
            .iter()
            .any(|entry| entry.id == second.id));
        assert_eq!(workspace.manager_requests[0].id, "req_b");
        assert_eq!(workspace.swarm_runs[0].id, "swarm_b");
        assert_eq!(workspace.swarm_tasks[0].id, "task_b");
        assert_eq!(workspace.swarm_agents[0].id, "agent_b");
        assert_eq!(workspace.swarm_messages[0].id, "message_b");
        assert_eq!(workspace.swarm_worktrees[0].id, "worktree_b");
        assert_eq!(workspace.swarm_dirty_acknowledgements.len(), 1);
        assert_eq!(workspace.swarm_proof_packages[0].id, "proof_b");
        assert_eq!(workspace.agent_runs[0].id, "generic_b");
        assert_eq!(workspace.agent_events[0].id, "event_b");
        assert_eq!(workspace.evidence.len(), 1);
        assert_eq!(workspace.evidence[0].id, "evidence_shared");
        assert!(workspace.review_results.is_empty());
    }

    fn delete_is_idempotent(workspace: &mut Workspace, id: &str) -> bool {
        delete(workspace, id).unwrap();
        workspace.workspace_configurations.is_empty()
    }

    #[test]
    fn reopening_records_the_time_without_changing_anything_else() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(&mut workspace, &project_id, &eight()).unwrap();

        let reopened = touch_opened(&mut workspace, &created.id).unwrap();
        assert_eq!(reopened.id, created.id);
        assert_eq!(reopened.terminals, created.terminals);
        assert!(reopened.last_opened_at >= created.last_opened_at);

        assert!(touch_opened(&mut workspace, "wsc_missing").is_err());
    }

    #[test]
    fn a_new_workspace_may_run_every_pane_at_once() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = create(&mut workspace, &project_id, &eight()).unwrap();

        assert_eq!(created.concurrency.maximum_concurrent_sessions, 8);
        assert!(created.concurrency.auto_start_assigned_terminals);
        assert_eq!(created.concurrency.startup_mode, StartupMode::Parallel);
        assert_eq!(
            created.concurrency.isolation_mode,
            IsolationMode::SharedProjectFolder
        );

        let json = serde_json::to_string(&created).unwrap();
        let parsed: WorkspaceConfiguration = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, created);
    }

    #[test]
    fn version_two_large_grids_migrate_the_stale_eight_session_clamp() {
        let (mut workspace, project_id) = workspace_with_project();
        let runtimes = vec![Some("claude-code"); 16];
        let created = create(&mut workspace, &project_id, &draft(&runtimes, 4, 4)).unwrap();
        let stored = workspace
            .workspace_configurations
            .iter_mut()
            .find(|entry| entry.id == created.id)
            .unwrap();
        stored.setup_version = 2;
        stored.concurrency.maximum_concurrent_sessions = 8;

        assert!(migrate_saved_configurations(&mut workspace));
        let migrated = workspace
            .workspace_configurations
            .iter()
            .find(|entry| entry.id == created.id)
            .unwrap();
        assert_eq!(migrated.setup_version, SETUP_VERSION);
        assert_eq!(migrated.concurrency.maximum_concurrent_sessions, 16);
        assert!(!migrate_saved_configurations(&mut workspace));
    }

    #[test]
    fn legacy_proofswarm_concurrency_migrates_to_the_global_ceiling_once() {
        let (mut workspace, project_id) = workspace_with_project();
        let created = open_proofswarm(&mut workspace, &project_id).unwrap();
        let stored = workspace
            .workspace_configurations
            .iter_mut()
            .find(|entry| entry.id == created.id)
            .unwrap();
        stored.setup_version = 1;
        stored.concurrency.maximum_concurrent_sessions = 6;

        assert!(migrate_saved_configurations(&mut workspace));
        let migrated = workspace
            .workspace_configurations
            .iter()
            .find(|entry| entry.id == created.id)
            .unwrap();
        assert_eq!(migrated.setup_version, SETUP_VERSION);
        assert_eq!(
            migrated.concurrency.maximum_concurrent_sessions,
            max_terminals()
        );
        assert!(!migrate_saved_configurations(&mut workspace));
    }

    #[test]
    fn a_policy_past_the_hard_cap_or_the_pane_count_is_refused() {
        let (mut workspace, project_id) = workspace_with_project();

        let mut over_cap = eight();
        over_cap.concurrency.maximum_concurrent_sessions = max_terminals() + 1;
        assert!(create(&mut workspace, &project_id, &over_cap).is_err());

        // More sessions than panes is meaningless, not merely generous.
        let mut over_panes = draft(&[Some("claude-code"), None], 1, 2);
        over_panes.concurrency.maximum_concurrent_sessions = 4;
        assert!(create(&mut workspace, &project_id, &over_panes).is_err());

        let mut none = eight();
        none.concurrency.maximum_concurrent_sessions = 0;
        assert!(create(&mut workspace, &project_id, &none).is_err());

        let mut slow = eight();
        slow.concurrency.startup_delay_ms = 60_000;
        assert!(create(&mut workspace, &project_id, &slow).is_err());
    }

    /// The schema carries the mode so the next milestone has somewhere to put
    /// it. Saving one is refused, so nothing can claim isolation it lacks.
    #[test]
    fn git_worktree_isolation_is_represented_but_refused() {
        let (mut workspace, project_id) = workspace_with_project();
        let mut worktree = eight();
        worktree.concurrency.isolation_mode = IsolationMode::GitWorktree;

        let error = create(&mut workspace, &project_id, &worktree).unwrap_err();
        assert!(error.contains("next isolation milestone"));
    }

    #[test]
    fn auto_start_needs_an_order_to_start_in() {
        let (mut workspace, project_id) = workspace_with_project();
        let mut confused = eight();
        confused.concurrency.startup_mode = StartupMode::Manual;
        confused.concurrency.auto_start_assigned_terminals = true;

        assert!(create(&mut workspace, &project_id, &confused).is_err());

        // Manual with auto-start off is the ordinary "create only" case.
        confused.concurrency.auto_start_assigned_terminals = false;
        assert!(create(&mut workspace, &project_id, &confused).is_ok());
    }

    /// A workspace saved before concurrency existed ran one session at a time
    /// and started nothing by itself. Loading it must not change either.
    #[test]
    fn a_workspace_saved_before_concurrency_loads_as_one_manual_session() {
        let version_one = serde_json::json!({
            "id": "wsc_old", "projectId": "prj_1", "name": "alpha — 4 terminals",
            "createdAt": 1, "updatedAt": 1, "lastOpenedAt": 1, "setupVersion": 1,
            "layout": { "presetId": "agent-team", "rows": 2, "columns": 2,
                        "terminalCount": 4, "custom": false, "paneSizes": [] },
            "terminals": [{
                "id": "trm_a", "paneId": "pane_0", "position": 0,
                "runtimeId": "claude-code", "role": null, "displayName": "Terminal 1",
                "autoStart": false, "createdAt": 1
            }]
        });

        let parsed: WorkspaceConfiguration = serde_json::from_value(version_one).unwrap();
        assert_eq!(parsed.product_mode, ProductMode::ProofSpace);
        assert_eq!(parsed.concurrency, legacy_policy());
        assert_eq!(parsed.concurrency.maximum_concurrent_sessions, 1);
        assert!(!parsed.concurrency.auto_start_assigned_terminals);
        assert_eq!(parsed.concurrency.startup_mode, StartupMode::Manual);
        assert_eq!(
            parsed.concurrency.isolation_mode,
            IsolationMode::SharedProjectFolder
        );
        // The panes it did save are untouched.
        assert_eq!(parsed.terminals.len(), 1);
        assert_eq!(parsed.terminals[0].id, "trm_a");
        // And they start where they always did: the project root.
        assert_eq!(parsed.terminals[0].working_dir, None);
    }

    #[test]
    fn product_modes_have_stable_persistence_names() {
        assert_eq!(
            serde_json::to_value(ProductMode::ProofSpace).unwrap(),
            "proofspace"
        );
        assert_eq!(
            serde_json::to_value(ProductMode::ProofSwarm).unwrap(),
            "proofswarm"
        );
    }

    /// A stored file from before configurations existed must still load, and one
    /// with a garbled configuration list must not take the workspace with it.
    #[test]
    fn a_workspace_saved_before_configurations_still_loads() {
        let older = serde_json::json!({
            "version": 3,
            "importedLegacyTaskState": true,
            "importedLegacyProjects": true,
            "projects": [], "tasks": [], "plans": [],
            "agentRuns": [], "agentEvents": [], "evidence": [], "reviewResults": []
        });

        let parsed: Workspace = serde_json::from_value(older).unwrap();
        assert!(parsed.workspace_configurations.is_empty());
    }
}
