import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useLayoutEffect,
  useId,
  type CSSProperties,
  type PointerEvent,
  type ReactNode,
} from "react";
import {
  CanvasIcon,
  CloseIcon,
  FolderIcon,
  PlusIcon,
  GlobeIcon,
  MaximizeIcon,
  MonitorIcon,
} from "../Icons";
import { BrowserPanel, type BrowserPanelProps } from "./BrowserPanel";
import { useDockBrowser } from "../../workspace/useDockBrowser";
import { tabLabel } from "../../workspace/browser";
import { type DockTab } from "../../workspace/layout";

const TAB_LABELS: Record<DockTab, string> = {
  code: "Files",
  browser: "Browser",
  canvas: "Canvas",
  simulator: "Simulator",
  dashboard: "Dashboard",
};

function DashboardIcon({ size = 13 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      aria-hidden="true"
    >
      <rect x="2" y="2" width="5" height="5" rx="1" stroke="currentColor" strokeWidth="1.3" />
      <rect x="9" y="2" width="5" height="5" rx="1" stroke="currentColor" strokeWidth="1.3" />
      <rect x="2" y="9" width="5" height="5" rx="1" stroke="currentColor" strokeWidth="1.3" />
      <rect x="9" y="9" width="5" height="5" rx="1" stroke="currentColor" strokeWidth="1.3" />
    </svg>
  );
}

const TAB_ICONS: Record<DockTab, (props: { size?: number }) => ReactNode> = {
  code: FolderIcon,
  browser: GlobeIcon,
  canvas: CanvasIcon,
  simulator: MonitorIcon,
  dashboard: DashboardIcon,
};

/** One keyboard press of the separator, as a fraction of the area. */
const NUDGE = 0.02;

type WorkspaceDockProps = {
  open: boolean;
  browserProps?: Omit<BrowserPanelProps, "visible" | "browser"> & { requestedUrl: string | null; onRequestConsumed: () => void };
  /** Only the surfaces this build can actually show. Never a dead tab. */
  tabs: ReadonlyArray<DockTab>;
  tab: DockTab;
  /** Fraction of the workspace area, already clamped by the layout store. */
  width: number;
  onTabChange: (tab: DockTab) => void;
  onClose: () => void;
  onResize: (width: number) => void;
  maximized: boolean;
  onToggleMaximize: () => void;
  /** The active tab's surface. Rendered by the workspace that owns the data. */
  children: ReactNode;
};

/**
 * The right-hand dock: an editor, a browser and a canvas beside the terminals.
 *
 * It splits the workspace area rather than floating over it, because the whole
 * point is watching an agent work in a pane while reading the file it is
 * editing — an overlay that covered the terminals would defeat that.
 *
 * Only the visible tab is mounted, with one exception the workspace enforces:
 * the browser keeps its page while another tab shows, the same way terminals
 * keep their sessions.
 */
