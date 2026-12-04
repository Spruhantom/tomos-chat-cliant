# TomChat Windows Pear host

The Windows project is currently a native Rust host bootstrap for the shared Pear/Bare worker. It is not yet the finished messaging UI.

## Pear identity

The Windows host stores a dedicated X25519 Pear transport identity in:

`%LOCALAPPDATA%\TomChat\pear-transport.dpapi`

The file is protected using Windows DPAPI with CurrentUser scope and application-specific optional entropy. The host validates the stored public key against the private key on load and refuses to overwrite an existing identity.

Create a new identity explicitly:

```powershell
cargo run --release --manifest-path windows/Cargo.toml -- --create-pear-identity
```

On subsequent runs, omit the creation flag to load the existing identity.

## Bare Kit worker

The Windows host imports the shared Rust Bare Kit C-API host, IPC frame codec and typed Pear worker protocol from the repository's `src/` directory. It waits for `backend:ready`, then supplies the DPAPI-protected local identity to the worker. The private identity is not printed to the console.

Requirements:

- Rust stable and the MSVC C++ build tools / Windows SDK
- Node.js 22+ and npm for packaging the worker
- A compatible Bare Kit 3.x runtime DLL and a Windows-native worker bundle

Build the Windows worker bundle and its linked native addons from `p2p/pear-worker`:

```powershell
npm install
npx bare-pack --host win32-x64 --linked --out dist/pear-worker.bundle index.js
npx bare-link --host win32-x64 --out dist/addons index.js
```

The cross-platform helper `bash p2p/pear-worker/build-desktop.sh` builds the
same bundle and linked addon sets for Linux x64, Linux ARM64 and Windows x64.
A compatible Bare Kit 3.x runtime DLL must also be packaged; the helper does
not build or download that C runtime.

Build and test the Windows host:

```powershell
cargo test --manifest-path windows/Cargo.toml
cargo build --release --manifest-path windows/Cargo.toml
```

Set `BARE_KIT_LIBRARY` to the full path of the Bare Kit DLL and `TOMCHAT_PEAR_WORKER_BUNDLE` to the generated bundle when running from a development checkout.

## Remaining Windows work

- Add P-256 signing identity storage protected by DPAPI.
- Implement signed V3 contact-card creation, verification and fingerprint confirmation.
- Store trusted contacts and pairwise Pear conversation keys securely.
- Add a native Windows conversation UI wired to the shared worker protocol.
- Add message history, replication, reconnect and Android/Linux interoperability tests.
- Package and sign Bare Kit, the worker bundle and required native addons.

The host fails closed if Bare Kit or the worker bundle is unavailable. It does not fall back to the legacy Noise transport. No central messaging server, hosted relay, push gateway or hosted message store is introduced.
