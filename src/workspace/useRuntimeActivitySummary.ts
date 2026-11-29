import { useEffect, useRef, useState } from "react";
import {
  cachedRuntimeActivitySummary,
  requestRuntimeActivitySummary,
} from "./runtimeActivitySummary";

type RuntimeActivitySummaryOptions = {
  sessionId: string;
  prompt: string | null;
  providerId: string | null;
  enabled: boolean;
};

/**
 * Generates a pane label once for the submitted prompt. Terminal output is
 * deliberately not a dependency: the label describes the user's requested
 * work, not whichever sub-step the provider happens to be printing now.
 */
export function useRuntimeActivitySummary({
  sessionId,
  prompt,
  providerId,
  enabled,
}: RuntimeActivitySummaryOptions): string | null {
  const [summary, setSummary] = useState<{
    sessionId: string;
    prompt: string;
    text: string;
  } | null>(null);
  const mounted = useRef(true);
  const requestedFor = useRef<{ sessionId: string; prompt: string } | null>(
    null,
  );

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    const request = requestedFor.current;
    const samePrompt =
      request !== null &&
      request.sessionId === sessionId &&
      request.prompt === prompt;
    if (!samePrompt) {
      requestedFor.current = null;
      setSummary(null);
    }
    if (
      !enabled ||
      providerId === null ||
      prompt === null ||
      prompt.trim() === ""
    ) {
      return;
    }
    const cached = cachedRuntimeActivitySummary(sessionId, prompt);
    if (cached !== null) {
      requestedFor.current = { sessionId, prompt };
      setSummary({ sessionId, prompt, text: cached });
      return;
    }
    // The provider is captured when this prompt is first submitted. A later
    // Settings change must not rewrite the label for an already-running task.
    if (requestedFor.current !== null) return;
    requestedFor.current = { sessionId, prompt };

    void requestRuntimeActivitySummary(sessionId, prompt, providerId).then(
      (next) => {
        const current = requestedFor.current;
        if (
          mounted.current &&
          current !== null &&
          current.sessionId === sessionId &&
          current.prompt === prompt &&
          next !== null
        ) {
          setSummary({ sessionId, prompt, text: next });
        }
      },
    );
  }, [enabled, prompt, providerId, sessionId]);

  return enabled && summary?.sessionId === sessionId && summary.prompt === prompt
    ? summary.text
    : null;
}
