import type { CSSProperties } from "react";

type IconProps = {
  size?: number;
  style?: CSSProperties;
  className?: string;
};

function svgProps(size: number, style?: CSSProperties, className?: string) {
  return {
    width: size,
    height: size,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.6,
    strokeLinecap: "round",
    strokeLinejoin: "round",
    "aria-hidden": true,
    style,
    className,
  } as const;
}

export function LayersIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="m12 3 9 5-9 5-9-5 9-5Z" />
      <path d="m3 13 9 5 9-5" />
    </svg>
  );
}

export function TerminalIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="2.5" y="4" width="19" height="16" rx="2.5" />
      <path d="m7 9.5 3 2.5-3 2.5" />
      <path d="M13 15h4" />
    </svg>
  );
}

export function HomeIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M3 10.3 12 3l9 7.3" />
      <path d="M5.5 9.2V20h13V9.2" />
    </svg>
  );
}

export function FolderIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M3 7a2 2 0 0 1 2-2h3.5l2 2.4H19a2 2 0 0 1 2 2V18a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z" />
    </svg>
  );
}

export function SlidersIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M4 7h8M18 7h2M4 17h4M14 17h6" />
      <circle cx="15" cy="7" r="2.2" />
      <circle cx="9" cy="17" r="2.2" />
    </svg>
  );
}

export function GearIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M12 8.5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7Z" />
      <path d="m19.4 13.5 1.1.9-1.1 2-1.4-.5a7.7 7.7 0 0 1-1.4.8l-.2 1.5h-2.3l-.5-1.4a7.7 7.7 0 0 1-1.6 0l-.5 1.4H9.2L9 16.7a7.7 7.7 0 0 1-1.4-.8l-1.4.5-1.1-2 1.1-.9a7.7 7.7 0 0 1 0-1.6l-1.1-.9 1.1-2 1.4.5A7.7 7.7 0 0 1 9 8.7l.2-1.5h2.3l.5 1.4a7.7 7.7 0 0 1 1.6 0l.5-1.4h2.3l.2 1.5a7.7 7.7 0 0 1 1.4.8l1.4-.5 1.1 2-1.1.9a7.7 7.7 0 0 1 0 1.6Z" />
    </svg>
  );
}

export function PlusIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M12 5v14M5 12h14" />
    </svg>
  );
}

/** A two-prong plug, for the Plugins panel. */
export function PlugIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M9 7V3M15 7V3" />
      <path d="M6.5 7h11v3.5a5.5 5.5 0 0 1-11 0V7Z" />
      <path d="M12 16v5" />
    </svg>
  );
}

export function ArrowLeftIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M19 12H5M11 6l-6 6 6 6" />
    </svg>
  );
}

export function TrashIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M4 7h16M9.5 7V5.5A1.5 1.5 0 0 1 11 4h2a1.5 1.5 0 0 1 1.5 1.5V7" />
      <path d="M6.5 7v12a1.5 1.5 0 0 0 1.5 1.5h8a1.5 1.5 0 0 0 1.5-1.5V7" />
    </svg>
  );
}

export function GitBranchIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M6 8v8" />
      <circle cx="6" cy="5.5" r="2.2" />
      <circle cx="6" cy="18.5" r="2.2" />
      <circle cx="17" cy="7" r="2.2" />
      <path d="M17 9.2v1.3a3.5 3.5 0 0 1-3.5 3.5H6" />
    </svg>
  );
}

export function AlertIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 7.8v5M12 16.1h.01" />
    </svg>
  );
}

/** Points right when closed, down when open. */
export function ChevronIcon({
  size = 18,
  open = false,
}: IconProps & { open?: boolean }) {
  return (
    <svg
      {...svgProps(size)}
      style={{
        transform: open ? "rotate(90deg)" : "none",
        transition: "transform 0.15s ease",
      }}
    >
      <path d="m9 5 7 7-7 7" />
    </svg>
  );
}

export function RouteIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <circle cx="6" cy="18" r="2.4" />
      <circle cx="18" cy="6" r="2.4" />
      <path d="M15.6 6H10a3 3 0 0 0 0 6h4a3 3 0 0 1 0 6H8.4" />
    </svg>
  );
}

