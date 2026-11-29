/**
 * Push-to-talk dictation, behind an interface.
 *
 * The implementation here is the Web Speech API, which on this platform means
 * the webview's own recognition. Two things follow from that and are worth
 * being explicit about, because dictation is the kind of feature where the
 * user deserves to know what leaves the machine:
 *
 * - it is not available everywhere, so `voiceSupported` gates the button
 *   entirely rather than offering one that fails on click;
 * - the browser engine may perform recognition on a server. FlagForge AI does
 *   not send the audio anywhere itself, but it cannot promise the engine does
 *   not, which is why the button says "Dictate" and is never on by default.
 *
 * The `VoiceInput` shape is what the UI depends on, so swapping in a local
 * Whisper process later is a new implementation of this and nothing else.
 */

export interface VoiceSession {
  /** Ends the session and keeps whatever was transcribed. */
  stop: () => void;
  /** Ends the session and discards it. */
  cancel: () => void;
}

export interface VoiceInput {
  /**
   * Starts listening. `onText` is called with the transcript so far, which
   * grows and is corrected as the engine hears more — the caller should
   * replace what it has rather than append.
   */
  start: (handlers: {
    onText: (text: string, final: boolean) => void;
    /**
     * `code` is the engine's own error name, unwrapped from the wording.
     *
     * Callers need it because not every error is worth showing: a hold-to-talk
     * control that releases with nothing said gets `no-speech`, which is a
     * person changing their mind, not a fault. See [`isSilence`].
     */
    onError: (message: string, code: string | undefined) => void;
    onEnd: () => void;
  }) => VoiceSession;
}

/**
 * Whether an error code just means nobody spoke.
 *
 * Held the orb, thought better of it, let go. Nothing to report — and a control
 * that says "Nothing was heard" every time somebody changes their mind is a
 * control people stop pressing.
 */
export function isSilence(code: string | undefined): boolean {
  return code === "no-speech" || code === "aborted";
}

/** The two names browsers use for the same constructor. */
interface SpeechRecognitionLike {
  continuous: boolean;
  interimResults: boolean;
  lang: string;
  start: () => void;
  stop: () => void;
  abort: () => void;
  onresult: ((event: SpeechRecognitionEventLike) => void) | null;
  onerror: ((event: { error?: string }) => void) | null;
  onend: (() => void) | null;
}

interface SpeechRecognitionEventLike {
  resultIndex: number;
  results: ArrayLike<
    ArrayLike<{ transcript: string }> & { isFinal: boolean }
  >;
}

type RecognitionConstructor = new () => SpeechRecognitionLike;

function constructor(): RecognitionConstructor | null {
  if (typeof window === "undefined") return null;
  const scope = window as unknown as {
    SpeechRecognition?: RecognitionConstructor;
    webkitSpeechRecognition?: RecognitionConstructor;
  };
  return scope.SpeechRecognition ?? scope.webkitSpeechRecognition ?? null;
}

export function voiceSupported(): boolean {
  return constructor() !== null;
}

/**
 * Human wording for the error codes the API reports.
 *
 * None of these say "you refused". The recogniser reports the same code whether
 * the user denied a prompt, the prompt was never shown, or macOS declined on
 * the app's behalf — so the wording says what is true in all three cases (it is
 * off) and where to turn it on, rather than blaming a choice nobody made.
 *
 * The microphone and the transcriber are separate permissions on macOS, and
 * they are separate rows in System Settings, so they get separate sentences.
 */
export function voiceErrorMessage(code: string | undefined): string {
  switch (code) {
    case "not-allowed":
      return "Microphone access is off for FlagForge AI. Turn it on in System Settings › Privacy & Security › Microphone.";
    case "service-not-allowed":
      return "Speech recognition is off for FlagForge AI. Turn it on in System Settings › Privacy & Security › Speech Recognition.";
    case "no-speech":
      return "Nothing was heard.";
    case "audio-capture":
      return "No microphone was found.";
    case "network":
      return "Speech recognition could not reach its service.";
    case "aborted":
      return "Dictation stopped.";
    default:
      return "Dictation could not run.";
  }
}

