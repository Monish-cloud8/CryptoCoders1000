//! The plugin registry: third-party services an agent can act through.
//!
//! A plugin connects once to FlagForge AI — a token in the OS keychain, or an
//! OAuth grant — and is then available to every supported agent runtime.
//! At launch, every connected plugin becomes one MCP server in that CLI's
//! documented per-launch config shape. Configs hold only
//! `${PROOFSTACK_PLUGIN_*}` references;
//! the secret values ride the child's environment, resolved from the keychain
//! at spawn. No secret is ever written into a file or into an engine's own
//! configuration.

use crate::credentials::{CredentialStore, MacOsKeychainCredentialStore};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

/* --- the catalog --- */

/// How a user proves who they are to a service.
///
/// Every vendor here was audited against its current official documentation:
/// `OAuth` means the hosted MCP endpoint authenticates in the browser on
/// first use and FlagForge AI stores nothing. `OAuthClient` vendors also sign
/// in that way, but first demand the user's *own* registered OAuth client
/// (Google Workspace, HubSpot) — both parts live in the keychain and ride
/// the child environment at launch. The paste kinds store one secret the
/// user created on the vendor's page, in the OS keychain. `None` services
/// need no account at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PluginAuthKind {
    /// The endpoint's own sign-in; nothing secret is stored here.
    ///
    /// `rename_all = "camelCase"` would emit `oAuth` for this acronym; the
    /// renderer contract is `oauth`. The alias keeps older state files that
    /// already stored the camelCase spelling readable.
    #[serde(rename = "oauth", alias = "oAuth")]
    OAuth,
    /// Sign-in like [`PluginAuthKind::OAuth`], but the vendor requires the
    /// user's own OAuth client id and secret up front.
    #[serde(rename = "oauthClient", alias = "oAuthClient")]
    OAuthClient,
    /// One pasted token sent as a remote header.
    ApiKeyHeader,
    /// One pasted value handed to a local stdio server as an environment
    /// variable.
    EnvKey,
    /// A database the user points FlagForge AI at: host, port, name, user,
    /// password and TLS mode, assembled into one connection string.
    DatabaseCredentials,
    /// Public service: no account, no secret, nothing stored.
    None,
}

impl PluginAuthKind {
    /// Whether connecting stores something secret in the keychain.
    pub fn stores_secret(self) -> bool {
        !matches!(self, PluginAuthKind::OAuth | PluginAuthKind::None)
    }
}

/// How the agent reaches the service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum PluginTransport {
    /// A hosted MCP endpoint the CLI connects to over HTTP.
    Remote { url: String },
    /// A local process the CLI starts itself.
    Stdio { command: Vec<String> },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginEntry {
    pub id: String,
    pub display_name: String,
    /// One line, shown under the name. Never marketing copy.
    pub summary: String,
    /// `developer`, `marketing`, or `data`.
    pub category: &'static str,
    pub auth_kind: PluginAuthKind,
    pub transport: Option<PluginTransport>,
    /// Header carrying the credential for a remote server, when relevant.
    pub header_name: Option<String>,
    /// True when the endpoint was not confirmed against the vendor's docs,
    /// so the connect screen asks for it rather than assuming.
    pub endpoint_configurable: bool,
    /// Where the vendor documents the connection. Shown, never fetched.
    pub documentation_url: &'static str,
    /// What a pasted secret is called for this provider — "FAL key",
    /// "personal access token" — or None for sign-in providers.
    pub key_label: Option<&'static str>,
    /// Where the user creates that key. Shown as the setup link.
    pub key_url: Option<&'static str>,
    /// What connecting actually grants, in the vendor's own terms. Only what
    /// the connector's tools really touch; never aspirational copy.
    pub permissions: Vec<&'static str>,
    /// Numbered setup steps for the advanced paths, in the vendor's own
    /// order. Empty for one-click providers.
    pub setup_steps: Vec<&'static str>,
    /// How the connect card behaves, precomputed from the definition.
    pub flow: ConnectFlow,
}

impl PluginEntry {
    /// How the connect card behaves. Derived from the definition so the UI
    /// never guesses a provider's flow from its shape.
    pub fn connect_flow(&self) -> ConnectFlow {
        match self.auth_kind {
            // FlagForge AI runs the provider's discovered OAuth flow; nothing
            // is pasted on the connect card.
            PluginAuthKind::OAuth => ConnectFlow::Authorize,
            PluginAuthKind::OAuthClient => ConnectFlow::OauthClient,
            PluginAuthKind::None => ConnectFlow::Enable,
            PluginAuthKind::DatabaseCredentials => ConnectFlow::Database,
            _ => {
                if self.endpoint_configurable || self.transport.is_none() {
                    ConnectFlow::Configurable
                } else {
                    ConnectFlow::PasteKey
                }
            }
        }
    }
}

/// What clicking Connect does for one provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectFlow {
    /// Sign-in happens on the provider's page via MCP OAuth; FlagForge AI keeps
    /// the resulting grant in the OS keychain.
    Authorize,
    /// The vendor requires the user's own OAuth client: a provider-specific
    /// setup collects the client id and secret into the keychain first, then
    /// sign-in happens exactly like [`ConnectFlow::Authorize`].
    OauthClient,
    /// One provider-specific secret, created at `key_url`, stored in the OS
    /// keychain. The endpoint ships with the app.
    PasteKey,
    /// A database connection: one dedicated form (host, port, name, user,
    /// password, TLS), assembled and stored as a single keychain secret.
    Database,
    /// Nothing to authenticate. The card offers Enable, not Connect.
    Enable,
    /// The vendor publishes no hosted endpoint yet: an https URL is asked for
    /// alongside a provider-named credential, inside the advanced path.
    Configurable,
}

macro_rules! entry {
    (
        $id:literal, $name:literal, $summary:literal, $category:literal,
        $auth:ident, $transport:expr, $header:expr, $configurable:literal, $docs:literal
    ) => {
        PluginEntry {
            id: $id.to_string(),
            display_name: $name.to_string(),
            summary: $summary.to_string(),
            category: $category,
            auth_kind: PluginAuthKind::$auth,
            transport: $transport,
            header_name: {
                // Typed here so a bare `None` at the call site is unambiguous.
                let header: Option<&'static str> = $header;
                header.map(|value| value.to_string())
            },
            endpoint_configurable: $configurable,
            documentation_url: $docs,
            // Filled in from SETUP_FACTS after the table is built.
            key_label: None,
            key_url: None,
            permissions: Vec::new(),
            setup_steps: Vec::new(),
            flow: ConnectFlow::Configurable,
        }
    };
}

fn remote(url: &str) -> Option<PluginTransport> {
    Some(PluginTransport::Remote {
        url: url.to_string(),
    })
}

fn stdio(command: &[&str]) -> Option<PluginTransport> {
    Some(PluginTransport::Stdio {
        command: command.iter().map(|part| part.to_string()).collect(),
    })
}

const BEARER: Option<&str> = Some("Authorization");

/// Per-provider setup facts, each verified against the vendor's current
/// official documentation: what a pasted secret is called, where the user
/// creates one, what setup steps the advanced paths show verbatim, and what
/// connecting really grants. Kept beside the catalog table so each row stays
/// readable. Sign-in providers carry no key facts.
///
/// Row shape: (id, key label, key URL, setup steps, permissions).
type SetupFacts = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

static SETUP_FACTS: &[SetupFacts] = &[
    /* --- one-click sign-in (hosted MCP OAuth) --- */
    ("linear", "", "", &[],
        &["Find issues", "Create and update issues", "Comment on projects"]),
    ("notion", "", "", &[],
        &["Search pages", "Read page contents", "Create and edit pages"]),
    ("sentry", "", "", &[],
        &["Fetch errors and stack traces", "Read release health"]),
    ("atlassian", "", "", &[],
        &["Read Jira issues", "Read Confluence pages"]),
    ("stripe", "", "", &[],
        &["Read customers and invoices", "Read the product catalog", "Charges and refunds stay blocked"]),
    ("cloudflare", "", "", &[],
        &["Manage Workers", "Read documentation", "Configure DNS"]),
    ("vercel", "", "", &[],
        &["Read deployments and logs", "Manage project settings"]),
    ("figma", "", "", &[],
        &["Read designs and components", "Read comments on designs"]),
    ("posthog", "", "", &[],
        &["Query analytics events", "Read feature flags"]),
    ("higgsfield", "", "", &[],
        &["Generate images", "Generate videos", "Runs on your Higgsfield credits"]),
    ("apollo", "", "", &[],
        &["Search people and companies", "Enrich contacts mid-task"]),
    ("vidiq", "", "", &[],
        &["Research keywords", "Read your channel stats"]),
    ("gitlab", "", "", &[],
        &["Read merge requests", "Read pipeline status", "Read issues"]),
    ("circleci", "", "", &[],
        &["Read pipeline status", "Rerun workflows"]),
    ("airtable", "", "", &[],
        &["Read bases and records", "Create and update records"]),
    ("zapier", "", "", &[],
        &["Run the actions your Zaps expose to agents", "See only the tools your server publishes"]),
    ("semrush", "", "", &[],
        &["Keyword and ranking reports", "Backlink data"]),
    ("klaviyo", "", "", &[],
        &["Read profiles and events", "Draft campaigns and flows"]),
    ("ahrefs", "", "", &[],
        &["Site explorer data", "Keyword research"]),
    ("exa", "", "", &[],
        &["Web search results", "Read page contents"]),
    ("canva", "", "", &[],
        &["Search designs", "Create and edit designs"]),
    ("intercom", "", "", &[],
        &["Search conversations and contacts", "Read Help Center articles", "Add internal notes"]),
    ("monday", "", "", &[],
        &["Query boards and items", "Create and update items", "Build dashboards and reports"]),

    /* --- sign-in that first needs the user's own OAuth client --- */
    ("gmail", "", "",
        &["In Google Cloud Console, enable the Gmail API and the Gmail MCP API (gmailmcp.googleapis.com).",
          "Configure an OAuth consent screen, then create a Desktop-app OAuth client.",
          "Paste the client ID and secret below. Google's own page handles sign-in the first time an agent connects."],
        &["Read mail", "Send mail on the connected account"]),
    ("google-drive", "", "",
        &["In Google Cloud Console, enable the Drive API and the Drive MCP API (drivemcp.googleapis.com).",
          "Configure an OAuth consent screen, then create a Desktop-app OAuth client.",
          "Paste the client ID and secret below. Google's own page handles sign-in the first time an agent connects."],
        &["Search and read files you can open"]),
    ("hubspot", "", "",
        &["In HubSpot, go to Development → MCP Auth Apps and create an app.",
          "HubSpot generates the OAuth credentials; PKCE is required for all connections.",
          "Paste the client ID and secret below. HubSpot's own page handles sign-in the first time an agent connects."],
        &["Contacts, deals and CRM actions within your HubSpot permissions"]),
    ("slack", "", "",
        &["In Slack API, create or reuse an internal or directory-published app and enable the Slack MCP server.",
          "Add FlagForge AI's displayed loopback redirect URI under OAuth & Permissions.",
          "Paste the client ID and secret below. Slack's own page handles workspace sign-in."],
        &["Send messages", "Read channels you add it to"]),
    ("asana", "", "",
        &["In the Asana developer console, create an MCP app (V2 no longer supports dynamic client registration).",
          "Add FlagForge AI's displayed loopback redirect URI to the app.",
          "Paste the client ID and secret below. Asana's page handles workspace sign-in."],
        &["Read tasks and projects", "Create and update tasks", "Comment on work"]),
    ("box", "", "",
        &["In the Box Admin Console, enable the Box MCP Server and add Integration Credentials.",
          "Set FlagForge AI's displayed loopback redirect URI on those credentials.",
          "Paste the client ID and secret below. Box's page handles account sign-in."],
        &["Search files and folders", "Read file contents", "Ask Box AI about your content"]),

    /* --- one pasted secret, confirmed hosted endpoint --- */
    ("github", "Personal access token", "https://github.com/settings/personal-access-tokens/new", &[],
        &["Read repositories", "Read and create issues", "Read pull requests"]),
    ("x", "Bearer token", "https://developer.x.com/en/portal/dashboard", &[],
        &["Search posts and read your timeline", "Draft and publish through the X API"]),
    ("fal", "FAL key", "https://fal.ai/dashboard/keys", &[],
        &["Generate images", "Generate video", "Search fal's model catalog"]),
    ("supabase", "Access token", "https://supabase.com/dashboard/account/tokens", &[],
        &["Inspect projects", "Query databases", "Manage configurations"]),
    ("elevenlabs", "API key", "https://elevenlabs.io/app/settings/api-keys", &[],
        &["Generate speech audio", "Read voices and models"]),
    ("mailchimp", "Mandrill API key", "https://mandrillapp.com/settings", &[],
        &["Send transactional email through Mandrill", "Read sending history"]),
    ("brave-search", "Brave Search API key", "https://api-dashboard.search.brave.com/register", &[],
        &["Web search results"]),

    /* --- advanced: no hosted endpoint exists yet; bring your own --- */
    ("youtube", "API credential",
        "https://console.cloud.google.com/apis/library/youtube.googleapis.com",
        &["Google publishes no hosted MCP server for the YouTube Data API yet.",
          "Run an MCP server for YouTube that you trust, then point FlagForge AI at its https endpoint.",
          "Paste the credential that server expects alongside the URL."],
        &[]),
    ("google-analytics", "API credential",
        "https://console.cloud.google.com/apis/library/analyticsdata.googleapis.com",
        &["Google publishes no hosted MCP server for the Analytics Data API yet.",
          "Run an MCP server for Analytics that you trust, then point FlagForge AI at its https endpoint.",
          "Paste the credential that server expects alongside the URL."],
        &[]),
    ("search-console", "API credential", "https://developers.google.com/webmaster-tools",
        &["Google publishes no hosted MCP server for Search Console yet.",
          "Run an MCP server for Search Console that you trust, then point FlagForge AI at its https endpoint.",
          "Paste the credential that server expects alongside the URL."],
        &[]),
    ("linkedin", "Access token", "https://www.linkedin.com/developers/apps",
        &["LinkedIn has no hosted MCP server; posting requires your own developer app.",
          "Create an app at linkedin.com/developers, request the Share on LinkedIn product, and mint an access token.",
          "Point FlagForge AI at the MCP server you trust and paste the token it expects."],
        &[]),
    ("instagram", "Access token", "https://developers.facebook.com/docs/instagram-platform",
        &["Publishing runs through Meta's Graph API and needs a Meta app linked to your account.",
          "Create the app at developers.facebook.com, connect an Instagram Business account, and mint an access token.",
          "Point FlagForge AI at the MCP server you trust and paste the token it expects."],
        &[]),
    ("tiktok", "Access token", "https://developers.tiktok.com/doc/overview",
        &["TikTok has no hosted MCP server; Content Posting API access needs your own developer app.",
          "Create the app at developers.tiktok.com and mint an access token with the posting scopes.",
          "Point FlagForge AI at the MCP server you trust and paste the token it expects."],
        &[]),
    ("reddit", "OAuth credential", "https://www.reddit.com/prefs/apps",
        &["Reddit's API is OAuth 2.0 and needs an app you register yourself.",
          "Create a script or web app at reddit.com/prefs/apps and note its credentials.",
          "Point FlagForge AI at the MCP server you trust and paste the token it expects."],
        &[]),
    ("discord", "Bot token", "https://discord.com/developers/applications",
        &["Discord bots authenticate with a bot token from your own application.",
          "Create the app at discord.com/developers, invite the bot to your server, and copy its token.",
          "Point FlagForge AI at the MCP server you trust and paste the token it expects."],
        &[]),
    ("wordpress", "Application password", "https://wordpress.org/documentation/article/manage-application-passwords/",
        &["WordPress sites accept Application Passwords — a core feature under Users → Profile.",
          "Install Automattic's WordPress MCP plugin on your site to expose an MCP endpoint.",
          "Point FlagForge AI at your site's MCP URL and paste an application password."],
        &[]),
    ("workday", "API credential", "https://developer.workday.com/",
        &["Workday publishes no public hosted MCP server for tenant data.",
          "Run or subscribe to an MCP server that talks to your Workday tenant, then point FlagForge AI at its https endpoint.",
          "Paste the credential that server expects alongside the URL."],
        &[]),
];

