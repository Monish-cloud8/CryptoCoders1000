import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { ErrorBoundary } from "./components/ErrorBoundary";
// The bench's mono. Cabinet Grotesk and Switzer are variable fonts declared
// with @font-face in styles.css; this one ships as static weights.
import "@fontsource/commit-mono/latin-400.css";
import "@fontsource/commit-mono/latin-700.css";
// The evidence surface's type — a different family on purpose, so a reader
// knows they have moved before they have read a word. Bundled locally, like
// everything else: nothing loads from a CDN.
import "@fontsource/ibm-plex-sans/400.css";
import "@fontsource/ibm-plex-sans/500.css";
import "@fontsource/ibm-plex-sans/600.css";
import "@fontsource/ibm-plex-sans-condensed/600.css";
import "@fontsource/ibm-plex-mono/400.css";
import "@fontsource/ibm-plex-mono/500.css";
import "./styles.css";
import { watchFullscreen } from "./workspace/chrome";
import { applyTheme, readPreference, watchSystemTheme } from "./workspace/theme";

// Before first paint, so a light-theme user never sees a dark flash. The
// *preference* is what is replayed — resolving it here is what makes "system"
// follow the OS at launch rather than at the next click.
applyTheme(readPreference());
// And keeps following it: the OS switching at sunset moves the app with it.
watchSystemTheme();

// macOS puts its traffic lights over the top-left of the window, so the custom
// titlebar has to hold that corner clear. Which platform we are on is a fact
// about the chrome, not about the app, so it is stamped on <html> and answered
// in CSS rather than threaded through React.
if (navigator.platform.startsWith("Mac") || /Mac/.test(navigator.userAgent)) {
  document.documentElement.dataset.platform = "macos";
}

// Fullscreen takes those traffic lights away again, so the corner it holds
// clear has to close up behind them. Async, and never blocking first paint:
// the windowed layout is what the app opens as either way.
void watchFullscreen();

// Looping status animations repaint every frame. While the window is in the
// background nobody sees them, so they pause and give that CPU to the agents.
const markBackground = () => {
  document.documentElement.toggleAttribute(
    "data-app-background",
    document.hidden || !document.hasFocus(),
  );
};
window.addEventListener("focus", markBackground);
window.addEventListener("blur", markBackground);
document.addEventListener("visibilitychange", markBackground);
markBackground();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </React.StrictMode>,
);
