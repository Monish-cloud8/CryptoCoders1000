/**
 * The project tree and the open buffers, for one project.
 *
 * Folders are loaded a level at a time and cached, so opening a project never
 * walks a whole repository, and reopening a folder you have already looked at
 * is instant. Every path handled here is project-relative: Rust rebuilds it
 * against the recorded root, so nothing in this hook can widen what the editor
 * is allowed to reach.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import {
  createProjectEntry,
  deleteProjectEntry,
  errorMessage,
  listProjectDirectory,
  readProjectFile,
  renameProjectEntry,
  writeProjectFile,
} from "../lib/api";
import {
  ancestorsOf,
  activeTab,
  closeTab,
  editTab,
  emptyEditor,
  flattenTree,
  forgetPath,
  markSaved,
  openFile,
  reloadFile,
  parentPath,
  toggleExpanded,
  type EditorState,
  type EditorTab,
  type TreeRow,
} from "./files.ts";
import type { DirectoryEntry, FileEntryKind } from "../types";

export interface ProjectFilesApi {
  rows: TreeRow[];
  editor: EditorState;
  current: EditorTab | null;
  loading: boolean;
  error: string | null;
  /** True while a save is in flight, so the button cannot be pressed twice. */
  saving: boolean;
  truncatedFolders: string[];
  toggleFolder: (path: string) => void;
  open: (path: string, line?: number | null) => Promise<void>;
  /** The line a terminal link named for the open file, if it named one. */
  revealLine: number | null;
  /** Discards the buffer for what is on disk. Only ever user-initiated. */
  reload: (path: string) => Promise<void>;
  focus: (path: string) => void;
  edit: (path: string, text: string) => void;
  close: (path: string) => void;
  /** True only when the file reached disk, so a caller can close on success. */
  save: () => Promise<boolean>;
  create: (directory: string, name: string, kind: FileEntryKind) => Promise<void>;
  rename: (from: string, name: string) => Promise<void>;
  remove: (path: string) => Promise<void>;
  /** Rereads one folder — used after a change and by the file watcher. */
  refresh: (directory: string) => Promise<void>;
  clearError: () => void;
}

