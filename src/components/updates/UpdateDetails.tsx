import { useId } from "react";
import { PackageIcon } from "../Icons";
import type { AvailableAppUpdate } from "../../workspace/updater";

export interface VersionDetailsProps {
  version: string;
  /** A browser preview reports its bundled version, not an installed desktop app. */
  preview?: boolean;
}

export function VersionDetails({ version, preview = false }: VersionDetailsProps) {
  return (
    <dl className="updates__version">
      <dt>{preview ? "Preview version" : "Installed version"}</dt>
      <dd>v{version}</dd>
    </dl>
  );
}

export interface ReleaseNotesProps {
  update: Pick<AvailableAppUpdate, "version" | "notes" | "date"> | null;
  checking?: boolean;
  current?: boolean;
  preview?: boolean;
  failed?: boolean;
}

export function ReleaseNotes({ update, checking = false, current = false, preview = false, failed = false }: ReleaseNotesProps) {
  const titleId = useId();
  const date = update?.date ? new Date(update.date) : null;
  const validDate = date !== null && !Number.isNaN(date.getTime());
  return (
    <section className="updates__release" aria-labelledby={titleId} aria-busy={checking}>
      <div className="updates__release-heading">
        <h2 id={titleId}>Release notes</h2>
        {update ? <span className="updates__release-version">v{update.version}</span> : null}
      </div>
      {update ? (
        <div className="updates__notes">
          {validDate ? <time dateTime={date.toISOString()}>{new Intl.DateTimeFormat(undefined, { month: "long", day: "numeric", year: "numeric" }).format(date)}</time> : null}
          <p>{update.notes?.trim() || "No release notes were included with this version."}</p>
        </div>
      ) : (
        <div className="updates__release-empty">
          <PackageIcon size={22} />
          <div>
            <h3>{checking ? "Looking for a new release…" : current ? "You have the latest release" : failed ? "Release notes are unavailable" : "What’s new, when it’s new"}</h3>
            <p>{checking ? "Release details will appear here when the check is complete." : current ? "Release notes will appear here when a new update is available." : failed ? "Try checking again to load the latest release details." : preview ? "Check for updates in the desktop app to see the latest release notes." : "Check for updates to see the changes in the next version."}</p>
          </div>
        </div>
      )}
    </section>
  );
}
