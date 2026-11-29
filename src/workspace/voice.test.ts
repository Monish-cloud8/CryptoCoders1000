import assert from "node:assert/strict";
import { test } from "node:test";
import {
  isSilence,
  micAccessMessage,
  micAccessOf,
  requestMicrophone,
  transcriptOf,
  voiceErrorMessage,
  voiceSupported,
} from "./voice.ts";

/** The shape the Web Speech API delivers: a list of lists of alternatives. */
function results(
  entries: ReadonlyArray<{ text: string; isFinal: boolean }>,
): Parameters<typeof transcriptOf>[0] {
  const list = entries.map((entry) => {
    const alternatives = [{ transcript: entry.text }] as unknown as ArrayLike<{
      transcript: string;
    }> & { isFinal: boolean };
    alternatives.isFinal = entry.isFinal;
    return alternatives;
  });
  return {
    resultIndex: 0,
    results: list as unknown as Parameters<typeof transcriptOf>[0]["results"],
  };
}

test("a transcript is the whole sentence, not the bookkeeping", () => {
  const { text, final } = transcriptOf(
    results([
      { text: "add a footer ", isFinal: true },
      { text: "to the pricing page", isFinal: true },
    ]),
  );
  assert.equal(text, "add a footer to the pricing page");
  assert.equal(final, true);
});

test("a sentence still being revised is reported as not final", () => {
  const { text, final } = transcriptOf(
    results([
      { text: "add a footer ", isFinal: true },
      { text: "to the pri", isFinal: false },
    ]),
  );
  assert.equal(text, "add a footer to the pri");
  assert.equal(final, false);
});

test("an empty result set is an empty transcript, not a crash", () => {
  assert.deepEqual(transcriptOf(results([])), { text: "", final: true });
});

test("every error code has wording a person can act on", () => {
  // Not "access was refused": the engine reports `not-allowed` whether the user
  // denied a prompt or macOS declined without showing one, so the wording says
  // what is true either way and where to change it. See the test below that
  // holds that line.
  assert.equal(
    voiceErrorMessage("not-allowed"),
    "Microphone access is off for FlagForge AI. Turn it on in System Settings › Privacy & Security › Microphone.",
  );
  assert.equal(voiceErrorMessage("audio-capture"), "No microphone was found.");
  assert.equal(voiceErrorMessage("no-speech"), "Nothing was heard.");
  // An unknown code still says something rather than showing the code.
  assert.equal(voiceErrorMessage("something-new"), "Dictation could not run.");
  assert.equal(voiceErrorMessage(undefined), "Dictation could not run.");
});

test("support is reported as absent when the platform has no engine", () => {
  // Under `node --test` there is no window, which is exactly the case the
  // button must handle by not existing at all.
  assert.equal(voiceSupported(), false);
});

/* --- silence is not an error --- */

test("letting go without speaking is a no-op, not a fault", () => {
  // Hold-to-talk releases with `no-speech` every time somebody presses the orb
  // and changes their mind, and with `aborted` every time a gesture is
  // cancelled. Reporting either would train people to stop pressing it.
  assert.equal(isSilence("no-speech"), true);
  assert.equal(isSilence("aborted"), true);

  // Everything a person can actually act on still reports.
  for (const code of [
    "not-allowed",
    "service-not-allowed",
    "audio-capture",
    "network",
    "start-failed",
    undefined,
  ]) {
    assert.equal(isSilence(code), false, String(code));
  }
});

test("every reportable error still has wording a person can act on", () => {
  for (const code of ["not-allowed", "audio-capture", "network"]) {
    const message = voiceErrorMessage(code);
    assert.ok(message.length > 0 && message.endsWith("."), code);
  }
});

/* --- never claim a refusal nobody was asked for --- */

test("no message blames the user for a permission they were never asked for", () => {
  // The bug: macOS denies without prompting when the bundle declares no
  // microphone usage description, and the recogniser reports the same code it
  // reports for a real denial. "Access was refused" was therefore a claim about
  // a choice that had not happened.
  for (const code of ["not-allowed", "service-not-allowed"]) {
    const message = voiceErrorMessage(code);
    assert.ok(
      !/refus|denied by you|you declined/i.test(message),
      `${code} must not assert the user refused: ${message}`,
    );
    assert.ok(
      message.includes("System Settings"),
      `${code} must say where to turn it on: ${message}`,
    );
  }
});

test("the microphone and the transcriber are named as separate permissions", () => {
  // Two different rows in System Settings, granted independently. Sending
  // someone to the wrong one is the same as telling them nothing.
  assert.match(voiceErrorMessage("not-allowed"), /Microphone$|Microphone\./);
  assert.match(voiceErrorMessage("service-not-allowed"), /Speech Recognition/);
});

test("each way of failing to get a microphone reads as itself", () => {
  assert.equal(micAccessOf({ name: "NotAllowedError" }), "denied");
  assert.equal(micAccessOf({ name: "PermissionDeniedError" }), "denied");
  assert.equal(micAccessOf({ name: "NotFoundError" }), "noDevice");
  assert.equal(micAccessOf({ name: "OverconstrainedError" }), "noDevice");
  // The state this app was actually in: not permitted to even ask.
  assert.equal(micAccessOf({ name: "SecurityError" }), "cannotAsk");
  assert.equal(micAccessOf({ name: "NotSupportedError" }), "cannotAsk");
  // Anything unrecognised is reported as "could not ask" rather than as a
  // refusal, because a refusal is the one thing we would be inventing.
  assert.equal(micAccessOf({ name: "SomethingNew" }), "cannotAsk");
  assert.equal(micAccessOf(null), "cannotAsk");
  assert.equal(micAccessOf(undefined), "cannotAsk");
  assert.equal(micAccessOf("a string"), "cannotAsk");
});

test("every access state has wording, and only the granted one is silent", () => {
  assert.equal(micAccessMessage("granted"), "");
  for (const access of ["denied", "noDevice", "cannotAsk", "unsupported"] as const) {
    const message = micAccessMessage(access);
    assert.ok(message.length > 0 && message.endsWith("."), access);
  }
  // "Cannot ask" points at the build, not at the user's settings — it is the
  // one case System Settings would not fix.
  assert.ok(!micAccessMessage("cannotAsk").includes("System Settings"));
});

test("asking for a microphone where there is no media API is unsupported, not denied", async () => {
  // Under `node --test` there is no navigator. The panel must report that as a
  // platform without microphone access, never as a refusal.
  assert.equal(await requestMicrophone(), "unsupported");
});
