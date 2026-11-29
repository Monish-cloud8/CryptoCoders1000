import { useCallback, useEffect, useRef, useState } from "react";
import {
  ArrowLeftIcon,
  GlobeIcon,
  CursorIcon,
  RefreshIcon,
} from "../Icons";
import { DesignComposer } from "./DesignComposer";
import {
  activeBrowserTab,
  normalizeAddress,
  setTabUrl,
} from "../../workspace/browser";
import {
  browserHistory,
  closeBrowserView,
  errorMessage,
  hideBrowserView,
  moveBrowserView,
  openBrowserView,
  setDesignPicker,
  takeDesignSelection,
} from "../../lib/api";
import { usePageVisibility } from "../../workspace/usePageVisibility";
import {
  browserOperation,
  discardPendingBrowserView,
  whenBrowserViewCurrent,
  type DockBrowser,
} from "../../workspace/useDockBrowser";
import type { DesignSelection } from "../../types";

/** How often the page is asked whether something was picked. */
const PICK_POLL_MS = 250;

export type BrowserPanelProps = {
  browser: DockBrowser;
  /** True only while the browser tab is the one showing in the dock. */
  visible: boolean;
  /** Where a design request can be sent. Empty disables dispatch, not picking. */
  targets: ReadonlyArray<{ id: string; label: string }>;
  onDispatch: (targetId: string, prompt: string) => void;
  onAttach: () => Promise<string | null>;
};

/**
 * The built-in browser.
 *
 * The page itself is a child webview owned by Rust, not an iframe: an iframe of
 * a dev server is cross-origin, which would make the element picker impossible.
 * The consequence is that the page floats *above* this component rather than
 * inside it, so everything here is about keeping a real rectangle and the
 * webview's position agreeing with each other.
 */
