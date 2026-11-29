import { createContext, useContext, useEffect, useRef } from "react";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { findFileLinks } from "../../workspace/terminalLinks";
import { selectedInputDeleteSequence } from "../../workspace/terminalSelection";
import { attachTerminalFocusRecovery } from "../../workspace/terminalFocus";
import { createTerminalOutputScheduler } from "../../workspace/terminalOutputScheduler";
import { subscribeNativeWindowFocus } from "../../workspace/nativeWindowFocus";
import { isTauriDesktop } from "../../workspace/updater";
import { shellEscapePath } from "../../workspace/session";
import type { OutputSubscriber } from "../../workspace/useRuntimeSessions";

/**
 * One design token, as written.
 *
 * xterm paints to a canvas and cannot read a CSS variable, so its font and its
 * four colours have to arrive as strings. Reading them from the stylesheet
 * keeps the token layer the single source of truth: the terminal follows a
 * theme change or a palette edit without anyone remembering it exists.
 */
function token(name: string): string {
  return getComputedStyle(document.documentElement)
    .getPropertyValue(name)
    .trim();
}

/**
 * One design token, as a colour xterm can actually parse.
 *
 * Several tokens are `color-mix()`, which is a colour to CSS and a syntax error
 * to xterm's own parser. Letting the browser compute it against a detached
 * element normalises whatever the token says — hex, `color-mix`, a future
 * `oklch` — down to the `rgb()` form xterm understands. The alternative is
 * hardcoding four hexes here, which is exactly the parallel system this pass
 * exists to delete.
 */
function colorToken(name: string): string {
  const probe = document.createElement("span");
  probe.style.color = `var(${name})`;
  probe.style.display = "none";
  document.body.append(probe);
  const resolved = getComputedStyle(probe).color;
  probe.remove();
  return resolved;
}

/** The palette xterm paints into its canvas; CSS alone cannot recolour it. */
function terminalTheme() {
  return {
    background: colorToken("--terminal-bg"),
    foreground: colorToken("--terminal-text"),
    cursor: colorToken("--accent"),
    selectionBackground: colorToken("--accent-glow"),
  };
}

/** What a click on something in the output should do. */
export interface TerminalLinkHandlers {
  /** A URL an agent printed — a dev server, a docs page, a PR. */
  onOpenUrl: (url: string) => void;
  /** A file path, with the line it named when it named one. */
  onOpenPath: (path: string, line: number | null) => void;
  /**
   * Whether this path is one the editor could actually open. Detection and
   * openability have to agree: an underlined link that does nothing when
   * clicked is worse than plain text.
   */
  canOpenPath: (path: string) => boolean;
}

/**
 * Where this workspace's terminals send what you click.
 *
 * A context rather than a prop because every terminal on screen wants the same
 * answer, and the components between here and the workspace — panes, grids,
 * the swarm's run view — have no opinion about links and should not have to
 * carry them. The default does nothing, so a terminal rendered outside a
 * workspace has inert links rather than a crash.
 */
export const TerminalLinksContext = createContext<TerminalLinkHandlers>({
  onOpenUrl: () => undefined,
  onOpenPath: () => undefined,
  canOpenPath: () => false,
});

/** Repeated pane drags collapse into one resize. */
const RESIZE_DEBOUNCE_MS = 120;

/** Drain large bursts without discarding ANSI state or terminal queries. */
const MAX_QUEUED_OUTPUT_CHARS = 512 * 1024;

/**
 * Detached emulators kept for a workspace you are not looking at.
 *
 * ponytail: a plain cap rather than a lifecycle. A session that ends while its
 * workspace is off screen leaves its emulator behind until this evicts it; if
 * that is ever measurable, release on the exit event instead.
 */
const MAX_DETACHED = 24;

/**
 * xterm's default DOM renderer rebuilds a span per styled run on every redraw,
 * which is what made typing stall while several agents streamed at once. The
 * WebGL renderer draws from a glyph atlas on the GPU instead. WebKit allows a
 * limited number of live WebGL contexts, so only panes on screen hold one, up
 * to this many; the rest keep the DOM renderer.
 */