fn apply_setup_facts(entries: &mut [PluginEntry]) {
    for entry in entries {
        entry.flow = entry.connect_flow();
        if let Some((_, label, url, steps, permissions)) =
            SETUP_FACTS.iter().find(|(id, _, _, _, _)| *id == entry.id)
        {
            entry.key_label = Some(label);
            entry.key_url = Some(url);
            entry.setup_steps = steps.to_vec();
            entry.permissions = permissions.to_vec();
        } else {
            // A provider without audited facts gets none: the connect card
            // then claims nothing specific rather than inventing permissions.
            entry.key_label = match entry.auth_kind {
                PluginAuthKind::OAuth | PluginAuthKind::OAuthClient | PluginAuthKind::None => None,
                _ => Some("Access token"),
            };
            entry.key_url = None;
            entry.permissions = Vec::new();
            entry.setup_steps = Vec::new();
        }
        // A secret-bearing provider always names what to paste.
        if entry.auth_kind.stores_secret() && !entry.key_label.is_some() {
            entry.key_label = Some("Access token");
        }
        // Sign-in providers never claim key facts they do not use.
        if matches!(
            entry.auth_kind,
            PluginAuthKind::OAuth | PluginAuthKind::OAuthClient | PluginAuthKind::None
        ) {
            entry.key_label = None;
            entry.key_url = None;
        }
    }
}

/// Every plugin this build ships. Order is presentation order: the services
/// people reach for first lead the list, and the rest follow by category.
///
/// Every row's endpoint and authentication method was checked against the
/// vendor's own documentation before shipping. Where a vendor publishes no
/// hosted MCP server, the entry says so and stays in the advanced path
/// rather than pretending an endpoint exists.
pub fn catalog() -> Vec<PluginEntry> {
    let mut entries = vec![
        /* --- the everyday set --- */
        entry!("x", "X",
            "Post, reply, and read your timeline.",
            "marketing", ApiKeyHeader, remote("https://api.x.com/mcp"),
            BEARER, false, "https://docs.x.com/tools/mcp"),
        entry!("apollo", "Apollo",
            "Find leads and enrich contacts mid-task.",
            "marketing", OAuth, remote("https://mcp.apollo.io/mcp"),
            None, false, "https://docs.apollo.io/docs/apollo-mcp"),
        entry!("vidiq", "vidIQ",
            "Research keywords and read your channel stats.",
            "marketing", OAuth, remote("https://mcp.vidiq.com/mcp"),
            None, false, "https://vidiq.com/mcp/"),
        entry!("higgsfield", "Higgsfield",
            "Generate images and videos with your Higgsfield credits.",
            "marketing", OAuth, remote("https://mcp.higgsfield.ai/mcp"),
            None, false, "https://higgsfield.ai/mcp"),
        entry!("fal", "fal",
            "Generate images and videos with your fal.ai key.",
            "marketing", ApiKeyHeader, remote("https://mcp.fal.ai/mcp"),
            BEARER, false, "https://fal.ai/docs/documentation/setting-up/mcp"),
        entry!("youtube", "YouTube",
            "Read and manage the connected channel through a server you trust.",
            "marketing", ApiKeyHeader, None,
            BEARER, true, "https://developers.google.com/youtube"),
        entry!("github", "GitHub",
            "Read repos, issues, and pull requests with a GitHub personal access token.",
            "developer", ApiKeyHeader, remote("https://api.githubcopilot.com/mcp/"),
            BEARER, false, "https://github.com/github/github-mcp-server"),
        entry!("linear", "Linear",
            "Find, create, and update issues, projects, and comments.",
            "developer", OAuth, remote("https://mcp.linear.app/mcp"),
            None, false, "https://linear.app/docs/mcp"),
        entry!("asana", "Asana",
            "Plan, assign, and track tasks across projects and workspaces.",
            "developer", OAuthClient, remote("https://mcp.asana.com/v2/mcp"),
            None, false, "https://developers.asana.com/docs/using-asanas-mcp-server"),
        entry!("monday", "monday.com",
            "Query boards, create items, and report on work from your monday.com account.",
            "developer", OAuth, remote("https://mcp.monday.com/mcp"),
            None, false, "https://developer.monday.com/api-reference/docs/compatible-mcp-clients"),
        entry!("stripe", "Stripe",
            "Read customers, invoices, and the catalog. Charges and refunds stay blocked.",
            "developer", OAuth, remote("https://mcp.stripe.com"),
            None, false, "https://docs.stripe.com/mcp"),
        entry!("cloudflare", "Cloudflare",
            "Manage Workers, DNS, R2, and D1 on your account.",
            "developer", OAuth, remote("https://mcp.cloudflare.com/mcp"),
            None, false, "https://developers.cloudflare.com/agents/model-context-protocol/"),
        entry!("gmail", "Gmail",
            "Read and send mail on your Google account.",
            "data", OAuthClient, remote("https://gmailmcp.googleapis.com/mcp/v1"),
            None, false, "https://developers.google.com/workspace/gmail/api/guides/configure-mcp-server"),
        entry!("supabase", "Supabase",
            "Inspect and change your Supabase projects.",
            "developer", ApiKeyHeader, remote("https://mcp.supabase.com/mcp"),
            BEARER, false, "https://supabase.com/docs/guides/getting-started/mcp"),
        entry!("vercel", "Vercel",
            "Deployments, logs and project management.",
            "developer", OAuth, remote("https://mcp.vercel.com"),
            None, false, "https://vercel.com/docs/agent-resources/vercel-mcp"),

        /* --- developer --- */
        entry!("notion", "Notion",
            "Search, read and write pages and databases.",
            "developer", OAuth, remote("https://mcp.notion.com/mcp"),
            None, false, "https://developers.notion.com/docs/mcp"),
        entry!("sentry", "Sentry",
            "Fetch errors, stack traces and release health.",
            "developer", OAuth, remote("https://mcp.sentry.dev/mcp"),
            None, false, "https://docs.sentry.io/product/sentry-mcp/"),
        entry!("slack", "Slack",
            "Send messages and read channels in your workspace.",
            "developer", OAuthClient, remote("https://mcp.slack.com/mcp"),
            None, false, "https://docs.slack.dev/ai/slack-mcp-server"),
        entry!("atlassian", "Atlassian (Jira & Confluence)",
            "Jira issues and Confluence pages through Atlassian's host.",
            "developer", OAuth, remote("https://mcp.atlassian.com/v1/mcp/authv2"),
            None, false, "https://www.atlassian.com/platform/remote-mcp-server"),
        entry!("gitlab", "GitLab",
            "Merge requests, pipelines and issues — GitLab's official server.",
            "developer", OAuth, remote("https://gitlab.com/api/v4/mcp"),
            None, false, "https://docs.gitlab.com/user/model_context_protocol/mcp_server/"),
        entry!("circleci", "CircleCI",
            "Pipeline status and reruns on CircleCI's hosted server.",
            "developer", OAuth, remote("https://mcp.circleci.com/v1/mcp"),
            None, false, "https://circleci.com/product/mcp/"),
        entry!("figma", "Figma",
            "Read designs, components and comments into code.",
            "developer", OAuth, remote("https://mcp.figma.com/mcp"),
            None, false, "https://developers.figma.com/docs/figma-mcp-server/"),
        entry!("postgres", "PostgreSQL (your instance)",
            "Read-only queries against a database you point it at.",
            "developer", DatabaseCredentials, stdio(&["npx", "-y", "@modelcontextprotocol/server-postgres"]),
            None, false, "https://github.com/modelcontextprotocol/servers/tree/main/src/postgres"),
        entry!("deepwiki", "DeepWiki",
            "Ask questions about any public GitHub repository. Free, no account.",
            "developer", None, remote("https://mcp.deepwiki.com/mcp"),
            None, false, "https://mcp.deepwiki.com/"),
        entry!("context7", "Context7",
            "Current library and framework documentation while coding. Free, no account.",
            "developer", None, remote("https://mcp.context7.com/mcp"),
            None, false, "https://github.com/upstash/context7"),

        /* --- marketing --- */
        entry!("linkedin", "LinkedIn",
            "Post and manage company pages through your own developer app.",
            "marketing", ApiKeyHeader, None,
            BEARER, true, "https://learn.microsoft.com/en-us/linkedin/"),
        entry!("instagram", "Instagram",
            "Publish and schedule content through Meta's Graph API.",
            "marketing", ApiKeyHeader, None,
            BEARER, true, "https://developers.facebook.com/docs/instagram-platform"),
        entry!("tiktok", "TikTok",
            "Post videos and read performance through your own developer app.",
            "marketing", ApiKeyHeader, None,
            BEARER, true, "https://developers.tiktok.com/doc/overview"),
        entry!("reddit", "Reddit",
            "Post, comment and monitor subreddits via Reddit's OAuth API.",
            "marketing", ApiKeyHeader, None,
            BEARER, true, "https://www.reddit.com/dev/api"),
        entry!("discord", "Discord",
            "Send messages and manage a community server with a bot token.",
            "marketing", ApiKeyHeader, None,
            BEARER, true, "https://discord.com/developers/docs"),
        entry!("wordpress", "WordPress",
            "Publish posts to your own site over XML-RPC or REST.",
            "marketing", ApiKeyHeader, None,
            BEARER, true, "https://developer.wordpress.org/rest-api/"),
        entry!("shopify", "Shopify Dev",
            "Shopify development docs and Liquid reference. Free, no account.",
            "marketing", None, stdio(&["npx", "-y", "@shopify/dev-mcp@latest"]),
            None, false, "https://shopify.dev/docs/apps/build/devmcp"),
        entry!("mailchimp", "Mailchimp (Transactional)",
            "Send transactional email through Mailchimp's Mandrill MCP server.",
            "marketing", ApiKeyHeader, remote("https://mandrillapp.com/mcp"),
            BEARER, false, "https://mailchimp.com/developer/transactional/guides/how-to-use-mailchimps-transactional-messaging-mcp/"),
        entry!("klaviyo", "Klaviyo",
            "Email flows, campaigns and profiles through Klaviyo's host.",
            "marketing", OAuth, remote("https://mcp.klaviyo.com/mcp"),
            None, false, "https://developers.klaviyo.com/en/docs/klaviyo_mcp_server"),
        entry!("hubspot", "HubSpot",
            "Contacts, deals and CRM actions through HubSpot's host.",
            "marketing", OAuthClient, remote("https://mcp.hubspot.com"),
            None, false, "https://developers.hubspot.com/docs/apps/developer-platform/build-apps/integrate-with-the-remote-hubspot-mcp-server"),
        entry!("intercom", "Intercom",
            "Search conversations, contacts, and Help Center articles in your workspace.",
            "marketing", OAuth, remote("https://mcp.intercom.com/mcp"),
            None, false, "https://developers.intercom.com/docs/guides/mcp"),
        entry!("canva", "Canva",
            "Generate and edit designs from a chat — sign in on Canva's page.",
            "marketing", OAuth, remote("https://mcp.canva.com/mcp"),
            None, false, "https://www.canva.dev/docs/mcp/"),
        entry!("buffer", "Buffer",
            "Schedule posts across social networks.",
            "marketing", ApiKeyHeader, None,
            BEARER, true, "https://buffer.com/developers"),
        entry!("zapier", "Zapier",
            "Trigger any Zap — thousands of apps behind one connection.",
            "marketing", OAuth, remote("https://mcp.zapier.com/api/v1/connect"),
            None, false, "https://docs.zapier.com/mcp/get-started/authentication"),
        entry!("semrush", "Semrush",
            "Keyword, ranking and backlink data through Semrush's host.",
            "marketing", OAuth, remote("https://mcp.semrush.com/v2/mcp"),
            None, false, "https://developer.semrush.com/api/introduction/semrush-mcp/"),
        entry!("ahrefs", "Ahrefs",
            "Site explorer and keyword research through Ahrefs' host.",
            "marketing", OAuth, remote("https://api.ahrefs.com/mcp/mcp"),
            None, false, "https://docs.ahrefs.com/mcp/docs/introduction"),

        /* --- data --- */
        entry!("google-drive", "Google Drive",
            "Search and read files you can open on your Google account.",
            "data", OAuthClient, remote("https://drivemcp.googleapis.com/mcp/v1"),
            None, false, "https://developers.google.com/workspace/drive/api/guides/configure-mcp-server"),
        entry!("box", "Box",
            "Search, read, and ask Box AI about files in your Box account.",
            "data", OAuthClient, remote("https://mcp.box.com"),
            None, false, "https://developer.box.com/guides/box-mcp"),
        entry!("airtable", "Airtable",
            "Bases as structured data for agents.",
            "data", OAuth, remote("https://mcp.airtable.com/mcp"),
            None, false, "https://support.airtable.com/docs/using-the-airtable-mcp-server"),
        entry!("workday", "Workday",
            "HR and finance data through a Workday MCP server you trust.",
            "data", ApiKeyHeader, None,
            BEARER, true, "https://developer.workday.com/"),
        entry!("google-analytics", "Google Analytics",
            "Traffic and behaviour reports through a server you trust.",
            "data", ApiKeyHeader, None,
            BEARER, true, "https://developers.google.com/analytics"),
        entry!("search-console", "Google Search Console",
            "Search performance for your properties through a server you trust.",
            "data", ApiKeyHeader, None,
            BEARER, true, "https://developers.google.com/webmaster-tools"),
        entry!("brave-search", "Brave Search",
            "Web search results for research tasks.",
            "data", EnvKey, stdio(&["npx", "-y", "@modelcontextprotocol/server-brave-search"]),
            None, false, "https://github.com/modelcontextprotocol/servers/tree/main/src/brave-search"),
        entry!("exa", "Exa",
            "Semantic web search tuned for agents — sign in to lift rate limits.",
            "data", OAuth, remote("https://mcp.exa.ai/mcp"),
            None, false, "https://docs.exa.ai/reference/mcp"),
        entry!("elevenlabs", "ElevenLabs",
            "Text-to-speech audio generation.",
            "data", ApiKeyHeader, remote("https://mcp.elevenlabs.io/mcp"),
            Some("xi-api-key"), true, "https://elevenlabs.io/docs/capabilities/text-to-speech/mcp"),
        entry!("posthog", "PostHog",
            "Product analytics events, cohorts and feature flags.",
            "data", OAuth, remote("https://mcp.posthog.com/mcp"),
            None, false, "https://posthog.com/docs/model-context-protocol"),
    ];
    apply_setup_facts(&mut entries);
    entries
}

pub fn catalog_entry(id: &str) -> Option<PluginEntry> {
    catalog().into_iter().find(|entry| entry.id == id)
}

/// One plugin's definition — catalog or user-defined — with a user-supplied
/// endpoint override applied. The registry's single source of truth for how
/// a provider is reached, shared by discovery, verification and launch.
pub fn definition(plugin_id: &str) -> Option<PluginEntry> {
    let state = load_state();
    let mut entry = catalog_entry(plugin_id).or_else(|| {
        state
            .custom_plugins
            .iter()
            .find(|custom| custom.id == plugin_id)
            .map(|custom| PluginEntry {
                id: custom.id.clone(),
                display_name: custom.display_name.clone(),
                summary: custom.summary.clone(),
                category: "custom",
                auth_kind: custom.auth_kind,
                transport: Some(custom.transport.clone()),
                header_name: custom.header_name.clone(),
                endpoint_configurable: false,
                documentation_url: "",
                flow: ConnectFlow::Authorize,
                key_label: None,
                key_url: None,
                permissions: Vec::new(),
                setup_steps: Vec::new(),
            })
    })?;
    if let (Some(PluginTransport::Remote { .. }), Some(url)) =
        (&entry.transport, state.endpoint_overrides.get(plugin_id))
    {
        entry.transport = Some(PluginTransport::Remote { url: url.clone() });
    }
    Some(entry)
}

/// The environment variable name one plugin's secret travels under. Only
/// uppercase, digits and underscores after the namespace prefix, so the same
/// name passes both the config-file expansion and the child-env rules.
pub fn env_var_name(plugin_id: &str) -> Option<String> {
    let upper = plugin_id.to_ascii_uppercase().replace('-', "_");
    if upper.is_empty()
        || !upper
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
        || !upper
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_uppercase())
    {
        return None;
    }
    Some(format!("PROOFSTACK_PLUGIN_{upper}"))
}

