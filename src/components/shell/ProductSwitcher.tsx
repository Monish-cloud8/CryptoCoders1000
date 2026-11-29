import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import {
  PRODUCT_TAB_HINTS,
  PRODUCT_TAB_LABELS,
  PRODUCT_TABS,
  type ProductTab,
} from "../../workspace/productTabs";

export interface ProductSwitcherProps {
  /** The product the window is on, or null on Home / Settings / Routines. */
  current: ProductTab | null;
  onSelect: (tab: ProductTab) => void;
}

/**
 * Agent / Swarm / ProofSpace / Check, centred in the titlebar.
 *
 * Four words in one track, one per product. This replaced the Agent / Code /
 * Chat view switcher: those three described *views of one grid*. The switcher
 * now moves between FlagForge AI's four products and is always on screen —
 * it is the app's top-level navigation, not a control that only exists inside
 * a workspace.
 *
 * The current segment is marked by a raised surface (the "thumb") and the
 * primary text colour, and the thumb *slides* between segments rather than
 * jumping. Selection is marked by that surface alone: no accent, no ring, no
 * glow, the same rule the view switcher followed.
 *
 * `radiogroup` rather than unrelated buttons: the segments are one exclusive
 * choice, arrow keys move between them, and assistive technology can announce
 * the current position in the four-product set.
 */
export function ProductSwitcher({ current, onSelect }: ProductSwitcherProps) {
  const trackRef = useRef<HTMLDivElement>(null);
  const segRefs = useRef<Map<ProductTab, HTMLButtonElement>>(new Map());
  const [thumb, setThumb] = useState<{ left: number; width: number } | null>(null);

  const useIsomorphicLayoutEffect =
    typeof window !== "undefined" ? useLayoutEffect : useEffect;

  useIsomorphicLayoutEffect(() => {
    if (current === null) {
      setThumb(null);
      return;
    }
    const seg = segRefs.current.get(current);
    const track = trackRef.current;
    if (!seg || !track) return;

    const measure = () => {
      setThumb({
        left: seg.offsetLeft,
        width: seg.offsetWidth,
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
  }, [current]);

  const selectTab = (tab: ProductTab) => {
    if (tab === current) return;

    const segment = segRefs.current.get(tab);
    if (segment !== undefined) {
      setThumb({ left: segment.offsetLeft, width: segment.offsetWidth });
    }

    // Navigation is part of the click contract. Deferring this through nested
    // animation frames can leave the thumb moved while the route stays on the
    // previous product in Tauri/WebKit. The thumb still animates from its
    // state update, and the route callback must run immediately.
    onSelect(tab);
  };

  return (
    <div className="prodsw" role="radiogroup" aria-label="Product">
      <div className="prodsw__track" ref={trackRef}>
        <span
          className="prodsw__thumb"
          aria-hidden="true"
          data-hidden={current === null || thumb === null}
          style={
            thumb !== null
              ? ({
                  transform: `translateX(${thumb.left}px)`,
                  width: `${thumb.width}px`,
                } as CSSProperties)
              : undefined
          }
        />
        {PRODUCT_TABS.map((tab) => (
          <button
            key={tab}
            ref={(el) => {
              if (el) segRefs.current.set(tab, el);
              else segRefs.current.delete(tab);
            }}
            type="button"
            className="prodsw__seg"
            role="radio"
            aria-checked={current === tab}
            data-current={current === tab}
            title={PRODUCT_TAB_HINTS[tab]}
            // Arrow keys are the radiogroup's own navigation; only the current
            // segment stays in the tab order so Tab crosses the switcher once.
            // With no product current, the first segment takes that one slot
            // rather than the group being unreachable by keyboard.
            tabIndex={
              current === tab || (current === null && PRODUCT_TABS.indexOf(tab) === 0)
                ? 0
                : -1
            }
            onClick={() => selectTab(tab)}
            onKeyDown={(event) => {
              const step =
                event.key === "ArrowRight" || event.key === "ArrowDown"
                  ? 1
                  : event.key === "ArrowLeft" || event.key === "ArrowUp"
                    ? -1
                    : 0;
              if (step === 0) return;
              event.preventDefault();
              const index = PRODUCT_TABS.indexOf(tab);
              const next =
                PRODUCT_TABS[
                  (index + step + PRODUCT_TABS.length) % PRODUCT_TABS.length
                ];
              if (next !== undefined) selectTab(next);
            }}
          >
            {PRODUCT_TAB_LABELS[tab]}
          </button>
        ))}
      </div>
    </div>
  );
}
