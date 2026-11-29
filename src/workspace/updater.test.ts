import assert from "node:assert/strict";
import test from "node:test";
import { checkForAppUpdate, installAppUpdate, isTauriDesktop, normalizeReleaseNotes } from "./updater.ts";

test("release notes are compacted and bounded for the update notice", () => {
  assert.equal(normalizeReleaseNotes("  Fix\n\nterminal   startup.  "), "Fix terminal startup.");
  assert.equal(normalizeReleaseNotes("   "), null);
  const notes = normalizeReleaseNotes("x".repeat(600));
  assert.equal(notes?.length, 480);
  assert.equal(notes?.endsWith("…"), true);
});

test("the updater is disabled in the plain Vite browser", () => {
  assert.equal(isTauriDesktop(), false);
});

test("the page keeps complete release notes while the notice stays compact", async () => {
  const originalWindow = Object.getOwnPropertyDescriptor(globalThis, "window");
  const notes = "Fixed terminal startup.\n\n" + "Release details. ".repeat(50);
  const events: string[] = [];
  const updaterOptions: unknown[] = [];
  Object.defineProperty(globalThis, "window", {
    configurable: true,
    value: {
      __TAURI_INTERNALS__: {
        transformCallback: () => 1,
        invoke: async (command: string, args: any) => {
          events.push(command);
          if (command === "plugin:updater|check") {
            updaterOptions.push(args);
            return { rid: 1, version: "0.1.5", currentVersion: "0.1.4", body: notes };
          }
          if (command === "plugin:updater|download_and_install") {
            updaterOptions.push(args);
            args.onEvent.onmessage({ event: "Started", data: { contentLength: 100 } });
            args.onEvent.onmessage({ event: "Progress", data: { chunkLength: 50 } });
            args.onEvent.onmessage({ event: "Finished" });
          }
          if (command === "plugin:process|restart") throw new Error("Restart unavailable");
        },
      },
    },
  });
  try {
    const full = await checkForAppUpdate({ fullNotes: true });
    const compact = await checkForAppUpdate();
    assert.equal(full?.notes, notes.trim());
    assert.equal(compact?.notes?.length, 480);
    assert.equal(full?.currentVersion, "0.1.4");
    assert.equal(full?.date, null);
    assert.deepEqual(updaterOptions, [{ timeout: 20_000 }, { timeout: 20_000 }]);
    const progress: unknown[] = [];
    assert.equal(await installAppUpdate(full!, (value) => progress.push(value)), false);
    assert.deepEqual(progress[1], { downloadedBytes: 50, contentLength: 100 });
    await full?.close();
    await compact?.close();
    assert.equal(events.filter((event) => event === "plugin:resources|close").length, 2);
  } finally {
    if (originalWindow) Object.defineProperty(globalThis, "window", originalWindow);
    else Reflect.deleteProperty(globalThis, "window");
  }
});