const MAX_GPU_TERMINALS = 8;
let gpuTerminals = 0;
/** Set once if this WebView cannot create a context, so we stop trying. */
let gpuUnavailable = false;

/** Scrollback lines kept in each emulator. Rust keeps the full bounded replay. */
const SCROLLBACK_LINES = 2_000;

interface LiveTerminal {
  terminal: Terminal;
  fit: FitAddon;
  /** Holds the xterm DOM. Moved between mounts rather than rebuilt. */
  host: HTMLDivElement;
  /** Flushes output collected while the retained host was inactive. */
  resumeOutput: () => void;
  /** Restores keyboard focus only if this terminal owned it before detaching. */
  resumeFocus: () => void;
  /** Explicitly takes focus after the user maximizes this pane. */
  requestFocus: () => void;
  /** Moves rendering to the GPU while this pane is on screen. */
  attachGpu: () => void;
  /** Frees the GPU context when the pane leaves the screen. */
  detachGpu: () => void;
  /** Points a retained emulator at the current pane after React remounts it. */
  updateHandlers: (
    onInput: (sessionId: string, data: string) => void,
    links: () => TerminalLinkHandlers,
  ) => void;
  release: () => void;
}

/**
 * One emulator per session id while its caller asks to retain it.
 *
 * Switching workspaces unmounts the pane but not the session, so the emulator
 * is kept and re-parented when you come back. Output is still subscribed by
 * session id, but a hidden or detached canvas only buffers a bounded recent
 * tail; it does not render work the operator cannot see.
 */
const attached = new Map<string, LiveTerminal>();

function evictDetached() {
  if (attached.size <= MAX_DETACHED) return;
  for (const [sessionId, entry] of attached) {
    if (attached.size <= MAX_DETACHED) return;
    // Never touch an emulator that is on screen.
    if (entry.host.isConnected) continue;
    entry.release();
    attached.delete(sessionId);
  }
}

