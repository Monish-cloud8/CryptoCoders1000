# Plugin Authentication Audit

Every FlagForge AI plugin was audited against its **current official vendor
documentation** before implementation. No endpoint, scope, or flow is
invented; where a vendor publishes no hosted MCP server, the connector says
so and lives in the advanced path instead of pretending.

## Architecture note (read first)

FlagForge AI is a local desktop app. Agents are CLIs (Claude Code, Codex)
launched with a generated MCP config; secrets ride the child process
environment from the OS keychain. For hosted MCP providers, the app either
runs the provider's OAuth flow and stores the resulting grant in the keychain,
or collects the provider-supported static credential. "Connect" always uses
the confirmed endpoint and authentication flow documented by that vendor.

## Auth types in the model

`oauth` · `oauthClient` · `apiKeyHeader` · `envKey` · `databaseCredentials`
· `none`

## Provider audit table

| Plugin | Auth Type | Official Flow Verified | Endpoint / Credential Source | Implementation |
| --- | --- | --- | --- | --- |
| X | API key (Bearer header) | ✓ docs.x.com/tools/mcp | `https://api.x.com/mcp`; key from developer.x.com portal | Done |
| vidIQ | OAuth (MCP) | ✓ vidiq.com/mcp + help center | `https://mcp.vidiq.com/mcp`; OAuth 2.0 | Done |
| Higgsfield | OAuth (MCP) | ✓ higgsfield.ai/mcp | `https://mcp.higgsfield.ai/mcp` | Done |
| YouTube | BYO endpoint + credential | ✓ Google publishes no hosted YouTube MCP | Advanced path; credential from Google Cloud console | Done (advanced) |
| GitHub | PAT (Bearer); hosted OAuth has no dynamic client registration | ✓ github.com/github/github-mcp-server | `https://api.githubcopilot.com/mcp/`; fine-grained or classic PAT | Done |
| LinkedIn | BYO endpoint + access token | ✓ No first-party hosted MCP; developer app required | linkedin.com/developers apps page | Done (advanced) |
| Instagram | BYO endpoint + Graph token | ✓ Meta Graph API requires a Meta app | developers.facebook.com | Done (advanced) |
| TikTok | BYO endpoint + access token | ✓ Content Posting API needs own app | developers.tiktok.com | Done (advanced) |
| Reddit | BYO endpoint + OAuth credential | ✓ Reddit API is OAuth 2.0 with self-registered apps | reddit.com/prefs/apps | Done (advanced) |
| Discord | BYO endpoint + bot token | ✓ Bot token from own application | discord.com/developers/applications | Done (advanced) |
| Canva | OAuth (MCP, CIMD/DCR) | ✓ canva.dev/docs/mcp | `https://mcp.canva.com/mcp` | Done |
| Buffer | BYO endpoint + credential | ✓ No official hosted MCP found | buffer.com/developers | Done (advanced) |
| Apollo | OAuth 2.0 (MCP) | ✓ docs.apollo.io/docs/apollo-mcp | `https://mcp.apollo.io/mcp`, no API key needed | Done |
| Stripe | OAuth (MCP) | ✓ docs.stripe.com/mcp | `https://mcp.stripe.com` | Done |
| Mailchimp | API key (Bearer) | ✓ Official **Transactional (Mandrill)** MCP only | `https://mandrillapp.com/mcp`; Mandrill key | Done (renamed honestly) |
| Klaviyo | OAuth (MCP, DCR) | ✓ developers.klaviyo.com MCP guide | `https://mcp.klaviyo.com/mcp` | Done |
| HubSpot | OAuth client (PKCE required) | ✓ Remote MCP GA announcement + docs | `https://mcp.hubspot.com`; user's MCP auth app credentials | Done |
| Semrush | OAuth default (API-key fallback uses non-Bearer scheme, so not offered) | ✓ developer.semrush.com MCP page | `https://mcp.semrush.com/v2/mcp` | Done |
| Ahrefs | OAuth 2.0 + PKCE (MCP-scoped key fallback at vendor) | ✓ docs.ahrefs.com/mcp | `https://api.ahrefs.com/mcp/mcp` | Done |
| Zapier | OAuth for listed clients (token fallback at vendor) | ✓ docs.zapier.com/mcp | `https://mcp.zapier.com/api/v1/connect` | Done |
| GitLab | OAuth 2.0 DCR (PAT **not** supported on MCP server — open issue) | ✓ docs.gitlab.com MCP server docs | `https://gitlab.com/api/v4/mcp` | Done |
| Linear | OAuth (MCP) | ✓ linear.app/docs/mcp | `https://mcp.linear.app/mcp` | Done |
| Cloudflare | OAuth (MCP) | ✓ Cloudflare agents docs | `https://mcp.cloudflare.com/mcp` | Done |
| Supabase | Access token (Bearer) | ✓ supabase.com MCP docs | `https://mcp.supabase.com/mcp`; dashboard token | Done |
| Vercel | OAuth (MCP) | ✓ vercel.com/docs/agent-resources | `https://mcp.vercel.com` | Done |
| Sentry | OAuth (MCP) | ✓ docs.sentry.io/product/sentry-mcp | `https://mcp.sentry.dev/mcp` | Done |
| CircleCI | OAuth 2.1 (personal token fallback at vendor) | ✓ circleci.com/product/mcp | `https://mcp.circleci.com/v1/mcp` | Done |
| Figma | OAuth (MCP) | ✓ developers.figma.com MCP docs | `https://mcp.figma.com/mcp` | Done |
| PostgreSQL | Database credentials | ✓ libpq connection string via official stdio server | Dedicated form: host/port/db/user/password/TLS → one keychain secret | Done |
| DeepWiki | None | ✓ mcp.deepwiki.com — free public server | Enable only; nothing stored | Done |
| Context7 | None (free tier) | ✓ github.com/upstash/context7 | Enable only; optional vendor-side key for limits | Done |
| Shopify Dev | None | ✓ shopify.dev dev-mcp — docs-only stdio | Enable only | Done |
| Brave Search | Env key (stdio) | ✓ modelcontextprotocol servers repo | `npx @modelcontextprotocol/server-brave-search`; api-dashboard key | Done |
| Exa | OAuth preferred (anonymous free tier works) | ✓ exa.ai/docs/reference/exa-mcp + repo | `https://mcp.exa.ai/mcp` | Done |
| ElevenLabs | API key (`xi-api-key`) | ✓ elevenlabs.io API auth docs + official MCP docs | Hosted URL kept configurable pending confirmation of exact path | Done |
| PostHog | OAuth recommended (key fallback at vendor) | ✓ posthog.com/docs/model-context-protocol | `https://mcp.posthog.com/mcp` | Done |
| Gmail | OAuth client (Google Workspace MCP) | ✓ developers.google.com Workspace MCP guide | `https://gmailmcp.googleapis.com/mcp/v1`; user's own Google Cloud OAuth client; scopes `gmail.readonly`, `gmail.compose` | Done |
| Google Drive | OAuth client (Google Workspace MCP) | ✓ developers.google.com Drive MCP guide | `https://drivemcp.googleapis.com/mcp/v1`; scopes `drive.readonly`, `drive.file` | Done |
| Google Analytics | BYO endpoint + credential | ✓ No hosted Analytics MCP published | console.cloud.google.com API library | Done (advanced) |
| Google Search Console | BYO endpoint + credential | ✓ No hosted Search Console MCP published | developers.google.com/webmaster-tools | Done (advanced) |
| Airtable | OAuth recommended (PAT fallback at vendor) | ✓ support.airtable.com MCP article | `https://mcp.airtable.com/mcp` | Done |
| Notion | OAuth (MCP) | ✓ developers.notion.com/docs/mcp | `https://mcp.notion.com/mcp` | Done |
| Slack | OAuth client (`client_secret_post`; no DCR) | ✓ docs.slack.dev/ai/slack-mcp-server | `https://mcp.slack.com/mcp`; user's Slack app credentials | Done |
| Atlassian | OAuth (MCP) | ✓ atlassian.com/platform/remote-mcp-server | `https://mcp.atlassian.com/v1/mcp/authv2` | Done |
| WordPress | BYO endpoint + application password | ✓ Core Application Passwords + Automattic WordPress MCP plugin | Site's own MCP URL; wordpress.org application-password docs | Done (advanced) |