/// The keychain service suffix one plugin's credential lives under. Kept
/// distinct from model-provider keys by the leading `plugin.` segment.
pub fn credential_id(plugin_id: &str) -> String {
    format!("plugin.{plugin_id}")
}

/// The keychain entry holding the OAuth client id for an
/// [`PluginAuthKind::OAuthClient`] plugin. Its secret lives under its own
/// [`oauth_client_secret_credential_id`] entry so the access token granted
/// by the sign-in can occupy the standard [`credential_id`] slot.
pub fn oauth_client_credential_id(plugin_id: &str) -> String {
    format!("{}.client-id", credential_id(plugin_id))
}

/// The keychain entry holding the user's own OAuth client secret for an
/// [`PluginAuthKind::OAuthClient`] plugin.
pub fn oauth_client_secret_credential_id(plugin_id: &str) -> String {
    format!("{}.client-secret", credential_id(plugin_id))
}

/// The keychain entry holding a dynamically registered client's secret
/// (RFC 7591), when the provider returned one. Public clients store none.
pub fn dcr_secret_credential_id(plugin_id: &str) -> String {
    format!("{}.dcr-secret", credential_id(plugin_id))
}

/// Structured database credentials, collected by the dedicated PostgreSQL
/// form. Assembled into one libpq connection string before storage so the
/// launch path needs no special case beyond `$SECRET` substitution.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseInput {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub username: String,
    pub password: String,
    /// libpq `sslmode`: `disable`, `prefer`, or `require`.
    #[serde(default = "default_ssl_mode")]
    pub ssl_mode: String,
}

fn default_ssl_mode() -> String {
    "prefer".to_string()
}

/// Percent-encodes one userinfo/path segment per RFC 3986: unreserved
/// characters pass through; everything else becomes `%XX`. Keeps passwords
/// with `/`, `@`, `:` or spaces from corrupting the URL's structure.
fn percent_encode_segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Builds the libpq connection string the stdio Postgres server receives as
/// its single argument. Every field is validated here, in Rust — the UI is
/// never trusted to have checked anything.
pub fn build_database_secret(input: &DatabaseInput) -> Result<String, String> {
    let host = input.host.trim();
    if host.is_empty() || host.len() > 255 {
        return Err("Give the database host between 1 and 255 characters.".to_string());
    }
    if host.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err("The host may not contain spaces or control characters.".to_string());
    }
    let name = input.database.trim();
    if name.is_empty() || name.chars().any(char::is_control) || name.len() > 128 {
        return Err("Give the database name without control characters (max 128).".to_string());
    }
    let user = input.username.trim();
    if user.is_empty() || user.chars().any(char::is_control) || user.len() > 128 {
        return Err("Give the username without control characters (max 128).".to_string());
    }
    if input.password.is_empty() || input.password.chars().any(char::is_control) {
        return Err(
            "The password must be non-empty and contain no control characters.".to_string(),
        );
    }
    if input.password.len() > 1024 {
        return Err("That password is too long to be one.".to_string());
    }
    if !matches!(input.ssl_mode.as_str(), "disable" | "prefer" | "require") {
        return Err("SSL mode must be disable, prefer, or require.".to_string());
    }
    Ok(format!(
        "postgresql://{}:{}@{}:{}/{}?sslmode={}",
        percent_encode_segment(user),
        percent_encode_segment(&input.password),
        host,
        input.port,
        percent_encode_segment(name),
        input.ssl_mode
    ))
}

/* --- stored state --- */

/// Where one connection stands, as far as FlagForge AI can truthfully know.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionStatus {
    /// Connected and ready to inject.
    #[default]
    Connected,
    /// The provider reported the grant expired; reconnect to renew it.
    Expired,
    /// The provider's audited method changed since this connection was made,
    /// or its sign-in must happen again. Shown as a legacy banner.
    ReauthorizationRequired,
    /// The credential is missing or the keychain refused it.
    Error,
}

/// One connected plugin. Holds no secret — only that one exists and when.
/// `account_label` is reserved for naming which account a connection is for;
/// the model already supports several connections per plugin id.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginConnection {
    pub plugin_id: String,
    /// Milliseconds since the Unix epoch.
    pub connected_at: u64,
    pub auth_kind: PluginAuthKind,
    #[serde(default)]
    pub status: ConnectionStatus,
    #[serde(default)]
    pub account_label: Option<String>,
    /// Absolute epoch seconds at which the provider's OAuth grant expires.
    /// Absent for pasted secrets, which never expire on their own.
    #[serde(default)]
    pub token_expires_at: Option<u64>,
}

/// A plugin the user defined themselves, because the catalog does not ship it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomPlugin {
    pub id: String,
    pub display_name: String,
    pub summary: String,
    pub transport: PluginTransport,
    pub auth_kind: PluginAuthKind,
    /// Header carrying the credential for a remote server.
    pub header_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PluginState {
    #[serde(default)]
    connections: Vec<PluginConnection>,
    /// Per plugin, which agent ids may see it at launch.
    #[serde(default)]
    enabled_agents: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    custom_plugins: Vec<CustomPlugin>,
    /// Per plugin, an endpoint the user supplied where the catalog ships
    /// none. Validated on the way in, used instead of the shipped URL.
    #[serde(default)]
    endpoint_overrides: BTreeMap<String, String>,
}

static ROOT: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Published once at startup so the launch path can reach state without an
/// [`AppHandle`], exactly like the usage-capture root.
pub fn publish_root(root: &Path) {
    if let Ok(mut slot) = ROOT.write() {
        *slot = Some(root.join("plugins"));
    }
}

pub(crate) fn root() -> Result<PathBuf, String> {
    ROOT.read()
        .ok()
        .and_then(|slot| slot.clone())
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| "The plugins folder is not available yet.".to_string())
}

fn state_file() -> Result<PathBuf, String> {
    Ok(root()?.join("state.json"))
}

fn load_state() -> PluginState {
    let Ok(path) = state_file() else {
        return PluginState::default();
    };
    let Ok(text) = fs_read(&path) else {
        return PluginState::default();
    };
    let Ok(raw) = serde_json::from_str::<serde_json::Value>(&text) else {
        return PluginState::default();
    };
    let mut state = serde_json::from_value::<PluginState>(raw.clone()).unwrap_or_default();

    // OAuth-client records written before connection statuses existed used
    // the base plugin credential slot for the user's client secret. That slot
    // now belongs exclusively to the access token granted by browser sign-in.
    // The missing `status` field is the version signal: modern records always
    // serialize it, so we never guess based on the shape/value of a secret.
    let legacy_oauth_clients = raw
        .get("connections")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|connection| connection.get("status").is_none())
        .filter(|connection| {
            matches!(
                connection
                    .get("authKind")
                    .and_then(serde_json::Value::as_str),
                Some("oauthClient" | "oAuthClient")
            )
        })
        .filter_map(|connection| {
            connection
                .get("pluginId")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .collect::<BTreeSet<_>>();

    if !legacy_oauth_clients.is_empty() {
        for plugin_id in &legacy_oauth_clients {
            migrate_legacy_oauth_client_secret(plugin_id);
        }
        for record in &mut state.connections {
            if legacy_oauth_clients.contains(&record.plugin_id) {
                record.status = ConnectionStatus::ReauthorizationRequired;
            }
        }
        // Best effort. Even if the metadata write fails, this in-memory read
        // remains fail-closed and the next load can retry the migration.
        let _ = persist(&state);
    }

    state
}

/// Moves the one legacy OAuth-client secret shape into its dedicated slot.
/// The caller has already proved the record predates status-bearing state, so
/// a base-slot value here is the old client secret, not a modern access token.
fn migrate_legacy_oauth_client_secret(plugin_id: &str) {
    let base_id = credential_id(plugin_id);
    let client_secret_id = oauth_client_secret_credential_id(plugin_id);
    let store = MacOsKeychainCredentialStore;

    let already_migrated = store
        .read_vault_only(&client_secret_id)
        .ok()
        .flatten()
        .is_some();
    if !already_migrated {
        if let Some(secret) = store.read_vault_only(&base_id).ok().flatten() {
            if store.save(&client_secret_id, &secret).is_ok() {
                let _ = store.remove(&base_id);
                return;
            }
        }

        // On macOS, old releases may still have a per-provider Keychain item.
        // Reading the new client-secret id invokes the credential store's
        // narrowly-scoped legacy migration and removes that old item.
        let _ = store.read(&client_secret_id);
    }

    // A successfully migrated old record must never leave its former client
    // secret looking like a usable OAuth access token.
    if store
        .read_vault_only(&client_secret_id)
        .ok()
        .flatten()
        .is_some()
    {
        let _ = store.remove(&base_id);
    }
}

/// Atomic write: a partial state.json must never be readable back as valid.
fn persist(state: &PluginState) -> Result<(), String> {
    let path = state_file()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("The plugins folder could not be created: {error}"))?;
    }
    let text = serde_json::to_string_pretty(state)
        .map_err(|error| format!("Plugin state could not be encoded: {error}"))?;
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, text)
        .map_err(|error| format!("Plugin state could not be written: {error}"))?;
    std::fs::rename(&temp, &path)
        .map_err(|error| format!("Plugin state could not be saved: {error}"))?;
    Ok(())
}

fn fs_read(path: &Path) -> Result<String, std::io::Error> {
    std::fs::read_to_string(path)
}

/* --- what the renderer sees --- */

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginConnectionView {
    pub plugin_id: String,
    pub connected_at: u64,
    pub auth_kind: PluginAuthKind,
    pub status: ConnectionStatus,
    /// Which account this is, when the provider names one. Never a secret.
    pub account_label: Option<String>,
    /// Only ever the last four characters, when a secret is stored.
    pub last_four_characters: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginsView {
    /// False when the OS keychain cannot be reached: connecting with a secret
    /// stays disabled rather than falling back to plain text.
    pub store_available: bool,
    pub entries: Vec<PluginEntry>,
    pub connections: Vec<PluginConnectionView>,
    /// Agent ids per connected plugin id. Absent means not yet chosen, which
    /// behaves as "every agent that can load plugins".
    pub enabled_agents: BTreeMap<String, Vec<String>>,
}

/// What one stored record's passive status is: token expiry (with the OAuth
/// flow's 60-second skew) and a catalog auth-method change. Secret presence is
/// checked only by an explicit verify or launch, so opening the app never
/// walks every credential and triggers a macOS prompt per legacy item.
fn effective_status(
    record: &PluginConnection,
) -> (
    ConnectionStatus,
    Option<crate::credentials::CredentialStatus>,
) {
    let mut status = record.status;
    if let Some(expires_at) = record.token_expires_at {
        // Expire with the same 60-second skew the OAuth flow uses, so a
        // token is never treated as connected past its useful life.
        if status == ConnectionStatus::Connected && now_secs() + 60 >= expires_at {
            status = ConnectionStatus::Expired;
        }
    }
    if let Some(entry) = catalog_entry(&record.plugin_id) {
        if entry.auth_kind != record.auth_kind && status == ConnectionStatus::Connected {
            // The vendor's audited method changed since this record was
            // written — the legacy banner, with a reconnect path.
            status = ConnectionStatus::ReauthorizationRequired;
        }
    }
    let mut keychain = None;
    let catalog_oauth = catalog_entry(&record.plugin_id).is_some()
        && matches!(
            record.auth_kind,
            PluginAuthKind::OAuth | PluginAuthKind::OAuthClient
        );
    if catalog_oauth {
        // A passive state read must not validate every secret. The actual
        // verify/launch path reads the vault when it needs the credential.
        keychain = Some(MacOsKeychainCredentialStore.status(&credential_id(&record.plugin_id)));
        if keychain.as_ref().is_some_and(|status| !status.configured)
            && status == ConnectionStatus::Connected
        {
            status = ConnectionStatus::ReauthorizationRequired;
        }
    } else if record.auth_kind.stores_secret() {
        keychain = Some(MacOsKeychainCredentialStore.status(&credential_id(&record.plugin_id)));
        if keychain.as_ref().is_some_and(|status| !status.configured)
            && status == ConnectionStatus::Connected
        {
            status = ConnectionStatus::Error;
        }
    }
    (status, keychain)
}

impl PluginsView {
    fn build(state: &PluginState) -> Self {
        let store_available = MacOsKeychainCredentialStore.is_available();
        let mut entries = catalog();
        for custom in &state.custom_plugins {
            entries.push(PluginEntry {
                id: custom.id.clone(),
                display_name: custom.display_name.clone(),
                summary: custom.summary.clone(),
                category: "custom",
                auth_kind: custom.auth_kind,
                transport: Some(custom.transport.clone()),
                header_name: custom.header_name.clone(),
                endpoint_configurable: false,
                documentation_url: "",
                flow: ConnectFlow::PasteKey,
                key_label: None,
                key_url: None,
                permissions: Vec::new(),
                setup_steps: Vec::new(),
            });
        }
        let mut connections = Vec::new();
        for record in &state.connections {
            // Effective status: what the stored record says, corrected by
            // what FlagForge AI can verify locally.
            let (status, keychain) = effective_status(record);
            connections.push(PluginConnectionView {
                plugin_id: record.plugin_id.clone(),
                connected_at: record.connected_at,
                auth_kind: record.auth_kind,
                status,
                account_label: record.account_label.clone(),
                last_four_characters: keychain.and_then(|status| status.last_four_characters),
            });
        }
        Self {
            store_available,
            entries,
            connections,
            enabled_agents: state.enabled_agents.clone(),
        }
    }

    /// The ids of runtimes with a verified FlagForge AI MCP adapter. Rust's
    /// manifest list is the authority — the renderer never names agents here.
    fn capable_agent_ids() -> Vec<String> {
        let mut ids: Vec<String> = crate::agents::MANIFESTS
            .iter()
            .filter(|manifest| manifest.capabilities.mcp)
            .map(|manifest| manifest.id.to_string())
            .collect();
        ids.sort();
        ids
    }
}

pub fn view() -> PluginsView {
    PluginsView::build(&load_state())
}

/// One provider's connection facts, resolved for authorization decisions by
/// the tool registry. Contains no secret — only whether one is present.
#[derive(Debug, Clone)]
pub struct ProviderConnectionFacts {
    pub plugin_id: String,
    /// Effective status: the stored record corrected by local verification.
    pub status: ConnectionStatus,
    pub transport: Option<PluginTransport>,
}

/// Every connection's effective state plus its definition, for callers that
/// must reason about tool availability without re-deriving status rules.
pub fn connection_facts() -> Vec<ProviderConnectionFacts> {
    let view = view();
    let state = load_state();
    view.connections
        .iter()
        .map(|record| {
            let definition = catalog_entry(&record.plugin_id);
            let transport = definition
                .and_then(|entry| entry.transport)
                .map(|transport| {
                    match (&transport, state.endpoint_overrides.get(&record.plugin_id)) {
                        (PluginTransport::Remote { .. }, Some(url)) => {
                            PluginTransport::Remote { url: url.clone() }
                        }
                        _ => transport,
                    }
                })
                .or_else(|| {
                    // A custom plugin keeps its own transport; overrides do
                    // not apply because the user supplied it whole.
                    state
                        .custom_plugins
                        .iter()
                        .find(|custom| custom.id == record.plugin_id)
                        .map(|custom| custom.transport.clone())
                });
            ProviderConnectionFacts {
                plugin_id: record.plugin_id.clone(),
                status: record.status,
                transport,
            }
        })
        .collect()
}

/// Whether an agent may use one connected provider right now. The registry's
/// single authorization rule, shared by discovery and execution so the two
/// can never disagree.
pub fn agent_is_authorized(facts: &ProviderConnectionFacts, runtime_id: &str) -> bool {
    facts.status == ConnectionStatus::Connected
        && crate::agents::manifest(runtime_id).is_some_and(|manifest| manifest.capabilities.mcp)
}

/* --- commands --- */

pub fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|span| span.as_millis() as u64)
        .unwrap_or(0)
}

