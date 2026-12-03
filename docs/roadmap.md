# TomChat development roadmap

## Current phase — Pear/Bare migration and cross-platform validation

The Pear/Bare P2P backend is the sole target architecture on `main`. Android has an embedded Bare Kit host and Pear-backed encrypted chat path. The desktop integration branch now provisions the Linux worker with Secret Service identity and verified contact keys, sends AES-GCM encrypted messages and retrieves replicated history. Windows has a DPAPI-protected Pear identity/bootstrap. Linux real-device replication validation and Windows signed-contact/native UI cutover remain outstanding. Keep the project experimental until the release gates below are demonstrated.

### Completed on main
- [x] Native Android Kotlin/Jetpack Compose client foundation.
- [x] Native Linux Rust/GTK4/libadwaita client foundation.
- [x] Shared Pear/Bare worker foundation using Hyperswarm, Corestore/Hypercore and Hyperbee.
- [x] Versioned length-prefixed worker IPC protocol and worker protocol tests.
- [x] Android Bare Kit Kotlin host, worker packaging and lifecycle integration.
- [x] Android Keystore-backed Pear transport identity and signed V3 contact cards.
- [x] Per-contact key derivation and AES-GCM encrypted message records for Pear replication.
- [x] Linux Pear identity and signed V3 contact-card foundations.
- [x] CI workflows for Android, worker protocol and Rust/Linux client.

### Next priorities
1. Complete Linux GTK conversation send/receive/history wiring over the shared Bare Kit worker; identity and trusted-peer key provisioning are now integrated on the development branch.
2. Package and sign the Bare Kit runtime, host-native worker bundle and required native addons for Linux distributions.
3. Add Windows signed V3 contact-card signing/verification and DPAPI-protected trusted-contact storage; Pear X25519 transport identity storage and worker bootstrap are now integrated on the development branch.
4. Build the Windows native conversation UI on the shared worker commands/events and package the Windows Bare Kit runtime, bundle and native addons.
5. Verify Android-to-Android, Android-to-Linux, Android-to-Windows and desktop-to-desktop contact trust, discovery, encrypted message replication, ordering, duplicate/replay handling and reconnect.
6. Migrate voice and media call signalling/sessions to Pear; then remove the legacy Noise transport and JNI/API surface.
7. Complete peer discovery and NAT traversal with physical-device tests across separate networks, including restrictive NAT, CGNAT, IPv6 and UDP-blocked networks.
8. Complete storage lifecycle, backup/recovery, privacy review and independent security review.

## Platform responsibilities

### Android
- Kotlin, Jetpack Compose and Material 3 UI.
- Bare Kit Kotlin host and shared Pear worker lifecycle.
- Android Keystore-backed Pear transport identity and signed V3 contact cards.
- Versioned framed IPC between the native app and worker.
- Android lifecycle, permissions, notifications and audio routing.

### Linux desktop
- Native Rust GTK4/libadwaita application.
- Secret Service/keyring-backed Pear identity and trusted contacts.
- Bare Kit C API embedded behind a small Rust FFI boundary.
- Shared IPC framing, worker lifecycle, verified contact key derivation, swarm joins, AES-GCM message sending and replicated-history display. Physical-device replication/reconnect validation remains outstanding.

### Windows
- Native Rust console host bootstrap, DPAPI-protected Pear X25519 transport identity and shared Bare Kit worker startup.
- Signed V3 contact-card signing/verification, DPAPI trusted-contact storage and the native conversation UI remain outstanding; the earlier Noise-based prototype is not the final backend.

### Shared P2P worker
- Hyperswarm discovery and encrypted peer transport.
- Per-contact Corestore isolation and Hypercore writer feeds.
- Hyperbee message indexes and ciphertext-only replicated message records.
- Versioned, bounded IPC; the native host remains authoritative for identity trust and key provisioning.

## Deferred / gated work

Group messaging (including OpenMLS integration), status updates, file/media transfer and voice/video calling must be integrated with the Pear identity and transport model. Do not reintroduce a central server, hosted message store, TURN relay or plaintext fallback to make these features work.

## Release gates

A wider release requires:
1. CI passing for the exact release commit on every supported platform.
2. Successful install/upgrade tests on each advertised platform.
3. Verified identity persistence, signed contact migration and fingerprint verification.
4. Demonstrated Android-to-Android and Android-to-Linux encrypted messaging on physical devices.
5. Replication, reconnect, duplicate/replay handling and recovery tests.
6. Voice/media migration and regression tests before claiming calling support on Pear.
7. No unresolved critical/high-severity security or data-loss defects.
8. Independent cryptographic/security review and appropriate privacy/age-safety review.

A successful CI run alone is not proof of production readiness.
