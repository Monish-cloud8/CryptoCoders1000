//! Several sign-ins per CLI, and a way to switch between them.
//!
//! ## The whole idea
//!
//! An account is **a directory**, not a credential. Every CLI here keeps its
//! login inside its own config folder, and every one of them takes an
//! environment variable that moves that folder. So switching accounts is:
//! point the CLI at a different directory and let it do its own login there.
//!
//! FlagForge AI therefore never reads, writes, parses, copies or stores a token,
//! a cookie or an API key for any of these agents. It makes empty folders and
//! names one of them. That is the entire mechanism, and it is why this file has
//! no secret handling in it to review — there is nothing here to leak.
//!
//! ## Why not every provider
//!
//! [`config_home_var`] is deliberately a short, closed list. A provider is only
//! switchable if its CLI documents a variable that relocates its config; for
//! anything else, FlagForge AI would be creating folders that nothing reads and
//! showing an "Active" badge that changes nothing. Those providers say plainly
//! that switching is not supported yet rather than pretending. Adding one later
//! is a line in the match below and nothing else.

use std::path::{Path, PathBuf};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

/// One stored sign-in slot for one agent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccount {
    pub id: String,
    /// The agent manifest id this account belongs to, e.g. `claude-code`.
    pub agent_id: String,
    /// What the user calls it — "Work", "Personal". Never an email we inferred.
    pub label: String,
    /// Exactly one account per agent may be active. Enforced by [`activate`].
    #[serde(default)]
    pub active: bool,
    pub created_at: u64,
}

/// The variable that moves a CLI's config directory, and therefore its login.
///
/// Only agents whose own documentation defines one appear here. Guessing a
/// variable name would produce an account that silently shares the default
/// login with every other account — the worst possible failure, because it
/// looks like it worked.
pub fn config_home_var(agent_id: &str) -> Option<&'static str> {
    match agent_id {
        crate::agents::AGENT_CLAUDE_CODE => Some("CLAUDE_CONFIG_DIR"),
        crate::agents::AGENT_CODEX_CLI => Some("CODEX_HOME"),
        _ => None,
    }
}

/// Fixed arguments for the vendor's own browser sign-in flow.
///
/// These stay separate from the display-only command string in the manifest:
/// the renderer can choose an account id, but can never choose a program or an
/// argument that FlagForge AI executes.
pub fn login_args(agent_id: &str) -> Option<&'static [&'static str]> {
    match agent_id {
        crate::agents::AGENT_CLAUDE_CODE => Some(&["auth", "login"]),
        crate::agents::AGENT_CODEX_CLI => Some(&["login"]),
        _ => None,
    }
}

/// Whether this agent can hold more than one account at all.
pub fn supports_switching(agent_id: &str) -> bool {
    config_home_var(agent_id).is_some()
}

/// Where one account's config lives: `<app data>/accounts/<id>`.
///
/// Derived from the id rather than stored, so no path from the renderer ever
/// reaches the filesystem and an account cannot be pointed at somebody else's
/// directory by editing the workspace file.
pub fn directory(root: &Path, account_id: &str) -> PathBuf {
    root.join("accounts").join(account_id)
}

/// Resolves only ids minted by FlagForge AI, for commands whose id comes from
/// the renderer or a hand-edited workspace file.
pub fn checked_directory(root: &Path, account_id: &str) -> Option<PathBuf> {
    is_our_id(account_id).then(|| directory(root, account_id))
}

/// Rejects anything that is not one of our own generated ids.
///
/// [`directory`] joins this onto the app-data root, so a value carrying `..` or
/// a separator would escape it. Ids are minted by `store::unique_id`, so a
/// failure here is a tampered workspace file rather than a user mistake.
fn is_our_id(account_id: &str) -> bool {
    !account_id.is_empty()
        && account_id.len() <= 64
        && account_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

pub const MAX_LABEL: usize = 40;

/// Cleans a user-typed label, or explains why it cannot be used.
pub fn validate_label(label: &str) -> Result<String, String> {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return Err("Give the account a name so you can tell it apart.".to_string());
    }
    if trimmed.chars().count() > MAX_LABEL {
        return Err(format!("Account names are at most {MAX_LABEL} characters."));
    }
    if trimmed.chars().any(char::is_control) {
        return Err("That name contains characters FlagForge AI cannot show.".to_string());
    }
    Ok(trimmed.to_string())
}

/// Makes exactly one account of an agent active, and returns whether it worked.
///
/// Every other account of the *same* agent is deactivated in the same pass, so
/// "two actives" is not a state this can produce. Other agents are untouched:
/// switching a Claude account must not sign anybody out of Codex.
pub fn activate(accounts: &mut [ProviderAccount], account_id: &str) -> bool {
    let Some(agent_id) = accounts
        .iter()
        .find(|entry| entry.id == account_id)
        .map(|entry| entry.agent_id.clone())
    else {
        return false;
    };
    for entry in accounts.iter_mut().filter(|e| e.agent_id == agent_id) {
        entry.active = entry.id == account_id;
    }
    true
}

/// Drops an account, handing the active slot back to the system default.
///
/// Removing the *active* account deliberately does not promote another one:
/// falling back to the CLI's own default login is the predictable answer, and
/// silently signing somebody into a different account because they deleted one
/// is not.
pub fn remove(accounts: &mut Vec<ProviderAccount>, account_id: &str) {
    accounts.retain(|entry| entry.id != account_id);
}