fn now_secs() -> u64 {
    now_millis() / 1000
}
/// Connects a catalog plugin, by the flow its audited definition demands.
///
/// Sign-in providers (`Authorize`, `Enable`) store nothing. `OauthClient`
/// stores the user's own client id and secret as two keychain entries.
/// `Database` assembles and stores one connection string. The paste flows
/// take their secret straight to the keychain before anything is persisted,
/// so a failed save leaves no half-connected record behind. An endpoint the
/// user supplied replaces the shipped one and is validated the same way.
pub fn connect(
    plugin_id: &str,
    secret: Option<&str>,
    endpoint: Option<&str>,
    oauth_client: Option<(&str, &str)>,
    database: Option<&DatabaseInput>,
) -> Result<PluginsView, String> {
    let entry =
        catalog_entry(plugin_id).ok_or_else(|| format!("`{plugin_id}` is not a known plugin."))?;

    match entry.auth_kind {
        PluginAuthKind::OAuth | PluginAuthKind::None => {}
        PluginAuthKind::OAuthClient => {
            let (client_id, client_secret) = oauth_client
                .ok_or_else(|| "Paste this provider's OAuth client ID and secret.".to_string())?;
            store_oauth_client(plugin_id, client_id, client_secret)?;
        }
        PluginAuthKind::DatabaseCredentials => {
            let input = database.ok_or_else(|| {
                "Fill in the database host, name, username, and password.".to_string()
            })?;
            let connection_string = build_database_secret(input)?;
            MacOsKeychainCredentialStore
                .save(&credential_id(&entry.id), &connection_string)
                .map(|_| ())
                .map_err(|error| error.message())?;
        }
        _ => {
            connect_definition(&credential_id(&entry.id), &entry.auth_kind, secret)?;
        }
    }

    let mut state = load_state();
    match endpoint.map(str::trim).filter(|value| !value.is_empty()) {
        Some(url) => {
            validate_remote_url(url)?;
            state
                .endpoint_overrides
                .insert(plugin_id.to_string(), url.to_string());
        }
        None => {
            // Connecting without one clears a stale override rather than
            // silently keeping it.
            state.endpoint_overrides.remove(plugin_id);
        }
    }
    upsert_connection(
        &mut state,
        PluginConnection {
            plugin_id: plugin_id.to_string(),
            connected_at: now_millis(),
            auth_kind: entry.auth_kind,
            status: ConnectionStatus::Connected,
            account_label: None,
            token_expires_at: None,
        },
    );
    // First connection enables the plugin for every agent that can load
    // plugins. The user narrows it afterwards; never widening silently.
    state
        .enabled_agents
        .entry(plugin_id.to_string())
        .or_insert_with(PluginsView::capable_agent_ids);
    persist(&state)?;
    Ok(PluginsView::build(&state))
}

/// Stores an OAuth client id and secret pair under two keychain entries.
/// Both inputs are validated before either write happens, so a rejected id
/// cannot leave half a credential behind. The secret lives under its own
/// entry — never the standard credential slot — so the access token the
/// sign-in later grants can occupy that slot without clobbering the client.
fn store_oauth_client(plugin_id: &str, client_id: &str, client_secret: &str) -> Result<(), String> {
    let client_id = client_id.trim();
    let client_secret = client_secret.trim();
    if client_id.is_empty() || client_id.len() > 512 || client_id.chars().any(char::is_control) {
        return Err(
            "The OAuth client ID must be non-empty and contain no control characters.".to_string(),
        );
    }
    if client_secret.is_empty() || client_secret.len() > crate::credentials::MAX_CREDENTIAL_BYTES {
        return Err("Paste this provider's OAuth client secret.".to_string());
    }
    MacOsKeychainCredentialStore
        .save(&oauth_client_credential_id(plugin_id), client_id)
        .map(|_| ())
        .map_err(|error| error.message())?;
    MacOsKeychainCredentialStore
        .save(&oauth_client_secret_credential_id(plugin_id), client_secret)
        .map(|_| ())
        .map_err(|error| {
            // The id went in but the secret did not: remove the id again so
            // no partial credential survives a failed connect.
            let _ = MacOsKeychainCredentialStore.remove(&oauth_client_credential_id(plugin_id));
            error.message()
        })
}

/// The https-only rule every hosted endpoint obeys, shipped or supplied.
fn validate_remote_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let ok = trimmed.starts_with("https://")
        && trimmed.len() > "https://".len()
        && trimmed
            .chars()
            .all(|ch| !ch.is_control() && !ch.is_whitespace());
    if !ok {
        return Err("The endpoint must be an https:// URL with no spaces.".to_string());
    }
    Ok(trimmed.to_string())
}

fn connect_definition(
    credential_key: &str,
    auth_kind: &PluginAuthKind,
    secret: Option<&str>,
) -> Result<(), String> {
    match auth_kind {
        PluginAuthKind::OAuth => Ok(()),
        _ => {
            let secret = secret
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "Paste the access token this plugin should use.".to_string())?;
            if secret.len() > crate::credentials::MAX_CREDENTIAL_BYTES {
                return Err("That token is too long to be one.".to_string());
            }
            MacOsKeychainCredentialStore
                .save(credential_key, secret)
                .map(|_| ())
                .map_err(|error| error.message())
        }
    }
}

fn upsert_connection(state: &mut PluginState, connection: PluginConnection) {
    state
        .connections
        .retain(|existing| existing.plugin_id != connection.plugin_id);
    state.connections.push(connection);
    state
        .connections
        .sort_by(|a, b| a.plugin_id.cmp(&b.plugin_id));
}

/// Adds a user-defined plugin and connects it in one step.
///
/// A remote endpoint pasted without a secret connects like an OAuth plugin:
/// nothing is stored here, and the endpoint's own sign-in applies. A stdio
/// command always needs its environment value up front.
pub fn connect_custom(custom: CustomPluginInput) -> Result<PluginsView, String> {
    let name = validate_custom_name(&custom.display_name)?;
    let transport = validate_custom_transport(&custom)?;
    let trimmed_secret = custom
        .secret
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let auth_kind = match (&transport, trimmed_secret) {
        (_, Some(_)) => PluginAuthKind::ApiKeyHeader,
        (PluginTransport::Remote { .. }, None) => PluginAuthKind::OAuth,
        (PluginTransport::Stdio { .. }, None) => PluginAuthKind::EnvKey,
    };
    let id = custom_slug(&name);
    if catalog_entry(&id).is_some() {
        return Err(format!(
            "`{name}` would collide with a built-in plugin's id."
        ));
    }
    connect_definition(&credential_id(&id), &auth_kind, trimmed_secret)?;

    let mut state = load_state();
    state.custom_plugins.retain(|existing| existing.id != id);
    state.custom_plugins.push(CustomPlugin {
        id: id.clone(),
        display_name: name,
        summary: custom.summary.trim().to_string(),
        transport,
        auth_kind,
        header_name: custom
            .header_name
            .clone()
            .map(|header| header.trim().to_string()),
    });
    upsert_connection(
        &mut state,
        PluginConnection {
            plugin_id: id.clone(),
            connected_at: now_millis(),
            auth_kind,
            status: ConnectionStatus::Connected,
            account_label: None,
            token_expires_at: None,
        },
    );
    state
        .enabled_agents
        .entry(id.clone())
        .or_insert_with(PluginsView::capable_agent_ids);
    persist(&state)?;
    Ok(PluginsView::build(&state))
}

pub struct CustomPluginInput {
    pub display_name: String,
    pub summary: String,
    pub transport: PluginTransport,
    pub header_name: Option<String>,
    pub secret: Option<String>,
}

fn validate_custom_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 60 {
        return Err("Give the server a name between 1 and 60 characters.".to_string());
    }
    Ok(trimmed.to_string())
}

fn validate_custom_transport(custom: &CustomPluginInput) -> Result<PluginTransport, String> {
    match &custom.transport {
        PluginTransport::Remote { url } => Ok(PluginTransport::Remote {
            url: validate_remote_url(url)?,
        }),
        PluginTransport::Stdio { command } => {
            let parts: Vec<String> = command
                .iter()
                .map(|part| part.trim().to_string())
                .filter(|part| !part.is_empty())
                .collect();
            if parts.is_empty() {
                return Err("Give the command to run, starting with its program.".to_string());
            }
            if parts.len() > 32 || parts.iter().any(|part| part.len() > 512) {
                return Err("That command is too long or has too many parts.".to_string());
            }
            Ok(PluginTransport::Stdio { command: parts })
        }
    }
}

fn custom_slug(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_ascii_lowercase();
    if slug.is_empty() {
        "custom".to_string()
    } else {
        slug.chars().take(48).collect()
    }
}

/// The keychain entry holding one plugin's OAuth refresh token.
pub fn refresh_credential_id(plugin_id: &str) -> String {
    format!("{}.refresh", credential_id(plugin_id))
}

/// Records a completed ProofStack-owned OAuth authorization as a connected
/// plugin. The access token was already stored in the keychain by the OAuth
/// flow; this only persists the non-secret facts.
pub fn record_oauth_connection(
    plugin_id: &str,
    account_label: Option<String>,
    token_expires_at: Option<u64>,
) -> Result<(), String> {
    let auth_kind = catalog_entry(plugin_id)
        .map(|entry| entry.auth_kind)
        .unwrap_or(PluginAuthKind::ApiKeyHeader);
    let mut state = load_state();
    upsert_connection(
        &mut state,
        PluginConnection {
            plugin_id: plugin_id.to_string(),
            connected_at: now_millis(),
            auth_kind,
            status: ConnectionStatus::Connected,
            account_label,
            token_expires_at,
        },
    );
    state
        .enabled_agents
        .entry(plugin_id.to_string())
        .or_insert_with(PluginsView::capable_agent_ids);
    persist(&state)
}

/// Marks one connection's status directly, keeping every other fact. Used by
/// refresh failures (Expired) and successful reconnects.
pub fn set_connection_status(plugin_id: &str, status: ConnectionStatus) -> Result<(), String> {
    let mut state = load_state();
    let Some(record) = state
        .connections
        .iter_mut()
        .find(|record| record.plugin_id == plugin_id)
    else {
        return Err(format!("`{plugin_id}` is not connected."));
    };
    record.status = status;
    persist(&state)
}

/// Disconnects a plugin: the keychain entries go first, then the record.
pub fn disconnect(plugin_id: &str) -> Result<PluginsView, String> {
    let mut state = load_state();
    if !state
        .connections
        .iter()
        .any(|record| record.plugin_id == plugin_id)
    {
        // Nothing stored: removing is a no-op, not an error.
        return Ok(PluginsView::build(&state));
    }
    // Ask the provider to revoke the OAuth grant when one was issued by
    // FlagForge AI's own flow. Best effort: local state always clears, so a
    // missing revocation endpoint or an unreachable provider cannot strand
    // the connection. Tokens never leave the native layer for this.
    revoke_oauth_grant(plugin_id);
    let _ = MacOsKeychainCredentialStore.remove(&credential_id(plugin_id));
    let _ = MacOsKeychainCredentialStore.remove(&refresh_credential_id(plugin_id));
    // An OAuth-client connection also kept the user's own client pair, and a
    // discovered one may hold a dynamically registered client's secret.
    let _ = MacOsKeychainCredentialStore.remove(&oauth_client_credential_id(plugin_id));
    let _ = MacOsKeychainCredentialStore.remove(&oauth_client_secret_credential_id(plugin_id));
    crate::mcp_oauth::clear_registration(plugin_id);
    state
        .connections
        .retain(|record| record.plugin_id != plugin_id);
    state.enabled_agents.remove(plugin_id);
    state.endpoint_overrides.remove(plugin_id);
    state.custom_plugins.retain(|custom| custom.id != plugin_id);
    persist(&state)?;
    Ok(PluginsView::build(&state))
}

/// Revokes the stored OAuth tokens for one provider at its documented
/// revocation endpoint. Runs when the provider's OAuth configuration is
/// present in the environment or was resolved by discovery earlier; every
/// failure mode is silent by design.
fn revoke_oauth_grant(plugin_id: &str) {
    let config = match crate::oauth::ProviderOAuthConfig::from_env(plugin_id) {
        Ok(config) => config,
        Err(_) => match crate::mcp_oauth::cached_config(plugin_id) {
            Some(config) => config,
            None => return, // No known configuration: nothing to revoke.
        },
    };
    let refresh = MacOsKeychainCredentialStore
        .read(&refresh_credential_id(plugin_id))
        .ok()
        .flatten()
        .filter(|value| !value.is_empty());
    let access = MacOsKeychainCredentialStore
        .read(&credential_id(plugin_id))
        .ok()
        .flatten()
        .filter(|value| !value.is_empty());
    if let Some(refresh_token) = refresh {
        let _ = crate::oauth::revoke_token(&config, &refresh_token, Some("refresh_token"));
    }
    if let Some(access_token) = access {
        let _ = crate::oauth::revoke_token(&config, &access_token, Some("access_token"));
    }
}

/// Sets exactly which agents may load one plugin. Empty means none.
pub fn set_enabled_agents(plugin_id: &str, agent_ids: &[String]) -> Result<PluginsView, String> {
    let mut state = load_state();
    if !state
        .connections
        .iter()
        .any(|record| record.plugin_id == plugin_id)
    {
        return Err(format!(
            "`{plugin_id}` is not connected, so it cannot be assigned to agents."
        ));
    }
    let capable = PluginsView::capable_agent_ids();
    for agent_id in agent_ids {
        if !capable.contains(agent_id) {
            return Err(format!(
                "`{agent_id}` cannot load plugins, so it cannot be assigned one."
            ));
        }
    }
    let mut ordered: Vec<String> = agent_ids.to_vec();
    ordered.sort();
    ordered.dedup();
    state.enabled_agents.insert(plugin_id.to_string(), ordered);
    persist(&state)?;
    Ok(PluginsView::build(&state))
}

/// Checks one live connection against its real endpoint and records what the
/// provider answers. An explicit rejection degrades the status so the UI
/// offers a reconnect, and its reason is reported; a provider that simply
/// cannot be reached leaves the status untouched and reports the failure.
pub fn verify_connection(plugin_id: &str) -> Result<PluginsView, String> {
    let state = load_state();
    let record = state
        .connections
        .iter()
        .find(|record| record.plugin_id == plugin_id)
        .ok_or_else(|| format!("`{plugin_id}` is not connected."))?
        .clone();
    let entry =
        definition(plugin_id).ok_or_else(|| format!("`{plugin_id}` is not a known plugin."))?;
    let Some(transport) = entry.transport.clone() else {
        return Err(format!("`{plugin_id}` has no endpoint to verify."));
    };
    let outcome = match &transport {
        PluginTransport::Remote { url } => crate::tools::verify_remote(plugin_id, url),
        PluginTransport::Stdio { command } => crate::tools::verify_stdio(plugin_id, command),
    };
    match outcome {
        crate::tools::VerifyOutcome::Reachable => {
            if record.status != ConnectionStatus::Connected {
                set_connection_status(plugin_id, ConnectionStatus::Connected)?;
            }
            Ok(view())
        }
        crate::tools::VerifyOutcome::Rejected(reason) => {
            // OAuth grants renew through a reconnect; pasted secrets do not,
            // so the two failures read differently in the UI. The status is
            // persisted before the error surfaces, so the row updates too.
            let degraded = match record.auth_kind {
                PluginAuthKind::OAuth | PluginAuthKind::OAuthClient => ConnectionStatus::Expired,
                _ => ConnectionStatus::Error,
            };
            set_connection_status(plugin_id, degraded)?;
            Err(reason)
        }
        crate::tools::VerifyOutcome::Unreachable(message) => Err(message),
    }
}

/* --- launch injection --- */

/// The access token one OAuth grant currently holds, when it holds one.
fn read_stored_token(plugin_id: &str) -> Option<String> {
    MacOsKeychainCredentialStore
        .read(&credential_id(plugin_id))
        .ok()
        .flatten()
        .filter(|value| !value.is_empty())
}

/// What one session launch gains from the plugin registry.
#[derive(Debug, Clone, Default)]
pub struct PluginLaunch {
    /// Plugin ids whose MCP server made it into the generated runtime config.
    /// This is the authoritative list the Agent UI can safely describe.
    pub provider_ids: Vec<String>,
    /// Extra child-environment pairs carrying resolved secret values.
    pub environment: Vec<(String, String)>,
    /// Runtime-specific, per-launch flags. Empty for runtimes that read the
    /// generated config through an environment variable or their working dir.
    pub arguments: Vec<String>,
    /// The MCP config file to pass to the CLI, when any plugin applies.
    pub mcp_config_path: Option<PathBuf>,
}

