import assert from "node:assert/strict";
import { test } from "node:test";
import { agentMediaByEvent, extractChatMedia } from "./chatMedia.ts";
import type { SessionEvent } from "./chatEvents.ts";

test("extractChatMedia finds local generated images and videos with spaces", () => {
  const media = extractChatMedia(
    "Saved `/Users/me/Desktop/Minimax H3 max/final/shot-01.mp4` and '/Users/me/out/final image.png'.",
  );
  assert.deepEqual(
    media.map(({ kind, name }) => ({ kind, name })),
    [
      { kind: "video", name: "shot-01.mp4" },
      { kind: "image", name: "final image.png" },
    ],
  );
});

test("extractChatMedia understands structured plugin URLs without extensions", () => {
  const media = extractChatMedia(
    JSON.stringify({ output: { video_url: "https://cdn.example.test/generated/abc123" } }),
  );
  assert.equal(media.length, 1);
  assert.equal(media[0]?.kind, "video");
  assert.equal(media[0]?.source, "https://cdn.example.test/generated/abc123");
});

test("extractChatMedia treats screenshot and cua paths as images when the extension matches", () => {
  const media = extractChatMedia(
    "Captured `/tmp/cua/session/screenshot.png` and /var/folders/xx/get_window_state-1.jpg",
  );
  assert.deepEqual(
    media.map(({ kind, name }) => ({ kind, name })),
    [
      { kind: "image", name: "screenshot.png" },
      { kind: "image", name: "get_window_state-1.jpg" },
    ],
  );
});

test("extractChatMedia understands labeled media URLs without extensions", () => {
  const media = extractChatMedia(
    "Video URL: https://cdn.example.test/generated/signed-asset?token=abc123",
  );
  assert.equal(media.length, 1);
  assert.equal(media[0]?.kind, "video");
  assert.equal(
    media[0]?.source,
    "https://cdn.example.test/generated/signed-asset?token=abc123",
  );
});

test("agentMediaByEvent renders tool media once even when assistant repeats it", () => {
  const path = "/Users/me/output/final.mp4";
  const events: SessionEvent[] = [
    {
      kind: "tools",
      id: 1,
      calls: [
        {
          id: "tool-1",
          name: "video.generate",
          category: "other",
          label: "generate video",
          file: null,
          added: 0,
          removed: 0,
          input: "{}",
          result: JSON.stringify({ video_path: path }),
          errored: false,
          done: true,
        },
      ],
    },
    { kind: "assistant", id: 2, text: `Done: ${path}`, streaming: false },
  ];
  const byEvent = agentMediaByEvent(events);
  assert.equal(byEvent.get(1)?.[0]?.source, path);
  assert.equal(byEvent.has(2), false);
});
