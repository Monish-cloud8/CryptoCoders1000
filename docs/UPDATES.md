# ProofStack desktop updates

The Tauri updater is wired into the desktop shell. Authenticated and signed-out
launches check the configured HTTPS feed after four seconds, every 30 minutes,
and when the app becomes active again; when a newer signed artifact is
available, ProofStack shows release notes and an **Update and restart** action.

## One-time release setup

1. Generate the updater keypair and keep the private key in a password manager
   or CI secret store. Never commit it:

   ```sh
   npm run tauri -- signer generate -- -w ~/.tauri/proofstack.key
   ```

2. Put the generated public-key contents in `plugins.updater.pubkey` in
   `src-tauri/tauri.conf.json`. The source repository can remain private.

3. Configure the updater endpoint to point at the public release-only
   repository. ProofStack currently uses:

   `https://github.com/Monish-cloud8/proofstack-releases/releases/latest/download/latest.json`

   Only the release repository needs to be publicly readable for this static
   GitHub Releases feed; application source remains in the private repository.

4. Add these private source-repository Actions secrets:

   - `RELEASES_TOKEN`: a token allowed to create releases and upload assets in
     `Monish-cloud8/proofstack-releases`

   - `TAURI_SIGNING_PRIVATE_KEY`: the generated private-key contents
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: the key password, if one was set

5. Run `npm run release:check` before the first release. It refuses to allow a
   placeholder key or feed URL into a release build.

## Publishing an update

Initialize the public release-only repository with a `main` branch if it is
empty. Then update the version in `package.json`, `src-tauri/Cargo.toml`, and
`src-tauri/tauri.conf.json`, commit the change, and push a tag matching that
version, such as `v0.1.4`. The workflow in `.github/workflows/release.yml`
builds macOS Apple Silicon, macOS Intel, and Windows x64 artifacts, signs
their updater bundles, generates `latest.json`, and creates a draft GitHub
Release in `proofstack-releases`. Review and publish that release;
already-installed updater-enabled apps will discover it from `latest.json` on
their next check.

The first release using this updater must be newer than the version installed
on a user's machine. Keep the private key permanently: changing it makes all
previously installed builds unable to verify future updates.

The desktop check uses the Tauri updater plugin with a 20-second timeout for
both feed metadata and artifact download. A stalled feed therefore returns an
error that the Updates page can recover from instead of leaving the check
running forever. The release workflow serializes its platform jobs because
each job merges its platform into `latest.json`; parallel uploads can overwrite
one another and publish a manifest for only one operating system.

## Persistent user data

An update replaces the signed application bundle; it does not clear the
user's data. Keep `identifier: "com.proofstack.desktop"` unchanged. The
authenticated session lives in the stable `com.proofstack.credentials` secure
store (macOS Keychain or Windows Credential Manager), saved workspaces live in
the app-data `workspace.json`, and Agent chat history lives in the app's
persistent WebKit storage. A brand-new
profile has no seeded chats or workspaces; those records appear only after the
user creates them and remain available after a quit/reopen or signed update.
