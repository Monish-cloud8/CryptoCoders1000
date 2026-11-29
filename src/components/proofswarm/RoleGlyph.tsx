/**
 * Which agent this is, as a shape.
 *
 * Role is nominal data — a coordinator is not more or less than a scout — so
 * it gets a nominal channel. Shape is one; hue is another, but this app spends
 * hue on state, and a role that is green cannot help reading as "succeeded".
 * Luminance would be worse still: an ordered channel implies a rank that does
 * not exist.
 *
 * The four shapes come out of the mark. The coordinator is the hub — solid,
 * central, the one filled thing. The others are the satellites, differentiated
 * by outline: a square, a ring, a diamond. At 10px they are still
 * distinguishable when a hue at 10px on a dark ground often is not.
 *
 * Used identically on the rail, on the graph and in the chat feed, so the
 * shape is learned once.
 */

export type Role =
  | "coordinator"
  | "builder"
  | "scout"
  | "reviewer"
  | "planner"
  | "generalBuilder"
  | "agent"
  | "operator";

export const ROLE_SHAPES: Record<string, string> = {
  coordinator: "Filled circle",
  planner: "Filled circle",
  builder: "Square",
  generalBuilder: "Square",
  scout: "Ring",
  reviewer: "Diamond",
  agent: "Small circle",
  operator: "Filled circle",
};

export function normalizeRole(role: string): Role {
  if (role === "coordinator" || role === "planner" || role === "operator") return "coordinator";
  if (role === "builder" || role === "generalBuilder") return "builder";
  if (role === "scout") return "scout";
  if (role === "reviewer") return "reviewer";
  return "agent";
}

export function RoleGlyph({
  role,
  size = 12,
  className,
}: {
  role: Role | string;
  size?: number;
  className?: string;
}) {
  const norm = normalizeRole(role);
  return (
    <svg
      className={["roleglyph", className].filter(Boolean).join(" ")}
      viewBox="0 0 16 16"
      width={size}
      height={size}
      data-role={norm}
      aria-hidden="true"
      focusable="false"
    >
      {norm === "coordinator" || norm === "operator" ? (
        // The hub: the only solid shape, and the only one at full size.
        <circle cx="8" cy="8" r="6" />
      ) : norm === "builder" ? (
        <rect x="2.5" y="2.5" width="11" height="11" rx="1.5" />
      ) : norm === "scout" ? (
        <circle cx="8" cy="8" r="5" fill="none" strokeWidth="2" />
      ) : norm === "reviewer" ? (
        <path d="M8 1.5 14.5 8 8 14.5 1.5 8Z" fill="none" strokeWidth="2" />
      ) : (
        <circle cx="8" cy="8" r="3.5" />
      )}
    </svg>
  );
}

/**
 * The key, kept on screen rather than in a tooltip.
 *
 * A shape code has to be learnable, and a legend you have to hover for is one
 * you never read. It costs a 24px strip at the bottom of the board, which is
 * cheaper than a board you cannot decode.
 */
export function RoleLegend({ roles }: { roles: ReadonlyArray<Role> }) {
  return (
    <ul className="rolelegend" aria-label="What each shape means">
      {roles.map((role) => (
        <li key={role} className="rolelegend__item">
          <RoleGlyph role={role} size={10} />
          {role}
        </li>
      ))}
    </ul>
  );
}
