import { Component, type ErrorInfo, type ReactNode } from "react";

type ErrorBoundaryProps = { children: ReactNode };
type ErrorBoundaryState = { error: Error | null };

/** WebKit's dynamic import() rejection. The failed record survives a redraw. */
function moduleScriptFailed(error: Error): boolean {
  return /module script failed|Failed to fetch dynamically imported module/i.test(
    error.message,
  );
}

/**
 * The last line between one bad render and a blank window.
 *
 * Terminal sessions belong to Rust and keep running whatever React does, and
 * a live pane's emulator is held in a module cache rather than in the tree —
 * so re-rendering from here gets the workspace back with its scrollback
 * intact. A failed module script is the exception: WebKit keeps the
 * rejection for the life of the document, so Try again reloads.
 */
export class ErrorBoundary extends Component<
  ErrorBoundaryProps,
  ErrorBoundaryState
> {
  state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    // Nothing leaves the machine; this is what the user can quote to us.
    console.error("FlagForge AI render failure", error, info.componentStack);
  }

  render() {
    const { error } = this.state;
    if (error === null) return this.props.children;
    return (
      <div className="crash" role="alert">
        <div className="crash__panel">
          <h1 className="crash__title">A screen failed to render.</h1>
          <p className="crash__note">
            Your terminal sessions are unaffected — they run outside this
            window and are still going.
            {moduleScriptFailed(error)
              ? " Try again reloads this window so the screen can be fetched again."
              : " Try again redraws the app and keeps them on screen with their output."}
          </p>
          <pre className="crash__detail">{error.message}</pre>
          <div className="crash__actions">
            <button
              type="button"
              className="pane-btn"
              onClick={() => window.location.reload()}
            >
              Reload the window
            </button>
            <button
              type="button"
              className="pane-btn pane-btn--accent"
              onClick={() => {
                // A rejected module script stays rejected for this document.
                // Clearing the boundary only paints the same failure again.
                if (moduleScriptFailed(error)) {
                  window.location.reload();
                  return;
                }
                this.setState({ error: null });
              }}
            >
              Try again
            </button>
          </div>
        </div>
      </div>
    );
  }
}
