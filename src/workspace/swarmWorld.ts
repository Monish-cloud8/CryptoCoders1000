import type {
  RuntimeSessionStatus,
  SwarmAgentStatus,
  TerminalActivitySnapshot,
} from "../types";
import { QUIET_MS } from "./notifications.ts";

export const MAX_SWARM_WORLD_AGENTS = 15;

export interface SwarmWorldStation {
  index: number;
  angle: number;
  monitor: readonly [number, number];
  avatar: readonly [number, number];
  chair: readonly [number, number];
}

export interface SwarmWorldLayout {
  count: number;
  tableRadius: number;
  roomHalfSize: number;
  stations: SwarmWorldStation[];
}

export interface SwarmWorldCameraPlan {
  targetHeight: number;
  followDistance: number;
  minDistance: number;
  maxDistance: number;
  overviewDistance: number;
}

export interface SwarmWorldMovementBounds {
  minX: number;
  maxX: number;
  minZ: number;
  maxZ: number;
  tableExclusionRadius: number;
}

/**
 * Where a focused agent stands after leaving its chair.
 *
 * There is intentionally not enough radial room to walk straight toward the
 * table: the seated avatar is only 0.38 m outside the tabletop. A straight
 * forward step either leaves the body inside the chair or pushes it through the
 * desk. Step diagonally instead — a little toward the table and almost one metre
 * around the ring — so the full chibi body clears the chair seat/arms while
 * remaining outside the tabletop.
 */
export function swarmWorldStandingPosition(
  station: SwarmWorldStation,
): readonly [number, number] {
  const outwardX = station.chair[0] - station.avatar[0];
  const outwardZ = station.chair[1] - station.avatar[1];
  const length = Math.max(0.001, Math.hypot(outwardX, outwardZ));
  const unitOutwardX = outwardX / length;
  const unitOutwardZ = outwardZ / length;
  const unitInwardX = -unitOutwardX;
  const unitInwardZ = -unitOutwardZ;
  // Clockwise tangent around the collaboration table. Only one agent can be
  // focused at once, so this deterministic side-step cannot create focused
  // agent-to-agent collisions even at the 15-agent layout ceiling.
  const tangentX = unitOutwardZ;
  const tangentZ = -unitOutwardX;
  const inwardStep = 0.12;
  const sideStep = 0.95;
  return [
    station.avatar[0] + unitInwardX * inwardStep + tangentX * sideStep,
    station.avatar[1] + unitInwardZ * inwardStep + tangentZ * sideStep,
  ] as const;
}

export function swarmWorldOperatorSpawn(layout: SwarmWorldLayout): readonly [number, number] {
  const exclusionRadius = layout.tableRadius + 1.15;
  const preferredRadius = Math.min(6.2, layout.tableRadius + 1.85);
  return [0, -Math.max(exclusionRadius + 0.45, preferredRadius)] as const;
}

/**
 * A deterministic radial layout for the operations floor.
 *
 * The circle expands with the real squad instead of switching to rows, so the
 * table stays one shared object and adjacent chairs/monitors keep useful space
 * at the 15-agent ceiling. The first roster entry is placed toward the camera;
 * direct squads put their coordinator first, which gives the lead a stable
 * visual anchor without inventing another hierarchy.
 */
export function swarmWorldLayout(agentCount: number): SwarmWorldLayout {
  const count = Math.max(0, Math.min(MAX_SWARM_WORLD_AGENTS, Math.floor(agentCount)));
  if (count === 0) {
    return { count, tableRadius: 2.4, roomHalfSize: 11.6, stations: [] };
  }

  const tableRadius = Math.min(4.65, 2.4 + (count - 1) * 0.16);
  const monitorRadius = tableRadius - 0.38;
  // Pull the worker and chair ring closer to the shared desk so their hands can
  // actually reach the keyboard without the station hanging over the rim.
  const avatarRadius = tableRadius + 0.38;
  const chairRadius = tableRadius + 0.68;
  // The authored office floor is much larger than the collaboration table.
  // Keep the live table compact while exposing the surrounding lounges/pods as
  // real walkable space instead of trapping the player in the old 6.6-unit box.
  const roomHalfSize = Math.max(11.6, chairRadius + 4.6);

  const stations = Array.from({ length: count }, (_, index) => {
    const angle = Math.PI / 2 + (index / count) * Math.PI * 2;
    const point = (radius: number): readonly [number, number] => [
      Math.cos(angle) * radius,
      Math.sin(angle) * radius,
    ];
    return {
      index,
      angle,
      monitor: point(monitorRadius),
      avatar: point(avatarRadius),
      chair: point(chairRadius),
    };
  });

  return { count, tableRadius, roomHalfSize, stations };
}

