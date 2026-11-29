import { useEffect, useRef, useState } from "react";
import { onTerminalActivity, terminalActivity } from "../lib/api";
import type { TerminalActivitySnapshot } from "../types";
import { activityBelongsToSession, activityForSession } from "./terminalActivity";

/**
 * One exact session's activity stream. The Tauri event is global, but the
 * session id check is deliberately kept at this boundary so panes cannot
 * render one another's file events.
 */
export function useTerminalActivity(
  sessionId: string | null,
): TerminalActivitySnapshot | null {
  const [activity, setActivity] = useState<TerminalActivitySnapshot | null>(
    null,
  );

  useEffect(() => {
    let alive = true;
    let unlisten: (() => void) | null = null;
    setActivity(null);

    if (sessionId === null) {
      return () => {
        alive = false;
      };
    }

    const accept = (next: TerminalActivitySnapshot) => {
      if (!alive || !activityBelongsToSession(next, sessionId)) return;
      setActivity((current) =>
        current === null || next.revision >= current.revision ? next : current,
      );
    };

    const connect = async () => {
      // Subscribe before reading the snapshot. If a write lands during the
      // read, revision ordering keeps the newer live event in the UI.
      const listener = await onTerminalActivity(accept).catch(() => null);
      if (!alive) {
        listener?.();
        return;
      }
      unlisten = listener;

      const initial = await terminalActivity(sessionId).catch(() => null);
      if (initial !== null) accept(initial);
    };
    void connect();

    return () => {
      alive = false;
      unlisten?.();
    };
  }, [sessionId]);

  // Effects clear state after render. Guard synchronously as well so changing
  // the selected session cannot paint the previous session for one frame.
  return activityForSession(activity, sessionId);
}

/**
 * The World needs only command state. Keep one listener and retain only that
 * small projection; file/timeline updates must not repaint the entire squad.
 * Revision ordering still protects the subscribe-before-snapshot race.
 */
export function useTerminalCommandStatuses(
  sessionIds: readonly string[],
): Readonly<Record<string, Pick<TerminalActivitySnapshot, "currentCommandStatus">>> {
  const sessionKey = [...new Set(sessionIds)].sort().join("\u001f");
  const [activities, setActivities] = useState<Record<string, Pick<TerminalActivitySnapshot, "currentCommandStatus">>>({});
  const revisions = useRef(new Map<string, number>());

  useEffect(() => {
    let alive = true;
    let unlisten: (() => void) | null = null;
    const ids = sessionKey.length === 0 ? [] : sessionKey.split("\u001f");
    const activeIds = new Set(ids);
    for (const id of revisions.current.keys()) {
      if (!activeIds.has(id)) revisions.current.delete(id);
    }

    setActivities((current) => {
      const next = Object.fromEntries(
        Object.entries(current).filter(([id]) => activeIds.has(id)),
      );
      return Object.keys(next).length === Object.keys(current).length ? current : next;
    });

    if (ids.length === 0) {
      return () => {
        alive = false;
      };
    }

    const accept = (next: TerminalActivitySnapshot) => {
      if (!alive || !activeIds.has(next.sessionId)) return;
      const revision = revisions.current.get(next.sessionId);
      if (revision !== undefined && next.revision <= revision) return;
      revisions.current.set(next.sessionId, next.revision);
      setActivities((current) => {
        const previous = current[next.sessionId];
        if (previous?.currentCommandStatus === next.currentCommandStatus) return current;
        return { ...current, [next.sessionId]: { currentCommandStatus: next.currentCommandStatus } };
      });
    };

    const connect = async () => {
      const listener = await onTerminalActivity(accept).catch(() => null);
      if (!alive) {
        listener?.();
        return;
      }
      unlisten = listener;

      const initial = await Promise.all(
        ids.map((id) => terminalActivity(id).catch(() => null)),
      );
      for (const snapshot of initial) {
        if (snapshot !== null) accept(snapshot);
      }
    };
    void connect();

    return () => {
      alive = false;
      unlisten?.();
    };
  }, [sessionKey]);

  return activities;
}