function create(
  sessionId: string,
  container: HTMLElement,
  subscribeOutput: (
    sessionId: string,
    subscriber: OutputSubscriber,
  ) => () => void,
  onInput: (sessionId: string, data: string) => void,
  links: () => TerminalLinkHandlers,
): LiveTerminal {
  let currentInput = onInput;
  let currentLinks = links;
  const host = document.createElement("div");
  host.className = "terminal__host";
  // xterm measures the DOM as it opens, so it is attached before that happens.
  container.appendChild(host);

  const terminal = new Terminal({
    convertEol: false,
    cursorBlink: false,
    scrollback: SCROLLBACK_LINES,
    fontFamily: token("--mono"),
    fontSize: 13,
    lineHeight: 1.5,
    // OpenCode's TUI (OpenTUI) sends Alt bindings and CSI window-size
    // queries. Option must be Meta on macOS, and size reports must be
    // answered or the TUI starts at 80×24 and never fits the pane.
    macOptionIsMeta: true,
    windowOptions: {
      getWinSizeChars: true,
      getCellSizePixels: true,
      getWinSizePixels: true,
    },
    // Ligatures stay off — no ligature addon is loaded, which is the default
    // we want: in a terminal, `=>` should read as the two characters typed.
    // The terminal is the content, so it sits on the app's deepest surface and
    // the chrome around it is the lighter thing. Cursor and selection are the
    // one accent, same as everywhere else.
    //
    // xterm cannot read CSS variables, so the tokens are resolved once here
    // rather than duplicated as hex. This is the only place in the app that
    // reaches into the computed stylesheet, and it is why it does.
    theme: terminalTheme(),
  });
  // Same reason as Monaco: a canvas cannot follow a theme by cascade, so the
  // four colours are re-read when the app theme changes.
  const retheme = () => {
    terminal.options.theme = terminalTheme();
  };
  window.addEventListener("proofstack:themechange", retheme);

  const fit = new FitAddon();
  terminal.loadAddon(fit);

  // A URL an agent prints opens in FlagForge AI's own browser rather than
  // handing the window to Safari: the page an agent just started is a thing to
  // look at *beside* the pane that started it.
  terminal.loadAddon(
    new WebLinksAddon((_event, uri) => currentLinks().onOpenUrl(uri)),
  );

  // File paths are FlagForge AI's own matcher rather than the addon's, because
  // what counts as a path here is a decision — see `terminalLinks` — and it is
  // one worth testing separately from a terminal.
  const paths = terminal.registerLinkProvider({
    provideLinks(row, callback) {
      const buffer = terminal.buffer.active;
      const text = buffer.getLine(row - 1)?.translateToString(true) ?? "";
      const found = findFileLinks(text).filter((link) =>
        currentLinks().canOpenPath(link.path),
      );
      if (found.length === 0) {
        callback(undefined);
        return;
      }
      callback(
        found.map((link) => ({
          // xterm columns are 1-based and the range end is inclusive.
          range: {
            start: { x: link.start + 1, y: row },
            end: { x: link.end, y: row },
          },
          text: link.path,
          activate: () => currentLinks().onOpenPath(link.path, link.line),
        })),
      );
    },
  });

  terminal.open(host);

  let gpu: WebglAddon | null = null;
  const detachGpu = () => {
    if (gpu === null) return;
    const addon = gpu;
    gpu = null;
    gpuTerminals--;
    try {
      addon.dispose();
    } catch {
      // A context already lost has nothing left to free.
    }
  };
  const attachGpu = () => {
    if (gpu !== null || gpuUnavailable || gpuTerminals >= MAX_GPU_TERMINALS) return;
    if (!host.isConnected) return;
    try {
      const addon = new WebglAddon();
      // The OS can reclaim a context at any time (sleep, GPU switch). Fall
      // back to the DOM renderer rather than leaving a blank canvas.
      addon.onContextLoss(detachGpu);
      terminal.loadAddon(addon);
      gpu = addon;
      gpuTerminals++;
    } catch {
      gpuUnavailable = true;
    }
  };
  attachGpu();

  const focusRecovery = attachTerminalFocusRecovery(host, terminal);

  /**
   * Native Terminal inserts a dropped item's shell-escaped absolute path. That
   * is also the input contract Claude Code and other image-aware TUIs use to
   * turn a screenshot into an image attachment. Tauri consumes OS file drops at
   * the webview boundary, so xterm's DOM never receives these as `drop` events;
   * listen to Tauri and route the drop to the terminal beneath the cursor.
   */
  let released = false;
  let stopNativeDrop: (() => void) | undefined;
  let lastDrop: { key: string; at: number } | null = null;
  const sendDroppedPaths = (paths: ReadonlyArray<string>) => {
    const usable = paths.filter((path) => path.length > 0);
    if (usable.length === 0) return;
    const key = usable.join("\u0000");
    const now = Date.now();
    // WebKit can report the same OS drop through both its native and DOM
    // bridges. Do not insert an image path twice when that happens.
    if (lastDrop?.key === key && now - lastDrop.at < 250) return;
    lastDrop = { key, at: now };
    terminal.focus();
    currentInput(sessionId, usable.map(shellEscapePath).join(" "));
  };

  const containsDropPoint = (position: { x: number; y: number }) => {
    // Tauri exposes a PhysicalPosition, but WKWebView reports AppKit points
    // here on macOS. Those already match CSS pixels, including on Retina;
    // other desktop webviews report physical pixels and need scaling.
    const macOS =
      navigator.platform.startsWith("Mac") ||
      navigator.userAgent.includes("Macintosh");
    const scale = macOS ? 1 : window.devicePixelRatio || 1;
    const x = position.x / scale;
    const y = position.y / scale;
    const rect = host.getBoundingClientRect();
    return (
      x >= rect.left &&
      x <= rect.right &&
      y >= rect.top &&
      y <= rect.bottom
    );
  };

  // Tauri's native path list is the reliable path on macOS, including the
  // temporary file represented by the Screenshot toolbar thumbnail.
  if (isTauriDesktop()) {
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type !== "drop") return;
        if (!containsDropPoint(event.payload.position)) return;
        sendDroppedPaths(event.payload.paths);
      })
      .then((unlisten) => {
        if (released) {
          unlisten();
        } else {
          stopNativeDrop = unlisten;
        }
      })
      .catch(() => {
        // Vite's browser preview has no Tauri IPC. DOM drops below still work
        // there when the browser exposes a local file path.
      });
  }

  // Keep the fallback for browser previews and WebKit versions that surface a
  // File object before the native Tauri bridge. Tauri's native event remains
  // the primary path because standard browsers intentionally hide file paths.
  const onDragOver = (event: DragEvent) => {
    if (!event.dataTransfer?.types.includes("Files")) return;
    event.preventDefault();
    event.stopPropagation();
    event.dataTransfer.dropEffect = "copy";
  };
  const onDrop = (event: DragEvent) => {
    if (!event.dataTransfer?.types.includes("Files")) return;
    event.preventDefault();
    event.stopPropagation();
    const paths = Array.from(event.dataTransfer.files)
      .map((file) => (file as File & { path?: string }).path)
      .filter((path): path is string => path !== undefined && path.length > 0);
    sendDroppedPaths(paths);
  };
  host.addEventListener("dragover", onDragOver);
  host.addEventListener("drop", onDrop);

  // xterm's mouse highlight is a screen selection, not an editable selection.
  // The PTY therefore knows nothing about it and an ordinary Backspace would
  // delete just one character. When the selection is on the exact row that
  // owns the live cursor, translate Backspace/Delete into normal text-field
  // behavior: move to the end of the selected span, erase the whole span, and
  // leave the cursor at its start. Historical output remains copy-only because
  // selections on any other row are deliberately ignored here.
  terminal.attachCustomKeyEventHandler((event) => {
    if (
      event.type !== "keydown" ||
      (event.key !== "Backspace" && event.key !== "Delete") ||
      event.ctrlKey ||
      event.altKey ||
      event.metaKey ||
      event.isComposing ||
      !terminal.hasSelection()
    ) {
      return true;
    }

    const selection = terminal.getSelectionPosition();
    if (selection === undefined) return true;

    const buffer = terminal.buffer.active;
    const cursorRow = buffer.baseY + buffer.cursorY;

    // xterm 6 currently returns zero-based positions at runtime even though
    // its public type comment says one-based. Accept both shapes so this stays
    // correct if that API contract is fixed upstream later.
    const zeroBased =
      selection.start.y === cursorRow && selection.end.y === cursorRow;
    const oneBased =
      selection.start.y === cursorRow + 1 && selection.end.y === cursorRow + 1;
    if (!zeroBased && !oneBased) return true;

    const offset = oneBased ? 1 : 0;
    const startColumn = selection.start.x - offset;
    const endColumn = selection.end.x - offset;
    const sequence = selectedInputDeleteSequence(
      startColumn,
      endColumn,
      buffer.cursorX,
    );
    if (sequence === null) return true;

    event.preventDefault();
    event.stopPropagation();
    terminal.clearSelection();
    currentInput(sessionId, sequence);
    return false;
  });

  // Keystrokes and pasted text both arrive here and go straight to this
  // session's PTY — the id is captured with the instance, so typing in one
  // pane cannot reach another.
  const typed = terminal.onData((data) => currentInput(sessionId, data));

  // Parse bytes even when the pane is detached or the app is backgrounded:
  // interactive CLIs can wait for xterm's terminal-query replies. xterm's
  // renderer already pauses hidden panes independently of its parser.
  // Coalesce small PTY reads without routing terminal bytes through React.
  let queued: string[] = [];
  let queuedChars = 0;
  let windowFocused = document.hasFocus();
  let paneVisible = true;
  const flushOutput = () => {
    if (queued.length === 0) return;
    const data = queued.join("");
    queued = [];
    queuedChars = 0;
    terminal.write(data);
  };
  const outputScheduler = createTerminalOutputScheduler(
    window,
    () => queued.length > 0,
    flushOutput,
    () => windowFocused && !document.hidden && host.isConnected && paneVisible,
  );
  const visibilityObserver = new IntersectionObserver((entries) => {
    paneVisible = entries.some((entry) => entry.isIntersecting);
    if (paneVisible) attachGpu();
    else detachGpu();
    outputScheduler.resume();
  });
  visibilityObserver.observe(host);
  const queueOutput = (data: string) => {
    if (data.length === 0) return;
    queued.push(data);
    queuedChars += data.length;
    // Flush rather than cut ANSI commands when a redraw burst fills the batch.
    if (queuedChars >= MAX_QUEUED_OUTPUT_CHARS) flushOutput();
  };
  const onVisibilityChange = () => {
    if (!document.hidden) outputScheduler.resume();
  };
  const onWindowFocus = () => {
    windowFocused = true;
    outputScheduler.resume();
  };
  const onWindowBlur = () => {
    windowFocused = false;
    outputScheduler.resume();
  };
  const stopNativeFocus = subscribeNativeWindowFocus((focused) => {
    if (released) return;
    if (focused) {
      onWindowFocus();
      focusRecovery.foreground();
    } else {
      onWindowBlur();
      focusRecovery.background();
    }
  });
  document.addEventListener("visibilitychange", onVisibilityChange);
  window.addEventListener("focus", onWindowFocus);
  window.addEventListener("blur", onWindowBlur);
  const unsubscribe = subscribeOutput(sessionId, (data) => {
    queueOutput(data);
    outputScheduler.schedule();
  });

  return {
    terminal,
    fit,
    host,
    resumeOutput: outputScheduler.resume,
    attachGpu,
    detachGpu,
    resumeFocus: focusRecovery.resume,
    requestFocus: focusRecovery.request,
    updateHandlers: (nextInput, nextLinks) => {
      currentInput = nextInput;
      currentLinks = nextLinks;
    },
    release: () => {
      released = true;
      stopNativeFocus();
      focusRecovery.dispose();
      stopNativeDrop?.();
      host.removeEventListener("dragover", onDragOver);
      host.removeEventListener("drop", onDrop);
      outputScheduler.dispose();
      visibilityObserver.disconnect();
      flushOutput();
      detachGpu();
      document.removeEventListener("visibilitychange", onVisibilityChange);
      window.removeEventListener("focus", onWindowFocus);
      window.removeEventListener("blur", onWindowBlur);
      unsubscribe();
      window.removeEventListener("proofstack:themechange", retheme);
      typed.dispose();
      paths.dispose();
      terminal.dispose();
      host.remove();
    },
  };
}

