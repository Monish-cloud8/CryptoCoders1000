@/Users/monishannabheemoju/.codex/RTK.md

# ProofStack live development

- The locally installed development build is produced with `npm run dev:live:install`.
- In that build, edits under `src/` hot-reload through Vite. Do not ask the user to run `npm run dev` and do not restart the app for ordinary React, TypeScript, or CSS changes.
- Changes under `src-tauri/`, Tauri configuration, capabilities, or dependencies still require `npm run dev:live:install` and one app restart.
- The `live-dev` Cargo feature is local-only. Never enable it in release, updater, CI release, or distribution builds.
- Installing the live build must preserve the bundle identifier, application-support data, Keychain records, and current running process. The installer keeps the previous bundle in Trash for recovery.
