export type PairingRecord = {
  expiresAt: number;
  used: boolean;
};

export type ClientRecord = {
  clientId: string;
  createdAt: number;
  ownerUserId: string;
  /**
   * Transport capability is bound to the durable client credential. An absent
   * value is an older, explicitly legacy record and must remain V1-compatible.
   */
  tunnelV2?: boolean;
  name?: string;
  platform?: string;
  lastSeenAt?: number;
};

export type PairingState = "valid" | "expired" | "used";

export async function hashCredential(value: string): Promise<string> {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(value),
  );
  return [...new Uint8Array(digest)]
    .map((byte) => byte.toString(16).padStart(2, "0"))
    .join("");
}

export function newCredential(): string {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary)
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replaceAll("=", "");
}

export function equalCredential(left: string, right: string): boolean {
  if (left.length !== right.length) return false;
  let difference = 0;
  for (let index = 0; index < left.length; index += 1) {
    difference |= left.charCodeAt(index) ^ right.charCodeAt(index);
  }
  return difference === 0;
}

export function pairingState(record: PairingRecord, now: number): PairingState {
  if (record.used) return "used";
  if (record.expiresAt <= now) return "expired";
  return "valid";
}

export function registrationAccepts(
  storedHash: string | null,
  candidateHash: string,
): boolean {
  return storedHash === null || equalCredential(storedHash, candidateHash);
}

export function clientRequiresTunnelV2(
  record: Pick<ClientRecord, "tunnelV2">,
): boolean {
  return record.tunnelV2 === true;
}

export function validDeviceId(value: unknown): value is string {
  return (
    typeof value === "string" &&
    /^desktop_[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(
      value,
    )
  );
}
