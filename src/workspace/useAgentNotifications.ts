/**
 * Watching every pane in every workspace for the moment it goes quiet.
 *
 * This lives above the routed views on purpose. The whole point is being told
 * about a workspace you are *not* looking at — a notification that only worked
 * for the pane already on screen would be pointless.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import { playDing, readNotificationSettings } from "./chime.ts";
import {
  QUIET_MS,
  addNotice,
  dismissNotice,
  emptyTiming,
  expireNotices,
  markAllRead as markAllReadNotices,
  markAnnounced,
  recordAutomatedPrompt,
  recordOutput,
  recordPrompt,
  shouldAnnounce,
  shouldAnnounceWaiting,
  shouldChimeForNotice,
  shouldNotifyTerminalTransition,
  unreadCount as countUnread,
  type FinishedNotice,
  type PaneTiming,
} from "./notifications.ts";
import { isSessionLive } from "./session.ts";
import type { RuntimeSessionsApi } from "./useRuntimeSessions";
import type { WorkspaceConfiguration } from "../types";

/** How often settled panes are looked for. Well under the quiet window. */
const SWEEP_MS = 2_000;
const NO_CONFIRMED_SWARM_PROMPTS: Readonly<Record<string, number | null>> = {};

export interface AgentNotificationsApi {
  notices: FinishedNotice[];
  /** Notices the operator has not seen yet — the bell's red dot. */
  unreadCount: number;
  /**
   * Increases once per arriving notice. The titlebar bell watches it and
   * shakes on every change, so a re-render is the whole signal.
   */
  bellPulse: number;
  announce: (notice: FinishedNotice) => void;
  dismiss: (id: string) => void;
  clear: () => void;
  /** Everything on the list becomes read; the red dot goes away. */
  markAllRead: () => void;
}

