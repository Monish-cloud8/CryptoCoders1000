import { FileIcon, FolderIcon } from "../Icons";
import { useProjectFiles } from "../../workspace/useProjectFiles";

type FileRailProps = {
  /** Null whenever no workspace is open. The rail never asks for a folder. */
  projectId: string | null;
  /** Opens a file in the workspace's own editor surface. */
  onOpenFile: (path: string) => void;
};

/**
 * The right rail: the active workspace's files, and nothing else.
 *
 * It **follows** the workspace rather than being pointed at a directory. There
 * is deliberately no "choose a folder" affordance here — a second, competing
 * notion of "the folder you are working in" is exactly the confusion the
 * redesign is removing. With no workspace open it says so in one line and stops.
 *
 * Listing is the existing `useProjectFiles`, so this is a second view of the
 * same cached tree the code panel uses: opening a folder here does not re-walk
 * anything the editor has already read.
 */
export function FileRail({ projectId, onOpenFile }: FileRailProps) {
  const files = useProjectFiles(projectId);

  if (projectId === null) {
    return (
      <aside className="frail" aria-label="Files">
        <p className="frail__empty">Select a workspace to browse files</p>
      </aside>
    );
  }

  return (
    <aside className="frail" aria-label="Files">
      <p className="frail__head">Files</p>
      {files.error !== null ? (
        <p className="frail__empty" role="alert">
          {files.error}
        </p>
      ) : files.rows.length === 0 ? (
        <p className="frail__empty">
          {files.loading ? "Reading…" : "Nothing to show here"}
        </p>
      ) : (
        <ul className="frail__list">
          {files.rows.map((row) => (
            <li key={row.path}>
              <button
                type="button"
                className="frail__row"
                style={{ paddingLeft: `${8 + row.depth * 12}px` }}
                onClick={() =>
                  row.kind === "directory"
                    ? files.toggleFolder(row.path)
                    : onOpenFile(row.path)
                }
                title={row.path}
              >
                <span className="frail__glyph" aria-hidden="true">
                  {row.kind === "directory" ? (
                    <FolderIcon size={13} />
                  ) : (
                    <FileIcon size={13} />
                  )}
                </span>
                <span className="frail__name">{row.name}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </aside>
  );
}
