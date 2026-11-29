import { useCallback, useEffect, useRef, useState } from "react";
import { MicIcon } from "./Icons";
import {
  voiceSupported,
  webSpeechVoice,
  type VoiceSession,
} from "../workspace/voice";

type VoiceButtonProps = {
  /**
   * Called with the transcript so far. It grows and is corrected as the engine
   * hears more, so the caller replaces what it last received rather than
   * appending — see `onText` in `VoiceInput`.
   */
  onTranscript: (text: string) => void;
  /** Called once dictation ends, so the caller can commit what it has. */
  onDone?: () => void;
  /** Reports whether the microphone is open, for callers that show it. */
  onListening?: (listening: boolean) => void;
  disabled?: boolean;
};

/**
 * Hold-to-talk dictation, or nothing at all.
 *
 * When the platform has no speech engine this renders nothing rather than a
 * button that fails when pressed — a disabled mic with a tooltip would just be
 * a promise the app cannot keep.
 */
export function VoiceButton({
  onTranscript,
  onDone,
  onListening,
  disabled = false,
}: VoiceButtonProps) {
  const [supported] = useState(voiceSupported);
  const [listening, setListening] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const session = useRef<VoiceSession | null>(null);
  const emit = useRef(onTranscript);
  const finished = useRef(onDone);
  const opened = useRef(onListening);
  emit.current = onTranscript;
  finished.current = onDone;
  opened.current = onListening;

  // Reported from the state rather than from each call site, so every way the
  // session can end — stopped, errored, ended by the engine — reports once.
  useEffect(() => opened.current?.(listening), [listening]);

  // A session outliving its button would keep the microphone open, and a
  // caller still showing "listening" for a button that is gone.
  useEffect(
    () => () => {
      session.current?.cancel();
      opened.current?.(false);
    },
    [],
  );

  const start = useCallback(() => {
    if (listening || disabled) return;
    const voice = webSpeechVoice();
    if (voice === null) return;
    setError(null);
    setListening(true);
    session.current = voice.start({
      onText: (text) => emit.current(text),
      onError: (message) => {
        setError(message);
        setListening(false);
      },
      onEnd: () => {
        setListening(false);
        session.current = null;
        finished.current?.();
      },
    });
  }, [listening, disabled]);

  const stop = useCallback(() => {
    session.current?.stop();
    session.current = null;
    setListening(false);
  }, []);

  if (!supported) return null;

  return (
    <>
      <button
        type="button"
        className="mic"
        data-on={listening}
        aria-pressed={listening}
        disabled={disabled}
        title={
          listening ? "Stop dictating" : "Hold to dictate, or click to start"
        }
        aria-label={listening ? "Stop dictating" : "Dictate"}
        onClick={() => (listening ? stop() : start())}
        // Hold-to-talk as well as click-to-toggle: pressing and holding is the
        // faster gesture for one sentence, clicking is better for a paragraph.
        onPointerDown={start}
        onPointerUp={() => listening && stop()}
        onPointerLeave={() => listening && stop()}
      >
        <MicIcon size={14} />
      </button>
      {error !== null ? (
        <span className="mic__error" role="alert">
          {error}
        </span>
      ) : null}
    </>
  );
}
