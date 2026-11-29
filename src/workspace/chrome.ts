/**
 * Whether the window is in macOS fullscreen, answered in CSS rather than React.
 *
 * The titlebar holds its top-left corner clear for the traffic lights — 72px of
 * reservation, `--tbar-lights`, because macOS draws those buttons over our
 * webview and the app must not put anything under them.
 *
 * Fullscreen takes the traffic lights away. The reservation does not know that,
 * so the title and its controls sit stranded to the right of 72px of nothing.
 * This stamps `<html data-fullscreen>` so the stylesheet can collapse the gap
 * and let the cluster sit against the left edge where it belongs.
 *
 * Same reasoning as `data-platform` and `data-theme`: a fact about the chrome
 * belongs on the root element, not threaded through the component tree.
 */

/** True while the window is fullscreen. Read by `[data-fullscreen="true"]`. */
function stamp(fullscreen: boolean): void {
  document.documentElement.dataset.fullscreen = fullscreen ? "true" : "false";
}

/**
 * Follows the window's fullscreen state for as long as the app is open.
 *
 * There is no fullscreen event in Tauri, so the state is re-read on every
 * resize — entering and leaving fullscreen both resize the window. The DOM is
 * only touched when the answer changes, so a live window drag costs one cheap
 * getter per frame and nothing else.
 *
 * Off the desktop app — the dev server opened in a plain browser — there is no
 * Tauri window to ask, and the app stays in its windowed layout.
 */
export async function watchFullscreen(): Promise<void> {
  try {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    const win = getCurrentWindow();

    let current = await win.isFullscreen();
    stamp(current);

    await win.onResized(() => {
      void win.isFullscreen().then((next) => {
        if (next === current) return;
        current = next;
        stamp(next);
      });
    });
  } catch {
    // No Tauri window. Windowed layout is the right answer in a browser tab.
    stamp(false);
  }
}