export function HammerIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="m14.5 5.5 4 4-2.5 2.5-4-4z" />
      <path d="M12 8 4.8 15.2a1.8 1.8 0 0 0 0 2.5l1.5 1.5a1.8 1.8 0 0 0 2.5 0L16 12" />
    </svg>
  );
}

/** The coordinator, in the swarm graph and in the chat feed. */
export function CrownIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M3.4 7.6 6.8 12 12 5.4 17.2 12l3.4-4.4V17a1.6 1.6 0 0 1-1.6 1.6H5a1.6 1.6 0 0 1-1.6-1.6Z" />
    </svg>
  );
}

/** A network of nodes: the graph view's own tab. */
export function GraphIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <circle cx="12" cy="12" r="2.4" />
      <circle cx="12" cy="4.2" r="2" />
      <circle cx="19" cy="16" r="2" />
      <circle cx="5" cy="16" r="2" />
      <path d="M12 6.2v3.4M13.9 13.4l3.3 1.6M10.1 13.4l-3.3 1.6" />
    </svg>
  );
}

/** The chat view's tab. */
export function ChatIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M20.4 12.6c0 3.6-3.8 6.5-8.4 6.5a10 10 0 0 1-2.5-.3L4.6 20.4l1.3-3.5a6.2 6.2 0 0 1-2.3-4.6c0-3.6 3.8-6.5 8.4-6.5s8.4 2.9 8.4 6.8Z" />
    </svg>
  );
}

export function BeakerIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M10 3v6.2L4.8 17.4A1.7 1.7 0 0 0 6.2 20h11.6a1.7 1.7 0 0 0 1.4-2.6L14 9.2V3" />
      <path d="M8.5 3h7M7.6 14h8.8" />
    </svg>
  );
}

export function EyeIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M2.6 12S6 6.2 12 6.2 21.4 12 21.4 12 18 17.8 12 17.8 2.6 12 2.6 12Z" />
      <circle cx="12" cy="12" r="2.6" />
    </svg>
  );
}

export function ShieldCheckIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M12 3.2 5 6v5.4c0 4 3 7.4 7 9.4 4-2 7-5.4 7-9.4V6l-7-2.8Z" />
      <path d="m9 12 2.2 2.2L15.2 10" />
    </svg>
  );
}

export function ClipboardIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M9 4.6h6v2.2H9z" />
      <path d="M9 5.7H7a1.6 1.6 0 0 0-1.6 1.6v11.1A1.6 1.6 0 0 0 7 20h10a1.6 1.6 0 0 0 1.6-1.6V7.3A1.6 1.6 0 0 0 17 5.7h-2" />
      <path d="M8.8 11.6h6.4M8.8 15.2h4.4" />
    </svg>
  );
}

export function PanelIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="3.2" y="4.6" width="17.6" height="14.8" rx="2" />
      <path d="M9.4 4.6v14.8" />
    </svg>
  );
}

export function ExternalIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M13.5 4.5H19.5V10.5" />
      <path d="M19.5 4.5 11 13" />
      <path d="M18 14.4v4.1a1.6 1.6 0 0 1-1.6 1.6H5.5a1.6 1.6 0 0 1-1.6-1.6V7.6A1.6 1.6 0 0 1 5.5 6h4.1" />
    </svg>
  );
}

export function CloseIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M6.5 6.5 17.5 17.5M17.5 6.5 6.5 17.5" />
    </svg>
  );
}

/** The overflow control. Filled dots, so it reads as punctuation rather than
    as three more things to click. */
export function MoreIcon({ size = 18, style, className }: IconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="currentColor"
      aria-hidden="true"
      style={style}
      className={className}
    >
      <circle cx="5.6" cy="12" r="1.7" />
      <circle cx="12" cy="12" r="1.7" />
      <circle cx="18.4" cy="12" r="1.7" />
    </svg>
  );
}

/** Handing something over: an arrow leaving a tray. */
export function ShareIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M12 15.4V4.3" />
      <path d="m7.9 8.4 4.1-4.1 4.1 4.1" />
      <path d="M5.6 13v5.3A1.7 1.7 0 0 0 7.3 20h9.4a1.7 1.7 0 0 0 1.7-1.7V13" />
    </svg>
  );
}