export function useAgentNotifications(
  runtime: RuntimeSessionsApi,
  configurations: readonly WorkspaceConfiguration[],
  /** The workspace on screen, so a notice can say whether it is elsewhere. */
  currentWorkspaceId: string | null,
  /** Rust-confirmed squad preamble dispatch time, keyed by terminal pane. */
  promptDispatchedAtByTerminal: Readonly<Record<string, number | null>> =
    NO_CONFIRMED_SWARM_PROMPTS,
): AgentNotificationsApi {
  const [notices, setNotices] = useState<FinishedNotice[]>([]);
  /** One increment per arriving notice, so the bell can shake on each one. */
  const [bellPulse, setBellPulse] = useState(0);
  const timings = useRef(new Map<string, PaneTiming>());
  const previousStatuses = useRef(new Map<string, string>());
  const lastChimeAt = useRef(0);
  const lastChimedEvent = useRef(new Map<string, number>());
  const mountedAt = useRef(Date.now());
  // Read by the sweep, which runs on an interval and would otherwise close
  // over whichever notice list existed when the interval was installed.
  const noticesRef = useRef<readonly FinishedNotice[]>(notices);
  noticesRef.current = notices;

  // Read inside the sweep rather than held in state: changing the preference
  // in Settings should take effect on the next chime, not on a remount.
  const lookup = useRef({
    configurations,
    currentWorkspaceId,
    promptDispatchedAtByTerminal,
  });
  lookup.current = {
    configurations,
    currentWorkspaceId,
    promptDispatchedAtByTerminal,
  };

  const chimeFor = useCallback((notice: FinishedNotice) => {
    const now = Date.now();
    const key = `${notice.terminalId}\u001f${notice.kind ?? "waiting"}`;
    const previous = lastChimedEvent.current.get(key) ?? 0;
    // Runtime and dashboard observe the same transition at different moments.
    // Keep one audible event even when the second representation arrives on
    // the next 1.5-second heartbeat.
    if (!shouldChimeForNotice(previous === 0 ? undefined : previous, now)) return;
    lastChimedEvent.current.set(key, now);
    if (now - lastChimeAt.current > 500) {
      playDing(readNotificationSettings());
      lastChimeAt.current = now;
    }
  }, []);

  /**
   * The one way a notice enters the list. Adds it, and bumps the bell pulse
   * so the titlebar bell shakes once per arrival — even when the sound
   * preference is off, since the shake is the visual half of the news.
   */
  const pushNotice = useCallback((notice: FinishedNotice) => {
    setNotices((current) => addNotice(current, notice));
    setBellPulse((count) => count + 1);
  }, []);

  const { byTerminal, subscribeOutput, lastSubmittedAt } = runtime;

  // Status events replace `byTerminal` even when the pane still owns the same
  // live session. Key the subscription effect by session identity instead of
  // that object: re-subscribing asks Rust for replay, and treating the replay as
  // fresh output postpones (or fabricates) the quiet-work notification.
  const liveForSubscription = Object.entries(byTerminal)
    .filter(([, record]) => isSessionLive(record.status))
    .map(([terminalId, record]) => ({
      terminalId,
      sessionId: record.id,
      startedAt: record.startedAt,
    }))
    .sort((left, right) => left.sessionId.localeCompare(right.sessionId));
  const liveSubscriptionKey = liveForSubscription
    .map(({ terminalId, sessionId, startedAt }) =>
      `${terminalId}\u001f${sessionId}\u001f${startedAt ?? ""}`,
    )
    .join("\u001e");
  const liveForSubscriptionRef = useRef(liveForSubscription);
  liveForSubscriptionRef.current = liveForSubscription;

  // One subscription per live session. Output is only observed for its
  // timing — not a byte of it is kept, which is what lets this watch sixteen
  // terminals without becoming a second copy of the scrollback.
  useEffect(() => {
    const unsubscribes = liveForSubscriptionRef.current.map((record) =>
      subscribeOutput(record.sessionId, () => {
        let current = timings.current.get(record.sessionId) ?? emptyTiming();
        const workspace = lookup.current.configurations.find((entry) =>
          entry.terminals.some(
            (terminal) => terminal.id === record.terminalId,
          ),
        );
        // ProofSwarm's mission is injected by Rust. Only its persisted
        // dispatch timestamp may arm the detector; session startup cannot.
        current = recordAutomatedPrompt(
          current,
          workspace?.productMode === "proofswarm"
            ? (lookup.current.promptDispatchedAtByTerminal[record.terminalId] ?? null)
            : null,
        );
        timings.current.set(
          record.sessionId,
          recordOutput(current, Date.now()),
        );
      }),
    );

    return () => {
      for (const unsubscribe of unsubscribes) unsubscribe();
    };
  }, [liveSubscriptionKey, subscribeOutput]);

  // The dashboard carrying the confirmed dispatch can arrive after the first
  // PTY output event. Arm from that durable timestamp as soon as it is known,
  // without waiting for another chunk that may never come.
  useEffect(() => {
    for (const [terminalId, record] of Object.entries(byTerminal)) {
      const dispatchedAt = promptDispatchedAtByTerminal[terminalId] ?? null;
      if (dispatchedAt === null) continue;
      const timing = timings.current.get(record.id) ?? emptyTiming();
      timings.current.set(record.id, recordAutomatedPrompt(timing, dispatchedAt));
    }
  }, [byTerminal, promptDispatchedAtByTerminal]);

  // A process that exits or fails may do so without a long final output burst.
  // Announce only transitions observed while this hook is mounted; restoring a
  // historical workspace must not replay old failures as new notifications.
  useEffect(() => {
    const now = Date.now();
    for (const [terminalId, record] of Object.entries(byTerminal)) {
      const previous = previousStatuses.current.get(record.id);
      previousStatuses.current.set(record.id, record.status);
      if (
        !shouldNotifyTerminalTransition(
          previous,
          record.status,
          record.completedAt,
          mountedAt.current,
        )
      ) continue;
      const workspace = configurations.find((entry) =>
        entry.terminals.some((terminal) => terminal.id === terminalId),
      );
      if (workspace?.productMode !== "proofswarm") continue;
      const pane = workspace.terminals.find((terminal) => terminal.id === terminalId);
      const notice: FinishedNotice = {
        id: `${record.id}:${record.status}`,
        terminalId,
        paneName: pane?.displayName ?? record.runtimeName,
        workspaceId: workspace.id,
        workspaceName: workspace.name,
        elsewhere: workspace.id !== currentWorkspaceId,
        // A runtime session reaching `completed` means the process exited, not
        // that the assignment succeeded — nothing has checked what it left.
        // Only FlagForge AI's own verification produces a `completed` notice.
        kind: record.status === "failed" ? "failed" : "ended",
        at: now,
      };
      pushNotice(notice);
      chimeFor(notice);
    }
    const known = new Set(Object.values(byTerminal).map((record) => record.id));
    for (const id of previousStatuses.current.keys()) {
      if (!known.has(id)) previousStatuses.current.delete(id);
    }
  }, [byTerminal, configurations, currentWorkspaceId, chimeFor, pushNotice]);

  useEffect(() => {
    const sweep = () => {
      const now = Date.now();
      const { configurations: saved, currentWorkspaceId: showing } =
        lookup.current;
      // A full grid settling together must not become sixteen simultaneous
      // chimes. One sweep is one event to hear.
      let settled: FinishedNotice | null = null;

      for (const [terminalId, record] of Object.entries(byTerminal)) {
        let timing = timings.current.get(record.id);
        if (timing === undefined) continue;

        // Arm the pane if the user has submitted to it since the last sweep.
        // Recorded with the moment they submitted, not the moment the sweep
        // noticed, so being up to two seconds late changes nothing.
        const submitted = lastSubmittedAt(record.id);
        if (submitted !== null) {
          timing = recordPrompt(timing, submitted);
          timings.current.set(record.id, timing);
        }

        if (!shouldAnnounce(timing, now)) continue;
        // The debt is settled either way: a pane the dashboard has already
        // explained must not keep re-qualifying on every later sweep.
        timings.current.set(record.id, markAnnounced(timing));
        if (!shouldAnnounceWaiting(noticesRef.current, terminalId)) continue;

        // Named from the saved workspace rather than from the session, so the
        // toast says what the sidebar says.
        const workspace = saved.find((entry) =>
          entry.terminals.some((terminal) => terminal.id === terminalId),
        );
        if (workspace === undefined) continue;
        const pane = workspace.terminals.find(
          (terminal) => terminal.id === terminalId,
        );

        const notice: FinishedNotice = {
          id: record.id,
          terminalId,
          paneName: pane?.displayName ?? record.runtimeName,
          workspaceId: workspace.id,
          workspaceName: workspace.name,
          elsewhere: workspace.id !== showing,
          at: now,
        };

        pushNotice(notice);
        settled = notice;
      }
      // Through the same guard every other notice uses, so this cannot chime
      // over a toast the dashboard just chimed for.
      if (settled !== null) chimeFor(settled);
    };

    const timer = setInterval(sweep, SWEEP_MS);
    return () => clearInterval(timer);
  }, [byTerminal, lastSubmittedAt, chimeFor, pushNotice]);

  // A session that ends stops being watched, and its timing goes with it.
  useEffect(() => {
    const live = new Set(
      Object.values(byTerminal)
        .filter((record) => isSessionLive(record.status))
        .map((record) => record.id),
    );
    for (const id of [...timings.current.keys()]) {
      if (!live.has(id)) timings.current.delete(id);
    }
  }, [byTerminal]);

  // Transient notices clear themselves; persistent app errors stay available
  // until dismissed from the bell.
  //
  // An interval, not a timeout keyed on the list. The sweep runs every
  // `QUIET_MS` against a cutoff three times that, so the first few passes
  // expire nothing and `expireNotices` returns the same array — which is what
  // a one-shot timeout keyed on `[notices]` needs to re-arm itself, and never
  // got. Every toast stayed on screen for the rest of the session, and a stale
  // one then silenced its pane's quiet sweep permanently through
  // `shouldAnnounceWaiting`. The dependency is the emptiness of the list, so
  // the interval is installed once and torn down when the last notice goes.
  const idle = notices.length === 0;
  useEffect(() => {
    if (idle) return;
    const timer = setInterval(() => {
      const cutoff = Date.now() - QUIET_MS * 3;
      setNotices((current) => expireNotices(current, cutoff));
    }, QUIET_MS);
    return () => clearInterval(timer);
  }, [idle]);

  return {
    notices,
    unreadCount: countUnread(notices),
    bellPulse,
    announce: useCallback((notice: FinishedNotice) => {
      pushNotice(notice);
      chimeFor(notice);
    }, [chimeFor, pushNotice]),
    dismiss: useCallback(
      (id: string) => setNotices((current) => dismissNotice(current, id)),
      [],
    ),
    clear: useCallback(() => setNotices([]), []),
    markAllRead: useCallback(
      () => setNotices((current) => markAllReadNotices(current)),
      [],
    ),
  };
}
