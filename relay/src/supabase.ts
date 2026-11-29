type SupabaseUser = { id?: unknown };

/**
 * Validates the bearer token at Supabase's user endpoint. The relay never
 * stores or logs the token; it retains only the returned immutable user id.
 */
export async function verifySupabaseAccessToken(
  token: string,
  supabaseURL: string | undefined,
  publishableKey: string | undefined,
): Promise<string | null> {
  if (!token || !supabaseURL || !publishableKey) return null;

  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 5_000);
  try {
    const response = await fetch(
      `${supabaseURL.replace(/\/$/, "")}/auth/v1/user`,
      {
        headers: {
          apikey: publishableKey,
          Authorization: `Bearer ${token}`,
        },
        signal: controller.signal,
      },
    );
    if (!response.ok) return null;
    const user = (await response.json()) as SupabaseUser;
    return typeof user.id === "string" && user.id.length > 0 ? user.id : null;
  } catch {
    return null;
  } finally {
    clearTimeout(timeout);
  }
}
