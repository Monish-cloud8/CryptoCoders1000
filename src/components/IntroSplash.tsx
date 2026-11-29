/**
 * The launch intro.
 *
 * Plays once per app run — every fresh open after a quit replays it, but a
 * reload inside the same run does not (sessionStorage dies with the process,
 * so it is exactly "once per launch"). The real app renders underneath from
 * the first paint, so when the video ends the splash just fades away and the
 * app is already warm behind it.
 *
 * The source file ships without audio and as H.264: webviews refuse to
 * autoplay sound without a gesture, and H.264 decodes everywhere HEVC does
 * not. Autoplay with sound is still attempted first in case the embedded
 * audio ever returns; muting is the fallback, not the plan.
 */

import { useEffect, useRef, useState } from "react";

const PLAYED_KEY = "proofstack.intro-played";
/** Mirrors the 700ms fade on `.intro-splash` in styles.css. */
const FADE_MS = 700;
/** If metadata never arrives or `ended` never fires, bail out anyway. */
const HARD_CAP_MS = 8_000;

export function IntroSplash() {
  const [mounted, setMounted] = useState(
    () => sessionStorage.getItem(PLAYED_KEY) !== "1",
  );
  const [fading, setFading] = useState(false);
  const videoRef = useRef<HTMLVideoElement>(null);
  const finishedRef = useRef(false);

  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;

    function finish() {
      if (finishedRef.current) return;
      finishedRef.current = true;
      sessionStorage.setItem(PLAYED_KEY, "1");
      setFading(true);
      window.setTimeout(() => setMounted(false), FADE_MS);
    }

    // Sound first; a refused autoplay falls back to muted, which always plays.
    video.play().catch(() => {
      video.muted = true;
      void video.play().catch(finish);
    });

    video.addEventListener("ended", finish);
    video.addEventListener("error", finish);
    const onMetadata = () => {
      // Small tail so the last frame settles before the fade starts.
      window.setTimeout(finish, video.duration * 1000 + 250);
    };
    video.addEventListener("loadedmetadata", onMetadata);
    const cap = window.setTimeout(finish, HARD_CAP_MS);
    const skip = () => finish();
    window.addEventListener("pointerdown", skip);
    window.addEventListener("keydown", skip);

    return () => {
      video.removeEventListener("ended", finish);
      video.removeEventListener("error", finish);
      video.removeEventListener("loadedmetadata", onMetadata);
      window.clearTimeout(cap);
      window.removeEventListener("pointerdown", skip);
      window.removeEventListener("keydown", skip);
    };
    // Runs once per mount of the overlay.
  }, []);

  // Deliberately last: every hook above has run by here, so dropping out of
  // the tree after the fade can never change the hook count between renders.
  if (!mounted) return null;

  return (
    <div className="intro-splash" data-fading={fading || undefined}>
      <video ref={videoRef} src="/intro.mp4" autoPlay playsInline preload="auto" />
    </div>
  );
}