/**
 * Camera distances are derived from the actual collaboration radius instead of
 * a fixed Z position. This keeps the player visible in third-person and leaves
 * enough padding for the full circular table and labels at 5, 10, and 15 agents.
 */
export function swarmWorldCameraPlan(layout: SwarmWorldLayout): SwarmWorldCameraPlan {
  const contentRadius = layout.tableRadius + 2.35;
  const followDistance = Math.max(7.8, contentRadius * 1.18);
  return {
    targetHeight: 1.22,
    followDistance,
    minDistance: Math.max(4.8, contentRadius * 0.72),
    maxDistance: Math.max(15.0, contentRadius * 2.25),
    overviewDistance: Math.max(13.5, contentRadius * 1.9),
  };
}

/**
 * Walkable bounds track the authored office rather than the live table size.
 * The back edge stops just in front of the display wall while the side/front
 * edges expose the decorative work areas that were previously unreachable.
 */
export function swarmWorldMovementBounds(layout: SwarmWorldLayout): SwarmWorldMovementBounds {
  return {
    minX: -(layout.roomHalfSize + 0.8),
    maxX: layout.roomHalfSize + 0.8,
    minZ: -(layout.roomHalfSize - 1.4),
    maxZ: layout.roomHalfSize - 0.8,
    // Collide with the physical tabletop, not the entire chair/agent ring, so
    // the operator can walk up beside agents and around the collaboration area.
    tableExclusionRadius: layout.tableRadius + 0.35,
  };
}

/**
 * The durable swarm status owns work semantics, but a terminal lifecycle is
 * authoritative about whether the process behind that worker still exists.
 * This prevents the World from painting a dead pane as "working" while the
 * Terminals tab already knows that session stopped or disappeared.
 */
export function swarmWorldRuntimeStatus(
  agentStatus: SwarmAgentStatus,
  sessionStatus: RuntimeSessionStatus | null,
  hadRuntimeSession: boolean,
): SwarmAgentStatus {
  if (!hadRuntimeSession) return agentStatus;
  if (sessionStatus === null || sessionStatus === "completed") return "exited";
  if (sessionStatus === "failed") return "failed";
  if (sessionStatus === "stopped" || sessionStatus === "stopping") return "stopped";
  if (sessionStatus === "preparing" || sessionStatus === "starting") return "launching";
  if (sessionStatus === "waitingForConfirmation") {
    return agentStatus === "needs_login" || agentStatus === "needs_trust"
      ? agentStatus
      : "needs_permission";
  }
  return agentStatus;
}

/**
 * The durable swarm record says whether an assignment is in progress. The
 * World needs a stricter answer before it labels a character WORKING and plays
 * the typing animation: a live terminal alone is not evidence that work is
 * happening right now.
 *
 * The activity manager's process probe is the strongest positive signal we
 * have for a child command, while recent post-dispatch PTY output covers the
 * agent itself thinking/responding without launching one. If neither signal is
 * live, the World renders ready/idle rather than fabricating active work. This
 * is intentionally a display-only projection; callers must not persist the
 * downgrade back into the durable swarm record.
 */
export function swarmWorldActivityStatus(
  agentStatus: SwarmAgentStatus,
  sessionStatus: RuntimeSessionStatus | null,
  hadRuntimeSession: boolean,
  activity: Pick<TerminalActivitySnapshot, "currentCommandStatus"> | null,
  recentOutput: boolean,
): SwarmAgentStatus {
  const lifecycleStatus = swarmWorldRuntimeStatus(
    agentStatus,
    sessionStatus,
    hadRuntimeSession,
  );
  if (lifecycleStatus !== "working") return lifecycleStatus;
  if (
    sessionStatus === "running" &&
    (activity?.currentCommandStatus === "running" || recentOutput)
  ) {
    return "working";
  }
  return "ready";
}

/**
 * FlagForge AI's quiet-terminal detector already treats eight seconds without
 * PTY output as the point where a pane has settled and is waiting. Reuse the
 * same rule here, but only for output observed after the real swarm briefing
 * was dispatched. Startup banners therefore cannot make a World agent type.
 */
export function swarmWorldHasRecentOutput(
  promptDispatchedAt: number | null,
  lastActivityAt: number,
  now: number,
): boolean {
  if (promptDispatchedAt === null || lastActivityAt < promptDispatchedAt) return false;
  if (lastActivityAt > now) return false;
  return now - lastActivityAt < QUIET_MS;
}

/** The name shown inside the room must come from the active workspace root. */
export function projectFolderName(canonicalPath: string, fallback: string): string {
  const cleaned = canonicalPath.trim().replace(/[\\/]+$/, "");
  const parts = cleaned.split(/[\\/]/).filter(Boolean);
  const folder = parts[parts.length - 1]?.trim();
  if (folder) return folder;
  const safeFallback = fallback.trim();
  return safeFallback || "FlagForge AI Project";
}
