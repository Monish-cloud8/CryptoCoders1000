export type ProductRoute =
  | { mode: "home" }
  | { mode: "dashboard" }
  | { mode: "updates" }
  | { mode: "release" }
  | { mode: "agent" }
  | { mode: "proofspace"; workspaceId: string | null }
  | { mode: "proofswarm"; swarmId: string | null }
  | { mode: "routines" }
  | { mode: "skills" }
  | { mode: "plugins" }
  | { mode: "proofcheck" }
  | { mode: "account" };

export const LAST_ROUTE_KEY = "proofstack:last-route";

function segment(value: string | undefined): string | null {
  if (value === undefined || value.length === 0) return null;
  try {
    return decodeURIComponent(value);
  } catch {
    return null;
  }
}

/**
 * The route an unknown or empty path lands on.
 *
 * There is no launcher to fall back to any more — the titlebar's product
 * switcher is the top of the app — so an address the app does not recognise
 * opens ProofSpace's own surface, the same place a fresh launch starts.
 */
const DEFAULT_ROUTE: ProductRoute = { mode: "proofspace", workspaceId: null };

export function parseProductRoute(pathname: string): ProductRoute {
  const parts = pathname.split("/").filter(Boolean);
  if (parts[0] === "release") return { mode: "release" };
  if (parts[0] === "dashboard") {
    return { mode: "dashboard" };
  }
  if (parts[0] === "updates") {
    return { mode: "updates" };
  }
  if (parts[0] === "agent") {
    return { mode: "agent" };
  }
  if (parts[0] === "proofspace") {
    return { mode: "proofspace", workspaceId: segment(parts[1]) };
  }
  if (parts[0] === "proofswarm") {
    return { mode: "proofswarm", swarmId: segment(parts[1]) };
  }
  if (parts[0] === "routines") {
    return { mode: "routines" };
  }
  if (parts[0] === "skills") {
    return { mode: "skills" };
  }
  if (parts[0] === "plugins") {
    return { mode: "plugins" };
  }
  if (parts[0] === "proofcheck") {
    return { mode: "proofcheck" };
  }
  if (parts[0] === "account") {
    return { mode: "account" };
  }
  return DEFAULT_ROUTE;
}

export function productRoutePath(route: ProductRoute): string {
  if (route.mode === "release") return "/release";
  if (route.mode === "home") return "/";
  if (route.mode === "dashboard") return "/dashboard";
  if (route.mode === "updates") return "/updates";
  if (route.mode === "agent") return "/agent";
  if (route.mode === "routines") return "/routines";
  if (route.mode === "skills") return "/skills";
  if (route.mode === "plugins") return "/plugins";
  if (route.mode === "proofcheck") return "/proofcheck";
  if (route.mode === "account") return "/account";
  const id = route.mode === "proofspace" ? route.workspaceId : route.swarmId;
  return `/${route.mode}${id === null ? "" : `/${encodeURIComponent(id)}`}`;
}

export interface ProductNavigationPort {
  writeHistory: (path: string, replace: boolean) => void;
  persist: (key: string, path: string) => void;
}

/** Route changes have no terminal/process capability, so sessions stay owned by Rust. */
export function commitProductRoute(
  route: ProductRoute,
  port: ProductNavigationPort,
  replace = false,
): ProductRoute {
  const path = productRoutePath(route);
  port.writeHistory(path, replace);
  port.persist(LAST_ROUTE_KEY, path);
  return route;
}

/**
 * Whether the open workspace should render, rather than the setup wizard.
 *
 * The wizard is a full-screen destination reached with no workspace id, but a
 * workspace stays selected while you are in it — so the route alone is not
 * enough. Without the `view` half, every "new workspace" entry point left the
 * already-open workspace on screen and no second one could ever be created.
 */
export function showsOpenWorkspace(
  route: ProductRoute,
  hasSelectedProject: boolean,
  view: string,
): boolean {
  return route.mode === "proofspace" && hasSelectedProject && view !== "setup";
}

/**
 * Whether deleting a workspace should return to the launcher.
 *
 * True only for the workspace you are currently inside: it has just stopped
 * existing, and the route that names it would otherwise render an open grid
 * with no configuration behind it — every pane empty, every action dead.
 *
 * False for every other row in the sidebar. Deleting a workspace you are not
 * in is bookkeeping, and yanking someone out of the work they *are* doing to
 * confirm it would be a worse bug than the one this fixes.
 */
export function leavesRouteOrphaned(
  route: ProductRoute,
  deletedId: string,
): boolean {
  if (route.mode === "proofspace") return route.workspaceId === deletedId;
  if (route.mode === "proofswarm") return route.swarmId === deletedId;
  return false;
}

/** App restart begins at ProofSpace; a saved route restores mode and record. */
export function restoredProductRoute(
  pathname: string,
  savedPath: string | null,
): ProductRoute {
  if (pathname !== "/") return parseProductRoute(pathname);
  if (
    savedPath?.startsWith("/agent") ||
    savedPath?.startsWith("/release") ||
    savedPath?.startsWith("/dashboard") ||
    savedPath?.startsWith("/updates") ||
    savedPath?.startsWith("/proofspace") ||
    savedPath?.startsWith("/proofswarm") ||
    savedPath?.startsWith("/routines") ||
    savedPath?.startsWith("/skills") ||
    savedPath?.startsWith("/plugins") ||
    savedPath?.startsWith("/proofcheck") ||
    savedPath?.startsWith("/account")
  ) {
    return parseProductRoute(savedPath);
  }
  return DEFAULT_ROUTE;
}
