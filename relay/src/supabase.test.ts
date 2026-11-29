import { afterEach, describe, expect, it, vi } from "vitest";
import { verifySupabaseAccessToken } from "./supabase";

describe("Supabase ownership validation", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("validates through Supabase without trusting a client user id", async () => {
    const fetchMock = vi.fn(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        expect(String(input)).toBe("https://project.supabase.co/auth/v1/user");
        expect(init?.headers).toEqual({
          apikey: "publishable-test-key",
          Authorization: "Bearer short-lived-test-token",
        });
        return new Response(JSON.stringify({ id: "user-from-supabase" }), {
          status: 200,
        });
      },
    );
    vi.stubGlobal("fetch", fetchMock);

    await expect(
      verifySupabaseAccessToken(
        "short-lived-test-token",
        "https://project.supabase.co",
        "publishable-test-key",
      ),
    ).resolves.toBe("user-from-supabase");
  });

  it("rejects invalid or unavailable Supabase responses", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response("", { status: 401 })),
    );
    await expect(
      verifySupabaseAccessToken(
        "expired-token",
        "https://project.supabase.co",
        "key",
      ),
    ).resolves.toBeNull();
  });
});