/// The active account for an agent, if it has one.
pub fn active_for<'a>(
    accounts: &'a [ProviderAccount],
    agent_id: &str,
) -> Option<&'a ProviderAccount> {
    accounts
        .iter()
        .find(|entry| entry.agent_id == agent_id && entry.active)
}

/* --- the launch-time view ------------------------------------------------
 *
 * Mirrors `agents::OVERRIDES`: the workspace file is the only writer, and this
 * is the copy `plan_launch` reads so it does not need an AppHandle. */

static ACCOUNTS: RwLock<Vec<ProviderAccount>> = RwLock::new(Vec::new());
static ROOT: RwLock<Option<PathBuf>> = RwLock::new(None);

pub fn publish(accounts: &[ProviderAccount], root: &Path) {
    if let Ok(mut stored) = ACCOUNTS.write() {
        *stored = accounts.to_vec();
    }
    if let Ok(mut stored) = ROOT.write() {
        *stored = Some(root.to_path_buf());
    }
}

/// The `(variable, directory)` a launch of this agent should run under.
///
/// `None` means "use whatever the CLI already does", which is the correct
/// answer for an agent with no active account *and* for one whose CLI has no
/// config-home variable. Both cases leave the environment untouched.
pub fn active_config_home(agent_id: &str) -> Option<(String, PathBuf)> {
    let variable = config_home_var(agent_id)?;
    let accounts = ACCOUNTS.read().ok()?;
    let account = active_for(&accounts, agent_id)?;
    if !is_our_id(&account.id) {
        return None;
    }
    let root = ROOT.read().ok()?.clone()?;
    Some((variable.to_string(), checked_directory(&root, &account.id)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(id: &str, agent: &str, active: bool) -> ProviderAccount {
        ProviderAccount {
            id: id.to_string(),
            agent_id: agent.to_string(),
            label: id.to_string(),
            active,
            created_at: 0,
        }
    }

    #[test]
    fn only_the_documented_providers_are_switchable() {
        assert_eq!(
            config_home_var(crate::agents::AGENT_CLAUDE_CODE),
            Some("CLAUDE_CONFIG_DIR")
        );
        assert_eq!(
            config_home_var(crate::agents::AGENT_CODEX_CLI),
            Some("CODEX_HOME")
        );
        // Guessing a variable for these would make every account share one
        // login while showing an Active badge that changed nothing.
        assert_eq!(config_home_var(crate::agents::AGENT_KIMI_CLI), None);
        assert_eq!(config_home_var("something-invented"), None);
    }

    #[test]
    fn switchable_providers_have_fixed_vendor_login_arguments() {
        assert_eq!(
            login_args(crate::agents::AGENT_CLAUDE_CODE),
            Some(&["auth", "login"][..])
        );
        assert_eq!(
            login_args(crate::agents::AGENT_CODEX_CLI),
            Some(&["login"][..])
        );
        assert_eq!(login_args(crate::agents::AGENT_KIMI_CLI), None);
    }

    #[test]
    fn activating_one_account_deactivates_its_siblings_only() {
        let mut accounts = vec![
            account("acc_a", "claude-code", true),
            account("acc_b", "claude-code", false),
            account("acc_c", "codex-cli", true),
        ];

        assert!(activate(&mut accounts, "acc_b"));

        assert!(!accounts[0].active, "the old Claude account stands down");
        assert!(accounts[1].active, "the named account is active");
        // Switching Claude must not sign anybody out of Codex.
        assert!(accounts[2].active, "another agent is untouched");
    }

    #[test]
    fn activating_an_unknown_account_changes_nothing() {
        let mut accounts = vec![account("acc_a", "claude-code", true)];
        assert!(!activate(&mut accounts, "acc_missing"));
        assert!(accounts[0].active);
    }

    #[test]
    fn removing_the_active_account_falls_back_to_the_system_default() {
        let mut accounts = vec![
            account("acc_a", "claude-code", true),
            account("acc_b", "claude-code", false),
        ];
        remove(&mut accounts, "acc_a");
        // Deliberately not promoted: signing somebody into a different account
        // because they deleted one is a surprise, and the CLI's own login is
        // the predictable fallback.
        assert_eq!(active_for(&accounts, "claude-code"), None);
    }

    #[test]
    fn an_account_directory_cannot_climb_out_of_the_app_data_root() {
        // Ids are minted by `store::unique_id`; anything else means the
        // workspace file was edited by hand.
        assert!(is_our_id("acc_01H8XK"));
        assert!(!is_our_id("../../etc"));
        assert!(!is_our_id("acc/../.."));
        assert!(!is_our_id(""));

        let root = Path::new("/tmp/proofstack");
        assert_eq!(
            directory(root, "acc_1"),
            Path::new("/tmp/proofstack/accounts/acc_1")
        );
        assert_eq!(checked_directory(root, "../../etc"), None);
    }

    #[test]
    fn a_label_has_to_be_something_a_person_can_read() {
        assert_eq!(validate_label("  Work  ").as_deref(), Ok("Work"));
        assert!(validate_label("   ").is_err());
        assert!(validate_label(&"x".repeat(MAX_LABEL + 1)).is_err());
        assert!(validate_label("bad\u{7}name").is_err());
    }

    #[test]
    fn no_active_account_means_the_environment_is_left_alone() {
        let accounts = vec![account("acc_a", "claude-code", false)];
        assert_eq!(active_for(&accounts, "claude-code"), None);
    }
}
