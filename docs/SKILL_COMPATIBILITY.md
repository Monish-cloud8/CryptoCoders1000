# Agent Skills compatibility

Checked 2026-09-04. This matrix is the evidence behind the skill adapter in
`src-tauri/src/agents.rs`. A provider is marked native only when its own
documentation names the directory and the Skill format. ProofStack still uses
its prompt adapter when a provider exposes skills through a tool rather than a
documented user command, or when a skill is not present in that provider's
verified directory.

| Provider | Verified skill locations | Direct invocation | Reload | ProofStack behavior |
| --- | --- | --- | --- | --- |
| Claude Code | Project/user `.claude/skills`, `.agents/skills` | `/name args` | Automatic | Native when the directory is visible; otherwise prompt expansion |
| Codex CLI | Project/user `.agents/skills` | `$name args` | Session restart if needed | Native when visible; prompt expansion remains available |
| Gemini CLI | Project/user `.gemini/skills`, `.agents/skills` | Skills tool; `/skills reload` | Explicit reload | Prompt expansion for an explicit ProofStack turn |
| OpenCode | Project `.opencode/skills`, `.claude/skills`, `.agents/skills`; user `~/.config/opencode/skills`, `~/.claude/skills`, `~/.agents/skills` | `skill` tool | Explicit reload | Prompt expansion for an explicit ProofStack turn |
| Cursor CLI | Project/user `.cursor/skills`, `.agents/skills` | `/name args` / mention | Automatic | Native when visible; otherwise prompt expansion |
| Kimi Code CLI | Project/user `.kimi/skills`, `.claude/skills`, `.codex/skills`, `.agents/skills`; user `~/.config/agents/skills` | `/skill:name args` | Automatic | Native when visible; otherwise prompt expansion |
| Grok Build | Project/user `.grok/skills`, `.agents/skills` | `/name args` | Automatic | Native when visible; otherwise prompt expansion |
| Antigravity | No verified CLI skill destination | None | Unsupported | Unavailable until a documented CLI is configured |
| Factory Droid | Project/user `.factory/skills`, `.agents/skills`, `.agent/skills` | `/name args` | Explicit reload | Native when visible; otherwise prompt expansion |
| GitHub Copilot CLI | Project `.github/skills`, `.agents/skills`, `.claude/skills`; user `.copilot/skills`, `.agents/skills` | `/name` | Explicit reload | Native when visible; otherwise prompt expansion |
| Qwen Code | Project/user `.qwen/skills`, `.agents/skills` | Skills tool | Explicit reload | Prompt expansion for an explicit ProofStack turn |
| Windsurf | No verified ProofStack-controlled CLI | None | Unsupported | Unavailable until a documented CLI is configured |
| Amazon Q CLI | No verified SKILL.md contract | None | Unsupported | ProofStack prompt only when an explicitly controlled target is available |
| Aider | No Agent Skills contract in the documented command surface | None | Unsupported | ProofStack prompt adapter; built-in slash commands remain reserved |
| Crush | Project `.agents/skills`, `.crush/skills`, `.claude/skills`, `.cursor/skills`; user `.config/agents/skills`, `.config/crush/skills`, `.agents/skills`, `.claude/skills` | Native skill tool/command palette | Automatic | Prompt expansion for an explicit ProofStack turn |
| Amp | Project `.agents/skills`; user `.config/agents/skills`, `.claude/skills` | Native skills command surface | Explicit reload | Prompt expansion for an explicit ProofStack turn |
| Goose | No sufficiently specific current SKILL.md path/command contract | None | Unsupported | ProofStack prompt adapter |
| Custom CLI | No provider contract | None | Unsupported | Prompt expansion only after explicit target selection |
| Standard Terminal | Not an AI target | None | Unsupported | Unavailable; raw terminal input is never intercepted |

Sources: [Claude slash commands](https://code.claude.com/docs/en/slash-commands),
[Codex skills](https://developers.openai.com/codex/skills),
[Gemini Agent Skills](https://github.com/google-gemini/gemini-cli/blob/main/docs/cli/using-agent-skills.md),
[OpenCode skills](https://opencode.ai/docs/skills),
[Cursor skills](https://www.cursor.com/docs/context/skills),
[Kimi skills](https://github.com/MoonshotAI/kimi-cli/blob/main/docs/en/customization/skills.md),
[xAI skills](https://docs.x.ai/build/features/skills-plugins-marketplaces),
[Factory skills](https://docs.factory.ai/harness/skills),
[Copilot CLI commands](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference),
[Qwen skills](https://github.com/QwenLM/qwen-code/blob/main/docs/users/features/skills.md),
[Crush README](https://github.com/charmbracelet/crush/blob/main/README.md), and
[Amp skills](https://ampcode.com/docs/customize/skills).

The consumer ChatGPT application is outside this repository. “ChatGPT
support” in ProofStack means the OpenAI/Codex-backed Agent Chat and Codex CLI
surfaces implemented here; this matrix does not claim to change the consumer
application.
