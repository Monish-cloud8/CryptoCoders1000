/**
 * The account state machine, mounted once by App.
 *
 * Every transition lands in `apply`: the boot check, the callback event from
 * Rust, the poll, the manual refresh — one path, so a plan flip means the
 * same thing wherever it comes from. The vocabulary it moves between lives
 * in `auth.ts`, beside the paywall's own pure logic.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import {
  authRefresh,
  authSession,
  authSignIn,
  authSignOut,
  authOpenCheckout,
  onSessionChanged,
} from "../lib/api";
import {
  pollIntervalFor,
  parseSessionView,
  shouldPoll,
  type AuthStatus,
} from "./auth";
import type { BillingCycle, SessionView } from "../types";

export interface AuthController {
  status: AuthStatus;
  session: SessionView | null;
  /** True when this very session watched the account go free → pro. */
  justUpgraded: boolean;
  /** True once the post-upgrade screen has handed the app over. */
  entered: boolean;
  /** Set while the checkout page is open and the app is watching for the flip. */
  awaitingCheckout: boolean;
  /** True when the site could not be reached and the view is the cached one. */
  offline: boolean;
  error: string | null;
  signIn: (email: string, password: string) => void;
  signOut: () => void;
  openCheckout: (cycle: BillingCycle) => void;
  dismissCheckoutWait: () => void;
  refresh: () => void;
  enterApp: () => void;
}

/**
 * The one account state machine, mounted once by App.
 *
 * Every transition lands in `apply`: the boot check, the callback event from
 * Rust, the poll, the manual refresh — one path, so a plan flip means the
 * same thing wherever it comes from.
 */
export function useAuth(): AuthController {
  const [status, setStatus] = useState<AuthStatus>("loading");
  const [session, setSession] = useState<SessionView | null>(null);
  const [justUpgraded, setJustUpgraded] = useState(false);
  const [entered, setEntered] = useState(false);
  const [awaitingCheckout, setAwaitingCheckout] = useState(false);
  const [offline, setOffline] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** The status `apply` compares against, without a stale-closure re-render. */
  const statusRef = useRef<AuthStatus>("loading");
  const liveRef = useRef(true);

  const apply = useCallback((view: SessionView) => {
    setSession(view);
    setOffline(false);
    if (!view.signedIn) {
      statusRef.current = "signedOut";
      setStatus("signedOut");
      setJustUpgraded(false);
      setEntered(false);
      setAwaitingCheckout(false);
      return;
    }
    const next: AuthStatus = view.plan === "pro" ? "pro" : "free";
    // An upgrade is a flip this session watched happen — a free account that
    // comes back pro. A session that was pro all along is just the app opening.
    if (next === "pro" && statusRef.current === "free") {
      setJustUpgraded(true);
      setAwaitingCheckout(false);
    }
    statusRef.current = next;
    setStatus(next);
  }, []);

  /** A paid session must be verified live before the app can be used. */
  const lockToPaywall = useCallback(() => {
    statusRef.current = "free";
    setStatus("free");
    setJustUpgraded(false);
    setAwaitingCheckout(false);
    setSession((current) =>
      current?.signedIn ? { ...current, plan: "free", interval: null } : current,
    );
  }, []);

  const refreshNow = useCallback(() => {
    authRefresh()
      .then((view) => {
        if (!liveRef.current) return;
        const parsed = parseSessionView(view);
        // While a sign-in is in flight there is no token stored yet, so a
        // "signed out" answer only means "nothing stored" — it is not an
        // answer to the question the poll asked, and applying it would tear
        // the waiting screen down mid-flow. Only an account ends a wait.
        if (statusRef.current === "connecting" && !parsed.signedIn) return;
        apply(parsed);
      })
      .catch(() => {
        // An unreachable plan service cannot prove that Pro is still active.
        // Keep the identity for the paywall, but fail closed on access.
        if (liveRef.current) {
          setOffline(true);
          lockToPaywall();
        }
      });
  }, [apply, lockToPaywall]);

  useEffect(() => {
    liveRef.current = true;
    authSession()
      .then((stored) => {
        if (!liveRef.current) return;
        const view = parseSessionView(stored);
        if (!view.signedIn) {
          statusRef.current = "signedOut";
          setStatus("signedOut");
          setSession(view);
          return;
        }
        // Keep the cached identity for context, but never use its cached plan
        // to unlock the app. The live site answer decides access below.
        setSession(view);
        statusRef.current = "loading";
        setStatus("loading");
        refreshNow();
      })
      .catch(() => {
        if (!liveRef.current) return;
        statusRef.current = "signedOut";
        setStatus("signedOut");
      });

    const stopListening = onSessionChanged((payload) => {
      if (liveRef.current) apply(parseSessionView(payload));
    });
    return () => {
      liveRef.current = false;
      void stopListening.then((stop) => stop());
    };
  }, [apply, refreshNow]);

  // The paywall's watch. A sign-in resolves inside its own request; this is
  // what catches a checkout that completed in the browser without telling
  // anybody — the plan flips, the poll sees it, the app unlocks.
  useEffect(() => {
    if (!shouldPoll(status)) return;
    const timer = window.setInterval(refreshNow, pollIntervalFor(status));
    return () => window.clearInterval(timer);
  }, [status, refreshNow]);

  const signIn = useCallback((email: string, password: string) => {
    setError(null);
    statusRef.current = "connecting";
    setStatus("connecting");
    authSignIn(email, password)
      .then((view) => {
        if (!liveRef.current) return;
        apply(parseSessionView(view));
      })
      .catch((cause: unknown) => {
        if (!liveRef.current) return;
        setError(
          typeof cause === "string"
            ? cause
            : "Sign-in failed. Check your connection and try again.",
        );
        statusRef.current = "signedOut";
        setStatus("signedOut");
      });
  }, []);

  const signOut = useCallback(() => {
    authSignOut()
      .then((view) => apply(parseSessionView(view)))
      .catch(() => {
        // A failed sign-out leaves the session; the UI says so rather than
        // showing a signed-out screen over a live token.
        setError("FlagForge AI could not sign you out. Try again.");
      });
  }, [apply]);

  const openCheckout = useCallback((cycle: BillingCycle) => {
    setError(null);
    setAwaitingCheckout(true);
    authOpenCheckout(cycle).catch((cause: unknown) => {
      if (!liveRef.current) return;
      setAwaitingCheckout(false);
      setError(
        typeof cause === "string"
          ? cause
          : "FlagForge AI could not open checkout in your browser.",
      );
    });
  }, []);

  const dismissCheckoutWait = useCallback(() => setAwaitingCheckout(false), []);
  const enterApp = useCallback(() => setEntered(true), []);

  return {
    status,
    session,
    justUpgraded,
    entered,
    awaitingCheckout,
    offline,
    error,
    signIn,
    signOut,
    openCheckout,
    dismissCheckoutWait,
    refresh: refreshNow,
    enterApp,
  };
}
