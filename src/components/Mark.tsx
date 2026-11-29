/**
 * The mark, as geometry.
 *
 * One coordinator, four agents, drawn from the same coordinate table as
 * `assets/brand/*.svg` — see `assets/brand/build-mark.mjs`. It is here as a
 * component rather than an <img> for three reasons: the glyph has to inherit
 * `currentColor` so it works on any surface, the hub has to read `--accent` so
 * it follows the theme, and the loading state animates individual satellites.
 *
 * Edges are drawn first so no stroke is ever visible over a fill.
 */

const HUB = { x: 32, y: 32, r: 7.15 };

/** Clockwise from the top. Order matters: the loading pulse walks it. */
const NODES = [
  { x: 32.0, y: 14.7 },
  { x: 47.9, y: 20.6 },
  { x: 43.3, y: 44.5 },
  { x: 16.1, y: 49.3 },
];

export type MarkVariant =
  /** Nodes and edges only. Inherits colour. The one that goes inline in UI. */
  | "glyph"
  /** The full mark on its own container. For the launcher and the about box. */
  | "container";

export interface MarkProps {
  size?: number;
  variant?: MarkVariant;
  /**
   * Satellites pulse in sequence around the hub, 1.4s. This replaces every
   * spinner in the app; there is no other loading indicator.
   */
  thinking?: boolean;
  /** Edges draw outward from the hub. Cold start only, once. */
  assembling?: boolean;
  /**
   * The launcher's idle state: the hub hands a pulse to each satellite in
   * turn on a slow loop. Coordination, not loading — pass false when the
   * window is blurred so an idle desktop app never animates unseen.
   */
  idle?: boolean;
  className?: string;
  /** Omit for decoration beside a text label; a label makes it an image. */
  label?: string;
}

export function Mark({
  size = 20,
  variant = "glyph",
  thinking = false,
  assembling = false,
  idle = false,
  className,
  label,
}: MarkProps) {
  return (
    <svg
      className={["mark", className].filter(Boolean).join(" ")}
      viewBox="0 0 64 64"
      width={size}
      height={size}
      data-variant={variant}
      data-thinking={thinking || undefined}
      data-assembling={assembling || undefined}
      data-idle={idle || undefined}
      role={label === undefined ? "presentation" : "img"}
      aria-label={label}
      aria-hidden={label === undefined}
    >
      {variant === "container" ? (
        <rect className="mark__plate" width="64" height="64" rx="10.5" />
      ) : null}

      <g className="mark__edges">
        {NODES.map((node, index) => (
          <line
            key={index}
            x1={HUB.x}
            y1={HUB.y}
            x2={node.x}
            y2={node.y}
            strokeWidth="1.1"
            strokeLinecap="round"
            style={{ "--i": index } as React.CSSProperties}
          />
        ))}
      </g>

      {/* Packets ride under the nodes so each pulse is absorbed by the
          satellite it reaches rather than sliding over it. */}
      {idle
        ? NODES.map((node, index) => (
            <circle
              key={`packet-${index}`}
              className="mark__packet"
              cx={HUB.x}
              cy={HUB.y}
              r="1.8"
              style={
                {
                  "--i": index,
                  "--dx": `${node.x - HUB.x}px`,
                  "--dy": `${node.y - HUB.y}px`,
                } as React.CSSProperties
              }
            />
          ))
        : null}

      {NODES.map((node, index) => (
        <circle
          key={index}
          className="mark__node"
          cx={node.x}
          cy={node.y}
          r="4"
          style={{ "--i": index } as React.CSSProperties}
        />
      ))}

      <circle className="mark__hub" cx={HUB.x} cy={HUB.y} r={HUB.r} />
    </svg>
  );
}

/**
 * The glyph plus the name, for the top of the sidebar.
 *
 * Collapses to the glyph alone when the sidebar rails, which is why the
 * wordmark is markup rather than a second SVG file: the two states are one
 * component, and the name is real selectable text set in the display face.
 */
export function Wordmark({
  collapsed = false,
  size = 22,
}: {
  collapsed?: boolean;
  size?: number;
}) {
  return (
    <span className="wordmark" data-collapsed={collapsed || undefined}>
      <Mark size={size} label={collapsed ? "FlagForge AI" : undefined} />
      {collapsed ? null : <span className="wordmark__name">FlagForge AI</span>}
    </span>
  );
}