export function useProjectFiles(projectId: string | null): ProjectFilesApi {
  const [listings, setListings] = useState<Map<string, DirectoryEntry[]>>(
    new Map(),
  );
  const [truncated, setTruncated] = useState<Set<string>>(new Set());
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [editor, setEditor] = useState<EditorState>(emptyEditor());
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [revealLine, setRevealLine] = useState<number | null>(null);

  // Switching projects must not show the previous one's tree for a frame, and
  // must not let a listing that is still in flight land in the new project.
  const owner = useRef<string | null>(projectId);
  owner.current = projectId;

  const load = useCallback(
    async (directory: string) => {
      if (projectId === null) return;
      const requestedFor = projectId;
      try {
        const listing = await listProjectDirectory(projectId, directory);
        if (owner.current !== requestedFor) return;
        setListings((current) => {
          const next = new Map(current);
          next.set(listing.path, listing.entries);
          return next;
        });
        setTruncated((current) => {
          const next = new Set(current);
          if (listing.truncated) next.add(listing.path);
          else next.delete(listing.path);
          return next;
        });
      } catch (cause: unknown) {
        if (owner.current !== requestedFor) return;
        setError(errorMessage(cause));
      }
    },
    [projectId],
  );

  // A different project is a different tree and different buffers. Nothing is
  // carried over, including unsaved text, which belongs to the file it came
  // from and would be meaningless written into another project.
  useEffect(() => {
    setListings(new Map());
    setTruncated(new Set());
    setExpanded(new Set());
    setEditor(emptyEditor());
    setError(null);
    if (projectId === null) return;
    setLoading(true);
    void load("").finally(() => setLoading(false));
  }, [projectId, load]);

  const toggleFolder = useCallback(
    (path: string) => {
      setExpanded((current) => {
        const next = toggleExpanded(current, path);
        if (next.has(path) && !listings.has(path)) void load(path);
        return next;
      });
    },
    [listings, load],
  );

  const open = useCallback(
    async (path: string, line: number | null = null) => {
      if (projectId === null) return;
      const requestedFor = projectId;
      setError(null);
      setRevealLine(line);
      try {
        const file = await readProjectFile(projectId, path);
        if (owner.current !== requestedFor) return;
        setEditor((current) => openFile(current, file));
        // Opening a file from somewhere else — a terminal path click — has to
        // reveal it, or the tree shows no sign of what is now on screen.
        setExpanded((current) => {
          const next = new Set(current);
          for (const ancestor of ancestorsOf(path)) {
            next.add(ancestor);
            if (!listings.has(ancestor)) void load(ancestor);
          }
          return next;
        });
      } catch (cause: unknown) {
        if (owner.current === requestedFor) setError(errorMessage(cause));
      }
    },
    [projectId, listings, load],
  );

  const reload = useCallback(
    async (path: string) => {
      if (projectId === null) return;
      const requestedFor = projectId;
      setError(null);
      try {
        const file = await readProjectFile(projectId, path);
        if (owner.current !== requestedFor) return;
        setEditor((current) => reloadFile(current, file));
      } catch (cause: unknown) {
        if (owner.current === requestedFor) setError(errorMessage(cause));
      }
    },
    [projectId],
  );

  const save = useCallback(async () => {
    if (projectId === null) return false;
    const tab = activeTab(editor);
    if (tab === null || tab.text === tab.saved) return false;
    setSaving(true);
    setError(null);
    try {
      const written = await writeProjectFile(
        projectId,
        tab.path,
        tab.text,
        tab.modifiedAt,
        tab.revision,
      );
      setEditor((current) => markSaved(current, written));
      return true;
    } catch (cause: unknown) {
      setError(errorMessage(cause));
      return false;
    } finally {
      setSaving(false);
    }
  }, [projectId, editor]);

  const refresh = useCallback(
    async (directory: string) => {
      await load(directory);
    },
    [load],
  );

  const create = useCallback(
    async (directory: string, name: string, kind: FileEntryKind) => {
      if (projectId === null) return;
      setError(null);
      try {
        const path = await createProjectEntry(
          projectId,
          directory.length === 0 ? name : `${directory}/${name}`,
          kind,
        );
        await load(directory);
        if (kind === "file") await open(path);
      } catch (cause: unknown) {
        setError(errorMessage(cause));
      }
    },
    [projectId, load, open],
  );

  const rename = useCallback(
    async (from: string, name: string) => {
      if (projectId === null) return;
      setError(null);
      const directory = parentPath(from);
      try {
        const to = directory.length === 0 ? name : `${directory}/${name}`;
        await renameProjectEntry(projectId, from, to);
        // The old buffer describes a file that no longer exists under that
        // name. It is closed rather than left pointing at nothing.
        setEditor((current) => forgetPath(current, from));
        await load(directory);
      } catch (cause: unknown) {
        setError(errorMessage(cause));
      }
    },
    [projectId, load],
  );

  const remove = useCallback(
    async (path: string) => {
      if (projectId === null) return;
      setError(null);
      try {
        await deleteProjectEntry(projectId, path);
        setEditor((current) => forgetPath(current, path));
        setListings((current) => {
          const next = new Map(current);
          next.delete(path);
          return next;
        });
        await load(parentPath(path));
      } catch (cause: unknown) {
        setError(errorMessage(cause));
      }
    },
    [projectId, load],
  );

  return {
    rows: flattenTree(listings, expanded),
    editor,
    current: activeTab(editor),
    loading,
    saving,
    error,
    truncatedFolders: [...truncated],
    revealLine,
    toggleFolder,
    open,
    reload,
    focus: useCallback(
      (path: string) =>
        setEditor((current) => ({
          ...current,
          activePath: current.tabs.some((tab) => tab.path === path)
            ? path
            : current.activePath,
        })),
      [],
    ),
    edit: useCallback(
      (path: string, text: string) =>
        setEditor((current) => editTab(current, path, text)),
      [],
    ),
    close: useCallback(
      (path: string) => setEditor((current) => closeTab(current, path)),
      [],
    ),
    save,
    create,
    rename,
    remove,
    refresh,
    clearError: useCallback(() => setError(null), []),
  };
}
