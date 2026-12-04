# Pear P2P backend migration

## Decision

TomChat will adopt a shared Bare worker with Holepunch P2P building blocks while
keeping its native Android (Kotlin/Compose) and Linux (Rust/GTK4) interfaces.
This is a backend replacement, not a Pear desktop-shell rewrite. Pear's current
desktop platform API is not the mobile embedding API: TomChat will embed the
Bare runtime and run the shared Pear-end/P2P worker inside each native client.
The native Android and Linux user interfaces remain.

Upstream references:

- Pear platform and Bare/P2P layer separation: https://docs.pears.com/
- Hyperswarm topic discovery and encrypted transport: https://docs.pears.com/p2p/reference/building-blocks/hyperswarm/
- Shared worker pattern: https://github.com/holepunchto/hello-pear-worker

## Platform compatibility decision

TomChat is moving to Pear/Bare as its only P2P backend. There will be no
permanent Rust Noise fallback or split backend by Android version.

The Pear-backed Android client now targets API 29 (Android 10) or newer.
The Android Gradle plugin and Kotlin toolchain have been upgraded for the
Bare Kit Kotlin binding, and the app now declares the Bare Kit runtime. Android 8/9 (API 26–28) will no longer
be supported by the Pear-only Android client.

For Linux, the existing GTK4/Rust UI remains native. Embed the Bare Kit C API
behind a small Rust FFI boundary. Native library packaging, ABI builds,
lifecycle and IPC framing must be validated as part of the host integration.

## Target architecture

- Native UI: Android Kotlin/Compose and Linux Rust/GTK4 remain in place.
- P2P worker: one JavaScript worker running on Bare.
- Discovery and encrypted transport: Hyperswarm / HyperDHT.
- Durable replicated data: Corestore and Hypercore; Hyperbee indexes message
  records. Multi-writer conversation semantics will be evaluated separately
  (Autobase or per-device writer feeds).
- Host boundary: framed IPC with a versioned JSON protocol. The host owns
  platform lifecycle, identity/key access, notifications, and user interface.
- No TomChat application server, central account service, relay, hosted
  discovery service, push gateway, or central message store is introduced.

## Security boundary — do not bypass

Hyperswarm's encrypted connection is not, by itself, proof that a transport
public key belongs to a TomChat contact. The worker only accepts a remote key that the native host has already verified
against the existing signed contact card, independently checked fingerprint,
and identity-to-transport-key binding. Unknown, legacy, changed, or downgraded
identities are rejected and banned from reconnecting until explicitly trusted.
The worker never authorizes a peer merely because it knows a swarm topic.

The worker receives a dedicated local Pear/Hyperswarm transport identity and
a per-contact conversation key from the native host. It configures Hyperswarm
with that identity and only attaches replication when the remote Hyperswarm
public key exactly matches the transport identity bound to a trusted contact
card. Existing X25519 contact identity material must be bound to the new
transport identity through a reviewed, signed migration/update to the contact
trust record; do not assume an existing Noise static key is automatically a
Hyperswarm identity. Each contact has an isolated
Corestore directory and a pair of deterministically derived device-writer
Hypercores, preventing one contact's replication stream from receiving another
contact's conversation. The conversation key must be derived by the native host
from the X25519 shared secret with domain separation; that derivation and host
provisioning adapter are not yet implemented.
Until it is, the new backend is experimental and must not be enabled for
ordinary messaging.

The old Rust Noise transport is not a fallback target. It remains temporarily
for the existing Android/Linux call paths and is being removed as those paths
are migrated. The Android chat screen now uses Pear message replication, but
legacy connection and voice-call code still exists. The final Pear-only app
must route all P2P discovery, sessions and replication through the shared Bare
worker and remove the old Noise transport and JNI/API surface; do not ship a
dual-backend mode.

## Worker IPC v1

Every IPC frame is a 4-byte big-endian unsigned length followed by one UTF-8
JSON object with version: 1 and a type string. The Kotlin host and Bare worker
both enforce the 64 KiB frame limit and buffer partial reads. The worker accepts:

- swarm:join — join a 32-byte shared topic (hex).
- peer:trust / peer:untrust — add or remove a verified contact key and its
  pairwise conversation key.
- message:append — persist an already end-to-end-encrypted message for one
  trusted contact. The worker stores ciphertext only.
- message:list — return the local and remote writer feeds for one contact.
- backend:close — clean shutdown.

