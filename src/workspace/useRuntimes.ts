/**
 * Which coding-agent CLIs are installed, detected once at start-up and again
 * whenever the user asks. One machine roster feeds both Settings and the
 * workspace panes; Settings can explicitly opt a discovered CLI in as the
 * default summarizer.
 *
 * Detection returns two kinds of entry. *Known agents* come from the compiled
 * manifest and are what every surface offers by default. *Discovered* CLIs are
 * anything else the machine scan found on this machine: launchable, but claimed
 * by nothing, so they are kept separate and only ever offered where an operator
 * explicitly picks one (Settings or the swarm). Splitting them here means no
 * surface that used to list known agents is suddenly flooded with five hundred
 * executables.
 */

import { useCallback, useEffect, useMemo, useState } from "react";
import { detectRuntimes, errorMessage } from "../lib/api";
import type { RuntimeDetection } from "../types";

export interface RuntimesState {
  /** Null until the first detection finishes — never an empty stand-in. */
  runtimes: RuntimeDetection[] | null;
  /** Executables the machine scan found that no manifest claims. */
  discovered: RuntimeDetection[] | null;
  /** Known agents and discovered CLIs together, for the swarm. */
  all: RuntimeDetection[] | null;
  loading: boolean;
  error: string | null;
  refresh: () => void;
  /**
   * Adopts detection Rust has already produced. Configuring an agent returns
   * the machine as it is after the change, so publishing that costs nothing
   * and closes the window where the list would disagree with what would run.
   */
  replace: (runtimes: RuntimeDetection[]) => void;
}

export function useRuntimes(): RuntimesState {
  const [all, setAll] = useState<RuntimeDetection[] | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(() => {
    setLoading(true);
    setError(null);
    detectRuntimes()
      .then(setAll)
      .catch((cause: unknown) => setError(errorMessage(cause)))
      .finally(() => setLoading(false));
  }, []);

  useEffect(refresh, [refresh]);

  const runtimes = useMemo(
    () => (all === null ? null : all.filter((entry) => !entry.discovered)),
    [all],
  );
  const discovered = useMemo(
    () => (all === null ? null : all.filter((entry) => entry.discovered)),
    [all],
  );

  return { runtimes, discovered, all, loading, error, refresh, replace: setAll };
}
