# TomChat development roadmap

## Current phase — Pear/Bare migration and cross-platform validation

The Pear/Bare P2P backend is the sole target architecture on `main`. Android has an embedded Bare Kit host and Pear-backed encrypted chat path. Linux has Pear identity and contact-card foundations; its Bare Kit C host, worker lifecycle and GTK UI integration remain outstanding. Keep the project experimental until the release gates below are demonstrated.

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
1. Complete Linux Bare Kit C host/FFI, worker lifecycle and IPC bridge.
2. Route the Linux GTK conversation UI through the shared Pear worker.
3. Verify Android-to-Android and Android-to-Linux contact trust, discovery, message replication, ordering, duplicate/replay handling and reconnect.
4. Migrate voice and media call signalling/sessions to Pear; then remove the legacy Noise transport and JNI/API surface.
5. Complete peer discovery and NAT traversal with physical-device tests across separate networks, including restrictive NAT, CGNAT, IPv6 and UDP-blocked networks.
6. Migrate the Windows native client to the Pear architecture before considering it supported.
7. Complete storage lifecycle, backup/recovery, privacy review and independent security review.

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
- Shared IPC framing, worker lifecycle and Pear-backed conversation UI.

### Windows
- Native Rust desktop UI and OS-protected local identity storage.
- Port the trusted-contact and Pear host integration; the earlier Noise-based prototype is not the final backend.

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
