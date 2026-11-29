import { useEffect, useState } from "react";
import { CheckIcon } from "../components/Icons";
import { Mark } from "../components/Mark";
import {
  PRO_FEATURES,
  priceFor,
} from "../workspace/auth";
import type { AuthController } from "../workspace/useAuth";
import type { BillingCycle } from "../types";

/** How long the upgrade moment lingers before the app takes over. */
const ENTER_AFTER_MS = 2_400;

const CYCLES: ReadonlyArray<{ id: BillingCycle; label: string }> = [
  { id: "monthly", label: "Monthly" },
  { id: "annual", label: "Annual" },
];

/**
 * The paywall.
 *
 * Free accounts land here instead of the app, the way the gate does it: this
 * is the whole window. One plan, two cycles, one button — and while checkout
 * is open in the browser, the page watches the account and unlocks itself,
 * so coming back is not a step the user has to remember.
 *
 * Scoped violet, like the gate and first run: the checks and the CTA are the
 * two things on this screen that mean "this is the choice".
 */
export function Subscribe({
  auth,
  onEnter,
}: {
  auth: AuthController;
  onEnter: () => void;
}) {
  const [cycle, setCycle] = useState<BillingCycle>("monthly");
  const price = priceFor(cycle);
  const upgraded = auth.status === "pro" && auth.justUpgraded;

  // The upgrade moment lingers long enough to be seen, then the app opens
  // itself. A click skips the wait; nobody waits on purpose.
  useEffect(() => {
    if (!upgraded) return;
    const timer = window.setTimeout(onEnter, ENTER_AFTER_MS);
    return () => window.clearTimeout(timer);
  }, [upgraded, onEnter]);

  if (upgraded) {
    return (
      <div className="paywall">
        <div className="paywall__col paywall__col--done">
          <span className="paywall__done-check" aria-hidden="true">
            <CheckIcon size={22} />
          </span>
          <h1 className="paywall__title">You&rsquo;re in.</h1>
          <p className="paywall__lede">
            FlagForge AI Pro is active
            {auth.session?.email ? ` on ${auth.session.email}` : ""}. Opening
            the app…
          </p>
          <button type="button" className="paywall__cta" onClick={onEnter}>
            Enter FlagForge AI
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="paywall">
      <div className="paywall__col">
        <h1 className="paywall__title">One plan. It pays for itself.</h1>
        <p className="paywall__lede">
          Pro is the whole app — every agent, the swarm, dictation, scans,
          clean screenshots, and proof behind every claim of done. Hand one
          recurring job to an agent and the plan has paid for the month.
        </p>

        <div className="paywall__toggle" data-cycle={cycle} role="group" aria-label="Billing cycle">
          <span className="paywall__thumb" aria-hidden="true" />
          {CYCLES.map((option) => (
            <button
              key={option.id}
              type="button"
              className="paywall__cycle"
              data-active={cycle === option.id}
              aria-pressed={cycle === option.id}
              onClick={() => setCycle(option.id)}
            >
              {option.label}
              {option.id === "annual" ? (
                <span className="paywall__save">Save 25%</span>
              ) : null}
            </button>
          ))}
        </div>

        {auth.offline ? (
          <p className="paywall__offline" role="status">
            We can&rsquo;t verify your Pro subscription right now. Access stays
            locked until the account service confirms your plan.
          </p>
        ) : null}

        <section className="paywall__card" aria-label="FlagForge AI Pro plan">
          <p className="paywall__tier">Pro</p>
          <p className="paywall__price">
            <s className="paywall__was">{price.was}</s>
            <span className="paywall__now">{price.now}</span>
            <span className="paywall__per">{price.per}</span>
          </p>
          <p className="paywall__billed">{price.billed}</p>
          <p className="paywall__audience">
            For builders who run agents all day.
          </p>

          <div className="paywall__rule">
            <span>One plan · every update included</span>
          </div>

          <ul className="paywall__features">
            {PRO_FEATURES.map((feature) => (
              <li key={feature}>
                <span className="paywall__check" aria-hidden="true">
                  <CheckIcon size={12} />
                </span>
                {feature}
              </li>
            ))}
          </ul>

          {auth.awaitingCheckout ? (
            <div className="paywall__waiting" role="status">
              <Mark size={16} thinking />
              <span className="paywall__waiting-text">
                <strong>Waiting for checkout…</strong>
                <span>Finish in your browser — this page unlocks itself.</span>
              </span>
              <button
                type="button"
                className="paywall__waiting-cancel"
                onClick={auth.dismissCheckoutWait}
              >
                Cancel
              </button>
            </div>
          ) : (
            <button
              type="button"
              className="paywall__cta"
              onClick={() => auth.openCheckout(cycle)}
            >
              Continue to checkout
            </button>
          )}

          <p className="paywall__guarantee">
            Cancel anytime
          </p>
        </section>

        {auth.error !== null ? (
          <p className="paywall__error" role="alert">
            {auth.error}
          </p>
        ) : null}

        <footer className="paywall__account">
          <span className="paywall__email">
            Signed in as {auth.session?.email ?? "your account"}
          </span>
          <button type="button" className="paywall__signout" onClick={auth.signOut}>
            Sign out
          </button>
        </footer>
      </div>
    </div>
  );
}
