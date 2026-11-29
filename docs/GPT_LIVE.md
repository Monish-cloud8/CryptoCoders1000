# GPT-Live voice

The iOS Voice tab uses GPT-Live 1 through the authenticated Proofstack Desktop relay.

The Cloudflare DeviceRoom must allowlist `voice.session.start`, `voice.session.audio`, `voice.session.command`, and `voice.session.stop`. Unknown operations close the iPhone websocket as `malformed_payload`, which the iOS client reports as “Connection to Proofstack Desktop was lost.” Live audio is forwarded without a pending-request slot, and `voice-*` events are not written into sequenced replay.

Desktop presents its Supabase access token only at `desktop.authenticate`. A Worker deploy or network drop then reconnects; that handshake must refresh an expired JWT or the DeviceRoom has no desktop socket and iOS reports “Proofstack Desktop is offline.”

The OpenAI credential is server-side only. Save it once in Proofstack Desktop → Remote Access → GPT-Live OpenAI key (the same Keychain slot as Settings → Providers → OpenAI). `OPENAI_API_KEY` in the process environment still works as an override. The iOS app never stores the key.

The bridge connects to `wss://api.openai.com/v1/live/sessions`, starts `gpt-live-1` with client delegation, streams mono PCM16 audio at 24 kHz, and forwards bounded audio/transcript/delegation events to the paired iPhone. The iOS bundle contains no OpenAI credential.

GPT-Live client delegation is intentionally routed through the existing iOS navigation and Proofstack Manager paths. Mutating workspace work continues to use the desktop plan/approval gates.

Do not commit the environment value, place it in the iOS app, or paste it into logs. Rotate any key that has been shared in chat, source, screenshots, or shell history before enabling this feature.
