import type { ProviderAccount } from "../types";

/** Finds the profile created by one add response without assuming list order. */
export function addedProviderAccount(
  previousIds: Iterable<string>,
  accounts: ProviderAccount[],
  agentId: string,
): ProviderAccount | null {
  const previous = new Set(previousIds);
  return (
    accounts.find(
      (account) => account.agentId === agentId && !previous.has(account.id),
    ) ?? null
  );
}