Worker events include backend:ready, identity:configured, peer:authorized,
peer:rejected, peer:closed, message:stored, message:list-result, and backend:error.

Frames are capped at 64 KiB; encrypted message payloads are capped at 24 KiB. The protocol
is intentionally versioned so Android and Linux can migrate independently.

## Implementation phases

1. Foundation (this change): add the shared Bare worker, IPC framing,
   Hyperswarm discovery/transport, per-contact Corestore isolation,
   device-writer Hypercore feeds, Hyperbee indexes and protocol tests.
2. Android host (in progress): upgrade the Android toolchain, set minSdk 29,
   add the Bare Kit Kotlin runtime, add a Kotlin IPC host, and package the
   worker plus linked native addons with Bare Pack/Bare Link. Complete secure
   Pear identity provisioning and route native chat actions through this host.
3. Linux desktop host: use the shared Rust Bare Kit C-API host, package a
   host-native worker bundle with bare-pack, and connect the GTK lifecycle to
   versioned worker IPC. Then complete identity provisioning and chat cutover.
4. Windows desktop host: reuse the same Rust IPC codec and Bare Kit C-API host,
   package a Windows-native worker bundle, and add DPAPI-backed Pear identity
   and signed V3 contact-card support. Then complete identity provisioning
   and chat cutover.
5. Identity migration: define and implement signed binding of each trusted
   TomChat contact to its new Pear/Hyperswarm transport identity. Derive
   per-contact encryption keys with domain-separated HKDF and fail closed
   on unknown, changed or downgraded identities.
6. Replication semantics: test device-writer feeds, message ordering,
   deletion/tombstone rules, duplicate handling, reconnect and bounded storage.
7. Cutover: route both native clients exclusively through Pear, remove the old
   Noise transport and JNI/API surface, and pass Android-to-Android and
   Android-to-Linux acceptance tests before release.

## Current implementation status

The Pear/Bare backend migration foundation is merged on `main`. The desktop work is still on PR #33 and has not been merged to main. CI for the current branch is queued; passing Android/main CI does not validate the new desktop integration. Automated builds alone do not establish physical-device interoperability or production readiness.

- Android now has a Bare Kit Kotlin host bridge, a Bare Pack/Bare Link build
  script, app-lifecycle worker startup, and a 4-byte length-prefixed IPC codec.
  It creates a Keystore-wrapped Pear X25519 identity, signs it into V3 contact
  cards, derives per-contact keys with X25519 + HKDF-SHA256, and routes the
  Android chat screen through AES-256-GCM ciphertext in the replicated feeds.
- Linux creates and stores a separate Pear X25519 identity in Secret Service,
  derives pairwise HKDF material, and reads/writes signed V3 contact cards.
  The shared Rust Bare Kit C-API host, typed IPC codec and GTK worker polling
  now provision the worker with the local identity and verified V3 contact
  keys, derive pairwise conversation keys and join the corresponding swarms.
  AES-GCM message sending, bounded recent-history retrieval and sender
  fingerprint checks are now wired into the GTK chat view. Older-history
  pagination is not implemented yet. Legacy Noise direct connect/listen
  controls are disabled in this migration branch. Physical replication/reconnect
  testing and voice/media cutover remain outstanding.
- Windows now stores a dedicated Pear X25519 transport identity under
  Windows DPAPI (CurrentUser), validates the public/private keypair on load,
  and configures the shared Pear worker through the same Rust host and IPC
  protocol. Windows signed V3 contact-card signing/verification, protected
  trusted-contact storage and native conversation UI are still outstanding.
  The current Windows host is a console bootstrap, not the finished GUI.
- Desktop packaging must ship a compatible Bare Kit 3.x shared library, the
  platform-native worker bundle and all native addons. The host deliberately
  fails to start if either runtime or bundle is missing; the final Pear-only
  release must not silently fall back to the legacy Noise transport.
- Voice calls and other real-time media have not yet been migrated to Pear.
- The worker cannot start discovery until the native host supplies a valid
  local keypair and verified per-contact conversation keys.
- The worker has per-contact storage and separate device-writer feeds, but
  end-to-end replication, conflict handling, and history reconciliation have
  not yet been integration-tested.
- Android minimum SDK is now 29 (Android 10) for the current Bare Kit Kotlin
  binding.
- No production readiness, real-device compatibility, or security audit is
  claimed.
