#![cfg_attr(not(debug_assertions), windows_subsystem = "console")]

#[cfg(not(target_os = "windows"))]
compile_error!("TomChat Windows Pear host must be built for a Windows target.");

#[path = "../../src/pear_ipc.rs"]
mod pear_ipc;
#[path = "../../src/pear_protocol.rs"]
mod pear_protocol;
#[path = "../../src/pear_host.rs"]
mod pear_host;
mod pear_identity_store;

use pear_identity_store::PearIdentity;
use pear_protocol::{TrustedPeer, WorkerCommand, WorkerEvent};
use std::{env, thread, time::Duration};
use zeroize::Zeroize;

fn main() -> Result<(), String> {
    let create = env::args().any(|arg| arg == "--create-pear-identity");
    let identity = if create {
        PearIdentity::create()?
    } else {
        PearIdentity::load()?
    };

    println!("TomChat Pear/Bare desktop host");
    println!("Transport public key: {}", identity.public_key_hex());
    println!("Private key remains protected by Windows DPAPI (CurrentUser).");

    let mut host = pear_host::BareKitHost::start_from_environment()?;
    let mut configured = false;
    println!("Pear worker starting; press Ctrl+C to stop.");

    loop {
        for event in host.poll_events()? {
            match event {
                WorkerEvent::BackendReady { .. } if !configured => {
                    let secret_key = identity.secret_key_hex();
                    let mut command = WorkerCommand::ConfigureIdentity {
                        public_key: identity.public_key_hex(),
                        secret_key,
                        trusted_peers: Vec::<TrustedPeer>::new(),
                    };
                    let send_result = host.send(&command);
                    if let WorkerCommand::ConfigureIdentity { secret_key, .. } = &mut command {
                        secret_key.zeroize();
                    }
                    send_result?;
                    configured = true;
                    println!("Pear/Bare worker ready; DPAPI identity sent; awaiting worker confirmation.");
                }
                WorkerEvent::IdentityConfigured { trusted_peer_count } => {
                    println!("Identity configured; {trusted_peer_count} trusted peers loaded.");
                }
                WorkerEvent::BackendError { message } | WorkerEvent::BackendFatal { message } => {
                    return Err(format!("Pear worker error: {message}"));
                }
                other => println!("Pear event: {other:?}"),
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
}
