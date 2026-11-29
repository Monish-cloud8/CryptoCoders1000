# Updates UI

The Updates page uses ProofStack’s existing Cabinet Grotesk, Switzer, and
Commit Mono fonts, its brand mark, and theme tokens. Purple identifies the
primary action. A single software panel groups the installed version and
update controls; release notes remain a quiet reading surface underneath.

## Component architecture

- `src/pages/Updates.tsx` owns the desktop version lookup, update resource,
  asynchronous state, download progress, and restart action.
- `src/components/updates/UpdateDetails.tsx` exports two presentation components:
  `VersionDetails` and `ReleaseNotes`. Neither calls the native API.
- Existing `Button`, `Mark`, and icon components supply controls and branding.
- `src/workspace/updater.ts` remains the native boundary. Its optional
  `fullNotes` flag preserves complete notes for this page; existing shell
  callers continue receiving the compact summary.

## Props and usage

`VersionDetails` takes a required `version: string` and optional
`preview: boolean` (default false). The page reads the installed version with
Tauri’s `getVersion()`, falling back to the bundled package version if that
lookup fails. Browser previews explicitly label their bundled version.

```tsx
import { VersionDetails, ReleaseNotes } from "./components/updates/UpdateDetails";

<div className="updates">
  <VersionDetails version="0.1.4" />
  <ReleaseNotes
    update={{
      version: "0.1.5",
      date: "2026-09-04",
      notes: "Improved workspace reliability.\n\nFixed terminal startup.",
    }}
  />
</div>
```

The release data above is example content, not shipped release history.
`ReleaseNotes.update` accepts `{ version, date, notes }` or null. The optional
`checking`, `current`, `preview`, and `failed` flags describe its empty state
and default to false. Normally only one applies; when combined, checking,
current, and failed take precedence in that order.

```tsx
<ReleaseNotes update={null} checking />
<ReleaseNotes update={null} current />
<VersionDetails version="0.1.4" preview />
```

## Behavior and accessibility

- Checks run on request. Browser previews explain desktop requirements and
  disable the native update action.
- Pending operations disable repeat requests. Strict Mode resets the mounted
  guard correctly; resources close after navigation without interrupting an
  installation in progress.
- A polite status region announces state changes. Errors have alert semantics
  and recovery instructions. Native progress supports unknown download sizes.
- Download failures can be retried. A failed automatic relaunch leaves an
  explicit restart action and manual restart guidance.
- Release notes remain escaped text, preserve line breaks, and are not
  truncated. Missing notes have a fallback; invalid dates are omitted.
- Container queries adapt to the actual content pane width. Long versions and
  notes wrap. Buttons have a 44px minimum height and visible focus; help uses
  a native keyboard-operable disclosure. Shared reduced-motion rules apply.

## Validation

```sh
rtk npm run typecheck
rtk npm run build
rtk proxy node --test src/workspace/updater.test.ts
```

Also exercised in an isolated browser render with the real CSS and a simulated
Tauri bridge: Strict Mode, current/available/offline states, long notes and
versions, invalid dates, indeterminate and known progress, install retry,
restart failure, keyboard disclosure, and widths from 360 to 1280px. Both
themes were visually inspected. The authenticated app shell and actual
installation/relaunch were not exercised by those browser checks.
