import "./AgentAvatar.css";
import { agentPortraitIndex } from "../workspace/agentPersonas";

/** Original FlagForge AI faces: a soft tile resting on a second, offset tile. */
const PORTRAITS = [
  { color: "teal", fill: "#12C8B0", edge: "#0B9184", shape: "M32 6C47 6 56 16 56 30C56 45 47 54 32 54C17 54 8 45 8 30C8 16 17 6 32 6Z" },
  { color: "pink", fill: "#F72E96", edge: "#B31F71", shape: "M22 8H42C51 8 57 15 57 24V36C57 47 48 54 36 54H25C14 54 7 46 7 35V26C7 16 13 8 22 8Z" },
  { color: "orange", fill: "#FF8C25", edge: "#CA5D18", shape: "M28 6C31 4 35 4 38 6L52 15C56 17 58 21 57 26L55 41C54 47 50 51 44 52L26 55C20 56 15 53 12 48L6 34C4 29 5 24 9 20L22 9Z" },
  { color: "violet", fill: "#9860FF", edge: "#653DD0", shape: "M29 6C40 3 50 10 53 21L57 34C59 44 52 53 42 54L24 55C13 55 6 47 7 37L9 24C10 14 18 8 29 6Z" },
  { color: "blue", fill: "#3883FF", edge: "#2257BF", shape: "M19 8H44C52 8 56 13 56 21V40C56 49 50 54 42 54H21C12 54 7 48 7 40V22C7 13 11 8 19 8Z" },
  { color: "coral", fill: "#FF5363", edge: "#C42F45", shape: "M29 6C43 3 55 12 57 26C59 40 50 51 37 54C23 58 10 50 7 37C4 23 14 9 29 6Z" },
  // Flagsmith persona only: a deep-purple pennant (a flag with a notched fly), distinct from Iris's violet.
  { color: "purple", fill: "#7B3FE4", edge: "#4E1FAF", shape: "M16 6H49C53 6 56 9 56 13L49 30L56 47C56 51 53 54 49 54H16C10 54 7 51 7 45V15C7 9 10 6 16 6Z" },
] as const;

type AgentAvatarProps = {
  /** A saved agent ID or Swarm handle, never the editable display name. */
  identity?: string | null;
  personaId?: string | null;
  size?: number;
};

export function AgentAvatar({ identity, personaId, size = 28 }: AgentAvatarProps) {
  // Deterministic in both apps and during server rendering. Existing agents
  // need no avatar field, storage migration, image fetch, or loading fallback.
  const portrait = PORTRAITS[agentPortraitIndex(identity, personaId)];

  return (
    <svg
      className="agent-avatar"
      data-agent-avatar={portrait.color}
      width={size}
      height={size}
      viewBox="0 0 64 64"
      fill="none"
      aria-hidden="true"
      focusable="false"
      style={{ width: size, height: size, flexShrink: 0 }}
    >
      <path d={portrait.shape} fill={portrait.edge} transform="translate(0 4)" />
      <path d={portrait.shape} fill={portrait.fill} />
      <g fill="#13151C">
        <rect x="21" y="23" width="7" height="12" rx="3.5" />
        <rect x="37" y="21" width="7" height="12" rx="3.5" />
      </g>
      <path d="M29 41Q33 44 37 40" stroke="#13151C" strokeWidth="2.5" strokeLinecap="round" />
    </svg>
  );
}
