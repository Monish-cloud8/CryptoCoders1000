import assert from "node:assert/strict";
import { test } from "node:test";
import {
  defaultView,
  nextWorkspaceView,
  paneView,
  setAllPaneViews,
  setDefaultView,
  setPaneView,
  viewMix,
  type KeyValueStore,
} from "./viewMode.ts";

function memoryStore(): KeyValueStore {
  const map = new Map<string, string>();
  return {
    getItem: (key) => map.get(key) ?? null,
    setItem: (key, value) => void map.set(key, value),
  };
}

test("panes default to terminal and inherit the workspace default", () => {
  const store = memoryStore();
  assert.equal(paneView(store, "t1"), "terminal");
  setDefaultView(store, "chat");
  assert.equal(paneView(store, "t1"), "chat");
  setPaneView(store, "t1", "terminal");
  assert.equal(paneView(store, "t1"), "terminal");
  assert.equal(paneView(store, "t2"), "chat");
});

test("the mix reports all, none and mixed", () => {
  const store = memoryStore();
  const ids = ["a", "b", "c"];
  assert.equal(viewMix(store, ids).state, "terminal");
  setPaneView(store, "a", "chat");
  const mixed = viewMix(store, ids);
  assert.deepEqual(mixed, { chat: 1, total: 3, state: "mixed" });
  setAllPaneViews(store, ids, "chat");
  assert.equal(viewMix(store, ids).state, "chat");
  assert.equal(viewMix(store, []).state, "empty");
});

test("the workspace toggle converts mixed to chat first, then back", () => {
  const store = memoryStore();
  const ids = ["a", "b"];
  setPaneView(store, "a", "chat");
  assert.equal(nextWorkspaceView(viewMix(store, ids), "terminal"), "chat");
  setAllPaneViews(store, ids, "chat");
  assert.equal(nextWorkspaceView(viewMix(store, ids), "chat"), "terminal");
  assert.equal(nextWorkspaceView(viewMix(store, []), "terminal"), "chat");
});

test("setAllPaneViews also moves the default so new panes follow", () => {
  const store = memoryStore();
  setAllPaneViews(store, ["a"], "chat");
  assert.equal(defaultView(store), "chat");
  assert.equal(paneView(store, "new-pane"), "chat");
});

test("a corrupt store falls back rather than throwing", () => {
  const store = memoryStore();
  store.setItem("proofstack.paneViews", "{not json");
  assert.equal(paneView(store, "t1"), "terminal");
});
