import { useEffect, useRef } from "react";
import { readTheme } from "../../workspace/theme";
import * as monaco from "monaco-editor/esm/vs/editor/editor.api";
// The standalone editor's own features — find, folding, bracket matching, the
// context menu. Imported for effect; without it `create` produces a textarea
// with syntax colour and nothing else.
import "monaco-editor/esm/vs/editor/editor.all.js";
// Monarch highlighting for every language `editorLanguage` can return. Each one
// is a lazy import, so opening a Rust file never loads the Python grammar.
import "monaco-editor/esm/vs/basic-languages/monaco.contribution.js";
import EditorWorker from "monaco-editor/esm/vs/editor/editor.worker.js?worker";
import { editorLanguage } from "../../workspace/files";

// Deliberately only the base worker. The TypeScript, JSON, CSS and HTML
// *language services* are several megabytes and would duplicate what the
// agents in the panes next door already do better; this editor is here to read
// and edit files beside them, so it ships highlighting and editing, not a
// second opinion about your types.
self.MonacoEnvironment = {
  getWorker: () => new EditorWorker(),
};

/**
 * A design token's value, read from the stylesheet rather than copied.
 *
 * Monaco cannot read CSS custom properties, so a literal is unavoidable — but
 * hand-copying twenty of them meant they matched today and nothing kept them
 * matching. This reads the one source of truth once, when the editor chunk
 * first loads.
 */
function token(name: string): string {
  return getComputedStyle(document.documentElement)
    .getPropertyValue(name)
    .trim();
}

