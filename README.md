# TomChat

TomChat is a decentralised peer-to-peer messaging prototype with native clients:

- **Android:** Kotlin, Jetpack Compose and Material 3, embedding the shared Pear/Bare P2P worker.
- **Linux desktop:** Rust, GTK4 and libadwaita, with the shared Bare Kit C-API host, Secret Service Pear identity provisioning, signed V3 contact verification, trusted-peer key derivation, AES-GCM message sending and bounded history display. Cursor-based older-history pages are implemented on the development branch; real-device replication/reconnect validation remains outstanding.
- **Windows:** native Rust console host using the same Bare Kit host and IPC modules, with DPAPI-protected Pear X25519 transport identity and worker provisioning. Signed V3 contact cards, protected trusted contacts and a native conversation UI remain outstanding.

There is no TomChat application server, central account service, TURN relay, hosted discovery service, push gateway, central directory or hosted message store. The target architecture uses Pear/Bare, Hyperswarm and replicated peer data; peers connect directly when the network permits it. Direct connectivity is best-effort: carrier NAT, firewalls, network policy and device sleep can prevent connections.

> **Development status:** This is a pre-release prototype. The Pear/Bare migration foundation is on main and the latest Android, worker and Rust CI runs passed. Linux real-device replication/reconnect validation, Windows signed-contact and native UI integration, voice/media migration, physical cross-platform testing and an independent security review remain outstanding. Do not use it for sensitive or emergency communications, and do not describe it as production-ready or independently audited.

## Install

### Linux desktop — Arch, Omarchy, Debian and Ubuntu

Run the installer as your normal user (do not run the whole command with `sudo`). It installs system build dependencies through sudo, fetches the latest `main` branch, builds the GTK client and installs it under `~/.local`.

```bash
curl -fsSL https://raw.githubusercontent.com/Spruhantom/tomos-chat-cliant/main/install.sh | bash
```

For safer inspection before execution:

```bash
curl -fsSLO https://raw.githubusercontent.com/Spruhantom/tomos-chat-cliant/main/install.sh
less install.sh
bash install.sh
```

Uninstall the user-local executable and launcher (this does not delete identity/keyring data):

```bash
curl -fsSL https://raw.githubusercontent.com/Spruhantom/tomos-chat-cliant/main/install.sh | bash -s -- --uninstall
```

Supported package managers: `pacman` (Arch Linux and Omarchy) and `apt-get` (Debian 13+ and Ubuntu 24.04+). The GTK client requires libadwaita 1.5 or newer; older Debian/Ubuntu releases may not provide a compatible version. QR contact support uses `qrencode` and `zbar`; live webcam QR scanning uses `zbarcam` and requires a working camera device and permission for your desktop user. The installer requires an active desktop session with a working Secret Service/keyring for secure identity and trusted-contact storage. It fails closed if secure storage is unavailable.

### Android

