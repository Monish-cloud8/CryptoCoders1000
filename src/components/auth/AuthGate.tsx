import { useMemo, useState } from "react";
import { Mark } from "../Mark";
import { authOpenReset, authOpenSignIn, authOpenSignUp } from "../../lib/api";
import type { AuthController } from "../../workspace/useAuth";
import OrbitImages from "./OrbitImages";
import { BrandMark } from "./BrandMarks";

/**
 * The brands on the ring — the AI agents and models FlagForge AI drives, in
 * riding order. Real marks, official colours; see BrandMarks for the source.
 */
const ORBIT_BRANDS = [
  "claude",
  "openai",
  "googlegemini",
  "deepseek",
  "perplexity",
  "mistralai",
  "huggingface",
  "qwen",
  "raycast",
  "cursor",
  "kimi",
  "githubcopilot",
] as const;

/**
 * The sign-in gate.
 *
 * Owns the whole window, the way first run does: no shell behind it, because
 * there is no session to shell yet. The landing is one composition — the
 * agents orbiting the FlagForge AI mark, the name, the plan in five words, and
 * the two doors. Both doors open the hosted account flow; its completion page
 * hands the browser session back to the app over a one-time local callback.
 *
 * One of the scoped-violet surfaces (see "Scoped violet" in styles.css): the
 * hub, the accent word and the primary button are the violet on this screen.
 */
export function AuthGate({ auth }: { auth: AuthController }) {
  const [signInStep, setSignInStep] = useState<"landing" | "browser">("landing");
  const [opening, setOpening] = useState<"sign-in" | "sign-up" | null>(null);
  const [browserOpened, setBrowserOpened] = useState(false);
  const [browserError, setBrowserError] = useState<string | null>(null);
  const pending = auth.status === "connecting";

  // The orbit is the one moving thing here, and it sits still for people who
  // ask their machine for less motion.
  const reducedMotion = useMemo(
    () =>
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches,
    [],
  );

  async function openBrowserAuth(
    destination: "sign-in" | "sign-up",
    open: () => Promise<void>,
  ) {
    if (opening) return;
    setOpening(destination);
    setBrowserError(null);
    try {
      await open();
      if (destination === "sign-in") setBrowserOpened(true);
    } catch (cause) {
      setBrowserError(
        typeof cause === "string"
          ? cause
          : "FlagForge AI could not open the account page in your browser.",
      );
    } finally {
      setOpening(null);
    }
  }

  return (
    <div className="gate">
      <div className="gate__col">
        <div className="gate__stage">
          <OrbitImages
            items={ORBIT_BRANDS.map((slug) => (
              <span className="gate-orbit__tile" key={slug}>
                <BrandMark slug={slug} size={24} />
              </span>
            ))}
            shape="circle"
            baseWidth={400}
            radius={168}
            itemSize={46}
            duration={48}
            paused={reducedMotion}
            centerContent={
              <span className="gate-orbit__center">
                <span className="gate-orbit__halo" aria-hidden="true" />
                <span className="gate-orbit__ring" aria-hidden="true" />
                <Mark size={84} label="FlagForge AI" />
              </span>
            }
          />
        </div>

        {signInStep === "landing" ? (
          <>
            <p className="gate__eyebrow">
              FlagForge AI
              <span className="gate__eyebrow-dot" aria-hidden="true">
                •
              </span>
              One
            </p>
            <h1 className="gate__headline">
              The Vibecoding <span className="gate__headline-accent">SuperApp</span>
            </h1>
          </>
        ) : (
          <>
            <p className="gate__eyebrow">
              FlagForge AI
              <span className="gate__eyebrow-dot" aria-hidden="true">
                •
              </span>
              Secure sign in
            </p>
            <h1 className="gate__headline">Continue in browser</h1>
            <p className="gate__browser-copy">
              Sign in at proofstack.org. When you finish, FlagForge AI will detect
              your account automatically and continue here.
            </p>
          </>
        )}

        <div className="gate__swap">
          <div className="gate__panel" data-active={signInStep === "landing" || undefined}>
            <div className="gate__actions">
              <button
                type="button"
                className="gate__btn gate__btn--primary"
                disabled={opening !== null || pending}
                onClick={() => {
                  setBrowserError(null);
                  setBrowserOpened(false);
                  setSignInStep("browser");
                }}
              >
                Sign in
              </button>
              <button
                type="button"
                className="gate__btn gate__btn--ghost"
                disabled={opening !== null || pending}
                onClick={() => void openBrowserAuth("sign-up", authOpenSignUp)}
              >
                {opening === "sign-up" ? "Opening…" : "Create account"}
              </button>
            </div>
            {browserError ? (
              <p className="gate__error" role="alert">
                {browserError}
              </p>
            ) : null}
            <footer className="gate__links">
              <button type="button" onClick={() => void authOpenReset()}>
                Forgot password?
              </button>
            </footer>
          </div>

          <div className="gate__panel" data-active={signInStep === "browser" || undefined}>
            <div className="gate__actions gate__actions--browser">
              <button
                type="button"
                className="gate__btn gate__btn--primary"
                disabled={opening !== null || pending}
                onClick={() => void openBrowserAuth("sign-in", authOpenSignIn)}
              >
                {opening === "sign-in"
                  ? "Opening browser…"
                  : browserOpened
                    ? "Open browser again"
                    : "Continue in browser"}
              </button>

              {browserOpened ? (
                <div className="gate__browser-wait" role="status" aria-live="polite">
                  <Mark size={15} thinking />
                  <span>
                    <strong>Waiting for sign in…</strong>
                    <span>Finish on proofstack.org, then return here.</span>
                  </span>
                </div>
              ) : null}

              {browserError ? (
                <p className="gate__error" role="alert">
                  {browserError}
                </p>
              ) : null}

              <button
                type="button"
                className="gate__btn gate__btn--ghost"
                disabled={opening !== null || pending}
                onClick={() => {
                  setBrowserError(null);
                  setBrowserOpened(false);
                  setSignInStep("landing");
                }}
              >
                Back
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