/* --- asking for the microphone --- */

/**
 * What came back from asking for the microphone.
 *
 * `cannotAsk` is the one worth naming separately: it is the state this app was
 * in before it declared `NSMicrophoneUsageDescription`, where macOS refuses
 * without ever showing a prompt. Reporting that as "refused" was wrong — the
 * user was never asked — and it is the one case where the fix is in the build
 * rather than in System Settings.
 */
export type MicAccess = "granted" | "denied" | "noDevice" | "cannotAsk" | "unsupported";

/**
 * Asks macOS for the microphone, and lets go of it again.
 *
 * Dictation used to skip this and just start the recogniser, which meant the
 * permission prompt was the recogniser's to raise — and in an embedded webview
 * it does not raise one. Asking here, explicitly, is what makes the system
 * dialog actually appear the first time somebody holds the orb.
 *
 * The stream is stopped immediately. This call is for the permission, not the
 * audio: the recogniser opens its own capture, and holding a second one would
 * leave the microphone-in-use indicator lit for the whole session.
 */
export async function requestMicrophone(): Promise<MicAccess> {
  if (
    typeof navigator === "undefined"
    || navigator.mediaDevices?.getUserMedia === undefined
  ) {
    return "unsupported";
  }
  try {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    for (const track of stream.getTracks()) track.stop();
    return "granted";
  } catch (cause: unknown) {
    return micAccessOf(cause);
  }
}

/** The DOM exception name, read as one of the four ways asking can fail. */
export function micAccessOf(cause: unknown): MicAccess {
  const name =
    typeof cause === "object" && cause !== null && "name" in cause
      ? String((cause as { name: unknown }).name)
      : "";
  switch (name) {
    case "NotAllowedError":
    case "PermissionDeniedError":
      return "denied";
    case "NotFoundError":
    case "DevicesNotFoundError":
    case "OverconstrainedError":
      return "noDevice";
    // Thrown when the page is not permitted to ask at all: an insecure context,
    // or a macOS build with no microphone usage description.
    case "SecurityError":
    case "NotSupportedError":
      return "cannotAsk";
    default:
      return "cannotAsk";
  }
}

export function micAccessMessage(access: MicAccess): string {
  switch (access) {
    case "granted":
      return "";
    case "denied":
      return voiceErrorMessage("not-allowed");
    case "noDevice":
      return "No microphone was found.";
    case "cannotAsk":
      return "This build of FlagForge AI cannot ask for the microphone.";
    case "unsupported":
      return "This platform has no microphone access.";
  }
}

/**
 * Joins the engine's result list into one transcript.
 *
 * Results arrive as a growing list of alternatives, some final and some still
 * being revised; the caller wants the sentence, not the bookkeeping.
 */
export function transcriptOf(event: SpeechRecognitionEventLike): {
  text: string;
  final: boolean;
} {
  let text = "";
  let final = true;
  for (let index = 0; index < event.results.length; index += 1) {
    const result = event.results[index];
    text += result[0]?.transcript ?? "";
    if (!result.isFinal) final = false;
  }
  return { text: text.trim(), final };
}

export function webSpeechVoice(): VoiceInput | null {
  const Recognition = constructor();
  if (Recognition === null) return null;

  return {
    start: ({ onText, onError, onEnd }) => {
      const recognition = new Recognition();
      recognition.continuous = true;
      recognition.interimResults = true;
      recognition.lang = navigator.language || "en-US";

      recognition.onresult = (event) => {
        const { text, final } = transcriptOf(event);
        onText(text, final);
      };
      recognition.onerror = (event) =>
        onError(voiceErrorMessage(event.error), event.error);
      recognition.onend = onEnd;

      try {
        recognition.start();
      } catch {
        // Already running, or refused before it began. Reported after this
        // call returns, so the caller is holding the session handle before it
        // hears the session is dead — otherwise its own cleanup is overwritten
        // by the handle it is still waiting for.
        queueMicrotask(() => onError("Dictation could not start.", "start-failed"));
      }

      return {
        stop: () => recognition.stop(),
        cancel: () => recognition.abort(),
      };
    },
  };
}