/** Corners out to maximize, corners in to restore. */
export function MaximizeIcon({
  size = 18,
  open = false,
}: IconProps & { open?: boolean }) {
  return (
    <svg {...svgProps(size)}>
      {open ? (
        <>
          <path d="M14 4v6h6M10 20v-6H4" />
          <path d="m14 10 6-6M10 14l-6 6" />
        </>
      ) : (
        <>
          <path d="M14 4h6v6M10 20H4v-6" />
          <path d="m20 4-6 6M4 20l6-6" />
        </>
      )}
    </svg>
  );
}

/** A four-pane grid: the workspace layout itself. */
/** FlagForge AI's own send mark: a bracket pointing forward, not a paper plane. */
export function SendIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M5 5.5 19 12 5 18.5" />
      <path d="M5 12h8" />
    </svg>
  );
}

export function StopIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="7" y="7" width="10" height="10" rx="2" />
    </svg>
  );
}

export function SparkIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M12 3.5v5M12 15.5v5M4.5 12h5M14.5 12h5" />
      <path d="m7.2 7.2 2.4 2.4M14.4 14.4l2.4 2.4M16.8 7.2l-2.4 2.4M9.6 14.4l-2.4 2.4" />
    </svg>
  );
}

export function AttachIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M18 8.5 10.2 16.3a3.1 3.1 0 0 1-4.4-4.4l7.9-7.9a2.2 2.2 0 0 1 3.1 3.1l-7.9 7.9a1.2 1.2 0 0 1-1.7-1.7l7.2-7.2" />
    </svg>
  );
}

/**
 * ProofSwarm: an orchestration hierarchy rather than a decorative node cloud.
 *
 * The previous four-dot glyph read like a generic AI-network mark at small
 * sizes. This uses the familiar org/workflow grammar instead: one coordinator
 * routes work to two execution branches.
 */
export function SwarmIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="9" y="2.5" width="6" height="5" rx="1.35" />
      <rect x="2.75" y="16.5" width="6.5" height="5" rx="1.35" />
      <rect x="14.75" y="16.5" width="6.5" height="5" rx="1.35" />
      <path d="M12 7.5v4.25M6 16.5v-4.75h12v4.75" />
    </svg>
  );
}

/** A shared conversation / team channel. */
export function UsersIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <circle cx="9" cy="7.5" r="3.25" />
      <path d="M3 20v-1.25A4.75 4.75 0 0 1 7.75 14h2.5A4.75 4.75 0 0 1 15 18.75V20" />
      <path d="M16.25 4.75a3.1 3.1 0 0 1 0 5.5" />
      <path d="M18 14.35a4.35 4.35 0 0 1 3 4.15V20" />
    </svg>
  );
}

export function GridIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="3.5" y="3.5" width="7" height="7" rx="1.5" />
      <rect x="13.5" y="3.5" width="7" height="7" rx="1.5" />
      <rect x="3.5" y="13.5" width="7" height="7" rx="1.5" />
      <rect x="13.5" y="13.5" width="7" height="7" rx="1.5" />
    </svg>
  );
}

export function FileIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M13.5 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8.5L13.5 3Z" />
      <path d="M13.5 3v5.5H19" />
    </svg>
  );
}

export function CodeIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="m8.5 8.5-4 3.5 4 3.5" />
      <path d="m15.5 8.5 4 3.5-4 3.5" />
      <path d="m13.5 5-3 14" />
    </svg>
  );
}

export function GlobeIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <circle cx="12" cy="12" r="9" />
      <path d="M3.5 9.5h17M3.5 14.5h17" />
      <path d="M12 3c2.4 2.6 3.6 5.6 3.6 9s-1.2 6.4-3.6 9c-2.4-2.6-3.6-5.6-3.6-9S9.6 5.6 12 3Z" />
    </svg>
  );
}

export function RefreshIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M20 12a8 8 0 1 1-2.6-5.9" />
      <path d="M20 4v4.5h-4.5" />
    </svg>
  );
}

export function SearchIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <circle cx="11" cy="11" r="6.5" />
      <path d="m16 16 4.5 4.5" />
    </svg>
  );
}

