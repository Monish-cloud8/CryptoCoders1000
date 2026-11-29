import assert from "node:assert/strict";
import { test } from "node:test";
import {
  FREE_POLL_MS,
  PRO_FEATURES,
  accountDisplayName,
  normalizeBillingCycle,
  normalizePlan,
  parseSessionView,
  pollIntervalFor,
  priceFor,
  shouldPoll,
} from "./auth.ts";

test("only a plan the site positively names pro unlocks", () => {
  assert.equal(normalizePlan("pro"), "pro");
  assert.equal(normalizePlan("Pro"), "pro");
  assert.equal(normalizePlan(" pro "), "pro");
  assert.equal(normalizePlan("free"), "free");
  assert.equal(normalizePlan(""), "free");
  assert.equal(normalizePlan(undefined), "free");
  assert.equal(normalizePlan(null), "free");
  // A renamed tier must never unlock the app by accident.
  assert.equal(normalizePlan("process"), "free");
  assert.equal(normalizePlan(7), "free");
});

test("billing cadence accepts the website contract and safe aliases", () => {
  assert.equal(normalizeBillingCycle("monthly"), "monthly");
  assert.equal(normalizeBillingCycle("annual"), "annual");
  assert.equal(normalizeBillingCycle("year"), "annual");
  assert.equal(normalizeBillingCycle("weekly"), null);
  assert.equal(normalizeBillingCycle(undefined), null);
});

test("a session payload that is not an object reads as signed out", () => {
  for (const raw of [null, undefined, "pro", 42, []]) {
    const view = parseSessionView(raw);
    assert.equal(view.signedIn, false);
    assert.equal(view.plan, "free");
  }
});

test("a signed-in payload keeps its identity and normalises its plan", () => {
  const view = parseSessionView({
    signedIn: true,
    email: " a@b.c ",
    name: "",
    plan: "Pro",
    interval: "year",
  });
  assert.equal(view.signedIn, true);
  assert.equal(view.email, "a@b.c");
  assert.equal(view.name, null);
  assert.equal(view.plan, "pro");
  assert.equal(view.interval, "annual");
});

test("missing fields read as absent, never as empty strings", () => {
  const view = parseSessionView({ signedIn: true, plan: "pro" });
  assert.equal(view.email, null);
  assert.equal(view.name, null);
});

test("only the paywall polls, at its own cadence", () => {
  // A sign-in resolves inside its own request now, so `connecting` has
  // nothing to poll for — only a free account waiting for a payment does.
  assert.equal(shouldPoll("loading"), false);
  assert.equal(shouldPoll("signedOut"), false);
  assert.equal(shouldPoll("connecting"), false);
  assert.equal(shouldPoll("pro"), false);
  assert.equal(shouldPoll("free"), true);
  assert.equal(pollIntervalFor("free"), FREE_POLL_MS);
});

test("monthly is the anchor price, annual is the discounted one", () => {
  const monthly = priceFor("monthly");
  assert.equal(monthly.was, "$30");
  assert.equal(monthly.now, "$20");
  assert.equal(monthly.per, "/month");
  assert.equal(monthly.billed, "Billed monthly.");
  assert.equal(monthly.cycle, "monthly");

  const annual = priceFor("annual");
  assert.equal(annual.was, "$20");
  assert.equal(annual.now, "$15");
  assert.equal(annual.billed, "Billed annually as $180.");
  assert.equal(annual.cycle, "annual");
});

test("the paywall card lists the plan's features, not filler", () => {
  assert.ok(PRO_FEATURES.length >= 5);
  for (const feature of PRO_FEATURES) {
    assert.equal(typeof feature, "string");
    assert.ok(feature.length > 0);
  }
});

test("the account row prefers the profile name over the email", () => {
  assert.equal(
    accountDisplayName({
      signedIn: true,
      email: "mon@x.dev",
      name: "Monish",
      plan: "pro",
      interval: "monthly",
    }),
    "Monish",
  );
});

test("without a profile name, the email's local part is the name", () => {
  assert.equal(
    accountDisplayName({
      signedIn: true,
      email: "monish@x.dev",
      name: null,
      plan: "pro",
      interval: "annual",
    }),
    "monish",
  );
  // The domain is never part of a person's name.
  assert.equal(
    accountDisplayName({
      signedIn: true,
      email: "monish@x.dev",
      name: "  ",
      plan: "pro",
      interval: null,
    }),
    "monish",
  );
});

test("no identity at all still reads as an account, never as blank", () => {
  assert.equal(accountDisplayName(null), "Account");
  assert.equal(
    accountDisplayName({
      signedIn: true,
      email: null,
      name: null,
      plan: "free",
      interval: null,
    }),
    "Account",
  );
});
