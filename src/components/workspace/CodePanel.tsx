import { Suspense, lazy, useCallback, useEffect, useRef, useState } from "react";
import {
  ChevronIcon,
  CloseIcon,
  FileIcon,
  FolderIcon,
  PlusIcon,
  RefreshIcon,
  RenameIcon,
  TrashIcon,
  SidebarRightIcon,
} from "../Icons";
import { confirmFileDeletion } from "../../lib/api";
import {
  fileName,
  isDirty,
  isStaleFileError,
  parentPath,
} from "../../workspace/files";
import type { ProjectFilesApi } from "../../workspace/useProjectFiles";

/**
 * Monaco is several times the size of the rest of the app, so it is fetched
 * the first time a file is opened rather than at launch. A workspace that only
 * ever runs terminals never pays for an editor it did not ask for.
 */
const CodeEditor = lazy(() =>
  import("./CodeEditor").then((module) => ({ default: module.CodeEditor })),
);

type CodePanelProps = {
  files: ProjectFilesApi;
  /** Shown as the tree's root row, so it is clear which project this is. */
  projectName: string;
};

type PendingCreate = { directory: string; kind: "file" | "directory" } | null;

/**
 * The built-in editor.
 *
 * A tree on the left, buffers on the right, and a save that refuses to
 * overwrite a file an agent changed underneath it. It edits the same checkout
 * the terminals are working in — that is the point of it being here rather
 * than in another window — so everything about it assumes the files are moving
 * while you read them.
 */