export function MicIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="9" y="3" width="6" height="11" rx="3" />
      <path d="M5.5 11.5a6.5 6.5 0 0 0 13 0" />
      <path d="M12 18v3" />
    </svg>
  );
}

export function CursorIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="m5 3 6.5 17 2.6-7.1 7-2.4L5 3Z" />
    </svg>
  );
}

export function CanvasIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="3" y="4" width="18" height="16" rx="2" />
      <path d="M3 9.5h18" />
      <path d="M9.5 9.5V20" />
    </svg>
  );
}

export function RenameIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M4 16.5 15.5 5a2.1 2.1 0 0 1 3 3L7 19.5 3 20.5l1-4Z" />
      <path d="m13.5 7 3 3" />
    </svg>
  );
}

/* --- Shell chrome ---------------------------------------------------------
   Added for the titlebar and status bar. Same 24-unit grid and 1.6 stroke as
   everything above, so they sit at the same weight beside the existing set. */

export function ChevronLeftIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="m15 18-6-6 6-6" />
    </svg>
  );
}

export function ChevronRightIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="m9 18 6-6-6-6" />
    </svg>
  );
}

/** Left sidebar toggle: a pane with its leading column filled. */
export function SidebarLeftIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="3" y="4" width="18" height="16" rx="2" />
      <path d="M9 4v16" />
    </svg>
  );
}

/** Right rail toggle: the mirror of the above. */
export function SidebarRightIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="3" y="4" width="18" height="16" rx="2" />
      <path d="M15 4v16" />
    </svg>
  );
}

export function BellIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M18 8a6 6 0 1 0-12 0c0 7-3 9-3 9h18s-3-2-3-9" />
      <path d="M13.7 21a2 2 0 0 1-3.4 0" />
    </svg>
  );
}

/** The resources cluster: a chip, for CPU and memory. */
export function ChipIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="7" y="7" width="10" height="10" rx="1.5" />
      <path d="M10 3v3M14 3v3M10 18v3M14 18v3M3 10h3M3 14h3M18 10h3M18 14h3" />
    </svg>
  );
}

/** An active task: a checklist line. */
export function TaskIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="m3 7 2 2 3.5-3.5" />
      <path d="m3 17 2 2 3.5-3.5" />
      <path d="M13 7h8M13 17h8" />
    </svg>
  );
}

export function SunIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" />
    </svg>
  );
}

export function MoonIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8Z" />
    </svg>
  );
}

/** "Match the OS" — a display, for the System theme card. */
export function MonitorIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="2" y="4" width="20" height="13" rx="2" />
      <path d="M8 21h8M12 17v4" />
    </svg>
  );
}

export function CopyIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="9" y="9" width="11" height="11" rx="2" />
      <path d="M5 15H4.5A1.5 1.5 0 0 1 3 13.5V4.5A1.5 1.5 0 0 1 4.5 3h9A1.5 1.5 0 0 1 15 4.5V5" />
    </svg>
  );
}

export function CheckIcon({ size = 18, style, className }: IconProps) {
  return (
    <svg {...svgProps(size, style, className)}>
      <path d="m20 6-11 11-5-5" />
    </svg>
  );
}

/** Notification sound: a speaker with a wave. */
export function SoundIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M11 5 6 9H3v6h3l5 4V5Z" />
      <path d="M15.5 8.5a5 5 0 0 1 0 7" />
    </svg>
  );
}

export function UserIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2" />
      <circle cx="12" cy="7" r="4" />
    </svg>
  );
}

export function WaveformIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M4 10v4M8 6v12M12 3v18M16 7v10M20 10v4" />
    </svg>
  );
}

export function BotIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="3" y="11" width="18" height="10" rx="2" />
      <circle cx="12" cy="5" r="2" />
      <path d="M12 7v4" />
      <line x1="8" y1="16" x2="8.01" y2="16" />
      <line x1="16" y1="16" x2="16.01" y2="16" />
    </svg>
  );
}


export function CreditCardIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect x="2" y="5" width="20" height="14" rx="2" />
      <path d="M2 10h20" />
    </svg>
  );
}

export function ShieldIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" />
    </svg>
  );
}