type EmbeddedTerminalProps = {
  sessionId: string;
  /**
   * Delivers PTY bytes for this session id only. Several of these are mounted
   * at once, each subscribed to its own session, so nothing is routed through
   * a shared "active terminal".
   */
  subscribeOutput: (
    sessionId: string,
    subscriber: OutputSubscriber,
  ) => () => void;
  onInput: (sessionId: string, data: string) => void;
  onResize: (sessionId: string, columns: number, rows: number) => void;
  /**
   * When true, unmounting only detaches the emulator. Live panes use this so
   * leaving the workspace cannot lose their screen; ProofSwarm also retains
   * finished panes so their bounded scrollback remains inspectable. Detached
   * emulators are capped at a generous memory guard above.
   */
  retain: boolean;
  /** Accessible name, so the terminal is not an unlabelled black box. */
  label: string;
  /**
   * Monotonic request token. Incrementing it focuses xterm's own textarea,
   * including repeated requests for the pane that is already selected.
   */
  focusRequest?: number;
};

/**
 * A real terminal emulator. Output goes straight into xterm rather than through
 * React state, so an alternate-screen interface renders at full speed and no
 * byte is ever kept in a component.
 *
 * Collapsing the pane, switching tabs or switching workspaces only hides it —
 * the session, its scrollback and its subscription all survive.
 */
