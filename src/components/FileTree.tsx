import { useState } from "react";
import { FolderIcon } from "./Icons";
import type { FileTreeEntry } from "../types";

type FileTreeProps = {
  entries: FileTreeEntry[];
  truncated: boolean;
  totalScanned: number;
  /** Large projects start collapsed so the screen stays readable. */
  collapsedByDefault: boolean;
};

/** Read-only preview. Nothing here opens, edits or selects a file. */
export function FileTree({
  entries,
  truncated,
  totalScanned,
  collapsedByDefault,
}: FileTreeProps) {
  const [open, setOpen] = useState(!collapsedByDefault);

  if (entries.length === 0) {
    return (
      <p className="muted">No readable files were found in this project.</p>
    );
  }

  return (
    <div className="tree">
      <button
        className="tree__toggle"
        onClick={() => setOpen((current) => !current)}
        aria-expanded={open}
      >
        <span className="tree__chevron" data-open={open}>
          ›
        </span>
        {open ? "Hide" : "Show"} file tree
        <span className="tree__count">
          {entries.length} of {totalScanned} entries
        </span>
      </button>

      {open ? (
        <>
          <ul className="tree__list">
            {entries.map((entry) => (
              <li
                key={entry.path}
                className="tree__row"
                style={{ paddingLeft: `${12 + entry.depth * 16}px` }}
              >
                <span className="tree__icon">
                  {entry.isDirectory ? <FolderIcon size={13} /> : null}
                </span>
                <span
                  className={
                    entry.isDirectory
                      ? "tree__name tree__name--dir"
                      : "tree__name"
                  }
                >
                  {entry.name}
                </span>
              </li>
            ))}
          </ul>
          {truncated ? (
            <p className="tree__truncated">
              Truncated — showing the first {entries.length} entries only.
            </p>
          ) : null}
        </>
      ) : null}
    </div>
  );
}
