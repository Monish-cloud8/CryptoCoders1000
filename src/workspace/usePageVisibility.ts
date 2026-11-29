import { useEffect, useState } from "react";

/**
 * Whether the app's document is currently visible.
 *
 * Desktop windows are often left open behind another app. Components that
 * only draw clocks or animation do not need to spend renderer time while that
 * document is hidden, but operational heartbeats still run at a slower pace.
 */
export function usePageVisibility(): boolean {
  const [visible, setVisible] = useState(
    () => typeof document === "undefined" || document.visibilityState === "visible",
  );

  useEffect(() => {
    const sync = () => setVisible(document.visibilityState === "visible");
    document.addEventListener("visibilitychange", sync);
    sync();
    return () => document.removeEventListener("visibilitychange", sync);
  }, []);

  return visible;
}
