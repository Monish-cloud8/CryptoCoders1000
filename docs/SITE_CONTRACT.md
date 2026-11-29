# The desktop's account flow

Sign-in and account creation happen on ProofStack's website. The desktop app
opens the hosted page with a short-lived, random loopback callback. After the
browser session is complete, the website stores the Supabase session behind a
short-lived one-time code and navigates the browser to the loopback callback
with only that random code. Rust exchanges the code directly with the site,
validates the session, and stores it in the platform secure credential store.
Supabase tokens never travel in the URL or renderer.

## The flow

1. **Launch.** The intro animation plays (every launch), then the app checks
   for a stored session. No session → the hosted sign-in gate.
2. **Sign in or create an account.** The gate opens `{site}/sign-in` or
   `{site}/sign-up` with a one-time local callback. Callback URL and state are
   sibling query params (`next=/desktop/complete&callback=…&state=…`), not a
   nested `next` query, so Google/GitHub OAuth cannot drop `state`. The website
   also stores that pair in a 30-minute first-party cookie. After email/password,
   OAuth, or email-verification, `/desktop/complete` creates a one-time handoff
   code (30-minute KV TTL) and navigates to the callback with that code. Rust
   exchanges it directly with the website, validates the session, and stores both
   Supabase tokens in the platform secure credential store (macOS Keychain or
   Windows Credential Manager). A legacy `auth-session.json` is read only once
   for migration and removed after a successful secure write. The desktop
   loopback listener waits 30 minutes.
3. **Plan check.** The app calls `GET {site}/api/desktop/session` with
   `Authorization: Bearer {access token}`. The route has Supabase verify the
   token, reads the account name from the user's RLS-protected `profiles` row,
   then reads the plan and billing interval live from Stripe:
   - `200 { "user": { "email", "name" }, "plan": "pro" | "free", "interval": "monthly" | "annual" | null }`
   - `401` — expired/unknown → the app refreshes the session once, then
     signs out if that fails
   - `503` — Stripe unreachable → the app fails closed at the paywall until
     the plan can be verified
   Only `"pro"` unlocks; anything else reads as free.
4. **Free plan → the paywall.** "Continue to checkout" has Rust POST
   `{site}/api/stripe/checkout` with the same bearer, the chosen cycle, and
   `{ "surface": "desktop" }`; the site creates a hosted Stripe Checkout
   session and returns its `url`, which the app opens in the browser. The
   browser never needs its own session. Website callers omit `surface` and
   continue to receive the Checkout Elements `clientSecret` contract.
5. **After payment**, the paywall — polling every 4 s while it is on screen —
   sees the plan flip to pro and unlocks by itself.
6. **Token expiry.** Access tokens last about an hour. Any 401 from the site
   triggers one refresh (`grant_type=refresh_token`); an unrefreshable
   session is a dead session and ends at the sign-in form honestly.
7. **Pro plan → the app.** Every later launch goes straight in.

## Keys and configuration

- The Supabase URL and **publishable** key live in
  `src-tauri/src/auth.rs` (they are public by design — the site ships them to
  every browser too). Override for development with `PROOFSTACK_SUPABASE_URL`
  / `PROOFSTACK_SUPABASE_KEY`.
- All builds use the public production origin, `https://proofstack.org`, by
  default. Override with `PROOFSTACK_SITE_URL` when intentionally using a
  local or staging environment.
- `STRIPE_SECRET_KEY` stays in the site's `.env.local` and must never leave
  the server.

## Endpoints (site side)

| Endpoint | Auth | Purpose |
| --- | --- | --- |
| `GET /desktop/complete` | Browser Supabase session | Creates a short-lived one-time handoff and navigates the browser to the desktop callback with only the random code |
| `POST /api/desktop/handoff` | Browser cookie session | Creates the short-lived one-time handoff code |
| `POST /api/desktop/handoff/exchange` | One-time code + desktop state | Consumes the handoff once and returns the Supabase session to the desktop backend |
| `GET /api/desktop/session` | `Authorization: Bearer <Supabase access token>` | Verify the session, return `{ user: { email, name }, plan, interval }` |
| `POST /api/stripe/checkout` | Cookie session **or** the same bearer; body `{ period: "monthly" \| "annual", surface?: "desktop" }` | Create a Stripe Checkout session; desktop returns `{ url }`, website callers return `{ clientSecret }` for Checkout Elements |

## App-side surface

| Piece | File |
| --- | --- |
| Supabase password grant, refresh, logout | `src-tauri/src/auth.rs` |
| Plan check + checkout hand-off | same file, "The site client" section |
| Hosted auth gate + browser callback | `src/components/auth/AuthGate.tsx`, `src-tauri/src/auth.rs` |
| State machine + polling | `src/workspace/useAuth.ts`, `src/workspace/auth.ts` |
| Paywall | `src/pages/Subscribe.tsx` |

## Notes

- Account creation, sign-in, and password reset stay on the website; the gate
  opens `{site}/sign-up`, `{site}/sign-in`, and `{site}/forgot-password` in the
  browser. The sign-in and sign-up pages preserve the callback through OAuth
  and email verification.
- Sign-out revokes the token at Supabase (best effort), removes the platform
  secure-store session entry, and removes any legacy local file. The account
  and subscription survive.
- When a Stripe webhook and a local subscription record eventually exist,
  `lib/stripe-plan.ts` becomes a table lookup and nothing else changes.