**Android test builds:** [Download from GitHub Releases](https://github.com/Spruhantom/tomos-chat-cliant/releases).

Successful Android CI runs on `main` automatically publish a prerelease containing both the debug APK and the release-variant APK signed with the Android debug key. These are test builds, not production-signed releases. Check the release notes and APK checksum before installing. Enable installation only from a source you trust.

## Build from source

### Linux desktop

Requirements: Rust stable/Cargo, a C toolchain, pkg-config, GTK4, libadwaita, and Secret Service command-line support (`secret-tool`, provided by `libsecret-tools` on Debian/Ubuntu or `libsecret` on Arch).

```bash
sudo apt-get install build-essential pkg-config libgtk-4-dev libadwaita-1-dev libsecret-tools
cargo build --release --locked
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --all -- --check
```

On Arch/Omarchy, install the equivalent packages with pacman: `base-devel pkgconf gtk4 libadwaita libsecret`.

The executable is `target/release/tomchat-client`.

### Android

Requirements: Java 17, Android SDK 35, Android NDK 27.2.12479018, Gradle 8.9, Rust stable with the Android targets, and cargo-ndk (`cargo install cargo-ndk --locked`).

From the repository root:

```bash
gradle --no-daemon :android:app:testDebugUnitTest
gradle --no-daemon :android:app:assembleDebug
```

The debug APK is produced at `android/app/build/outputs/apk/debug/app-debug.apk`. To run device/emulator instrumentation tests:

```bash
gradle --no-daemon :android:app:connectedDebugAndroidTest
```

See [Android build and debug releases](docs/android-debug-test-releases.md) and [the Android device test checklist](docs/android-device-test-checklist.md). For Linux installation, QR contact sharing, webcam scanning and source builds, see the [Linux desktop guide](docs/linux-desktop.md).

## Architecture and security

- Device identities are generated locally. Android uses Android Keystore; the Linux client uses the desktop Secret Service/keyring.
- Signed V2 contact cards bind the P-256 signing identity to the X25519 Noise static key. Users must independently compare contact fingerprints before trusting them.
- The shared Rust core implements a Noise XX transport with pinned remote static-key verification and bounded encrypted frames.
- The Linux GTK client supports local identity setup, V2 contact import/trust, QR display, QR image import, live webcam QR scanning, direct TCP connect/listen and encrypted peer chat.
- Android provides the Kotlin application and JNI integration with the Rust Noise core.
- No network route is trusted as an identity. The peer's signed identity and pinned Noise key must be verified before encrypted application traffic is accepted.

These are prototype implementations, not a security audit. See [architecture](docs/architecture.md), [the E2EE threat model](docs/e2ee-threat-model.md), [the Linux identity contract](docs/linux-peer-identity-and-desktop-migration.md), and [real-world testing](docs/real-world-testing.md).

## Pear P2P backend

Pear/Bare is TomChat's sole target P2P backend. The native Android Kotlin/Compose and Linux Rust/GTK4 interfaces remain; the shared Bare worker provides peer discovery, encrypted transport and replicated storage using Hyperswarm, Hypercore/Corestore and Hyperbee.

- Android embeds Bare Kit, starts the shared worker, provisions a Pear transport identity using Android Keystore, issues signed V3 contact cards and routes the chat UI through encrypted Pear replication.
- Linux provisions the Bare Kit worker from the desktop keyring, verifies signed V3 contacts, sends AES-GCM ciphertext and displays bounded recent history. Cursor-based older-history pagination is now implemented in the development branch; real-device replication and reconnection acceptance tests remain outstanding.
- Voice and media call signalling still require migration to Pear. The legacy Noise transport is transitional migration code, not a supported fallback.
- History uses a timestamp-prefixed secondary index and exclusive cursors across the two peer feeds. Each device indexes only its own writer feed and backfills its own existing records, preserving feed ownership; both peers should run the updated worker for complete history pagination. The current Pear implementation is experimental. Do not claim production readiness or complete cross-platform interoperability until replication, reconnect, identity migration and physical device acceptance tests pass.

The Pear-backed Android client requires Android 10 (API 29) or newer. See [the Pear P2P migration plan](docs/pear-p2p-migration.md) for architecture, compatibility requirements and acceptance gates.

## Project structure

- `android/app` — Android application and tests.
- `p2p/pear-worker` — shared Bare worker and versioned IPC protocol.
- `android/native/tomchat-noise` — legacy migration transport code being retired as call paths move to Pear.
- `src` — native Linux GTK4/libadwaita desktop client.
- `docs` — architecture, security, product decisions, platform instructions and testing plans.
- `.github/workflows` — Android and Linux CI plus Android build/release workflows.

## Development status and roadmap

The current phase is feature freeze and validation. Priorities are reproducible bug fixes, security fixes, build fixes, documentation and test coverage—not new product features.

1. Verify Android and Linux installation on supported real systems.
2. Test identity creation, secure persistence, contact-card exchange and fingerprint verification.
3. Demonstrate Android-to-Linux Noise handshake and encrypted bidirectional messaging on real devices.
4. Exercise reconnect, malformed/tampered frames, key mismatch, network changes and failure recovery.
5. Complete independent security review, privacy/age-safety review and release hardening.

See [the roadmap](docs/roadmap.md) and [real-world testing plan](docs/real-world-testing.md).

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request. Keep changes small and testable. Do not add centralised infrastructure, relays, hosted discovery or message storage. Do not claim physical interoperability or production security without evidence.