/** Monaco's `rules` want a bare hex, its `colors` want a leading `#`. */
function bare(name: string): string {
  return token(name).replace(/^#/, "");
}

/**
 * Re-read the tokens and hand Monaco a theme built from them.
 *
 * Called once on load and again whenever the app theme changes: the values
 * below are read out of the live stylesheet, so this is the only thing that
 * has to run for the editor to follow a light/dark switch. Defining the theme
 * once at module load is what left the editor dark inside a light app.
 */
export function defineEditorTheme(): void {
  monaco.editor.defineTheme("proofstack", {
  base: readTheme() === "light" ? "vs" : "vs-dark",
  inherit: true,
  // The editor sits on the app's deepest surface, exactly like the terminal,
  // and takes the one accent for its cursor and selection — nothing in it gets
  // a second colour.
  rules: [
    { token: "comment", foreground: bare("--text-tertiary"), fontStyle: "italic" },
    { token: "keyword", foreground: bare("--text-secondary") },
    { token: "string", foreground: bare("--ok-text") },
    { token: "number", foreground: bare("--warn-text") },
    { token: "type", foreground: bare("--text-primary") },
  ],
  colors: {
    "editor.background": token("--bg-app"),
    "editor.foreground": token("--text-primary"),
    "editorCursor.foreground": token("--accent"),
    // Monaco takes alpha as a hex suffix, which CSS tokens cannot carry.
    "editor.selectionBackground": `${token("--accent")}3d`,
    "editor.lineHighlightBackground": token("--bg-surface"),
    "editorLineNumber.foreground": token("--border-strong"),
    "editorLineNumber.activeForeground": token("--text-secondary"),
    "editorIndentGuide.background1": token("--bg-raised"),
    "editorGutter.background": token("--bg-app"),
    "editorWidget.background": token("--bg-surface"),
    "editorWidget.border": token("--border-subtle"),
    "input.background": token("--bg-raised"),
    "input.foreground": token("--text-primary"),
    "scrollbarSlider.background": `${token("--border-subtle")}80`,
    "scrollbarSlider.hoverBackground": token("--border-strong"),
    "scrollbarSlider.activeBackground": token("--border-strong"),
  },
  });
}

defineEditorTheme();

// `applyTheme` fires this after swapping <html data-theme>, which is the point
// at which the tokens above resolve to their new values.
window.addEventListener("proofstack:themechange", () => {
  defineEditorTheme();
  monaco.editor.setTheme("proofstack");
});

/**
 * One model per open file, kept for as long as the tab is.
 *
 * Monaco holds undo history on the model, so reusing it is what makes
 * switching tabs — or switching to the terminals and back — keep the undo
 * stack and not just the text.
 */
function modelFor(path: string, text: string): monaco.editor.ITextModel {
  // `inmemory:` rather than `file:`: this is a project-relative path, and a
  // model URI that looked absolute would be a lie about where the file is.
  const uri = monaco.Uri.parse(`inmemory://project/${path}`);
  const existing = monaco.editor.getModel(uri);
  if (existing !== null) return existing;
  return monaco.editor.createModel(text, editorLanguage(path), uri);
}

/** Drops the model for a file that is no longer open, with its undo history. */
export function releaseModel(path: string): void {
  monaco.editor.getModel(monaco.Uri.parse(`inmemory://project/${path}`))?.dispose();
}

type CodeEditorProps = {
  /** Null shows nothing: the panel draws its own empty state instead. */
  path: string | null;
  text: string;
  /** A line a terminal link named, revealed once when it changes. */
  revealLine?: number | null;
  onEdit: (path: string, text: string) => void;
  onSave: () => void;
};

/**
 * The editing surface.
 *
 * Text never round-trips through React on every keystroke: Monaco owns the
 * buffer, and the parent is told what changed so it can decide whether the tab
 * is dirty. Writing `text` back into the model is only done when it genuinely
 * differs — otherwise every keystroke would reset the cursor to the top.
 */
export function CodeEditor({ path, text, revealLine, onEdit, onSave }: CodeEditorProps) {
  const mount = useRef<HTMLDivElement>(null);
  const editor = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);
  const viewStates = useRef(new Map<string, monaco.editor.ICodeEditorViewState>());
  // Held in refs so a re-render never tears the editor down and rebuilds it.
  const edit = useRef(onEdit);
  const save = useRef(onSave);
  edit.current = onEdit;
  save.current = onSave;

  useEffect(() => {
    const container = mount.current;
    if (container === null) return;

    const instance = monaco.editor.create(container, {
      theme: "proofstack",
      automaticLayout: true,
      fontFamily: token("--mono"),
      fontSize: 13,
      lineHeight: 1.5,
      minimap: { enabled: false },
      scrollBeyondLastLine: false,
      renderLineHighlight: "line",
      smoothScrolling: true,
      padding: { top: 12, bottom: 12 },
      tabSize: 2,
      // The pane is narrow when the dock is. Wrapping beats a horizontal
      // scrollbar for reading code beside a terminal.
      wordWrap: "on",
      scrollbar: { verticalScrollbarSize: 10, horizontalScrollbarSize: 10 },
    });
    editor.current = instance;

    // ⌘S saves the file, not the browser's idea of the page.
    instance.addCommand(
      monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS,
      () => save.current(),
    );

    return () => {
      instance.dispose();
      editor.current = null;
    };
  }, []);

  // Swapping the shown file. The outgoing file's scroll position and selection
  // are kept, so coming back to it lands where you left rather than at line 1.
  useEffect(() => {
    const instance = editor.current;
    if (instance === null) return;

    const previous = instance.getModel();
    if (previous !== null) {
      const state = instance.saveViewState();
      const key = previous.uri.path.replace(/^\/project\//, "");
      if (state !== null) viewStates.current.set(key, state);
    }

    if (path === null) {
      instance.setModel(null);
      return;
    }

    const model = modelFor(path, text);
    instance.setModel(model);
    const restored = viewStates.current.get(path);
    if (restored !== undefined) instance.restoreViewState(restored);
  }, [path]);

  // Text arriving from outside the editor — a file reopened after an agent
  // rewrote it. Compared first, because assigning an identical value would
  // still reset the cursor and clear the undo stack.
  useEffect(() => {
    const instance = editor.current;
    if (instance === null || path === null) return;
    const model = instance.getModel();
    if (model === null || model.getValue() === text) return;
    model.setValue(text);
  }, [path, text]);

  // An error printed in a terminal names a line; opening the file at line 1
  // and leaving the user to scroll is most of the value of the link gone.
  useEffect(() => {
    const instance = editor.current;
    if (instance === null || path === null) return;
    if (revealLine === undefined || revealLine === null) return;
    const line = Math.min(
      Math.max(revealLine, 1),
      instance.getModel()?.getLineCount() ?? revealLine,
    );
    instance.revealLineInCenter(line);
    instance.setPosition({ lineNumber: line, column: 1 });
  }, [path, revealLine, text]);

  // Registered against the live model rather than the editor, so it stops
  // firing the moment a tab is switched instead of reporting the new file's
  // content as an edit to the old one.
  useEffect(() => {
    const instance = editor.current;
    if (instance === null || path === null) return;
    const model = instance.getModel();
    if (model === null) return;
    const subscription = model.onDidChangeContent(() => {
      edit.current(path, model.getValue());
    });
    return () => subscription.dispose();
  }, [path]);

  return <div ref={mount} className="code__editor" />;
}
