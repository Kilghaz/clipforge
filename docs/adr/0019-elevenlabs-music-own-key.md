# ADR-0019: Generated music from ElevenLabs with the user's own key

Date: 2026-10-12
Status: Accepted (supersedes the "cloud APIs, any AI features" non-goal of
`docs/PLAN.md` §1.2)

## Context

Finding music that fits the mood and length of a slideshow, and that may be
used legally, is a common sticking point (#18). ClipForge v1 ruled out cloud
APIs and AI features (PLAN.md §1.2) to stay offline, private and simple. A
music generator is the first feature that needs a network service.

Suno, the original idea, has no public API (partner-only since July 2026).
ElevenLabs Music has self-serve API keys, a documented REST endpoint
(`POST /v1/music`, 3 s to 5 min per request) and allows commercial use on
its paid plans. Google Lyria (licence unclear), MiniMax and Mureka were
considered and not chosen.

## Decision

- ClipForge talks to ElevenLabs Music only when the user asks for it, with
  the user's own API key. We never provide, proxy or pay for a key.
- A new crate `clipforge-online` holds the HTTP client and the generation
  job. It depends only on `clipforge-jobs`; `app` is its only user. HTTP is
  blocking `ureq` with rustls (no async runtime, no OpenSSL, matching the
  thread-based job scheduler). The client sits behind a `Transport` trait, so
  tests never touch the network.
- The key lives in the OS credential store (macOS Keychain, Windows
  Credential Manager) through `clipforge-platform::keychain` (`keyring`
  crate). It is never written to the settings file, a project file or logs.
- Request: `POST https://api.elevenlabs.io/v1/music?output_format=mp3_44100_192`
  with header `xi-api-key` and JSON `{prompt, music_length_ms, model_id,
  force_instrumental}`. MP3 at 192 kbit/s is what every plan with music
  access may request and what our decoders read.
- A show longer than the 5-minute limit gets the fewest equal consecutive
  tracks that cover it; the dialog says how many before anything is sent.
- Results are files in `<data>/generated-music/`, imported into the library
  and added to the music track as one command (one undo step) only after the
  user listened and chose Add. Discard deletes them.
- Only the description, the length, the model and the vocals switch leave
  the machine. The dialog says so and links the ElevenLabs music terms.

## Consequences

- ClipForge has a network dependency for one optional feature; everything
  else stays offline. Errors (bad key, no network, quota, plan without music
  access, rejected description) are mapped to typed errors with translated
  messages.
- `keyring`, `ureq` and rustls enter the tree; `cargo deny` checks them.
- Future providers (Suno once it has an API) plug in next to the ElevenLabs
  client in `clipforge-online`; a provider change needs a new ADR.
- Generated tracks are ordinary audio files; their usage rights depend on the
  user's ElevenLabs plan, which ClipForge cannot check.
