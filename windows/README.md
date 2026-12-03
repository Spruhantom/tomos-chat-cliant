# TomChat for Windows

This is the native Windows desktop client, implemented in Rust using Win32 APIs through `windows-sys`. It is not a browser wrapper, Electron application, or Linux compatibility layer.

## Pear/Bare migration status

The target P2P backend is the same shared Pear/Bare worker used by Android and Linux. The Windows crate now imports the shared Rust IPC framing codec, typed worker protocol and Bare Kit C-API host from the repository's `src/` modules. The host loads the Bare Kit 3.x shared library at runtime and starts a host-native worker bundle.

This is host/runtime groundwork, not a completed Windows chat client. The following work remains:

- Package and sign the Bare Kit runtime and Windows-native Pear worker bundle with the application.
- Migrate Windows identity storage from the legacy Noise key bundle to DPAPI-protected Pear X25519 transport identity plus P-256 signing identity.
- Generate, verify, import and explicitly trust signed V3 contact cards binding the Pear transport key.
- Provision trusted peer keys and pairwise conversation keys to the worker only after fingerprint verification.
- Replace the legacy Noise TCP UI path with the shared Pear worker command/event protocol.
- Add message history, replication, reconnection and multi-device acceptance tests.
- Migrate voice/video and other real-time media after the message transport is stable.

The host fails closed if the Bare Kit library or worker bundle is unavailable. It does not silently fall back to Noise. No central messaging server, hosted relay, push gateway or central message store is introduced.

## Build

Requirements: Rust stable and the MSVC C++ build tools / Windows SDK. For Pear worker packaging, install Node.js 22+ and npm. The packaged app must ship a compatible Bare Kit 3.x runtime DLL and the worker bundle.

From the repository root on Windows:

```powershell
cargo check --manifest-path windows/Cargo.toml
cargo test --manifest-path windows/Cargo.toml
cargo build --release --manifest-path windows/Cargo.toml
```

Build the worker bundle from `p2p/pear-worker` with:

```powershell
npm install
npx bare-pack --out dist/pear-worker.bundle index.js
```

Set `BARE_KIT_LIBRARY` to the full path of the Bare Kit DLL and `TOMCHAT_PEAR_WORKER_BUNDLE` to the generated bundle when running from a development checkout.

## Architecture constraints

- Use the shared Pear/Bare worker and versioned IPC protocol on every desktop/mobile client.
- Keep Windows private identity material protected by DPAPI (CurrentUser scope); never store private keys in plaintext files or logs.
- The native host is authoritative for signed contact verification and key provisioning. The worker must never trust a peer solely because it knows a swarm topic.
- Keep P2P best-effort and decentralised. Do not add an application server, TURN relay, hosted discovery, push gateway, central directory or hosted message store.
- Do not ship the legacy Noise path as a fallback after Pear cutover.

See [the Pear P2P migration plan](../docs/pear-p2p-migration.md) and [the project roadmap](../docs/roadmap.md).
