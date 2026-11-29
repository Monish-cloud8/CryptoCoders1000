/**
 * Press and hold the orb to talk.
 *
 * The gesture, not the engine: recognition itself is [`webSpeechVoice`], the
 * same wiring the Manager's mic button uses. What lives here is the part that
 * makes holding a *thing on screen* safe to build on — the arming delay, the
 * several ways a press can end, and the rule about never asking twice.
 *
 * Three decisions worth stating, because each one is a bug if reversed.
 *
 * **Nothing happens for the first {@link HOLD_MS}.** A press is armed, not
 * started. A stray click on the orb therefore never opens the microphone at
 * all — not for a moment, and never a permission prompt the user did not ask
 * for. Nobody starts speaking inside 200ms of pressing, so nothing is lost.
 *
 * **A press can end four ways and all of them end it.** Release, drag off,
 * the system taking the gesture away, and the component unmounting. A
 * microphone left hot because a pointer left the element by an unhandled route
 * is the failure this file exists to prevent, so the stop path is one function
 * every route calls.
 *
 * **A refusal is remembered.** Once the engine says no — no permission, no
 * engine, no microphone — pressing again does not quietly try again. The orb
 * says what is wrong and stays saying it until the draft changes, which is the
 * user doing something other than pressing an orb that will not work.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import {
  isSilence,
  micAccessMessage,
  requestMicrophone,
  voiceSupported,
  webSpeechVoice,
  type VoiceSession,
} from "./voice";

/**
 * How long the orb must be held before the microphone opens.
 *
 * Long enough that a click is not a recording, short enough that a deliberate
 * hold feels immediate.
 */
export const HOLD_MS = 200;

export interface HoldToTalk {
  /** True once recognition is actually running. Drives the orb's held state. */
  listening: boolean;
  /**
   * Why dictation will not run, or null. Latched: set once and not retried, so
   * a denied permission prompt is not re-raised on every press.
   */
  error: string | null;
  /** False when the platform has no speech engine; the orb then never arms. */
  supported: boolean;
  /** Clears a latched refusal. Called when the user types instead. */
  clearError: () => void;
  /** Handlers to spread onto the orb. */
  handlers: {
    onPointerDown: (event: React.PointerEvent) => void;
    onPointerUp: () => void;
    onPointerLeave: () => void;
    onPointerCancel: () => void;
    onKeyDown: (event: React.KeyboardEvent) => void;
    onKeyUp: (event: React.KeyboardEvent) => void;
    onContextMenu: (event: React.MouseEvent) => void;
  };
}

/** The keys that count as holding the orb, for a keyboard that cannot press. */
const HOLD_KEYS = new Set([" ", "Spacebar", "Enter"]);

export function useHoldToTalk(
  onTranscript: (text: string) => void,
): HoldToTalk {
  const [supported] = useState(voiceSupported);
  const [listening, setListening] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const session = useRef<VoiceSession | null>(null);
  const armed = useRef<number | null>(null);
  /** Latched separately from `error` so clearing the message cannot re-arm. */
  const refused = useRef(false);
  /** A held key repeats; only the first keydown of a hold may start anything. */
  const keyHeld = useRef(false);
  /** Set once macOS has said yes, so later presses do not re-open the device. */
  const allowed = useRef(false);
  /**
   * Which press is current. Asking for the microphone is asynchronous — the
   * first time, it is a system dialog someone has to answer — and a press that
   * ended while that was on screen must not then open the microphone behind
   * them. Every release bumps this, and a permission that resolves against a
   * stale number is dropped.
   */
  const press = useRef(0);
  const emit = useRef(onTranscript);
  emit.current = onTranscript;

  /** Ends a press however it ended. Safe to call when nothing is running. */
  const release = useCallback((discard: boolean) => {
    if (armed.current !== null) {
      window.clearTimeout(armed.current);
      armed.current = null;
    }
    keyHeld.current = false;
    // Abandons any permission request still in flight for this press.
    press.current += 1;
    const open = session.current;
    session.current = null;
    if (open === null) return;
    // `stop` keeps what was heard, `cancel` throws it away. A release is the
    // user finishing a sentence; a cancelled gesture is the system interrupting
    // one, and acting on half a sentence nobody meant to finish is worse than
    // losing it.
    if (discard) open.cancel();
    else open.stop();
    setListening(false);
  }, []);

  const begin = useCallback(async () => {
    armed.current = null;
    const voice = webSpeechVoice();
    if (voice === null) {
      refused.current = true;
      setError("This platform has no speech engine.");
      return;
    }

    // Ask macOS for the microphone before opening the recogniser, once per
    // session. The recogniser does not raise the system prompt itself inside an
    // embedded webview — it just fails — which is how "access was refused"
    // came to be reported for a permission nobody had been asked for.
    if (!allowed.current) {
      const mine = press.current;
      const access = await requestMicrophone();
      if (access !== "granted") {
        refused.current = true;
        setError(micAccessMessage(access));
        return;
      }
      allowed.current = true;
      // They let go while the dialog was up. Permission is kept; the
      // microphone is not opened for a press that is already over.
      if (mine !== press.current) return;
    }

    setListening(true);
    session.current = voice.start({
      onText: (text) => emit.current(text),
      onError: (message, code) => {
        session.current = null;
        setListening(false);
        // Letting go without speaking is not a fault. Neither is the abort a
        // cancelled gesture causes — the user already knows they did that.
        if (isSilence(code)) return;
        // Everything else is latched: the next press must not re-ask.
        refused.current = true;
        setError(message);
      },
      onEnd: () => {
        session.current = null;
        setListening(false);
      },
    });
  }, []);

  /** Starts the arming clock. Nothing opens until it fires. */
  const arm = useCallback(() => {
    if (!supported || refused.current) return;
    if (session.current !== null || armed.current !== null) return;
    armed.current = window.setTimeout(() => void begin(), HOLD_MS);
  }, [begin, supported]);

  // A session outliving its component would hold the microphone open with
  // nothing on screen saying so.
  useEffect(() => () => release(true), [release]);

  return {
    listening,
    error,
    supported,
    clearError: useCallback(() => {
      refused.current = false;
      setError(null);
    }, []),
    handlers: {
      onPointerDown: (event) => {
        // Touch: stops the press becoming a text selection, a drag, or a long
        // press context menu. Left button only — a right click is a menu.
        if (event.button !== 0) return;
        event.preventDefault();
        arm();
      },
      onPointerUp: () => release(false),
      onPointerLeave: () => release(false),
      // The system took the gesture: a scroll won, a call arrived. Not a
      // sentence anyone finished.
      onPointerCancel: () => release(true),
      onKeyDown: (event) => {
        if (!HOLD_KEYS.has(event.key)) return;
        // Holding a key repeats it. Only the first one is the press.
        if (event.repeat || keyHeld.current) {
          event.preventDefault();
          return;
        }
        event.preventDefault();
        keyHeld.current = true;
        arm();
      },
      onKeyUp: (event) => {
        if (!HOLD_KEYS.has(event.key)) return;
        event.preventDefault();
        release(false);
      },
      onContextMenu: (event) => event.preventDefault(),
    },
  };
}
