import { Badge } from "./Badge";
import type { RelevantFile } from "../types";

type RelevantFilesProps = {
  files: RelevantFile[];
  confidenceLow: boolean;
};

function lineRange(file: RelevantFile): string | null {
  if (file.startLine === 0) return null;
  return file.startLine === file.endLine
    ? `line ${file.startLine}`
    : `lines ${file.startLine}–${file.endLine}`;
}

/** Read-only list. Excerpts are shown, never edited, and never fetched here. */
export function RelevantFiles({ files, confidenceLow }: RelevantFilesProps) {
  if (files.length === 0) {
    return (
      <p className="muted">
        No candidate files matched yet. Describe the change in the task field
        and FlagForge AI will match names, folders and declarations against it.
      </p>
    );
  }

  return (
    <>
      {confidenceLow ? (
        <p className="muted">
          Low confidence: matching is deterministic and name-led, so the real
          entry point may be missing.
        </p>
      ) : null}
      <ul className="relevant">
        {files.map((file) => {
          const range = lineRange(file);
          return (
            <li key={file.relativePath} className="relevant__item">
              <div className="relevant__head">
                <code className="relevant__path">{file.relativePath}</code>
                {file.language ? <Badge>{file.language}</Badge> : null}
                {range ? <Badge tone="accent">{range}</Badge> : null}
                {file.contentTruncated ? (
                  <Badge tone="warning">truncated</Badge>
                ) : null}
              </div>

              <p className="relevant__reasons">{file.reasons.join(" · ")}</p>

              {file.warnings.length > 0 ? (
                <p className="relevant__warning">{file.warnings.join(" ")}</p>
              ) : null}

              {file.contentPreview ? (
                <details className="preview">
                  <summary className="preview__summary">
                    Show source preview
                  </summary>
                  <pre className="preview__code">{file.contentPreview}</pre>
                </details>
              ) : null}
            </li>
          );
        })}
      </ul>
    </>
  );
}