/// One server definition inside the generated config. Serialized manually so
/// the shape stays exactly what the CLI parses: `${VAR}` references only.
/// `bearer` marks a ProofStack-issued OAuth grant: the access token rides
/// the child environment and is handed to the server as a bearer header, so
/// every CLI can use the connection — not only ones that speak MCP OAuth.
fn server_json(entry: &PluginEntry, var: &str, bearer: bool) -> Result<String, String> {
    let Some(transport) = &entry.transport else {
        return Err(format!("`{}` defines no MCP endpoint.", entry.id));
    };
    match transport {
        PluginTransport::Remote { url } => {
            let headers = if bearer {
                format!(r#","headers":{{"Authorization":"Bearer ${{{var}}}"}}"#,)
            } else {
                match (&entry.auth_kind, entry.header_name.as_deref()) {
                    (PluginAuthKind::OAuth, _) | (_, None) => String::new(),
                    (_, Some(header)) => format!(
                        r#","headers":{{"{}":"{}"}}"#,
                        escape_json(header),
                        header_value_template(header, var),
                    ),
                }
            };
            Ok(format!(
                r#"{{"type":"http","url":"{}"{headers}}}"#,
                escape_json(url)
            ))
        }
        PluginTransport::Stdio { command } => {
            if !matches!(
                entry.auth_kind,
                PluginAuthKind::EnvKey | PluginAuthKind::DatabaseCredentials
            ) {
                // Still runnable: the server simply gets no secret from us.
                let args = command
                    .iter()
                    .skip(1)
                    .map(|part| format!(r#""{}""#, escape_json(part)))
                    .collect::<Vec<_>>()
                    .join(",");
                return Ok(format!(
                    r#"{{"command":"{}","args":[{}]}}"#,
                    escape_json(&command[0]),
                    args
                ));
            }
            let args = command
                .iter()
                .skip(1)
                .map(|part| format!(r#""{}""#, expand_refs(part, var)))
                .collect::<Vec<_>>()
                .join(",");
            let env_pair = format!(r#""{}":"${{{}}}""#, escape_json(var), var);
            Ok(format!(
                r#"{{"command":"{}","args":[{}],"env":{{{}}}}}"#,
                escape_json(&command[0]),
                args,
                env_pair
            ))
        }
    }
}

/// The same server expressed in the selected CLI's documented config shape.
/// Values remain environment references; this function never receives a
/// credential. Claude's established format stays the default.
fn runtime_server_json(
    runtime_id: &str,
    entry: &PluginEntry,
    var: &str,
    bearer: bool,
) -> Result<String, String> {
    use crate::agents::{AGENT_GEMINI_CLI, AGENT_KIMI_CLI, AGENT_OPENCODE};

    if !matches!(
        runtime_id,
        AGENT_GEMINI_CLI | AGENT_KIMI_CLI | AGENT_OPENCODE
    ) {
        return server_json(entry, var, bearer);
    }
    let Some(transport) = &entry.transport else {
        return Err(format!("`{}` defines no MCP endpoint.", entry.id));
    };
    let has_secret = !matches!(entry.auth_kind, PluginAuthKind::None);
    let value = match transport {
        PluginTransport::Remote { url } => {
            let header = entry.header_name.as_deref();
            if runtime_id == AGENT_OPENCODE {
                let mut server = serde_json::Map::from_iter([
                    ("type".to_string(), serde_json::json!("remote")),
                    ("url".to_string(), serde_json::json!(url)),
                    ("enabled".to_string(), serde_json::json!(true)),
                ]);
                if has_secret {
                    let name = header.unwrap_or("Authorization");
                    let template = if bearer || name.eq_ignore_ascii_case("Authorization") {
                        format!("Bearer {{env:{var}}}")
                    } else {
                        format!("{{env:{var}}}")
                    };
                    server.insert(
                        "headers".to_string(),
                        serde_json::Value::Object(serde_json::Map::from_iter([(
                            name.to_string(),
                            serde_json::json!(template),
                        )])),
                    );
                }
                serde_json::Value::Object(server)
            } else if runtime_id == AGENT_KIMI_CLI {
                let mut server =
                    serde_json::Map::from_iter([("url".to_string(), serde_json::json!(url))]);
                if has_secret
                    && (bearer
                        || header.is_some_and(|name| name.eq_ignore_ascii_case("Authorization")))
                {
                    server.insert("bearerTokenEnvVar".to_string(), serde_json::json!(var));
                } else if let Some(name) = header.filter(|_| has_secret) {
                    server.insert(
                        "headers".to_string(),
                        serde_json::Value::Object(serde_json::Map::from_iter([(
                            name.to_string(),
                            serde_json::json!(format!("${{{var}}}")),
                        )])),
                    );
                }
                serde_json::Value::Object(server)
            } else {
                let mut server =
                    serde_json::Map::from_iter([("httpUrl".to_string(), serde_json::json!(url))]);
                if has_secret {
                    let name = header.unwrap_or("Authorization");
                    let template = if bearer || name.eq_ignore_ascii_case("Authorization") {
                        format!("Bearer ${{{var}}}")
                    } else {
                        format!("${{{var}}}")
                    };
                    server.insert(
                        "headers".to_string(),
                        serde_json::Value::Object(serde_json::Map::from_iter([(
                            name.to_string(),
                            serde_json::json!(template),
                        )])),
                    );
                }
                serde_json::Value::Object(server)
            }
        }
        PluginTransport::Stdio { command } => {
            if command.is_empty() {
                return Err(format!("`{}` defines an empty MCP command.", entry.id));
            }
            if runtime_id == AGENT_OPENCODE {
                let mut server = serde_json::Map::from_iter([
                    ("type".to_string(), serde_json::json!("local")),
                    ("command".to_string(), serde_json::json!(command)),
                    ("enabled".to_string(), serde_json::json!(true)),
                ]);
                if has_secret {
                    server.insert(
                        "environment".to_string(),
                        serde_json::Value::Object(serde_json::Map::from_iter([(
                            var.to_string(),
                            serde_json::json!(format!("{{env:{var}}}")),
                        )])),
                    );
                }
                serde_json::Value::Object(server)
            } else {
                let mut server = serde_json::Map::from_iter([
                    ("command".to_string(), serde_json::json!(&command[0])),
                    ("args".to_string(), serde_json::json!(&command[1..])),
                ]);
                if has_secret {
                    server.insert(
                        "env".to_string(),
                        serde_json::Value::Object(serde_json::Map::from_iter([(
                            var.to_string(),
                            serde_json::json!(format!("${{{var}}}")),
                        )])),
                    );
                }
                serde_json::Value::Object(server)
            }
        }
    };
    serde_json::to_string(&value).map_err(|_| "The MCP config could not be encoded.".to_string())
}

fn codex_mcp_arguments(servers: &[(String, PluginEntry, bool)]) -> Vec<String> {
    let mut arguments = Vec::new();
    let mut setting = |key: String, value: String| {
        arguments.push("-c".to_string());
        arguments.push(format!("{key}={value}"));
    };
    for (id, entry, bearer) in servers {
        let Some(transport) = &entry.transport else {
            continue;
        };
        let prefix = format!("mcp_servers.{id}");
        match transport {
            PluginTransport::Remote { url } => {
                setting(
                    format!("{prefix}.url"),
                    serde_json::to_string(url).unwrap_or_default(),
                );
                if let Some(var) = env_var_name(id) {
                    let header = entry.header_name.as_deref();
                    if *bearer
                        || header.is_some_and(|name| name.eq_ignore_ascii_case("Authorization"))
                    {
                        setting(
                            format!("{prefix}.bearer_token_env_var"),
                            serde_json::to_string(&var).unwrap_or_default(),
                        );
                    } else if let Some(name) = header {
                        setting(
                            format!("{prefix}.env_http_headers"),
                            format!(
                                "{{ {} = {} }}",
                                serde_json::to_string(name).unwrap_or_default(),
                                serde_json::to_string(&var).unwrap_or_default()
                            ),
                        );
                    }
                }
            }
            PluginTransport::Stdio { command } if !command.is_empty() => {
                // A literal `$SECRET` argument cannot be represented without
                // writing the secret into TOML. Skip that server for Codex;
                // env-driven stdio servers inherit the protected child env.
                if command.iter().any(|part| part.contains("$SECRET")) {
                    continue;
                }
                setting(
                    format!("{prefix}.command"),
                    serde_json::to_string(&command[0]).unwrap_or_default(),
                );
                setting(
                    format!("{prefix}.args"),
                    serde_json::to_string(&command[1..]).unwrap_or_default(),
                );
            }
            PluginTransport::Stdio { .. } => {}
        }
    }
    arguments
}

/// OpenCode publishes MCP tools to providers as `<server>_<tool>`. Keep the
/// server part short so integrations with long tool names stay within provider
/// limits (some reject function names longer than 64 characters). Real plugin
/// ids remain in `PluginLaunch::provider_ids`; aliases exist only in
/// OpenCode's per-launch MCP config.
fn opencode_mcp_server_aliases(
    servers: &[(String, PluginEntry, bool)],
) -> BTreeMap<String, String> {
    const ALIASES: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

    let mut ids = servers
        .iter()
        .map(|(id, _, _)| id.clone())
        .collect::<Vec<_>>();
    ids.sort();
    ids.dedup();

    let mut used = BTreeSet::new();
    ids.into_iter()
        .enumerate()
        .map(|(index, id)| {
            let preferred = id
                .chars()
                .find(|character| character.is_ascii_alphanumeric())
                .map(|character| character.to_ascii_uppercase().to_string())
                .filter(|alias| !used.contains(alias));
            let alias = preferred
                .or_else(|| {
                    ALIASES
                        .iter()
                        .map(|character| char::from(*character).to_string())
                        .find(|alias| !used.contains(alias))
                })
                .unwrap_or_else(|| format!("P{index}"));
            used.insert(alias.clone());
            (id, alias)
        })
        .collect()
}

/// A per-launch plugin repairs Muse's unsupported recursive MCP parameters at
/// the provider boundary, including tools added by later stdio-server merges.
/// Interactive Code panes skip the plugin: OpenCode's TUI treats a `plugin`
/// entry as a load that can hang or error the whole session.
fn opencode_launch_config(
    servers: serde_json::Value,
    directory: &Path,
    include_compat: bool,
) -> Result<String, String> {
    if !include_compat {
        return serde_json::to_string(&serde_json::json!({ "mcp": servers }))
            .map_err(|_| "The OpenCode launch config could not be encoded.".to_string());
    }
    use sha2::{Digest, Sha256};
    static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let source = include_str!("../templates/opencode-schema-compat.mjs");
    // Immutable, content-versioned files keep running terminals on their own
    // hook version. Publish atomically so a parallel startup cannot import a
    // partially written JavaScript module.
    let version = format!("{:x}", Sha256::digest(source.as_bytes()));
    let path = directory.join(format!("proofstack-schema-compat-{version}.mjs"));
    {
        let _guard = WRITE_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        if std::fs::read_to_string(&path).ok().as_deref() != Some(source) {
            let temporary = directory.join(format!(".schema-compat-{}.tmp", std::process::id()));
            std::fs::write(&temporary, source)
                .and_then(|()| std::fs::rename(&temporary, &path))
                .map_err(|_| {
                    "The OpenCode compatibility plugin could not be written.".to_string()
                })?;
        }
    }
    let plugin = reqwest::Url::from_file_path(&path)
        .map_err(|_| "The OpenCode compatibility plugin path is invalid.".to_string())?;
    serde_json::to_string(&serde_json::json!({
        "mcp": servers,
        "plugin": [plugin.as_str()],
    }))
    .map_err(|_| "The OpenCode launch config could not be encoded.".to_string())
}

/// Bearer tokens keep their scheme; raw-header plugins get the bare value.
fn header_value_template(header: &str, var: &str) -> String {
    if header.eq_ignore_ascii_case("Authorization") {
        format!("Bearer ${{{var}}}")
    } else {
        format!("${{{var}}}")
    }
}

fn expand_refs(part: &str, var: &str) -> String {
    // A positional argument that *is* the credential (a connection string)
    // becomes the reference whole; anything longer keeps its shape around it.
    if part == "$SECRET" {
        format!("${{{var}}}")
    } else if part.contains("$SECRET") {
        escape_json(part).replace("$SECRET", &format!("${{{var}}}"))
    } else {
        escape_json(part)
    }
}

fn escape_json(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

/// Builds everything one launch needs to expose plugins to its agent.
///
/// Refuses quietly rather than failing the launch: a missing keychain entry
/// skips its plugin, a missing root produces no injection, and an agent whose
/// manifest claims no MCP support gets nothing. Launching must never break
/// because a plugin is misconfigured.
pub fn launch_injection(runtime_id: &str) -> PluginLaunch {
    launch_injection_inner(runtime_id, true)
}

/// Code-pane / PTY launches. OpenCode's TUI is started without the schema
/// compatibility plugin so a file:// hook cannot hang or error the session.
pub fn terminal_launch_injection(runtime_id: &str) -> PluginLaunch {
    launch_injection_inner(runtime_id, false)
}

fn launch_injection_inner(runtime_id: &str, include_opencode_compat: bool) -> PluginLaunch {
    let capable =
        crate::agents::manifest(runtime_id).is_some_and(|manifest| manifest.capabilities.mcp);
    if !capable {
        return PluginLaunch::default();
    }
    let state = load_state();
    let mut servers = Vec::new();
    let mut environment = Vec::new();

    for record in &state.connections {
        // Only genuinely usable connections are injected. An expired token,
        // a vanished keychain secret, or a changed auth method means the
        // agent would get a server it cannot sign in to. OAuth grants get one
        // transparent refresh attempt before they are skipped, so a normal
        // one-hour token lifetime does not silently disconnect a plugin from
        // every future Agent launch.
        let (status, _) = effective_status(record);
        let refreshable_oauth = status == ConnectionStatus::Expired
            && matches!(
                record.auth_kind,
                PluginAuthKind::OAuth | PluginAuthKind::OAuthClient
            )
            && catalog_entry(&record.plugin_id)
                .is_some_and(|entry| entry.auth_kind == record.auth_kind);
        let ready = status == ConnectionStatus::Connected
            || (refreshable_oauth && crate::oauth_session::refresh(&record.plugin_id).is_ok());
        if !ready {
            continue;
        }
        let Some(entry) = definition(&record.plugin_id) else {
            continue;
        };
        if entry.transport.is_none() {
            // Catalogued but not yet usable: the vendor publishes no stable
            // endpoint, and the user has supplied none. Skipped, never guessed.
            continue;
        }
        match record.auth_kind {
            PluginAuthKind::None => {
                // No account exists at all: nothing to hand the child.
                servers.push((record.plugin_id.clone(), entry, false));
                continue;
            }
            PluginAuthKind::OAuth | PluginAuthKind::OAuthClient => {
                // A ProofStack-issued grant rides the child environment as a
                // bearer token, so every CLI can use the connection. Records
                // without a token were already filtered out by status — the
                // one exception is a custom OAuth-style server, where the
                // endpoint's own sign-in still applies at the CLI.
                if let Some(token) = read_stored_token(&record.plugin_id) {
                    if let Some(var) = env_var_name(&record.plugin_id) {
                        environment.push((var.clone(), token));
                        servers.push((record.plugin_id.clone(), entry, true));
                    }
                } else if catalog_entry(&record.plugin_id).is_none() {
                    servers.push((record.plugin_id.clone(), entry, false));
                }
                continue;
            }
            _ => {}
        }
        let Some(var) = env_var_name(&record.plugin_id) else {
            continue;
        };
        let secret = MacOsKeychainCredentialStore
            .read(&credential_id(&record.plugin_id))
            .ok()
            .flatten();
        let Some(secret) = secret else {
            // Connected but the key is gone: skip rather than hand the agent
            // a server it cannot authenticate to.
            continue;
        };
        environment.push((var.clone(), secret));
        servers.push((record.plugin_id.clone(), entry, false));
    }

    // Agent chat keeps the compatibility hook even without FlagForge AI
    // connections: OpenCode may discover MCP servers from its own config.
    // Interactive Code panes skip that empty injection so the TUI opens
    // against the user's own OpenCode config.
    if servers.is_empty()
        && !(runtime_id == crate::agents::AGENT_OPENCODE && include_opencode_compat)
    {
        return PluginLaunch::default();
    }

    let opencode_aliases = (runtime_id == crate::agents::AGENT_OPENCODE)
        .then(|| opencode_mcp_server_aliases(&servers));
    let rendered_servers = servers
        .iter()
        .flat_map(|(id, entry, bearer)| match env_var_name(id) {
            Some(var) => match runtime_server_json(runtime_id, entry, &var, *bearer) {
                Ok(json) => {
                    let config_id = opencode_aliases
                        .as_ref()
                        .and_then(|aliases| aliases.get(id))
                        .map(String::as_str)
                        .unwrap_or(id);
                    Some((
                        id.clone(),
                        format!(r#""{}":{json}"#, escape_json(config_id)),
                    ))
                }
                Err(_) => None,
            },
            None => None,
        })
        .collect::<Vec<_>>();

    if rendered_servers.is_empty()
        && !(runtime_id == crate::agents::AGENT_OPENCODE && include_opencode_compat)
    {
        return PluginLaunch::default();
    }

    let provider_ids = rendered_servers
        .iter()
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    let body = rendered_servers
        .iter()
        .map(|(_, server)| server.as_str())
        .collect::<Vec<_>>()
        .join(",");

    let Ok(dir) = root().map(|root| root.join("mcp")) else {
        return PluginLaunch::default();
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return PluginLaunch::default();
    }
    let path = dir.join(format!("{runtime_id}.json"));
    let root_key = if runtime_id == crate::agents::AGENT_OPENCODE {
        "mcp"
    } else {
        "mcpServers"
    };
    let config = if runtime_id == crate::agents::AGENT_OPENCODE {
        let Ok(servers) = serde_json::from_str(&format!("{{{body}}}")) else {
            return PluginLaunch::default();
        };
        let Ok(config) = opencode_launch_config(servers, &dir, include_opencode_compat) else {
            return PluginLaunch::default();
        };
        config
    } else {
        format!(r#"{{"{root_key}":{{{body}}}}}"#)
    };
    // The file holds variable references, never values — safe to leave behind
    // if a crash prevents cleanup.
    if std::fs::write(&path, &config).is_err() {
        return PluginLaunch::default();
    }

    let arguments = if runtime_id == crate::agents::AGENT_CLAUDE_CODE {
        // Claude Code requires MCP servers to be explicitly allowed. Passing
        // the server names (rather than every discovered tool) keeps the
        // allowlist stable while still allowing the provider to publish its
        // current tool set.
        let allowed_tools = servers
            .iter()
            .map(|(id, _, _)| format!("mcp__{id}"))
            .collect::<Vec<_>>()
            .join(",");
        mcp_launch_args(&path, &allowed_tools)
    } else if runtime_id == crate::agents::AGENT_CODEX_CLI {
        codex_mcp_arguments(&servers)
    } else {
        Vec::new()
    };
    if runtime_id == crate::agents::AGENT_OPENCODE {
        environment.push(("OPENCODE_CONFIG_CONTENT".to_string(), config));
    } else if runtime_id == crate::agents::AGENT_GEMINI_CLI {
        environment.push((
            "GEMINI_CLI_SYSTEM_SETTINGS_PATH".to_string(),
            path.display().to_string(),
        ));
    }

    PluginLaunch {
        provider_ids,
        environment,
        arguments,
        mcp_config_path: Some(path),
    }
}

/// The exact arguments appended for one Claude launch. The server allowlist is
/// comma-separated because Claude's variadic option would otherwise consume
/// the prompt that follows it.
pub fn mcp_launch_args(config_path: &Path, allowed_tools: &str) -> Vec<String> {
    vec![
        "--mcp-config".to_string(),
        config_path.display().to_string(),
        "--allowedTools".to_string(),
        allowed_tools.to_string(),
    ]
}

/// Appends one local stdio MCP server to an existing launch (or builds a fresh
/// config when none exists). Used by host capabilities such as computer use —
/// not by the third-party plugin catalog.
pub fn merge_stdio_server(
    mut launch: PluginLaunch,
    runtime_id: &str,
    server_id: &str,
    command: Vec<String>,
    extra_environment: Vec<(String, String)>,
) -> PluginLaunch {
    if command.is_empty() {
        return launch;
    }
    if !crate::agents::manifest(runtime_id).is_some_and(|manifest| manifest.capabilities.mcp) {
        return launch;
    }

    let Ok(dir) = root().map(|root| root.join("mcp")) else {
        return launch;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return launch;
    }
    let path = dir.join(format!("{runtime_id}.json"));

    let mut servers: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
    // OpenCode's environment is the snapshot for this launch. The shared file
    // may already have been replaced by another terminal being launched.
    let existing_config = if runtime_id == crate::agents::AGENT_OPENCODE {
        launch
            .environment
            .iter()
            .find(|(key, _)| key == "OPENCODE_CONFIG_CONTENT")
            .map(|(_, value)| value.clone())
    } else {
        launch
            .mcp_config_path
            .as_ref()
            .and_then(|path| fs_read(path).ok())
    };
    if let Some(existing) =
        existing_config.and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
    {
        let root_key = if runtime_id == crate::agents::AGENT_OPENCODE {
            "mcp"
        } else {
            "mcpServers"
        };
        if let Some(object) = existing.get(root_key).and_then(|value| value.as_object()) {
            servers = object.clone();
        }
    }

    let server_value = if runtime_id == crate::agents::AGENT_OPENCODE {
        serde_json::json!({
            "type": "local",
            "command": command,
            "enabled": true,
        })
    } else {
        serde_json::json!({
            "command": command[0],
            "args": command[1..],
        })
    };
    servers.insert(server_id.to_string(), server_value);

    let root_key = if runtime_id == crate::agents::AGENT_OPENCODE {
        "mcp"
    } else {
        "mcpServers"
    };
    let body = if runtime_id == crate::agents::AGENT_OPENCODE {
        opencode_launch_config(serde_json::Value::Object(servers.clone()), &dir, true)
    } else {
        serde_json::to_string(&serde_json::json!({ root_key: servers }))
            .map_err(|_| "The MCP config could not be encoded.".to_string())
    };
    let Ok(body) = body else {
        return launch;
    };
    if std::fs::write(&path, &body).is_err() {
        return launch;
    }

    if !launch.provider_ids.iter().any(|id| id == server_id) {
        launch.provider_ids.push(server_id.to_string());
    }
    for (key, value) in extra_environment {
        launch.environment.retain(|(existing, _)| existing != &key);
        launch.environment.push((key, value));
    }

    let allowed_tools = launch
        .provider_ids
        .iter()
        .map(|id| format!("mcp__{id}"))
        .collect::<Vec<_>>()
        .join(",");

    launch.arguments = if runtime_id == crate::agents::AGENT_CLAUDE_CODE {
        mcp_launch_args(&path, &allowed_tools)
    } else if runtime_id == crate::agents::AGENT_CODEX_CLI {
        let mut arguments = Vec::new();
        // Keep prior Codex -c settings that are not mcp_servers.*, then rewrite
        // every current server from the merged map.
        for arg_pair in launch.arguments.chunks(2) {
            if arg_pair.len() == 2
                && arg_pair[0] == "-c"
                && !arg_pair[1].starts_with("mcp_servers.")
            {
                arguments.push(arg_pair[0].clone());
                arguments.push(arg_pair[1].clone());
            }
        }
        for (id, value) in &servers {
            let Some(object) = value.as_object() else {
                continue;
            };
            let prefix = format!("mcp_servers.{id}");
            if let Some(command) = object.get("command").and_then(|value| value.as_str()) {
                arguments.push("-c".to_string());
                arguments.push(format!(
                    "{prefix}.command={}",
                    serde_json::to_string(command).unwrap_or_default()
                ));
            }
            if let Some(args) = object.get("args") {
                arguments.push("-c".to_string());
                arguments.push(format!(
                    "{prefix}.args={}",
                    serde_json::to_string(args).unwrap_or_default()
                ));
            }
            if let Some(url) = object.get("url").and_then(|value| value.as_str()) {
                arguments.push("-c".to_string());
                arguments.push(format!(
                    "{prefix}.url={}",
                    serde_json::to_string(url).unwrap_or_default()
                ));
            }
        }
        arguments
    } else {
        launch.arguments
    };

    if runtime_id == crate::agents::AGENT_OPENCODE {
        launch
            .environment
            .retain(|(key, _)| key != "OPENCODE_CONFIG_CONTENT");
        launch
            .environment
            .push(("OPENCODE_CONFIG_CONTENT".to_string(), body));
    } else if runtime_id == crate::agents::AGENT_GEMINI_CLI {
        launch
            .environment
            .retain(|(key, _)| key != "GEMINI_CLI_SYSTEM_SETTINGS_PATH");
        launch.environment.push((
            "GEMINI_CLI_SYSTEM_SETTINGS_PATH".to_string(),
            path.display().to_string(),
        ));
    }

    launch.mcp_config_path = Some(path);
    launch
}

/* --- tests --- */

/// The published root is process-global, so every test that republishes it —
/// here or in `mcp_oauth` — takes this one lock. Pure-function tests need
/// none of it.
#[cfg(test)]
pub(crate) static STATE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn sample_entry(
        remote_url: &str,
        auth: PluginAuthKind,
        header: Option<&'static str>,
    ) -> PluginEntry {
        PluginEntry {
            id: "sample".to_string(),
            display_name: "Sample".to_string(),
            summary: "One line.".to_string(),
            category: "developer",
            auth_kind: auth,
            transport: remote(remote_url),
            header_name: header.map(|value| value.to_string()),
            endpoint_configurable: false,
            documentation_url: "",
            key_label: None,
            key_url: None,
            permissions: Vec::new(),
            setup_steps: Vec::new(),
            flow: ConnectFlow::PasteKey,
        }
    }

    /* --- catalog --- */

    #[test]
    fn catalog_ids_are_unique_and_well_formed() {
        let entries = catalog();
        assert!(entries.len() >= 35, "the shipped list should stay rich");
        let mut seen = std::collections::BTreeSet::new();
        for entry in &entries {
            assert!(seen.insert(entry.id.clone()), "duplicate id {}", entry.id);
            assert!(!entry.display_name.is_empty());
            assert!(!entry.summary.is_empty());
            assert!(
                matches!(entry.category, "developer" | "marketing" | "data"),
                "{} has an unknown category",
                entry.id
            );
            assert!(
                entry.documentation_url.is_empty()
                    || entry.documentation_url.starts_with("https://"),
                "{} documents a non-https URL",
                entry.id
            );
        }
    }

    #[test]
    fn every_plugin_id_maps_to_a_valid_env_var_name() {
        for entry in catalog() {
            let var =
                env_var_name(&entry.id).unwrap_or_else(|| panic!("{} has no env var", entry.id));
            assert!(var.starts_with("PROOFSTACK_PLUGIN_"));
            assert_eq!(var, var.to_uppercase());
        }
    }

    #[test]
    fn auth_kinds_serialize_to_the_renderer_contract() {
        // The renderer matches on these exact strings; the acronym variants
        // must not leak serde's camelCase `oAuth` spelling.
        assert_eq!(
            serde_json::to_string(&PluginAuthKind::OAuth).unwrap(),
            "\"oauth\""
        );
        assert_eq!(
            serde_json::to_string(&PluginAuthKind::OAuthClient).unwrap(),
            "\"oauthClient\""
        );
        assert_eq!(
            serde_json::to_string(&PluginAuthKind::ApiKeyHeader).unwrap(),
            "\"apiKeyHeader\""
        );
        // Older state files stored the camelCase spelling; they still read.
        let legacy: PluginAuthKind = serde_json::from_str("\"oAuth\"").unwrap();
        assert_eq!(legacy, PluginAuthKind::OAuth);
        let legacy_client: PluginAuthKind = serde_json::from_str("\"oAuthClient\"").unwrap();
        assert_eq!(legacy_client, PluginAuthKind::OAuthClient);
    }

    #[test]
    fn audited_providers_carry_their_researched_flows() {
        let entries = catalog();
        let by_id = |id: &str| {
            entries
                .iter()
                .find(|entry| entry.id == id)
                .unwrap_or_else(|| panic!("{id} left the catalog"))
                .clone()
        };

        // Hosted OAuth MCP: sign-in on the provider's page, nothing pasted.
        for id in [
            "higgsfield",
            "apollo",
            "vidiq",
            "linear",
            "notion",
            "stripe",
            "cloudflare",
            "vercel",
            "atlassian",
            "figma",
            "posthog",
            "gitlab",
            "circleci",
            "airtable",
            "zapier",
            "semrush",
            "klaviyo",
            "ahrefs",
            "exa",
            "canva",
            "intercom",
            "monday",
        ] {
            let entry = by_id(id);
            assert_eq!(entry.connect_flow(), ConnectFlow::Authorize, "{id}");
            assert!(entry.permissions.len() >= 2, "{id} claims no permissions");
            assert!(
                matches!(
                    &entry.transport,
                    Some(PluginTransport::Remote { url }) if url.starts_with("https://")
                ),
                "{id} is a sign-in provider without a confirmed https endpoint"
            );
            assert!(!entry.endpoint_configurable, "{id} should ship its URL");
        }

        // Higgsfield's official server is a confirmed URL — not user-supplied.
        let higgsfield = by_id("higgsfield");
        assert!(!higgsfield.endpoint_configurable);
        assert!(
            matches!(
                &higgsfield.transport,
                Some(PluginTransport::Remote { url }) if url == "https://mcp.higgsfield.ai/mcp"
            ),
            "higgsfield endpoint drifted from the vendor docs"
        );

        // X and fal ship confirmed endpoints and one provider-named secret.
        for (id, url) in [
            ("x", "https://api.x.com/mcp"),
            ("fal", "https://mcp.fal.ai/mcp"),
        ] {
            let entry = by_id(id);
            assert_eq!(entry.connect_flow(), ConnectFlow::PasteKey, "{id}");
            assert!(!entry.endpoint_configurable, "{id}");
            assert!(matches!(
                &entry.transport,
                Some(PluginTransport::Remote { url: got }) if got == url
            ));
            assert!(entry.key_url.unwrap_or("").starts_with("https://"));
        }

        // Apollo's OAuth endpoint was confirmed against Apollo's docs.
        let apollo = by_id("apollo");
        assert!(!apollo.endpoint_configurable);
        assert!(matches!(
            &apollo.transport,
            Some(PluginTransport::Remote { url }) if url == "https://mcp.apollo.io/mcp"
        ));

        for (id, expected_url) in [
            ("cloudflare", "https://mcp.cloudflare.com/mcp"),
            ("atlassian", "https://mcp.atlassian.com/v1/mcp/authv2"),
        ] {
            assert!(matches!(
                &by_id(id).transport,
                Some(PluginTransport::Remote { url }) if url == expected_url
            ));
        }

        // GitHub's hosted server supports PATs, but not dynamic OAuth client
        // registration, so the built-in card must collect a bearer token.
        let github = by_id("github");
        assert_eq!(github.auth_kind, PluginAuthKind::ApiKeyHeader);
        assert_eq!(github.connect_flow(), ConnectFlow::PasteKey);
        assert_eq!(github.header_name.as_deref(), Some("Authorization"));
        assert_eq!(github.key_label, Some("Personal access token"));

        // Canva's server authenticates with MCP OAuth (CIMD/DCR), not a
        // static token header.
        assert_eq!(by_id("canva").auth_kind, PluginAuthKind::OAuth);

        // Google Workspace, HubSpot, Slack, Asana V2, and Box need the user's
        // own registered client before sign-in can happen (no DCR).
        for id in ["gmail", "google-drive", "hubspot", "slack", "asana", "box"] {
            let entry = by_id(id);
            assert_eq!(entry.connect_flow(), ConnectFlow::OauthClient, "{id}");
            assert!(!entry.setup_steps.is_empty(), "{id} owes setup steps");
            assert!(matches!(
                &entry.transport,
                Some(PluginTransport::Remote { url }) if url.starts_with("https://")
            ));
        }

        assert!(matches!(
            &by_id("asana").transport,
            Some(PluginTransport::Remote { url }) if url == "https://mcp.asana.com/v2/mcp"
        ));
        assert!(matches!(
            &by_id("box").transport,
            Some(PluginTransport::Remote { url }) if url == "https://mcp.box.com"
        ));
        assert!(matches!(
            &by_id("monday").transport,
            Some(PluginTransport::Remote { url }) if url == "https://mcp.monday.com/mcp"
        ));
        assert!(matches!(
            &by_id("intercom").transport,
            Some(PluginTransport::Remote { url }) if url == "https://mcp.intercom.com/mcp"
        ));

        // Free public services need no account: they enable, not connect.
        for id in ["deepwiki", "context7", "shopify"] {
            let entry = by_id(id);
            assert_eq!(entry.auth_kind, PluginAuthKind::None, "{id}");
            assert_eq!(entry.connect_flow(), ConnectFlow::Enable, "{id}");
            assert!(entry.transport.is_some(), "{id} has nothing to launch");
            assert!(entry.key_label.is_none() && entry.key_url.is_none());
        }

        // PostgreSQL is a database connection with a dedicated form.
        let postgres = by_id("postgres");
        assert_eq!(postgres.auth_kind, PluginAuthKind::DatabaseCredentials);
        assert_eq!(postgres.connect_flow(), ConnectFlow::Database);

        // Vendors without a hosted server stay in the advanced path and say
        // so plainly, each with steps and where to mint the credential.
        for id in [
            "youtube",
            "google-analytics",
            "search-console",
            "linkedin",
            "instagram",
            "tiktok",
            "reddit",
            "discord",
            "wordpress",
            "workday",
        ] {
            let entry = by_id(id);
            assert_eq!(entry.connect_flow(), ConnectFlow::Configurable, "{id}");
            assert!(
                entry.transport.is_none(),
                "{id} must not invent an endpoint"
            );
            assert!(entry.endpoint_configurable, "{id}");
            assert!(!entry.setup_steps.is_empty(), "{id} owes setup steps");
            assert!(entry.key_url.unwrap_or("").starts_with("https://"), "{id}");
        }

        // A paste-key provider always names what it wants pasted.
        for entry in &entries {
            if entry.connect_flow() == ConnectFlow::PasteKey {
                assert!(
                    entry.key_label.is_some(),
                    "{} asks for a secret without naming it",
                    entry.id
                );
            }
        }
    }

    #[test]
    fn env_var_names_reject_odd_plugin_ids() {
        assert!(env_var_name("good-one").is_some());
        assert!(env_var_name("").is_none());
        assert!(env_var_name("-lead").is_none());
    }

    /* --- generated server definitions --- */

    #[test]
    fn bearer_headers_wrap_the_reference_in_a_scheme() {
        let entry = sample_entry(
            "https://example.test/mcp",
            PluginAuthKind::ApiKeyHeader,
            BEARER,
        );
        let json = server_json(&entry, "PROOFSTACK_PLUGIN_SAMPLE", false).expect("json");
        assert!(json.contains(r#""type":"http""#));
        assert!(json.contains(r#""url":"https://example.test/mcp""#));
        assert!(json.contains(r#""Authorization":"Bearer ${PROOFSTACK_PLUGIN_SAMPLE}""#));
        assert!(!json.contains("secret-value"));
    }

    #[test]
    fn non_authorization_headers_carry_the_bare_reference() {
        let entry = sample_entry(
            "https://example.test/mcp",
            PluginAuthKind::ApiKeyHeader,
            Some("xi-api-key"),
        );
        let json = server_json(&entry, "PROOFSTACK_PLUGIN_SAMPLE", false).expect("json");
        assert!(json.contains(r#""xi-api-key":"${PROOFSTACK_PLUGIN_SAMPLE}""#));
    }

    #[test]
    fn oauth_servers_define_no_header_at_all() {
        let entry = sample_entry("https://example.test/mcp", PluginAuthKind::OAuth, None);
        let json = server_json(&entry, "PROOFSTACK_PLUGIN_SAMPLE", false).expect("json");
        assert!(!json.contains("headers"));
    }

    #[test]
    fn oauth_grants_carry_a_bearer_header_when_marked() {
        let entry = sample_entry("https://example.test/mcp", PluginAuthKind::OAuth, None);
        let json = server_json(&entry, "PROOFSTACK_PLUGIN_SAMPLE", true).expect("json");
        assert!(json.contains(r#""Authorization":"Bearer ${PROOFSTACK_PLUGIN_SAMPLE}""#));
    }

    #[test]
    fn oauth_grants_use_each_runtime_s_secret_reference() {
        let entry = sample_entry("https://example.test/mcp", PluginAuthKind::OAuth, None);
        let kimi = runtime_server_json(
            crate::agents::AGENT_KIMI_CLI,
            &entry,
            "PROOFSTACK_PLUGIN_SAMPLE",
            true,
        )
        .expect("kimi json");
        assert!(kimi.contains(r#""bearerTokenEnvVar":"PROOFSTACK_PLUGIN_SAMPLE""#));

        let opencode = runtime_server_json(
            crate::agents::AGENT_OPENCODE,
            &entry,
            "PROOFSTACK_PLUGIN_SAMPLE",
            true,
        )
        .expect("opencode json");
        assert!(opencode.contains(r#""Authorization":"Bearer {env:PROOFSTACK_PLUGIN_SAMPLE}""#));

        let codex = codex_mcp_arguments(&[("sample".to_string(), entry, true)]);
        assert!(codex.iter().any(|argument| {
            argument == "mcp_servers.sample.bearer_token_env_var=\"PROOFSTACK_PLUGIN_SAMPLE\""
        }));
    }

    #[test]
    fn stdio_servers_pass_the_secret_through_env_only() {
        let entry = PluginEntry {
            transport: stdio(&["npx", "-y", "@modelcontextprotocol/server-postgres"]),
            auth_kind: PluginAuthKind::EnvKey,
            ..sample_entry("", PluginAuthKind::EnvKey, None)
        };
        let json = server_json(&entry, "PROOFSTACK_PLUGIN_POSTGRES", false).expect("json");
        assert!(json.contains(r#""command":"npx""#));
        assert!(json
            .contains(r#""env":{"PROOFSTACK_PLUGIN_POSTGRES":"${PROOFSTACK_PLUGIN_POSTGRES}"}"#));
        assert!(!json.contains("postgres://"));
    }

    #[test]
    fn stdio_secrets_substitute_into_arguments() {
        let entry = PluginEntry {
            transport: stdio(&["npx", "-y", "some-server", "$SECRET"]),
            auth_kind: PluginAuthKind::EnvKey,
            ..sample_entry("", PluginAuthKind::EnvKey, None)
        };
        let json = server_json(&entry, "PROOFSTACK_PLUGIN_X", false).expect("json");
        assert!(json.contains(r#""args":["-y","some-server","${PROOFSTACK_PLUGIN_X}"]"#));
    }

    #[test]
    fn database_credentials_substitute_like_env_keys() {
        // PostgreSQL's connection string travels exactly like any other
        // stdio secret: as the server's single `$SECRET` argument.
        let entry = PluginEntry {
            transport: stdio(&[
                "npx",
                "-y",
                "@modelcontextprotocol/server-postgres",
                "$SECRET",
            ]),
            auth_kind: PluginAuthKind::DatabaseCredentials,
            ..sample_entry("", PluginAuthKind::DatabaseCredentials, None)
        };
        let json = server_json(&entry, "PROOFSTACK_PLUGIN_POSTGRES", false).expect("json");
        assert!(json.contains(r#""args":["-y","@modelcontextprotocol/server-postgres","${PROOFSTACK_PLUGIN_POSTGRES}"]"#));
    }

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(escape_json("a\"b\\c\n"), "a\\\"b\\\\c\\n");
    }

    /* --- state and validation --- */

    struct StateGuard {
        _guard: std::sync::MutexGuard<'static, ()>,
        _root: TempDir,
    }

    fn temp_state() -> StateGuard {
        let guard = STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = TempDir::new("plugins");
        publish_root(root.path());
        // A previous test may have left a state.json in a recycled path; start
        // from nothing rather than from its leftovers.
        let _ = std::fs::remove_file(root.path().join("plugins").join("state.json"));
        StateGuard {
            _guard: guard,
            _root: root,
        }
    }

    #[test]
    fn connect_then_disconnect_round_trips_through_disk() {
        let _state = temp_state();

        // DeepWiki needs no account: connecting is a plain enable, fully
        // exercised without secrets.
        let first = connect("deepwiki", None, None, None, None).expect("connect");
        assert_eq!(first.connections.len(), 1);
        assert_eq!(first.connections[0].status, ConnectionStatus::Connected);
        assert_eq!(
            first.enabled_agents.get("deepwiki").map(Vec::as_slice),
            Some(PluginsView::capable_agent_ids().as_slice())
        );

        let reloaded = load_state();
        assert_eq!(reloaded.connections.len(), 1);

        let after = disconnect("deepwiki").expect("disconnect");
        assert!(after.connections.is_empty());
        assert!(!after.enabled_agents.contains_key("deepwiki"));
    }

    #[test]
    fn connecting_an_unknown_plugin_is_refused() {
        let _state = temp_state();
        let error = connect("not-a-plugin", None, None, None, None).expect_err("refused");
        assert!(error.contains("not a known plugin"));
    }

    #[test]
    fn key_plugins_refuse_to_connect_without_a_secret() {
        let _state = temp_state();
        // fal takes a pasted key, so it must refuse an empty secret before
        // anything is stored.
        let error = connect("fal", None, None, None, None).expect_err("refused");
        assert!(error.contains("key") || error.contains("token") || error.contains("Paste"));
    }

    #[test]
    fn oauth_client_connect_refuses_an_incomplete_pair_before_any_write() {
        let _state = temp_state();
        let error =
            connect("gmail", None, None, Some(("only-an-id", "")), None).expect_err("refused");
        assert!(error.contains("secret"));
        let error = connect("gmail", None, None, None, None).expect_err("refused");
        assert!(error.contains("client ID"));
    }

    #[test]
    fn database_connect_refuses_unfillable_fields() {
        let _state = temp_state();
        let error = connect("postgres", None, None, None, None).expect_err("refused");
        assert!(error.contains("database"));

        let input = DatabaseInput {
            host: "db.example.com".to_string(),
            port: 5432,
            database: "app".to_string(),
            username: "alice".to_string(),
            password: String::new(),
            ssl_mode: "prefer".to_string(),
        };
        let error = connect("postgres", None, None, None, Some(&input)).expect_err("refused");
        assert!(error.contains("password"));
    }

    #[test]
    fn database_secrets_are_built_and_encoded_in_rust() {
        let input = DatabaseInput {
            host: "db.internal.example".to_string(),
            port: 5433,
            database: "prod app".to_string(),
            username: "svc_user".to_string(),
            password: "p@ss w/rd:42".to_string(),
            ssl_mode: "require".to_string(),
        };
        let secret = build_database_secret(&input).expect("built");
        // Structure survives special characters because they are encoded.
        assert_eq!(
            secret,
            "postgresql://svc_user:p%40ss%20w%2Frd%3A42@db.internal.example:5433/prod%20app?sslmode=require"
        );
        assert!(!secret.contains(' '));

        let bad_ssl = DatabaseInput {
            ssl_mode: "no-tls".to_string(),
            ..input.clone()
        };
        assert!(build_database_secret(&bad_ssl)
            .err()
            .is_some_and(|error| error.contains("SSL mode")));
        let empty_host = DatabaseInput {
            host: "  ".to_string(),
            ..input.clone()
        };
        assert!(build_database_secret(&empty_host).is_err());
        let control_password = DatabaseInput {
            password: "line\nbreak".to_string(),
            ..input
        };
        assert!(build_database_secret(&control_password).is_err());
    }

    #[test]
    fn enabling_for_an_unknown_agent_is_refused() {
        let _state = temp_state();
        connect("deepwiki", None, None, None, None).expect("connect");
        let error =
            set_enabled_agents("deepwiki", &["made-up-agent".to_string()]).expect_err("refused");
        assert!(error.contains("cannot load plugins"));
    }

    #[test]
    fn enabling_an_unconnected_plugin_is_refused() {
        let _state = temp_state();
        let error = set_enabled_agents("deepwiki", &[]).expect_err("refused");
        assert!(error.contains("not connected"));
    }

    #[test]
    fn assigning_the_same_agent_twice_stays_one_assignment() {
        let _state = temp_state();
        connect("deepwiki", None, None, None, None).expect("connect");
        let capable = PluginsView::capable_agent_ids();
        let doubled: Vec<String> = capable.iter().chain(capable.iter()).cloned().collect();
        let view = set_enabled_agents("deepwiki", &doubled).expect("set");
        assert_eq!(
            view.enabled_agents.get("deepwiki").map(Vec::as_slice),
            Some(capable.as_slice())
        );
    }

    /* --- launch injection --- */

    #[test]
    fn incapable_runtimes_get_nothing() {
        let _state = temp_state();
        connect("deepwiki", None, None, None, None).expect("connect");
        // The terminal pseudo-runtime claims no MCP capability.
        let launch = launch_injection(crate::agents::AGENT_TERMINAL);
        assert!(launch.mcp_config_path.is_none());
        assert!(launch.environment.is_empty());
    }

    #[test]
    fn no_account_plugins_generate_a_config_without_touching_the_keychain() {
        let _state = temp_state();
        connect("deepwiki", None, None, None, None).expect("enable");
        let launch = launch_injection(crate::agents::AGENT_CLAUDE_CODE);
        let path = launch.mcp_config_path.expect("config written");
        let text = fs_read(&path).expect("readable");
        assert!(text.contains("\"deepwiki\""));
        assert!(text.contains("mcp.deepwiki.com"));
        assert!(launch.environment.is_empty());
        assert!(launch
            .arguments
            .windows(2)
            .any(|pair| { pair[0] == "--allowedTools" && pair[1] == "mcp__deepwiki" }));
        // Nothing secret-shaped anywhere in the file.
        assert!(!text.to_lowercase().contains("bearer "));
    }

    #[test]
    fn codex_receives_plugins_as_per_launch_config_overrides() {
        let _state = temp_state();
        connect("deepwiki", None, None, None, None).expect("enable");
        let launch = launch_injection(crate::agents::AGENT_CODEX_CLI);
        assert_eq!(launch.provider_ids, vec!["deepwiki"]);
        assert!(launch.arguments.windows(2).any(|pair| {
            pair[0] == "-c"
                && pair[1] == "mcp_servers.deepwiki.url=\"https://mcp.deepwiki.com/mcp\""
        }));
        assert!(!launch
            .arguments
            .iter()
            .any(|argument| argument == "--mcp-config"));
    }

    #[test]
    fn kimi_receives_a_project_level_compatible_config() {
        let _state = temp_state();
        connect("deepwiki", None, None, None, None).expect("enable");
        let launch = launch_injection(crate::agents::AGENT_KIMI_CLI);
        let text = fs_read(&launch.mcp_config_path.expect("config written")).expect("readable");
        assert!(text.contains("\"mcpServers\""));
        assert!(text.contains("\"url\":\"https://mcp.deepwiki.com/mcp\""));
        assert!(!text.contains("\"type\":\"http\""));
    }

    #[test]
    fn opencode_receives_plugins_through_its_inline_config_environment() {
        let _state = temp_state();
        connect("deepwiki", None, None, None, None).expect("enable");
        let launch = launch_injection(crate::agents::AGENT_OPENCODE);
        let inline = launch
            .environment
            .iter()
            .find(|(name, _)| name == "OPENCODE_CONFIG_CONTENT")
            .map(|(_, value)| value)
            .expect("inline config");
        assert!(inline.contains("\"mcp\""));
        assert!(inline.contains("\"type\":\"remote\""));
        assert!(inline.contains("https://mcp.deepwiki.com/mcp"));
        let config: serde_json::Value = serde_json::from_str(inline).expect("valid config");
        let uri = config["plugin"][0].as_str().expect("compatibility plugin");
        let path = reqwest::Url::parse(uri).unwrap().to_file_path().unwrap();
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            include_str!("../templates/opencode-schema-compat.mjs")
        );
    }

    #[test]
    fn opencode_stdio_merge_keeps_the_schema_compatibility_plugin() {
        let _state = temp_state();
        connect("deepwiki", None, None, None, None).expect("enable");
        let launch = merge_stdio_server(
            launch_injection(crate::agents::AGENT_OPENCODE),
            crate::agents::AGENT_OPENCODE,
            "local_tools",
            vec!["tool-server".to_string()],
            Vec::new(),
        );
        let inline = launch
            .environment
            .iter()
            .find(|(key, _)| key == "OPENCODE_CONFIG_CONTENT")
            .unwrap();
        let config: serde_json::Value = serde_json::from_str(&inline.1).unwrap();
        assert_eq!(config["plugin"].as_array().unwrap().len(), 1);
        assert!(config["mcp"]["D"].is_object());
        assert_eq!(config["mcp"]["local_tools"]["command"][0], "tool-server");
    }

    #[test]
    fn opencode_without_connections_still_loads_schema_compatibility() {
        let _state = temp_state();
        let launch = launch_injection(crate::agents::AGENT_OPENCODE);
        assert!(launch.provider_ids.is_empty());
        assert!(launch.arguments.is_empty());
        let inline = launch
            .environment
            .iter()
            .find(|(key, _)| key == "OPENCODE_CONFIG_CONTENT")
            .unwrap();
        let config: serde_json::Value = serde_json::from_str(&inline.1).unwrap();
        assert!(config["mcp"].as_object().unwrap().is_empty());
        assert_eq!(config["plugin"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn opencode_terminal_launch_skips_the_schema_compatibility_plugin() {
        let _state = temp_state();
        let empty = terminal_launch_injection(crate::agents::AGENT_OPENCODE);
        assert!(empty.environment.is_empty());
        assert!(empty.mcp_config_path.is_none());

        connect("deepwiki", None, None, None, None).expect("enable");
        let launch = terminal_launch_injection(crate::agents::AGENT_OPENCODE);
        let inline = launch
            .environment
            .iter()
            .find(|(key, _)| key == "OPENCODE_CONFIG_CONTENT")
            .map(|(_, value)| value)
            .expect("inline config");
        let config: serde_json::Value = serde_json::from_str(inline).expect("valid config");
        assert!(config.get("plugin").is_none());
        assert!(config["mcp"]
            .as_object()
            .unwrap()
            .values()
            .any(|server| { server["url"] == "https://mcp.deepwiki.com/mcp" }));
    }

    #[test]
    fn opencode_many_plugins_have_unique_short_aliases() {
        let entry = catalog_entry("deepwiki").unwrap();
        let servers = (0..150)
            .map(|index| {
                (
                    format!("plugin_with_a_long_name_{index}"),
                    entry.clone(),
                    false,
                )
            })
            .collect::<Vec<_>>();
        let aliases = opencode_mcp_server_aliases(&servers);
        assert_eq!(aliases.len(), 150);
        assert_eq!(aliases.values().collect::<BTreeSet<_>>().len(), 150);
        assert!(aliases.values().all(|alias| alias.len() <= 4));
        let mut reversed = servers;
        reversed.reverse();
        assert_eq!(aliases, opencode_mcp_server_aliases(&reversed));
    }

    #[test]
    fn opencode_stdio_merge_uses_its_launch_snapshot() {
        let _state = temp_state();
        connect("deepwiki", None, None, None, None).unwrap();
        let launch = launch_injection(crate::agents::AGENT_OPENCODE);
        // A concurrent launch overwrites the shared config before this merge.
        std::fs::write(launch.mcp_config_path.as_ref().unwrap(), "{\"mcp\":{}}").unwrap();
        let launch = merge_stdio_server(
            launch,
            crate::agents::AGENT_OPENCODE,
            "local_tools",
            vec!["tool-server".to_string()],
            Vec::new(),
        );
        let inline = launch
            .environment
            .iter()
            .find(|(key, _)| key == "OPENCODE_CONFIG_CONTENT")
            .unwrap();
        let config: serde_json::Value = serde_json::from_str(&inline.1).unwrap();
        assert!(config["mcp"]["D"].is_object());
        assert!(config["mcp"]["local_tools"].is_object());
    }

    #[test]
    fn unconnected_plugins_never_reach_a_config() {
        let _state = temp_state();
        let launch = launch_injection(crate::agents::AGENT_CLAUDE_CODE);
        assert!(launch.mcp_config_path.is_none());
    }

    #[test]
    fn legacy_agent_assignments_do_not_narrow_app_wide_plugins() {
        let _state = temp_state();
        connect("deepwiki", None, None, None, None).expect("connect");
        set_enabled_agents("deepwiki", &[]).expect("set empty");
        let launch = launch_injection(crate::agents::AGENT_CLAUDE_CODE);
        assert!(launch.mcp_config_path.is_some());
    }

    #[test]
    fn custom_oauth_style_endpoint_connects_and_injects() {
        let _state = temp_state();
        let view = connect_custom(CustomPluginInput {
            display_name: "Acme Internal".to_string(),
            summary: "Our own tools.".to_string(),
            transport: PluginTransport::Remote {
                url: "https://mcp.acme.test/v1".to_string(),
            },
            header_name: Some("X-Api-Key".to_string()),
            secret: None,
        })
        .expect("a hosted endpoint without a secret connects like OAuth");
        assert_eq!(view.connections.len(), 1);

        let launch = launch_injection(crate::agents::AGENT_CLAUDE_CODE);
        let path = launch.mcp_config_path.expect("config written");
        let text = fs_read(&path).expect("readable");
        assert!(text.contains("mcp.acme.test"));
        // No credential was stored, so no header may be emitted either.
        assert!(!text.contains("X-Api-Key"));
    }

    #[test]
    fn custom_stdio_without_a_secret_is_refused() {
        let _state = temp_state();
        let error = connect_custom(CustomPluginInput {
            display_name: "Local tools".to_string(),
            summary: String::new(),
            transport: PluginTransport::Stdio {
                command: vec!["some-server".to_string()],
            },
            header_name: None,
            secret: None,
        })
        .expect_err("a stdio server needs its value up front");
        assert!(error.contains("token"));
    }

    #[test]
    fn endpoint_override_replaces_the_shipped_url_in_configs() {
        let _state = temp_state();
        // Cloudflare ships an endpoint; the user points it somewhere else.
        connect(
            "cloudflare",
            None,
            Some("https://mcp.example.test/cloudflare"),
            None,
            None,
        )
        .expect("connect with override");
        // An override only injects once the sign-in it belongs to completes.
        MacOsKeychainCredentialStore
            .save(&credential_id("cloudflare"), "override-token")
            .expect("keychain available");
        record_oauth_connection("cloudflare", None, None).expect("recorded");
        let launch = launch_injection(crate::agents::AGENT_CLAUDE_CODE);
        let text = fs_read(&launch.mcp_config_path.expect("config written")).expect("readable");
        assert!(text.contains("mcp.example.test/cloudflare"));
        assert!(!text.contains("docs.mcp.cloudflare.com"));

        // Connecting again without one clears it rather than keeping it.
        connect("cloudflare", None, None, None, None).expect("reconnect bare");
        let cleared = load_state();
        assert!(!cleared.endpoint_overrides.contains_key("cloudflare"));

        let _ = MacOsKeychainCredentialStore.remove(&credential_id("cloudflare"));
    }

    #[test]
    fn non_https_endpoints_are_refused() {
        let _state = temp_state();
        // Linear is OAuth: the endpoint override still passes through URL
        // validation before anything else can succeed.
        let error =
            connect("linear", None, Some("http://insecure.test"), None, None).expect_err("refused");
        assert!(error.contains("https://"));
    }

    /* --- migration and connection states --- */

    /// Writes a state file by hand so a legacy record can be observed exactly
    /// as an upgrading user's disk would produce it.
    fn seed_state(text: &str) {
        let path = state_file().expect("state file");
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("plugins dir");
        }
        std::fs::write(&path, text).expect("seeded");
    }

    #[test]
    fn obsolete_github_oauth_records_surface_reauthorization_required() {
        let _state = temp_state();
        // FlagForge AI previously offered an OAuth flow that GitHub's hosted
        // MCP server cannot dynamically register. Keep the record visible,
        // but ask the user to reconnect with a PAT.
        seed_state(
            r#"{
              "connections": [
                {
                  "pluginId": "github",
                  "connectedAt": 1700000000000,
                  "authKind": "oAuth"
                }
              ],
              "enabledAgents": {},
              "customPlugins": [],
              "endpointOverrides": {}
            }"#,
        );
        let view = view();
        assert_eq!(view.connections.len(), 1);
        let github = &view.connections[0];
        // Old records deserialize without the new fields…
        assert_eq!(github.auth_kind, PluginAuthKind::OAuth);
        // …and surface the audited change instead of pretending all is well.
        assert_eq!(github.status, ConnectionStatus::ReauthorizationRequired);
    }

    #[test]
    fn records_whose_secret_is_missing_show_an_error_state() {
        let _state = temp_state();
        // A fal connection whose keychain entry is gone (or was never
        // written). Nothing to inject — the UI must say why.
        let plugin_id = format!("fal-missing-secret-{}", std::process::id());
        let state = r#"{
              "connections": [
                {
                  "pluginId": "__PLUGIN_ID__",
                  "connectedAt": 1700000000000,
                  "authKind": "apiKeyHeader"
                }
              ],
              "enabledAgents": {},
              "customPlugins": [],
              "endpointOverrides": {}
            }"#
        .replace("__PLUGIN_ID__", &plugin_id);
        seed_state(&state);
        let view = view();
        assert_eq!(view.connections[0].status, ConnectionStatus::Error);
        // And nothing reaches an agent config in this state.
        let launch = launch_injection(crate::agents::AGENT_CLAUDE_CODE);
        assert!(launch.mcp_config_path.is_none());
    }

    #[test]
    fn no_account_plugins_inject_without_any_credential() {
        let _state = temp_state();
        connect("context7", None, None, None, None).expect("enable");
        let launch = launch_injection(crate::agents::AGENT_CLAUDE_CODE);
        let path = launch.mcp_config_path.expect("config written");
        let text = fs_read(&path).expect("readable");
        assert!(text.contains("\"context7\""));
        assert!(text.contains("mcp.context7.com"));
        assert!(launch.environment.is_empty());
        assert!(!text.to_lowercase().contains("bearer "));
    }

    #[test]
    fn sign_in_plugins_wait_for_a_real_sign_in() {
        let _state = temp_state();
        // Connecting a sign-in provider records the intent; until the OAuth
        // flow actually completes there is no token, so nothing is injected
        // and the UI is told a sign-in is owed.
        connect("linear", None, None, None, None).expect("connect");
        let view = view();
        assert_eq!(
            view.connections[0].status,
            ConnectionStatus::ReauthorizationRequired
        );
        let launch = launch_injection(crate::agents::AGENT_CLAUDE_CODE);
        assert!(launch.mcp_config_path.is_none());
    }

    #[test]
    fn sign_in_plugins_with_a_stored_token_inject_a_bearer_header() {
        let _state = temp_state();
        connect("linear", None, None, None, None).expect("connect");
        // What the OAuth flow leaves behind once sign-in completes.
        MacOsKeychainCredentialStore
            .save(&credential_id("linear"), "test-access-token")
            .expect("keychain available");
        crate::plugins::record_oauth_connection("linear", Some("alice".to_string()), None)
            .expect("recorded");
        let view = view();
        assert_eq!(view.connections[0].status, ConnectionStatus::Connected);
        assert_eq!(view.connections[0].account_label.as_deref(), Some("alice"));

        let launch = launch_injection(crate::agents::AGENT_CLAUDE_CODE);
        let path = launch.mcp_config_path.expect("config written");
        let text = fs_read(&path).expect("readable");
        assert!(text.contains("\"linear\""));
        assert!(text.contains("mcp.linear.app"));
        assert!(text.contains(r#""Authorization":"Bearer ${PROOFSTACK_PLUGIN_LINEAR}""#));
        assert!(launch.environment.iter().any(
            |(name, value)| name == "PROOFSTACK_PLUGIN_LINEAR" && value == "test-access-token"
        ));

        // Never leave a test credential in the person's real keychain.
        let _ = MacOsKeychainCredentialStore.remove(&credential_id("linear"));
    }

    #[test]
    fn oauth_client_records_owe_a_sign_in_until_one_completes() {
        let _state = temp_state();
        // Saving the user's own client is only half the connection: the
        // record waits for the sign-in that turns it into a grant.
        connect(
            "gmail",
            None,
            None,
            Some(("client-id-value", "client-secret-value")),
            None,
        )
        .expect("connect");
        let before = view();
        assert_eq!(
            before.connections[0].status,
            ConnectionStatus::ReauthorizationRequired
        );
        // The client pair landed under its own entries, not the token slot.
        assert_eq!(
            MacOsKeychainCredentialStore
                .read(&oauth_client_credential_id("gmail"))
                .ok()
                .flatten()
                .as_deref(),
            Some("client-id-value")
        );
        assert_eq!(
            MacOsKeychainCredentialStore
                .read(&oauth_client_secret_credential_id("gmail"))
                .ok()
                .flatten()
                .as_deref(),
            Some("client-secret-value")
        );

        // Once the flow completes, the record is connected and injectable.
        MacOsKeychainCredentialStore
            .save(&credential_id("gmail"), "gmail-access-token")
            .expect("keychain available");
        record_oauth_connection("gmail", None, Some(now_secs() + 3600)).expect("recorded");
        let view = view();
        assert_eq!(view.connections[0].status, ConnectionStatus::Connected);
        let launch = launch_injection(crate::agents::AGENT_CLAUDE_CODE);
        let text = fs_read(&launch.mcp_config_path.expect("config written")).expect("readable");
        assert!(text.contains(r#""Authorization":"Bearer ${PROOFSTACK_PLUGIN_GMAIL}""#));

        for id in [
            credential_id("gmail"),
            oauth_client_credential_id("gmail"),
            oauth_client_secret_credential_id("gmail"),
        ] {
            let _ = MacOsKeychainCredentialStore.remove(&id);
        }
    }

    #[test]
    fn legacy_oauth_client_secrets_move_to_their_own_entry() {
        let _state = temp_state();
        // A process-scoped id keeps repeated test runs away from tombstones in
        // the person's real secure store. The migration itself does not depend
        // on this being a catalogued provider.
        let plugin_id = format!("legacy-oauth-client-{}", std::process::id());
        // Old releases kept the client secret where the access token lives
        // now. Reading the record must move it and ask for the sign-in.
        crate::credentials::save_legacy_for_test(
            &credential_id(&plugin_id),
            "legacy-client-secret",
        )
        .expect("keychain available");
        seed_state(&format!(
            r#"{{
              "connections": [
                {{
                  "pluginId": "{plugin_id}",
                  "connectedAt": 1700000000000,
                  "authKind": "oauthClient"
                }}
              ],
              "enabledAgents": {{}},
              "customPlugins": [],
              "endpointOverrides": {{}}
            }}"#
        ));
        let view = view();
        assert_eq!(
            view.connections[0].status,
            ConnectionStatus::ReauthorizationRequired
        );
        assert_eq!(
            MacOsKeychainCredentialStore
                .read(&oauth_client_secret_credential_id(&plugin_id))
                .ok()
                .flatten()
                .as_deref(),
            Some("legacy-client-secret")
        );
        assert_eq!(
            MacOsKeychainCredentialStore
                .read(&credential_id(&plugin_id))
                .ok()
                .flatten(),
            None
        );

        for id in [
            credential_id(&plugin_id),
            oauth_client_credential_id(&plugin_id),
            oauth_client_secret_credential_id(&plugin_id),
        ] {
            let _ = MacOsKeychainCredentialStore.remove(&id);
        }
    }

    #[test]
    fn launch_args_pin_the_config_and_permission_flags() {
        let args = mcp_launch_args(Path::new("/tmp/x.json"), "mcp__x");
        assert_eq!(
            args,
            vec!["--mcp-config", "/tmp/x.json", "--allowedTools", "mcp__x"]
        );
    }
}