export function EmbeddedTerminal({
  sessionId,
  subscribeOutput,
  onInput,
  onResize,
  retain,
  label,
  focusRequest = 0,
}: EmbeddedTerminalProps) {
  const mount = useRef<HTMLDivElement>(null);
  const links = useContext(TerminalLinksContext);
  // Kept in refs so a re-render never recreates or releases the terminal.
  // The link handlers are read through one on every click, so an emulator
  // created once still calls whatever the workspace's handlers are now.
  const input = useRef(onInput);
  const resize = useRef(onResize);
  const keep = useRef(retain);
  const handlers = useRef(links);
  input.current = onInput;
  resize.current = onResize;
  keep.current = retain;
  handlers.current = links;

  useEffect(() => {
    const container = mount.current;
    if (container === null) return;

    let entry = attached.get(sessionId);
    if (entry === undefined) {
      entry = create(
        sessionId,
        container,
        subscribeOutput,
        (id, data) => input.current(id, data),
        () => handlers.current,
      );
      attached.set(sessionId, entry);
      evictDetached();
      // Deliberately not focused. Focus belongs to whoever asked for it — the
      // `focusRequest` path below — and claiming it on creation meant every
      // pane that came up during a five-agent launch, and every restart, yanked
      // the caret out of whatever the operator was typing into the PTY.
    } else {
      // The same emulator keeps its output, but input and links must target
      // this mount rather than callbacks captured by the old React pane.
      entry.updateHandlers(
        (id, data) => input.current(id, data),
        () => handlers.current,
      );
      container.appendChild(entry.host);
      entry.attachGpu();
      entry.resumeOutput();
      entry.resumeFocus();
    }
    const live = entry;

    // Retained emulators can outlive a theme or stylesheet refresh. Reapply
    // the canvas palette whenever the surface renders or re-attaches so an
    // existing session never keeps the old light/dark canvas behind new chrome.
    live.terminal.options.theme = terminalTheme();

    const measureAndFit = () => {
      // A collapsed or hidden pane has no size; fitting it sends nonsense.
      if (container.clientWidth === 0 || container.clientHeight === 0) return;
      try {
        live.fit.fit();
      } catch {
        return;
      }
      if (live.terminal.cols > 0 && live.terminal.rows > 0) {
        resize.current(sessionId, live.terminal.cols, live.terminal.rows);
      }
    };

    // Layout is measured on the next frame: a pane that just expanded or
    // maximized still reports its old box during the event that changed it.
    // An occluded window never runs a frame callback, so fit directly there —
    // layout is still computed, and the terminal must not be stuck at 80x24
    // until the window happens to come back.
    let frame = 0;
    const applyFit = () => {
      cancelAnimationFrame(frame);
      if (document.hidden) {
        measureAndFit();
        return;
      }
      frame = requestAnimationFrame(measureAndFit);
    };

    let timer: ReturnType<typeof setTimeout> | undefined;
    const observer = new ResizeObserver(() => {
      clearTimeout(timer);
      timer = setTimeout(applyFit, RESIZE_DEBOUNCE_MS);
    });
    observer.observe(container);
    document.addEventListener("visibilitychange", applyFit);
    applyFit();

    return () => {
      clearTimeout(timer);
      cancelAnimationFrame(frame);
      document.removeEventListener("visibilitychange", applyFit);
      observer.disconnect();
      // Detach first. The caller decides whether this session's emulator must
      // survive the unmount; the detached-emulator cap bounds that choice.
      live.host.remove();
      live.detachGpu();
      if (!keep.current) {
        live.release();
        attached.delete(sessionId);
      }
    };
  }, [sessionId, subscribeOutput]);

  useEffect(() => {
    if (focusRequest <= 0) return;
    const container = mount.current;
    const entry = attached.get(sessionId);
    // A retained emulator can exist while detached in another workspace. Only
    // the mounted owner may take keyboard focus.
    if (container === null || entry === undefined || !container.contains(entry.host)) return;
    entry.requestFocus();
    // Maximizing after a dock close changes the pane box after React commits.
    // Refitting and renewing focus in the next frame avoids a stale PTY size
    // and a WebKit textarea that looks focused but no longer accepts keys.
    let settledFrame = 0;
    const layoutFrame = requestAnimationFrame(() => {
      settledFrame = requestAnimationFrame(() => {
        if (!container.contains(entry.host)) return;
        if (container.clientWidth > 0 && container.clientHeight > 0) {
          try {
            entry.fit.fit();
            if (entry.terminal.cols > 0 && entry.terminal.rows > 0) {
              resize.current(sessionId, entry.terminal.cols, entry.terminal.rows);
            }
          } catch {
            // Focus is still useful if fitting is briefly unavailable.
          }
        }
        entry.requestFocus();
      });
    });
    return () => {
      cancelAnimationFrame(layoutFrame);
      cancelAnimationFrame(settledFrame);
    };
  }, [focusRequest, sessionId]);

  return (
    <div
      ref={mount}
      className="terminal"
      role="application"
      aria-label={label}
      tabIndex={-1}
    />
  );
}
