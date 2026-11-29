import { useCallback, useEffect, useRef, useState } from "react";
import { errorMessage, tokenActivity } from "../lib/api";
import type { TokenActivitySnapshot } from "../types";

export interface TokenActivityState {
  snapshot: TokenActivitySnapshot | null;
  loading: boolean;
  error: string | null;
  refresh: () => void;
}

/**
 * Owns the application-wide token snapshot. Mount this once in the shell so a
 * slow provider-history scan keeps its result when the user changes routes.
 * The first read is automatic; later reads are deliberately user initiated so
 * the dashboard never changes underneath someone while they are reading it.
 */
export function useTokenActivity(): TokenActivityState {
  const [snapshot, setSnapshot] = useState<TokenActivitySnapshot | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const mounted = useRef(true);
  const inFlight = useRef<Promise<void> | null>(null);

  const refresh = useCallback(() => {
    if (inFlight.current !== null) return;
    setLoading(true);
    setError(null);
    const request = tokenActivity()
      .then((next) => {
        if (mounted.current) setSnapshot(next);
      })
      .catch((cause: unknown) => {
        if (mounted.current) setError(errorMessage(cause));
      })
      .finally(() => {
        inFlight.current = null;
        if (mounted.current) setLoading(false);
      });
    inFlight.current = request;
  }, []);

  useEffect(() => {
    mounted.current = true;
    // Fetch once when the authenticated shell opens. Every subsequent fetch
    // must come from the Dashboard's explicit Refresh data action.
    refresh();
    return () => {
      mounted.current = false;
    };
  }, [refresh]);

  return { snapshot, loading, error, refresh };
}
