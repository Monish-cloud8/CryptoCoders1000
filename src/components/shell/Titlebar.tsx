import { GridIcon, PanelIcon, SidebarLeftIcon } from "../Icons";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Mark } from "../Mark";
import { AddPaneMenu, type AddPaneApi } from "./AddPaneMenu";
import { ProductSwitcher } from "./ProductSwitcher";
import { NotificationBell, type NotificationBellApi } from "./NotificationBell";
import type { ProductTab } from "../../workspace/productTabs";

type TitlebarProps = {
  /** Shown beside the traffic lights. */
  title: string;
  sidebarHidden: boolean;
  /** Null when the window is too narrow for a sidebar to be a choice. */
  onToggleSidebar: () => void;
  dockOpen: boolean;
  /** Null off the four product tabs, where Files is not a workspace surface. */
  onToggleDock: (() => void) | null;
  /**
   * Which product the window is on, or null on Home, Settings and Routines.
   * Null leaves every segment unselected rather than hiding the switcher: this
   * is the app's top-level product navigation, so it stays on every screen.
   */
  productTab: ProductTab | null;
  onSelectProduct: (tab: ProductTab) => void;
  /**
   * Adding a terminal to the open grid, or null when there is no grid to add
   * one to. Null hides the control for the same reason as the view cluster: a
   * button with nothing behind it is worse than no button.
   */
  addPane: AddPaneApi | null;
  /**
   * Cycles the open workspace between a single row and a compact grid.
   * Null when there is no grid, or only one pane, so the control does not
   * sit over an empty promise.
   */
  paneLayout: { nextLabel: string; onCycle: () => void } | null;
  /**
   * Every notice the app produces. Always present — news can arrive on any
   * screen — and sits just left of the view cluster.
   */
  bell: NotificationBellApi;
};

const TITLEBAR_INTERACTIVE_SELECTOR = [
  "button",
  "a",
  "input",
  "select",
  "textarea",
  "summary",
  "[role=\"button\"]",
  "[role=\"link\"]",
  "[role=\"radiogroup\"]",
  "[role=\"dialog\"]",
  "[role=\"menu\"]",
  "[role=\"menuitem\"]",
  "[contenteditable=\"true\"]",
].join(", ");

/**
 * The window's own chrome, drawn by the app rather than by the OS.
 *
 * It exists for one reason: the native titlebar is a 28px band of a colour we
 * do not control sitting above an app whose whole design is one continuous
 * near-black surface. Overlay style hands that strip back, and the app paints
 * it — so the window reads as a single object rather than a document in a
 * frame.
 *
 * The cost is that the drag region becomes our problem. The bar starts a
 * native drag on primary-button presses that land outside interactive content,
 * so the empty space remains draggable even when the pointer starts on a
 * nested layout element.
 *
 * The middle of the bar holds the product switcher — see `ProductSwitcher`,
 * the Agent / Swarm / ProofSpace / Check navigation that replaced the old
 * within-workspace view switcher.
 */
export function Titlebar({
  title,
  sidebarHidden,
  onToggleSidebar,
  dockOpen,
  onToggleDock,
  productTab,
  onSelectProduct,
  addPane,
  paneLayout,
  bell,
}: TitlebarProps) {
  const startWindowDrag = (event: React.MouseEvent<HTMLElement>) => {
    if (event.button !== 0) return;

    const target = event.target;
    if (target instanceof Element && target.closest(TITLEBAR_INTERACTIVE_SELECTOR)) {
      return;
    }

    try {
      void getCurrentWindow().startDragging().catch(() => {
        // The desktop build has the capability above, so a rejected call is
        // only a non-desktop no-op.
      });
    } catch {
      // The browser preview has no Tauri window.
    }
  };

  return (
    <header className="tbar" onMouseDown={startWindowDrag}>
      {/* macOS parks its traffic lights here. The spacer is a CSS-only
          reservation — see [data-platform="macos"] in styles.css — so no other
          platform pays for the gap. */}
      <div className="tbar__side tbar__side--left">
        <div className="tbar__lights" aria-hidden="true" />

        <span className="tbar__title">
          {/* The mark rides with the name in the bar, the way the reference
              shell does — the sidebar carries no brand of its own. */}
          <Mark size={24} className="tbar__mark" />
          {title}
        </span>

        <div className="tbar__group">
          <button
            type="button"
            className="tbar__btn tbar__btn--sidebar"
            onClick={onToggleSidebar}
            aria-pressed={!sidebarHidden}
            title={sidebarHidden ? "Show sidebar" : "Hide sidebar"}
            aria-label={sidebarHidden ? "Show sidebar" : "Hide sidebar"}
          >
            <SidebarLeftIcon size={20} />
          </button>
        </div>
      </div>

      <ProductSwitcher current={productTab} onSelect={onSelectProduct} />

      <div className="tbar__side tbar__side--right">
        <div className="tbar__group">
          {/* What the window *contains* comes before how it is being shown. */}
          {addPane !== null ? <AddPaneMenu {...addPane} /> : null}

          {paneLayout !== null ? (
            <button
              type="button"
              className="tbar__btn"
              onMouseDown={(event) => event.preventDefault()}
              onClick={paneLayout.onCycle}
              title={`Switch layout: ${paneLayout.nextLabel}`}
              aria-label={`Switch terminal layout: ${paneLayout.nextLabel}`}
            >
              <GridIcon size={16} />
            </button>
          ) : null}

          {/* Every notice the app produces, one icon over. Stays on screens that
              have no switcher — news can arrive anywhere. */}
          <NotificationBell {...bell} />

          {onToggleDock !== null ? (
            <>
              <span className="tbar__sep" aria-hidden="true" />

              <button
                type="button"
                className="tbar__btn"
                onMouseDown={(event) => event.preventDefault()}
                onClick={onToggleDock}
                aria-pressed={dockOpen}
                title={dockOpen ? "Close dock" : "Open dock"}
                aria-label={dockOpen ? "Close dock" : "Open dock"}
              >
                <PanelIcon size={16} />
              </button>
            </>
          ) : null}

        </div>
      </div>
    </header>
  );
}
