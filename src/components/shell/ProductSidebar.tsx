import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import { GearIcon, PlusIcon } from "../Icons";
import { Wordmark } from "../Mark";
import type { Plan } from "../../types";
import { UpdateNotice } from "./UpdateNotice";

export type SidebarNavId =
  | "release"
  | "dashboard"
  | "updates"
  | "routines"
  | "remote"
  | "plugins"
  | "skills";

type ProductSidebarProps = {
  /**
   * What the list below is called — "Workspaces" in ProofSpace and Check,
   * "Swarms" in ProofSwarm, "Agents" in Agent. One product, one word.
   */
  heading: string;
  /** How many rows exist. Hidden while nothing does, like the count it is. */
  count: number;
  /** Names the thing the plus makes, for the tooltip and the screen reader. */
  newItemLabel: string;
  /** Starts this product's own setup flow. */
  onNew: () => void;
  collapsed: boolean;
  hidden: boolean;
  settingsOpen: boolean;
  onOpenSettings: () => void;
  /** Opens the account page: who is signed in, on what plan, sign out. */
  onOpenAccount: () => void;
  /** Active top navigation item (e.g. skills, plugins, routines, remote, dashboard). */
  activeNav?: SidebarNavId | null;
  onOpenDashboard?: () => void;
  onOpenUpdates?: () => void;
  onOpenRelease?: () => void;
  onOpenSkills: () => void;
  onOpenPlugins: () => void;
  /** Routes to Routines, the scheduled verified runs. */
  onOpenRoutines: () => void;
  /** Opens Settings on the development-only remote access panel. */
  onOpenRemoteAccess: () => void;
  /**
   * The signed-in account, for the footer's user row: the name to show and
   * the plan it is on. The app shell only renders with a Pro session, so
   * this is always present by the time this sidebar exists.
  */
  account: { name: string; plan: Plan | null };
  /**
   * The product's own list — workspace tree, check workspaces, agents. The
   * shell owns the chrome around it and nothing about its contents.
   */
  children: ReactNode;
};

/**
 * The chrome every product's sidebar shares, and the only copy of it.
 *
 * The titlebar switcher picks the product; this panel changes with it. What
 * stays fixed is the frame — the navigation items, the heading row with its
 * plus, and the footer — so switching products moves the list and the words
 * above it, never the shape of the shell. Each product renders its own list
 * as the children.
 */