export function CodePanel({ files, projectName }: CodePanelProps) {
  const [pendingCreate, setPendingCreate] = useState<PendingCreate>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [draftName, setDraftName] = useState("");
  /** The tab whose unsaved edits are being asked about before it closes. */
  const [pendingClose, setPendingClose] = useState<string | null>(null);
  const nameInput = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (pendingCreate !== null || renaming !== null) nameInput.current?.focus();
  }, [pendingCreate, renaming]);

  const { close: closeTab } = files;
  const handleClose = useCallback(
    (path: string) => {
      closeTab(path);
      // The buffer is gone, so its undo history should be too rather than
      // accumulating a model per file ever opened. Imported here rather than at
      // the top so closing a tab is not what drags Monaco into the app chunk;
      // by the time a tab exists to close, this resolves from cache.
      void import("./CodeEditor").then((module) => module.releaseModel(path));
    },
    [closeTab],
  );

  const submitName = useCallback(() => {
    const name = draftName.trim();
    if (name.length === 0) {
      setPendingCreate(null);
      setRenaming(null);
      return;
    }
    if (pendingCreate !== null) {
      void files.create(pendingCreate.directory, name, pendingCreate.kind);
    } else if (renaming !== null) {
      void files.rename(renaming, name);
    }
    setDraftName("");
    setPendingCreate(null);
    setRenaming(null);
  }, [draftName, pendingCreate, renaming, files]);

  const current = files.current;
  /** New files land beside whatever is selected, not always at the root. */
  const createDirectory =
    current === null ? "" : parentPath(current.path);

  return (
    <div className="code">
      <div className="code__bar">
        <span className="code__project" title={projectName}>
          <FolderIcon size={15} /><span>{projectName}</span>
        </span>
        <span className="code__spacer" />
        <button
          type="button"
          className="code__icon"
          title="New file"
          aria-label="New file"
          onClick={() => {
            setRenaming(null);
            setDraftName("");
            setPendingCreate({ directory: createDirectory, kind: "file" });
          }}
        >
          <PlusIcon size={14} />
        </button>
        <button
          type="button"
          className="code__icon"
          title="New folder"
          aria-label="New folder"
          onClick={() => {
            setRenaming(null);
            setDraftName("");
            setPendingCreate({ directory: createDirectory, kind: "directory" });
          }}
        >
          <FolderIcon size={14} />
        </button>
        <button
          type="button"
          className="code__icon"
          title="Reload the tree"
          aria-label="Reload the tree"
          onClick={() => void files.refresh("")}
        >
          <RefreshIcon size={14} />
        </button>
      </div>

      {files.error !== null ? (
        <p className="code__error" role="alert">
          {files.error}
          {/* Without this the only route to the new version is closing the
              tab, which is exactly what the refusal is trying to avoid. */}
          {isStaleFileError(files.error) && current !== null ? (
            <button
              type="button"
              className="code__dismiss"
              onClick={() => void files.reload(current.path)}
            >
              Reload from disk
            </button>
          ) : null}
          <button
            type="button"
            className="code__dismiss"
            onClick={files.clearError}
          >
            Dismiss
          </button>
        </p>
      ) : null}

      <div className="code__body">
        <div className="code__tree" role="tree" aria-label="Project files">
          {pendingCreate !== null ? (
            <div className="code__new">
              <input
                ref={nameInput}
                className="code__name"
                value={draftName}
                placeholder={
                  pendingCreate.kind === "file" ? "file name" : "folder name"
                }
                aria-label={
                  pendingCreate.kind === "file"
                    ? "New file name"
                    : "New folder name"
                }
                onChange={(event) => setDraftName(event.target.value)}
                onBlur={submitName}
                onKeyDown={(event) => {
                  if (event.key === "Enter") submitName();
                  if (event.key === "Escape") setPendingCreate(null);
                }}
              />
            </div>
          ) : null}

          {files.loading ? (
            <p className="code__hint">Reading the project…</p>
          ) : files.rows.length === 0 ? (
            <p className="code__hint">This folder is empty.</p>
          ) : (
            <ul className="code__rows">
              {files.rows.map((row) => {
                const open = current?.path === row.path;
                if (renaming === row.path) {
                  return (
                    <li key={row.path} style={{ paddingLeft: 8 + row.depth * 12 }}>
                      <input
                        ref={nameInput}
                        className="code__name"
                        value={draftName}
                        aria-label={`Rename ${row.name}`}
                        onChange={(event) => setDraftName(event.target.value)}
                        onBlur={submitName}
                        onKeyDown={(event) => {
                          if (event.key === "Enter") submitName();
                          if (event.key === "Escape") setRenaming(null);
                        }}
                      />
                    </li>
                  );
                }
                return (
                  <li key={row.path} className="code__row">
                    <button
                      type="button"
                      className="code__entry"
                      role="treeitem"
                      aria-selected={open}
                      aria-expanded={
                        row.kind === "directory" ? row.expanded : undefined
                      }
                      data-open={open}
                      style={{ paddingLeft: 8 + row.depth * 12 }}
                      onClick={() => {
                        if (row.kind === "directory") files.toggleFolder(row.path);
                        else void files.open(row.path);
                      }}
                    >
                      <span className="code__chev">
                        {row.kind === "directory" ? (
                          <ChevronIcon size={12} open={row.expanded} />
                        ) : null}
                      </span>
                      <span className="code__glyph" data-folder={row.kind === "directory"}>
                        {row.kind === "directory" ? (
                          <FolderIcon size={13} />
                        ) : (
                          <FileIcon size={13} />
                        )}
                      </span>
                      <span className="code__label">{row.name}</span>
                    </button>
                    <span className="code__rowactions">
                      <button
                        type="button"
                        className="code__icon"
                        title={`Rename ${row.name}`}
                        aria-label={`Rename ${row.name}`}
                        onClick={() => {
                          setPendingCreate(null);
                          setDraftName(row.name);
                          setRenaming(row.path);
                        }}
                      >
                        <RenameIcon size={13} />
                      </button>
                      <button
                        type="button"
                        className="code__icon"
                        title={`Delete ${row.name}`}
                        aria-label={`Delete ${row.name}`}
                        onClick={() =>
                          void confirmFileDeletion(row.path).then((yes) => {
                            if (yes) void files.remove(row.path);
                          })
                        }
                      >
                        <TrashIcon size={13} />
                      </button>
                    </span>
                  </li>
                );
              })}
            </ul>
          )}

          {files.truncatedFolders.length > 0 ? (
            <p className="code__hint">
              Some folders hold more files than the tree shows.
            </p>
          ) : null}
        </div>

        <div className="code__pane">
          {files.editor.tabs.length > 0 ? (
            <div className="code__tabs" role="tablist" aria-label="Open files">
              {files.editor.tabs.map((tab) => (
                <div
                  key={tab.path}
                  className="code__tab"
                  data-active={tab.path === current?.path}
                >
                  <button
                    type="button"
                    role="tab"
                    aria-selected={tab.path === current?.path}
                    className="code__tabname"
                    title={tab.path}
                    onClick={() => files.focus(tab.path)}
                  >
                    {isDirty(tab) ? (
                      <span className="code__dirty" aria-label="Unsaved">
                        ●
                      </span>
                    ) : null}
                    {fileName(tab.path)}
                  </button>
                  <button
                    type="button"
                    className="code__tabclose"
                    aria-label={`Close ${fileName(tab.path)}`}
                    onClick={() => {
                      // Closing disposes the model and its undo history, so
                      // unsaved edits would be unrecoverable. Ask first, and
                      // show the buffer being asked about.
                      if (!isDirty(tab)) return handleClose(tab.path);
                      files.focus(tab.path);
                      setPendingClose(tab.path);
                    }}
                  >
                    <CloseIcon size={11} />
                  </button>
                </div>
              ))}
              <span className="code__spacer" />
              <button
                type="button"
                className="code__save"
                disabled={current === null || !isDirty(current) || files.saving}
                onClick={() => void files.save()}
              >
                {files.saving ? "Saving…" : "Save"}
                <kbd>⌘S</kbd>
              </button>
            </div>
          ) : null}

          {current === null ? (
            <div className="code__empty">
              <SidebarRightIcon size={32} />
              <strong>No file open</strong>
              <p className="code__emptyhint">
                Pick a file from the tree to read and edit it here.
              </p>
            </div>
          ) : (
            <Suspense
              fallback={<div className="code__empty">Loading the editor…</div>}
            >
              <CodeEditor
                path={current.path}
                text={current.text}
                revealLine={files.revealLine}
                onEdit={files.edit}
                onSave={() => void files.save()}
              />
            </Suspense>
          )}
        </div>
      </div>

      {pendingClose !== null ? (
        <>
          <div className="drawer__scrim" aria-hidden="true" onClick={() => setPendingClose(null)} />
          <div className="dialog" role="dialog" aria-modal="true" aria-labelledby="code-close-title">
            <header className="dialog__head">
              <h2 className="dialog__title" id="code-close-title">
                Save {fileName(pendingClose)} before closing it?
              </h2>
            </header>
            <div className="dialog__body">
              <p className="pane-note">
                This file has edits that are not on disk. Closing the tab
                discards them and the undo history with them — there is no way
                back to them afterwards.
              </p>
            </div>
            <footer className="dialog__foot">
              <button type="button" className="wbar__btn" onClick={() => setPendingClose(null)}>
                Cancel
              </button>
              <button
                type="button"
                className="wbar__btn"
                onClick={() => {
                  handleClose(pendingClose);
                  setPendingClose(null);
                }}
              >
                Discard edits
              </button>
              <button
                type="button"
                className="pane-btn pane-btn--accent"
                disabled={files.saving}
                onClick={() => {
                  // Only close once the text is actually on disk. A save the
                  // mtime guard refuses leaves the tab open and dirty, with
                  // the reason in the panel's error line.
                  void files.save().then((saved) => {
                    if (saved) handleClose(pendingClose);
                    setPendingClose(null);
                  });
                }}
              >
                {files.saving ? "Saving…" : "Save and close"}
              </button>
            </footer>
          </div>
        </>
      ) : null}
    </div>
  );
}
