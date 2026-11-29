/**
 * Keeps ProofSwarm's Rust heartbeat alive independently of the routed view.
 *
 * Advancing is operational work: it dispatches preambles, delivers queued
 * messages, parses output, and reconciles exits. Owning that loop from the
 * mounted workspace made navigation pause the agents themselves. This hook is
 * mounted at the application shell and advances every swarm the foreground is
 * not advancing itself.
 *
 * The invariant is "never nobody", not "at most one". A brief overlap costs
 * nothing — Rust serialises the whole pass under one lock, and dispatch,
 * delivery and parsing are each guarded by their own persisted marker inside
 * it — whereas a gap means an agent sits unbriefed and a message sits
 * undelivered for as long as it lasts. So the foreground only claims a swarm
 * once its own loop is genuinely running.
 */

import { useEffect, useRef } from "react";
import { advanceSwarm, getSwarmDashboard } from "../lib/api.ts";
import { backgroundSwarmIds, shouldAdvanceSwarm } from "./swarm.ts";
import { usePageVisibility } from "./usePageVisibility.ts";
import type { SwarmDashboard, WorkspaceConfiguration } from "../types";

/** Visible polling keeps delivery responsive without refreshing twice a second. */
const HEARTBEAT_MS = 2_000;
/** A hidden window still advances agents, but does not compete for render time. */
const HIDDEN_HEARTBEAT_MS = 5_000;
const ERROR_RETRY_MS = 6_000;
/** Consecutive failures before a background swarm is reported as stalled. */
export const HEARTBEAT_FAILURES_BEFORE_REPORTING = 4;

export function useSwarmHeartbeat(
  configurations: readonly WorkspaceConfiguration[],
  foregroundId: string | null,
  onDashboard: (workspaceId: string, dashboard: SwarmDashboard) => void,
  /** Called once, when a swarm crosses from retrying into genuinely stalled. */
  onStalled: (workspaceId: string, cause: unknown) => void,
): void {
  const pageVisible = usePageVisibility();
  const callbacks = useRef({ onDashboard, onStalled });
  callbacks.current = { onDashboard, onStalled };
  const known = useRef(new Map<string, SwarmDashboard>());
  const failures = useRef(new Map<string, number>());
  /** When each failing swarm may next be tried, so one cannot slow the others. */
  const nextAttempt = useRef(new Map<string, number>());
  const ids = backgroundSwarmIds(configurations, foregroundId);
  const key = ids.join("\u001f");

  useEffect(() => {
    const allowed = new Set(ids);
    for (const id of known.current.keys()) {
      if (!allowed.has(id)) known.current.delete(id);
    }
    for (const id of failures.current.keys()) {
      if (!allowed.has(id)) failures.current.delete(id);
    }
    for (const id of nextAttempt.current.keys()) {
      if (!allowed.has(id)) nextAttempt.current.delete(id);
    }
    if (ids.length === 0) return;

    let cancelled = false;
    let timer = 0;
    let running = false;
    const heartbeatMs = pageVisible ? HEARTBEAT_MS : HIDDEN_HEARTBEAT_MS;

    const schedule = (delay: number) => {
      timer = window.setTimeout(tick, delay);
    };

    const advanceOne = async (workspaceId: string): Promise<boolean> => {
      try {
        let dashboard = known.current.get(workspaceId);
        const hadKnownDashboard = dashboard !== undefined;
        // A swarm that will never advance again — never launched, or already
        // closed — still needs its first read, but re-publishing that same
        // dashboard every 2 seconds re-rendered the whole application for the
        // life of the session. Read it once, then leave it alone.
        if (dashboard !== undefined && !shouldAdvanceSwarm(dashboard)) return true;
        if (dashboard === undefined) {
          dashboard = await getSwarmDashboard(workspaceId);
        }
        if (shouldAdvanceSwarm(dashboard)) {
          const next = await advanceSwarm(workspaceId);
          // Rust returns null for a pass that found no new state. Keep the
          // cached dashboard and, once it has been published once, avoid
          // waking the whole React tree for that no-op.
          if (next === null) {
            failures.current.delete(workspaceId);
            if (hadKnownDashboard) return true;
          } else {
            dashboard = next;
          }
        }
        if (cancelled) return true;
        failures.current.delete(workspaceId);
        known.current.set(workspaceId, dashboard);
        callbacks.current.onDashboard(workspaceId, dashboard);
        return true;
      } catch (cause: unknown) {
        if (cancelled) return true;
        const count = (failures.current.get(workspaceId) ?? 0) + 1;
        failures.current.set(workspaceId, count);
        // Reported once, at the threshold. Retrying forever behind a console
        // line nobody can see meant a stalled swarm looked healthy in the
        // sidebar while nothing was being dispatched or delivered.
        if (count === HEARTBEAT_FAILURES_BEFORE_REPORTING) {
          callbacks.current.onStalled(workspaceId, cause);
        }
        return false;
      }
    };

    const tick = () => {
      if (cancelled || running) return;
      running = true;
      void (async () => {
        // Sequential, because Rust serialises the passes anyway: each one holds
        // the workspace lock for its duration, so issuing them together only
        // queues them. The pace is set by whether *any* swarm is currently
        // failing, and a swarm that is failing is skipped on most ticks rather
        // than slowing the healthy ones — `nextAttempt` is per swarm.
        let healthy = true;
        for (const workspaceId of ids) {
          if (cancelled) break;
          const due = nextAttempt.current.get(workspaceId) ?? 0;
          if (Date.now() < due) {
            healthy = false;
            continue;
          }
          const ok = await advanceOne(workspaceId);
          if (ok) {
            nextAttempt.current.delete(workspaceId);
          } else {
            healthy = false;
            nextAttempt.current.set(workspaceId, Date.now() + ERROR_RETRY_MS);
          }
        }
        return healthy;
      })()
        .then((healthy) => {
          running = false;
          // The healthy swarms keep the fast cadence either way; a failing
          // one is held off by its own `nextAttempt` rather than by the clock.
          void healthy;
          if (!cancelled) schedule(heartbeatMs);
        })
        .catch(() => {
          // Nothing below throws today, but a heartbeat that stops because one
          // callback did would silently leave every swarm advanced by nobody.
          running = false;
          if (!cancelled) schedule(ERROR_RETRY_MS);
        });
    };

    tick();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
    // The sorted identity key is the operational dependency. Callback changes
    // are read through refs and cannot restart an in-flight heartbeat.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, pageVisible]);
}