export function ProductSidebar({
  heading,
  count,
  newItemLabel,
  onNew,
  collapsed,
  hidden,
  settingsOpen,
  onOpenSettings,
  onOpenAccount,
  activeNav = null,
  onOpenDashboard,
  onOpenUpdates,
  onOpenRelease,
  onOpenSkills,
  onOpenPlugins,
  onOpenRoutines,
  onOpenRemoteAccess,
  account,
  children,
}: ProductSidebarProps) {
  const trackRef = useRef<HTMLDivElement>(null);
  const segRefs = useRef<Map<SidebarNavId, HTMLButtonElement>>(new Map());
  const [thumb, setThumb] = useState<{ top: number; height: number } | null>(null);

  const useIsomorphicLayoutEffect =
    typeof window !== "undefined" ? useLayoutEffect : useEffect;

  useIsomorphicLayoutEffect(() => {
    if (activeNav === null || collapsed) {
      setThumb(null);
      return;
    }
    const seg = segRefs.current.get(activeNav);
    const track = trackRef.current;
    if (!seg || !track) {
      setThumb(null);
      return;
    }

    const measure = () => {
      setThumb({
        top: seg.offsetTop,
        height: seg.offsetHeight,
      });
    };

    measure();

    if (typeof document !== "undefined" && "fonts" in document) {
      document.fonts.ready.then(measure).catch(() => {});
    }

    if (typeof ResizeObserver !== "undefined") {
      const ro = new ResizeObserver(measure);
      ro.observe(track);
      ro.observe(seg);
      return () => ro.disconnect();
    }

    if (typeof window !== "undefined") {
      window.addEventListener("resize", measure);
      return () => window.removeEventListener("resize", measure);
    }
  }, [activeNav, collapsed]);

  return (
    <aside
      className="wside"
      data-collapsed={collapsed}
      aria-hidden={hidden || undefined}
      inert={hidden}
      aria-label="FlagForge AI navigation"
    >
      {/* The rail keeps the glyph at its top; expanded, the titlebar carries
          the mark and name, so the panel starts straight in at Dashboard —
          like the reference shell. */}
      {collapsed ? (
        <div className="wside__brand">
          <Wordmark collapsed={collapsed} size={22} />
        </div>
      ) : null}

      <nav className="wside__nav" aria-label="Navigation">
        {/* Top navigation items, like Dashboard, Routines, Plugins, Skills. */}
        {collapsed ? null : (
          <div className="wside__nav-items" ref={trackRef} data-active-nav={activeNav ?? undefined}>
            <span
              className="wside__nav-thumb"
              aria-hidden="true"
              data-hidden={activeNav === null || thumb === null}
              style={
                thumb !== null
                  ? ({
                      transform: `translateY(${thumb.top}px)`,
                      height: `${thumb.height}px`,
                    } as CSSProperties)
                  : undefined
              }
            />
            <button
              ref={(el) => {
                if (el) segRefs.current.set("dashboard", el);
                else segRefs.current.delete("dashboard");
              }}
              type="button"
              className="wside__nav-item"
              data-current={activeNav === "dashboard"}
              aria-current={activeNav === "dashboard" ? "page" : undefined}
              onClick={onOpenDashboard}
            >
              Dashboard
            </button>
            <button
              ref={(el) => {
                if (el) segRefs.current.set("updates", el);
                else segRefs.current.delete("updates");
              }}
              type="button"
              className="wside__nav-item"
              data-current={activeNav === "updates"}
              aria-current={activeNav === "updates" ? "page" : undefined}
              onClick={onOpenUpdates}
            >
              Updates
            </button>
            <button
              ref={(el) => { if (el) segRefs.current.set("release", el); else segRefs.current.delete("release"); }}
              type="button"
              className="wside__nav-item"
              data-current={activeNav === "release"}
              aria-current={activeNav === "release" ? "page" : undefined}
              onClick={onOpenRelease}
            >
              Release Guard
            </button>
            <button
              ref={(el) => {
                if (el) segRefs.current.set("routines", el);
                else segRefs.current.delete("routines");
              }}
              type="button"
              className="wside__nav-item"
              data-current={activeNav === "routines"}
              aria-current={activeNav === "routines" ? "page" : undefined}
              onClick={onOpenRoutines}
            >
              Automations
            </button>
            <button
              ref={(el) => {
                if (el) segRefs.current.set("remote", el);
                else segRefs.current.delete("remote");
              }}
              type="button"
              className="wside__nav-item"
              data-current={activeNav === "remote"}
              aria-current={activeNav === "remote" ? "page" : undefined}
              onClick={onOpenRemoteAccess}
            >
              Remote (Dev)
            </button>
            <button
              ref={(el) => {
                if (el) segRefs.current.set("plugins", el);
                else segRefs.current.delete("plugins");
              }}
              type="button"
              className="wside__nav-item"
              data-current={activeNav === "plugins"}
              aria-current={activeNav === "plugins" ? "page" : undefined}
              onClick={onOpenPlugins}
            >
              Plugins
            </button>
            <button
              ref={(el) => {
                if (el) segRefs.current.set("skills", el);
                else segRefs.current.delete("skills");
              }}
              type="button"
              className="wside__nav-item"
              data-current={activeNav === "skills"}
              aria-current={activeNav === "skills" ? "page" : undefined}
              onClick={onOpenSkills}
            >
              Skills
            </button>
          </div>
        )}

        {/* Heading, count and the one way to make another. The plus is the
            create control once any item exists — a full-width button above
            the list would outweigh the list it sits on. */}
        <div className="wside__label-row">
          <p className="wside__label">
            {heading}
            {count > 0 ? (
              <span className="wside__label-count">{count}</span>
            ) : null}
          </p>
          <button
            type="button"
            className="wside__add"
            aria-label={newItemLabel}
            title={newItemLabel}
            onClick={onNew}
          >
            <PlusIcon size={13} />
          </button>
        </div>

        {children}
      </nav>

      <div className="wside__foot">
        <UpdateNotice />

        {/* Keep identity and plan together, with Settings one tap away at the
            row's trailing edge. */}
        <div className="wside__account-controls">
          {collapsed ? null : (
            <button
              type="button"
              className="wside__user"
              onClick={onOpenAccount}
              title="Account"
              aria-label={account.plan === null ? "Account" : `Account for ${account.name}, ${account.plan === "pro" ? "Pro" : "Free"} plan`}
            >
              <span className="wside__user-avatar" aria-hidden="true">
                {account.name.trim().charAt(0).toUpperCase() || "P"}
              </span>
              <span className="wside__user-name">{account.name}</span>
              {account.plan !== null && <>
                <span className="wside__user-separator" aria-hidden="true">·</span>
                <span className="wside__user-tier">{account.plan === "pro" ? "Pro" : "Free"}</span>
              </>}
            </button>
          )}
          <button
            type="button"
            className="wside__settings-trigger"
            data-selected={settingsOpen}
            aria-current={settingsOpen ? "page" : undefined}
            aria-label="Settings"
            title="Settings"
            onClick={onOpenSettings}
          >
            <GearIcon size={16} />
          </button>
        </div>

      </div>
    </aside>
  );
}
