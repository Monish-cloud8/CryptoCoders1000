export interface AppUpdateProgress {
  downloadedBytes: number;
  contentLength: number | null;
}

export interface AvailableAppUpdate {
  version: string;
  currentVersion: string;
  notes: string | null;
  date: string | null;
  close: () => Promise<void>;
  install: (
    onProgress: (progress: AppUpdateProgress) => void,
  ) => Promise<void>;
}

type DownloadEvent =
  | { event: "Started"; data: { contentLength?: number } }
  | { event: "Progress"; data: { chunkLength: number } }
  | { event: "Finished" };

const MAX_NOTES_LENGTH = 480;
// A dead release feed must not leave the Updates page in a permanent checking state.
const UPDATE_REQUEST_TIMEOUT_MS = 20_000;

/** Keep release notes useful in the small shell notice without rendering a wall of text. */
export function normalizeReleaseNotes(body: string | null | undefined): string | null {
  const notes = body?.replace(/\s+/g, " ").trim();
  if (!notes) return null;
  return notes.length > MAX_NOTES_LENGTH
    ? `${notes.slice(0, MAX_NOTES_LENGTH - 1).trimEnd()}…`
    : notes;
}

/** Plugin calls are only valid in a Tauri webview; the Vite browser remains a usable preview. */
export function isTauriDesktop(): boolean {
  if (typeof window === "undefined") return false;
  return (
    typeof (window as Window & { __TAURI_INTERNALS__?: unknown })
      .__TAURI_INTERNALS__ !== "undefined"
  );
}

export async function checkForAppUpdate(
  { fullNotes = false }: { fullNotes?: boolean } = {},
): Promise<AvailableAppUpdate | null> {
  if (!isTauriDesktop()) return null;

  const { check } = await import("@tauri-apps/plugin-updater");
  const update = await check({ timeout: UPDATE_REQUEST_TIMEOUT_MS });
  if (update === null) return null;

  return {
    version: update.version,
    currentVersion: update.currentVersion,
    notes: fullNotes ? update.body?.trim() || null : normalizeReleaseNotes(update.body),
    date: update.date ?? null,
    close: () => update.close(),
    install: async (onProgress) => {
      let downloadedBytes = 0;
      let contentLength: number | null = null;
      await update.downloadAndInstall((event: DownloadEvent) => {
        if (event.event === "Started") {
          contentLength = event.data.contentLength ?? null;
          onProgress({
            downloadedBytes: 0,
            contentLength,
          });
        } else if (event.event === "Progress") {
          downloadedBytes += event.data.chunkLength;
          onProgress({ downloadedBytes, contentLength });
        } else {
          onProgress({ downloadedBytes, contentLength });
        }
      }, { timeout: UPDATE_REQUEST_TIMEOUT_MS });
    },
  };
}

/** Returns false only when the update installed but the platform could not relaunch the app. */
export async function installAppUpdate(
  update: AvailableAppUpdate,
  onProgress: (progress: AppUpdateProgress) => void,
): Promise<boolean> {
  await update.install(onProgress);
  try {
    await relaunchUpdatedApp();
    return true;
  } catch {
    return false;
  }
}

export async function relaunchUpdatedApp(): Promise<void> {
  const { relaunch } = await import("@tauri-apps/plugin-process");
  await relaunch();
}
