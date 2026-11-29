import { describe, expect, it } from "vitest";
import {
  equalCredential,
  hashCredential,
  clientRequiresTunnelV2,
  newCredential,
  pairingState,
  registrationAccepts,
  validDeviceId,
} from "./auth";

describe("relay credentials", () => {
  it("hashes credentials without retaining the raw value", async () => {
    const raw = newCredential();
    const hash = await hashCredential(raw);
    expect(hash).not.toBe(raw);
    expect(equalCredential(hash, await hashCredential(raw))).toBe(true);
    expect(equalCredential(hash, await hashCredential(newCredential()))).toBe(
      false,
    );
  });

  it("accepts only opaque desktop UUID identities", () => {
    expect(validDeviceId("desktop_00000000-0000-4000-8000-000000000000")).toBe(
      true,
    );
    expect(validDeviceId("desktop_other")).toBe(false);
    expect(validDeviceId("desktop_/Users/user")).toBe(false);
  });

  it("keeps registration idempotent and rejects a different desktop secret", async () => {
    const first = await hashCredential("first");
    const second = await hashCredential("second");
    expect(registrationAccepts(null, first)).toBe(true);
    expect(registrationAccepts(first, first)).toBe(true);
    expect(registrationAccepts(first, second)).toBe(false);
  });

  it("enforces single-use and expiry for pairing records", () => {
    expect(pairingState({ used: false, expiresAt: 20 }, 10)).toBe("valid");
    expect(pairingState({ used: false, expiresAt: 10 }, 10)).toBe("expired");
    expect(pairingState({ used: true, expiresAt: 20 }, 10)).toBe("used");
  });

  it("binds V2 transport to the durable client record while preserving legacy records", () => {
    expect(clientRequiresTunnelV2({ tunnelV2: true })).toBe(true);
    expect(clientRequiresTunnelV2({ tunnelV2: false })).toBe(false);
    expect(clientRequiresTunnelV2({})).toBe(false);
  });
});