export function ActivityIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <polyline points="22 12 18 12 15 21 9 3 6 12 2 12" />
    </svg>
  );
}

export function KeyIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <circle cx="7.5" cy="15.5" r="4.5" />
      <path d="m21 3-9.5 9.5" />
      <path d="m15.5 7.5 3 3" />
    </svg>
  );
}

export function PaletteIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <circle cx="13.5" cy="6.5" r=".5" fill="currentColor" />
      <circle cx="17.5" cy="10.5" r=".5" fill="currentColor" />
      <circle cx="8.5" cy="7.5" r=".5" fill="currentColor" />
      <circle cx="6.5" cy="12.5" r=".5" fill="currentColor" />
      <path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.926 0 1.648-.746 1.648-1.688 0-.437-.18-.835-.437-1.125-.29-.289-.438-.652-.438-1.125a1.64 1.64 0 0 1 1.668-1.668h1.996c3.051 0 5.555-2.503 5.555-5.554C21.965 6.012 17.461 2 12 2z" />
    </svg>
  );
}

export function ZapIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2" />
    </svg>
  );
}

export function WorkflowIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect width="8" height="8" x="3" y="3" rx="2" />
      <path d="M7 11v4a2 2 0 0 0 2 2h4" />
      <rect width="8" height="8" x="13" y="13" rx="2" />
    </svg>
  );
}

export function WrenchIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z" />
    </svg>
  );
}

export function FlaskIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="M10 2v7.527a2 2 0 0 1-.211.896L4.72 20.55a1 1 0 0 0 .9 1.45h12.76a1 1 0 0 0 .9-1.45l-5.069-10.127A2 2 0 0 1 14 9.527V2" />
      <path d="M8.5 2h7" />
      <path d="M7 16h10" />
    </svg>
  );
}

export function FilmIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <rect width="18" height="18" x="3" y="3" rx="2" />
      <path d="M7 3v18" />
      <path d="M3 7.5h4" />
      <path d="M3 12h18" />
      <path d="M3 16.5h4" />
      <path d="M17 3v18" />
      <path d="M17 7.5h4" />
      <path d="M17 16.5h4" />
    </svg>
  );
}

export function PackageIcon({ size = 18 }: IconProps) {
  return (
    <svg {...svgProps(size)}>
      <path d="m7.5 4.27 9 5.15" />
      <path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z" />
      <path d="m3.3 7 8.7 5 8.7-5" />
      <path d="M12 22V12" />
    </svg>
  );
}

export function CompassIcon({ size = 18, style, className }: IconProps) {
  return (
    <svg {...svgProps(size, style, className)}>
      <circle cx="12" cy="12" r="10" />
      <polygon points="16.24 7.76 14.12 14.12 7.76 16.24 9.88 9.88 16.24 7.76" />
    </svg>
  );
}

export function LightningIcon({ size = 18, style, className }: IconProps) {
  return (
    <svg {...svgProps(size, style, className)} fill="currentColor" stroke="none">
      <path d="M13 2 3 14h8l-1 8 11-12h-8l1-8Z" />
    </svg>
  );
}

export function ChevronsUpDownIcon({ size = 18, style, className }: IconProps) {
  return (
    <svg {...svgProps(size, style, className)}>
      <path d="m7 15 5 5 5-5" />
      <path d="m7 9 5-5 5 5" />
    </svg>
  );
}

export function SlashIcon({ size = 18, style, className }: IconProps) {
  return (
    <svg {...svgProps(size, style, className)}>
      <path d="M17 4 7 20" />
    </svg>
  );
}

export function ArrowUpIcon({ size = 18, style, className }: IconProps) {
  return (
    <svg {...svgProps(size, style, className)}>
      <path d="M12 19V5" />
      <path d="m5 12 7-7 7 7" />
    </svg>
  );
}

export function ModelSparkIcon({
  size = 14,
  color = "#D97757",
  style,
  className,
}: IconProps & { color?: string }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill={color}
      aria-hidden="true"
      className={className}
      style={{ display: "inline-block", verticalAlign: "middle", flexShrink: 0, ...style }}
    >
      <path d="m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z" />
    </svg>
  );
}
