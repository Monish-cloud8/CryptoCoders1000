# Live Terminal Activity

ProofStack owns one activity session for each PTY runtime session. The session
uses the existing `sessionId`, `terminalConfigurationId`, project id, workspace
id, process leader pid, and resolved working directory; it does not mint a
competing pane identity. Rust starts a recursive `notify` watcher as soon as a
session status/output event identifies the PTY, emits
`terminal-activity-changed` snapshots, and stops the watcher when the process
exits. The frontend subscribes by exact `sessionId` and keeps the terminal and
activity faces mounted together.

The watcher ignores `.git`, `node_modules`, `target`, `dist`, `build`, `.next`,
`.cache`, and ProofStack temporary/generated directory names. Create, modify,
remove, and rename events are normalized to `CREATE`, `EDIT`, `DELETE`, and
`RENAME`. One latest entry is retained per relative file path. Repeated events
within 900ms are coalesced; identical activity snapshots are emitted at most
once every 250ms during a burst.

Git totals use the existing read-only libgit2 boundary. A shared worker waits
750ms after the latest filesystem event for a working directory before reading
status and diff statistics, so a save operation does not cause a Git scan for
every kernel notification.

The Active File section has an on-demand, read-only disclosure for the file's
current contents. It can only read a path that the same session's watcher has
already reported, revalidates that path inside the session root, and limits the
preview to 32 KiB. The preview reloads when that exact file changes; deleted
files report that their contents are no longer available.

`Current Command` is populated from two actual per-session sources: a bounded
process-tree probe rooted at the PTY's own process leader (typically the
child `sh -c`, `bash -c`, or tool process) and command markers already present
in that terminal's PTY output. The process probe runs on one shared 400ms
worker, while output markers are handled immediately. A command that has
finished remains labeled `Last observed` until a newer command replaces it;
the UI never presents a stale observation as currently running. The short
`Currently Doing` label reuses the existing per-session activity-summary path
when a submitted prompt and a supported provider are available; it does not
infer work from an unrelated terminal or invent command text.

Filesystem notifications identify paths, not the process that caused them.
When two live activity sessions watch the same directory or overlapping
directories, ProofStack marks both sessions as ambiguous and withholds file
events rather than assigning a change to the wrong agent. Git totals remain
workspace-level and may therefore be the same in both views. Unique working
directories, including existing task worktrees, receive reliable per-session
file activity. A future worktree/isolation mode can provide stronger
attribution without changing the activity event contract.