export function WorkspaceDock({
  open,
  browserProps,
  tabs,
  tab,
  width,
  onTabChange,
  onClose,
  onResize,
  maximized,
  onToggleMaximize,
  children,
}: WorkspaceDockProps) {
  const frame = useRef<HTMLDivElement>(null);
  const dragging = useRef(false);
  const id = useId();
  const activateBrowser = useCallback(() => onTabChange("browser"), [onTabChange]);
  const activateDashboard = useCallback(() => { if (tab === "browser") onTabChange("dashboard"); }, [onTabChange, tab]);
  const browser = useDockBrowser(activateBrowser, activateDashboard);
  const [filesClosed, setFilesClosed] = useState(false);
  const [panelWidth, setPanelWidth] = useState(0);
  const [moving, setMoving] = useState(false);
  const lastOpen = useRef(open);
  const lastMaximized = useRef(maximized);
  const tabList = useRef<HTMLDivElement>(null);
  useEffect(() => { if (tab === "code") setFilesClosed(false); }, [tab]);
  useEffect(() => {
    if (!browserProps?.requestedUrl) return;
    browser.add(browserProps.requestedUrl);
    browserProps.onRequestConsumed();
  }, [browserProps?.requestedUrl, browser.add, browserProps?.onRequestConsumed]);
  useLayoutEffect(() => {
    const area = frame.current?.parentElement;
    if (!area) return;
    const measure = () => {
      if (open) {
        setPanelWidth(Math.max(0, area.clientWidth * (maximized ? 1 : width) - (maximized ? 30 : 0)));
      }
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(area);
    return () => observer.disconnect();
  }, [open, width, maximized]);
  useLayoutEffect(() => {
    const openChanged = lastOpen.current !== open;
    const maximizeChanged = lastMaximized.current !== maximized;
    lastOpen.current = open;
    lastMaximized.current = maximized;
    if (!openChanged && !maximizeChanged) return;
    const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    setMoving(true);
    const timer = window.setTimeout(() => setMoving(false), reduceMotion ? 0 : 280);
    return () => window.clearTimeout(timer);
  }, [open, maximized]);
  const fixedTabs = ["dashboard", ...(!filesClosed ? ["code"] : []),
    ...(tab === "simulator" ? ["simulator"] : [])].filter(entry => tabs.includes(entry as DockTab)) as DockTab[];
  const selected = tab === "browser" ? browser.state.activeId : tab;
  useEffect(() => {
    if (tabs.includes("browser") && open && tab === "browser" && browser.state.tabs.length === 0 && !browserProps?.requestedUrl) browser.add();
  }, [tabs, open, tab, browser.state.tabs.length, browser.add, browserProps?.requestedUrl]);
  useEffect(() => {
    tabList.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [selected]);



  const widthFromPointer = useCallback((clientX: number): number | null => {
    const area = frame.current?.parentElement;
    if (area === undefined || area === null) return null;
    const box = area.getBoundingClientRect();
    if (box.width === 0) return null;
    return (box.right - clientX) / box.width;
  }, []);

  // Pointer capture on the separator, so a fast drag that leaves the handle
  // keeps resizing instead of dropping the gesture mid-way.
  const onPointerDown = useCallback((event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.currentTarget.focus();
    dragging.current = true;
    event.currentTarget.setPointerCapture(event.pointerId);
    document.body.classList.add("is-resizing");
  }, []);

  const onPointerMove = useCallback(
    (event: PointerEvent<HTMLDivElement>) => {
      if (!dragging.current) return;
      const next = widthFromPointer(event.clientX);
      if (next !== null) onResize(next);
    },
    [onResize, widthFromPointer],
  );

  const onPointerUp = useCallback((event: PointerEvent<HTMLDivElement>) => {
    dragging.current = false;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    document.body.classList.remove("is-resizing");
  }, []);

  // Tab bar arrow keys, the standard tablist behaviour.
  const onTabKeyDown = useCallback(
    (event: React.KeyboardEvent) => {
      const buttons = Array.from(tabList.current?.querySelectorAll<HTMLButtonElement>('[role="tab"]') ?? []);
      const index = buttons.findIndex(button => button.getAttribute("aria-selected") === "true");
      let next = index;
      if (event.key === "ArrowRight") next = (index + 1) % buttons.length;
      else if (event.key === "ArrowLeft") next = (index - 1 + buttons.length) % buttons.length;
      else if (event.key === "Home") next = 0;
      else if (event.key === "End") next = buttons.length - 1;
      else return;
      event.preventDefault();
      buttons[next]?.click();
      buttons[next]?.focus();
    }, [],
  );

  useEffect(() => {
    if (!open) {
      dragging.current = false;
      document.body.classList.remove("is-resizing");
    }
    return () => document.body.classList.remove("is-resizing");
  }, [open]);

  return (
    // Kept mounted rather than unmounted: the browser panel owns a real
    // webview, and unmounting it closes the view and every tab in it.
    <div
      ref={frame}
      className="dock-slot"
      data-open={open}
      data-maximized={open && maximized}
      aria-hidden={!open}
      inert={!open}
      style={{ width: open ? panelWidth : 0, "--dock-panel-width": `${panelWidth}px` } as CSSProperties}
      onTransitionEnd={(event) => {
        if (event.target !== event.currentTarget) return;
        if (event.propertyName !== "width" && event.propertyName !== "margin-left") return;
        setMoving(false);
      }}
    >
    <div className="dock" data-open={open} data-maximized={maximized}>
      <div
        className="dock__grip"
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize the dock"
        aria-valuenow={Math.round(width * 100)}
        aria-valuemin={24}
        aria-valuemax={72}
        tabIndex={0}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onKeyDown={(event) => {
          if (event.key === "ArrowLeft") {
            event.preventDefault();
            onResize(width + NUDGE);
          }
          if (event.key === "ArrowRight") {
            event.preventDefault();
            onResize(width - NUDGE);
          }
        }}
      />

      <div className="dock__head">
        <div
          ref={tabList}
          className="dock__tabs"
          role="tablist"
          aria-label="Dock"
          onKeyDown={onTabKeyDown}
        >
          {fixedTabs.map(entry => {
            const Icon = TAB_ICONS[entry];
            return <div className="dock__tabwrap" data-active={selected === entry} key={entry}>
              <button type="button" role="tab" id={`${id}-tab-${entry}`}
                aria-controls={`${id}-panel`} aria-selected={selected === entry}
                tabIndex={selected === entry ? 0 : -1} className="dock__tab"
                onClick={() => onTabChange(entry)}><Icon size={14} /><span>{TAB_LABELS[entry]}</span></button>
              {entry === "code" && tabs.some(tabEntry => tabEntry !== "code") && <button type="button" className="dock__tabclose" aria-label="Close Files tab"
                onClick={() => { setFilesClosed(true); if (tab === "code") onTabChange("dashboard"); }}><CloseIcon size={12} /></button>}
            </div>;
          })}
          {browser.state.tabs.map(entry => <div className="dock__tabwrap dock__tabwrap--browser" data-active={selected === entry.id} key={entry.id}>
            <button type="button" role="tab" id={`${id}-tab-${entry.id}`} aria-controls={`${id}-panel`}
              aria-selected={selected === entry.id} tabIndex={selected === entry.id ? 0 : -1}
              className="dock__tab" title={entry.url || "New tab"}
              onClick={() => { browser.setState(current => ({ ...current, activeId: entry.id })); onTabChange("browser"); }}>
              <GlobeIcon size={14} /><span>{tabLabel(entry)}</span>
            </button>
            <button type="button" className="dock__tabclose" aria-label={`Close ${tabLabel(entry)}`}
              onClick={() => browser.close(entry.id)}><CloseIcon size={12} /></button>
          </div>)}
        </div>
        {filesClosed && <button type="button" className="dock__action" title="Open Files" aria-label="Open Files"
          onClick={() => { setFilesClosed(false); onTabChange("code"); }}><FolderIcon size={14} /></button>}
        {tabs.includes("simulator") && <button type="button" className="dock__action" title="Open Simulator" aria-label="Open Simulator"
          onClick={() => onTabChange("simulator")}><MonitorIcon size={14} /></button>}
        {tabs.includes("browser") ? (
          <button type="button" className="dock__action" title="New browser tab" aria-label="New browser tab"
            onClick={() => browser.add()}><PlusIcon size={16} /></button>
        ) : null}
        <button
          type="button"
          className="dock__maximize"
          aria-pressed={maximized}
          aria-label={maximized ? "Restore the dock" : "Maximize the dock"}
          title={maximized ? "Restore the dock" : "Maximize the dock"}
          onClick={onToggleMaximize}
        >
          <MaximizeIcon size={13} open={maximized} />
        </button>
        <button
          type="button"
          className="dock__close"
          title="Close the dock (⌘J)"
          aria-label="Close the dock"
          onClick={onClose}
        >
          <CloseIcon size={13} />
        </button>
      </div>

      <div
        className="dock__panel"
        id={`${id}-panel`}
        role="tabpanel"
        aria-labelledby={`${id}-tab-${selected}`}
      >
        <div className="dock__keep" hidden={tab === "browser"}>{children}</div>
        <div className="dock__keep" hidden={tab !== "browser"}>
          <BrowserPanel browser={browser} visible={open && !moving && tab === "browser"}
            targets={browserProps?.targets ?? []}
            onDispatch={browserProps?.onDispatch ?? (() => {})} onAttach={browserProps?.onAttach ?? (async () => null)} />
        </div>
      </div>
    </div>
    </div>
  );
}