## Providers that could not be upgraded to one-click, and why

- **YouTube / Google Analytics / Search Console** — Google publishes hosted
  MCP servers only for Workspace products (Gmail, Drive, Docs, Sheets,
  Slides, Calendar, Chat, People). No honest endpoint exists for these three.
- **LinkedIn / Instagram / TikTok / Reddit / Discord / Buffer** — no
  first-party hosted MCP server exists; each vendor's official path requires
  a developer-registered app. The cards now name exactly what to create and
  where, rather than showing a generic form.
- **Mailchimp** — the only official MCP covers Transactional (Mandrill),
  not Marketing campaigns. Renamed and re-scoped to match.

## Migration strategy

Connections persisted before this change deserialize unchanged (new fields
default). When a stored record's auth kind no longer matches the audited
catalog entry (e.g. an obsolete GitHub OAuth record or Canva token), the row surfaces
**"Legacy authentication detected"** with a **Reconnect** button instead of
silently breaking; launch injection keeps using the stored method until the
user reconnects, so nothing that worked stops working.

## Security posture (unchanged invariants, extended coverage)

- Secrets live only in the platform secure credential store (macOS Keychain or
  Windows Credential Manager); state.json holds existence, timestamps, statuses
  — never values.
- The renderer receives last-four characters at most; never tokens, client
  secrets, database passwords, or connection strings.
- Generated MCP configs contain `${VAR}` references only; values ride the
  child environment, resolved from the keychain at spawn.
- OAuth client id/secret pairs are validated before either write and removed
  again if the second write fails (no partial credentials).
- Database connection strings are assembled and percent-encoded in Rust,
  never in UI code; control characters are rejected before storage.
