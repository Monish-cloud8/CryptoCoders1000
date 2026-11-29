---
name: computer-use
description: Operate the user's Mac through ProofStack's computer-use MCP tools. Use when the user asks to click, type, open apps, fill UI, or do anything that requires looking at or controlling the screen.
---

# Computer use

Tools live on the `computer-use` MCP server. Prefer them over Bash for any GUI work.

## Loop

1. `launch_app` (bundle id) — never `open`, osascript, or cliclick.
2. `get_window_state(pid, window_id)` — tree + screenshot. Indices from earlier turns are stale.
3. Act with `element_token` (AX). Use pixel `x,y` only when the tree is `degraded`, the action is `suspected_noop`, or the tree disagrees with the screenshot.
4. `verify_state` (or a fresh snapshot) after every action.
5. Pass `session: "proofstack"` on tools that accept it.

## Rules

- Do not steal focus. Background delivery is the default.
- Ask before `delivery_mode: "foreground"`.
- Do not delete, send, submit, quit, or discard unsaved work unless the user asked for that exact step.
- Do not drive GUIs with Bash.