export function BrowserPanel({
  visible,
  browser,
  targets,
  onDispatch,
  onAttach,
}: BrowserPanelProps) {
  const pageVisible = usePageVisibility();
  const { state, setState } = browser;
  const [address, setAddress] = useState("");
  const [picking, setPicking] = useState(false);
  const [selection, setSelection] = useState<DesignSelection | null>(null);
  const [error, setError] = useState<string | null>(null);
  const stage = useRef<HTMLDivElement>(null);
  const addressInput = useRef<HTMLInputElement>(null);
  const navigations = useRef(new Map<string, number>());

  const active = activeBrowserTab(state);

  /** The rectangle the page must occupy, in the window's own coordinates. */
  const bounds = useCallback(() => {
    const box = stage.current?.getBoundingClientRect();
    if (box === undefined || box.width === 0 || box.height === 0) return null;
    return { x: box.x, y: box.y, width: box.width, height: box.height };
  }, []);

  const openAddress = useCallback((raw: string) => {
    const url = normalizeAddress(raw);
    if (url === null) { setError("Enter a valid http or https address."); return; }
    setError(null);
    if (active) setState(current => setTabUrl(current, active.id, url));
  }, [active, setState]);

  useEffect(() => {
    setAddress(active?.url ?? "");
  }, [active?.id, active?.url]);

  useEffect(() => {
    if (visible && !active?.url) addressInput.current?.focus();
  }, [visible, active?.id, active?.url]);

  useEffect(() => {
    void browserOperation(() => setDesignPicker(false)).catch(() => undefined);
    setPicking(false);
    setSelection(null);
    setError(null);
  }, [active?.id, active?.navigation]);

  // Keep each native page alive and only navigate for an address submission.
  useEffect(() => {
    let cancelled = false;
    if (!visible || !pageVisible || selection !== null || !active?.url) {
      discardPendingBrowserView();
      void browserOperation(hideBrowserView).catch(() => undefined);
      return;
    }
    const rect = bounds();
    if (!rect) return;
    const revision = active.navigation ?? 0;
    const navigate = navigations.current.get(active.id) !== revision;
    void whenBrowserViewCurrent(() => openBrowserView(active.url, rect, active.id, navigate))
      .then(() => { navigations.current.set(active.id, revision); })
      .catch(cause => { if (!cancelled) setError(errorMessage(cause)); });
    return () => { cancelled = true; };
  }, [visible, pageVisible, active?.id, active?.navigation, selection, bounds]);

  // The page is not part of the DOM, so it has to be told where the panel went
  // on every layout change — dock resize, window resize, sidebar toggle.
  useEffect(() => {
    if (!visible || !pageVisible || selection !== null || !active?.url) return;
    const sync = () => {
      const rect = bounds();
      if (rect !== null) void whenBrowserViewCurrent(() => moveBrowserView(rect)).catch(() => undefined);
    };
    sync();
    const observer = new ResizeObserver(sync);
    if (stage.current !== null) observer.observe(stage.current);
    window.addEventListener("resize", sync);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", sync);
    };
  }, [visible, pageVisible, active?.id, active?.url, selection, bounds]);

  useEffect(() => () => {
    discardPendingBrowserView();
    void browserOperation(() => closeBrowserView()).catch(() => undefined);
  }, []);

  // The picker's answers. Polled because the page cannot call back into the
  // app — deliberately, so a site you browse has no way to reach FlagForge AI.
  useEffect(() => {
    if (!picking || !visible || !pageVisible) return;
    let cancelled = false;
    const timer = setInterval(() => {
      void takeDesignSelection()
        .then((found) => {
          if (cancelled || found === null) return;
          setSelection(found);
          // One pick, one composer. Picking stays on so the next click after
          // dismissing the composer selects again without a second trip to
          // the toolbar.
        })
        .catch(() => undefined);
    }, PICK_POLL_MS);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [picking, visible, pageVisible]);

  const togglePicking = useCallback(() => {
    const next = !picking;
    setPicking(next);
    void browserOperation(() => setDesignPicker(next)).catch((cause: unknown) =>
      setError(errorMessage(cause)),
    );
  }, [picking]);

  return (
    <div className="brow">
      <div className="brow__bar">
        <button
          type="button"
          className="brow__icon"
          title="Back"
          aria-label="Back"
          disabled={!active?.url}
          onClick={() => void browserOperation(() => browserHistory("back")).catch(() => undefined)}
        >
          <ArrowLeftIcon size={14} />
        </button>
        <button
          type="button"
          className="brow__icon brow__icon--flip"
          title="Forward"
          aria-label="Forward"
          disabled={!active?.url}
          onClick={() => void browserOperation(() => browserHistory("forward")).catch(() => undefined)}
        >
          <ArrowLeftIcon size={14} />
        </button>
        <button
          type="button"
          className="brow__icon"
          title="Reload"
          aria-label="Reload"
          disabled={!active?.url}
          onClick={() => void browserOperation(() => browserHistory("reload")).catch(() => undefined)}
        >
          <RefreshIcon size={14} />
        </button>

        <form
          className="brow__form"
          onSubmit={(event) => {
            event.preventDefault();
            openAddress(address);
          }}
        >
          <input
            ref={addressInput}
            className="brow__address"
            value={address}
            placeholder="Enter a URL or localhost address"
            aria-label="Address"
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            onFocus={event => event.currentTarget.select()}
            onChange={(event) => setAddress(event.target.value)}
          />
        </form>

        <button
          type="button"
          className="brow__pick"
          data-on={picking}
          aria-pressed={picking}
          disabled={!active?.url}
          title="Select an element and send it to an agent"
          onClick={togglePicking}
        >
          <CursorIcon size={13} />
          Select
        </button>
      </div>

      {error !== null ? (
        <p className="brow__error" role="alert">
          {error}
        </p>
      ) : null}

      {/* The page is drawn over this box by the OS, not inside it. It stays in
          the layout so the rectangle it is told to occupy is a real one. */}
      <div className="brow__stage" ref={stage}>
        {!active?.url ? (
          <div className="brow__empty">
            <GlobeIcon size={32} />
            <strong>New tab</strong>
            <p>Enter a web address above to start browsing.</p>
          </div>
        ) : null}
      </div>

      {selection !== null ? (
        <DesignComposer
          selection={selection}
          targets={targets}
          onAttach={onAttach}
          onCancel={() => setSelection(null)}
          onSend={(targetId, prompt) => {
            onDispatch(targetId, prompt);
            setSelection(null);
          }}
        />
      ) : null}
    </div>
  );
}
