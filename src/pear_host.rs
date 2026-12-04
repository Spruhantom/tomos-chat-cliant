//! Embedded Bare Kit host for the shared Pear worker.
//!
//! The native UI owns identity verification and key provisioning. This module
//! only starts the worker, moves bounded protocol frames over Bare Kit IPC,
//! and decodes worker events. It never creates or trusts a peer identity.

use crate::pear_ipc::FrameDecoder;
use crate::pear_protocol::{decode_events, WorkerCommand, WorkerEvent};
use libloading::Library;
use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use zeroize::Zeroize;

type WorkletCreate = unsafe extern "C" fn(*const c_void, *mut *mut c_void) -> c_int;
type WorkletDestroy = unsafe extern "C" fn(*mut c_void);
type WorkletStart = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    *const c_void,
    usize,
    c_int,
    *const *const c_char,
) -> c_int;
type IpcCreate = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int;
type IpcDestroy = unsafe extern "C" fn(*mut c_void);
type IpcEnd = unsafe extern "C" fn(*mut c_void);
type IpcRead = unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> c_int;
type IpcWrite = unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> c_int;
type WorkletExitCallback = unsafe extern "C" fn(c_int, *mut c_void);
type WorkletOnExit =
    unsafe extern "C" fn(*mut c_void, Option<WorkletExitCallback>, *mut c_void) -> c_int;

const IPC_WOULD_BLOCK: c_int = -1;
const MAX_READ_BYTES: usize = 64 * 1024;
const MAX_PENDING_WRITE_BYTES: usize = 1024 * 1024;

struct PendingWrite {
    bytes: Vec<u8>,
    offset: usize,
}

impl Drop for PendingWrite {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

pub struct BareKitHost {
    // Keep the library alive for as long as any function pointer/worklet exists.
    _library: Library,
    worklet: *mut c_void,
    ipc: *mut c_void,
    worklet_destroy: WorkletDestroy,
    ipc_destroy: IpcDestroy,
    ipc_end: IpcEnd,
    ipc_read: IpcRead,
    ipc_write: IpcWrite,
    pending_writes: VecDeque<PendingWrite>,
    pending_bytes: usize,
    exit_state: Arc<(Mutex<bool>, Condvar)>,
    decoder: FrameDecoder,
}

impl BareKitHost {
    /// Start the shared worker from a packaged .bundle and a private data path.
    pub fn start(bundle: &Path, storage: &Path) -> Result<Self, String> {
        if !bundle.is_file() {
            return Err(format!(
                "Pear worker bundle was not found: {}",
                bundle.display()
            ));
        }
        std::fs::create_dir_all(storage)
            .map_err(|error| format!("Could not create Pear storage directory: {error}"))?;

        let filename = CString::new(bundle.to_string_lossy().as_bytes())
            .map_err(|_| "Pear worker bundle path contains a NUL byte".to_string())?;
        let storage_arg = CString::new(storage.to_string_lossy().as_bytes())
            .map_err(|_| "Pear storage path contains a NUL byte".to_string())?;
        let argv = [storage_arg.as_ptr()];

        let library = load_bare_kit()?;
        unsafe {
            let worklet_create: WorkletCreate = *library
                .get(b"bare_worklet_create\0")
                .map_err(|error| format!("Bare Kit is missing bare_worklet_create: {error}"))?;
            let worklet_destroy: WorkletDestroy = *library
                .get(b"bare_worklet_destroy\0")
                .map_err(|error| format!("Bare Kit is missing bare_worklet_destroy: {error}"))?;
            let worklet_start: WorkletStart = *library
                .get(b"bare_worklet_start\0")
                .map_err(|error| format!("Bare Kit is missing bare_worklet_start: {error}"))?;
            let ipc_create: IpcCreate = *library
                .get(b"bare_ipc_create\0")
                .map_err(|error| format!("Bare Kit is missing bare_ipc_create: {error}"))?;
            let ipc_destroy: IpcDestroy = *library
                .get(b"bare_ipc_destroy\0")
                .map_err(|error| format!("Bare Kit is missing bare_ipc_destroy: {error}"))?;
            let ipc_end: IpcEnd = *library
                .get(b"bare_ipc_end\0")
                .map_err(|error| format!("Bare Kit is missing bare_ipc_end: {error}"))?;
            let ipc_read: IpcRead = *library
                .get(b"bare_ipc_read\0")
                .map_err(|error| format!("Bare Kit is missing bare_ipc_read: {error}"))?;
            let ipc_write: IpcWrite = *library
                .get(b"bare_ipc_write\0")
                .map_err(|error| format!("Bare Kit is missing bare_ipc_write: {error}"))?;
            let worklet_on_exit: WorkletOnExit = *library
                .get(b"bare_worklet_on_exit\0")
                .map_err(|error| format!("Bare Kit is missing bare_worklet_on_exit: {error}"))?;

            let mut worklet = std::ptr::null_mut();
            check_status(
                worklet_create(std::ptr::null(), &mut worklet),
                "create Bare worklet",
            )?;
            if worklet.is_null() {
                return Err("Bare Kit returned an empty worklet handle.".into());
            }

            let mut ipc = std::ptr::null_mut();
            let ipc_status = ipc_create(worklet, &mut ipc);
            if let Err(error) = check_status(ipc_status, "create Bare IPC") {
                worklet_destroy(worklet);
                return Err(error);
            }
            if ipc.is_null() {
                worklet_destroy(worklet);
                return Err("Bare Kit returned an empty IPC handle.".into());
            }

            // Keep Bare Kit loaded until the asynchronous worklet teardown callback
            // has fired. bare_worklet_destroy() itself is deliberately non-blocking.
            let exit_state = Arc::new((Mutex::new(false), Condvar::new()));
            let callback_state = Arc::into_raw(exit_state.clone()) as *mut c_void;
            if let Err(error) = check_status(
                worklet_on_exit(worklet, Some(worklet_exit_callback), callback_state),
                "register Bare worklet exit callback",
            ) {
                drop(Arc::from_raw(
                    callback_state as *const (Mutex<bool>, Condvar),
                ));
                ipc_destroy(ipc);
                worklet_destroy(worklet);
                return Err(error);
            }

            let start_status = worklet_start(
                worklet,
                filename.as_ptr(),
                std::ptr::null(),
                0,
                1,
                argv.as_ptr(),
            );
            if let Err(error) = check_status(start_status, "start Pear worker") {
                let _ = worklet_on_exit(worklet, None, std::ptr::null_mut());
                drop(Arc::from_raw(
                    callback_state as *const (Mutex<bool>, Condvar),
                ));
                ipc_destroy(ipc);
                worklet_destroy(worklet);
                return Err(error);
            }

            Ok(Self {
                _library: library,
                worklet,
                ipc,
                worklet_destroy,
                ipc_destroy,
                ipc_end,
                ipc_read,
                ipc_write,
                pending_writes: VecDeque::new(),
                pending_bytes: 0,
                exit_state,
                decoder: FrameDecoder::new(),
            })
        }
    }

    /// Locate the packaged worker and start it using the platform data directory.
    pub fn start_from_environment() -> Result<Self, String> {
        let bundle = std::env::var_os("TOMCHAT_PEAR_WORKER_BUNDLE")
            .map(PathBuf::from)
            .or_else(|| {
                let cwd = std::env::current_dir().ok()?;
                let candidate = cwd.join("p2p/pear-worker/dist/pear-worker.bundle");
                candidate.is_file().then_some(candidate)
            })
            .or_else(|| {
                let exe = std::env::current_exe().ok()?;
                let candidate = exe.parent()?.join("pear-worker.bundle");
                candidate.is_file().then_some(candidate)
            })
            .ok_or_else(|| {
                "Set TOMCHAT_PEAR_WORKER_BUNDLE to the packaged Pear worker bundle.".to_string()
            })?;
        let storage = platform_storage_dir()?;
        Self::start(&bundle, &storage)
    }

    /// Queue one validated command and flush as much as Bare IPC accepts.
    /// Backpressure never blocks the GTK/Win32 UI thread; pending frames are
    /// resumed by subsequent calls to poll_events().
    pub fn send(&mut self, command: &WorkerCommand) -> Result<(), String> {
        let mut frame = command.encode()?;
        if self.pending_bytes.saturating_add(frame.len()) > MAX_PENDING_WRITE_BYTES {
            frame.zeroize();
            return Err("Pear worker IPC write queue is full; retry after it drains.".into());
        }
        self.pending_bytes += frame.len();
        self.pending_writes.push_back(PendingWrite {
            bytes: frame,
            offset: 0,
        });
        self.flush_pending()
    }

    fn flush_pending(&mut self) -> Result<(), String> {
        loop {
            let (data, remaining_len) = match self.pending_writes.front() {
                Some(front) => (
                    front.bytes[front.offset..].as_ptr(),
                    front.bytes.len() - front.offset,
                ),
                None => return Ok(()),
            };
            let written = unsafe { (self.ipc_write)(self.ipc, data.cast(), remaining_len) };
            if written > 0 {
                let accepted = written as usize;
                if accepted > remaining_len {
                    self.pending_writes.clear();
                    self.pending_bytes = 0;
                    return Err("Bare Kit reported an invalid IPC write length.".into());
                }
                let complete = {
                    let front = self.pending_writes.front_mut().expect("front write exists");
                    front.offset += accepted;
                    front.offset == front.bytes.len()
                };
                self.pending_bytes = self.pending_bytes.saturating_sub(accepted);
                if complete {
                    self.pending_writes.pop_front();
                }
            } else if written == IPC_WOULD_BLOCK {
                return Ok(());
            } else {
                self.pending_writes.clear();
                self.pending_bytes = 0;
                return Err("Pear worker IPC is closed or failed.".into());
            }
        }
    }

    /// Drain currently available worker events without blocking the GTK/Win32 UI thread.
    pub fn poll_events(&mut self) -> Result<Vec<WorkerEvent>, String> {
        self.flush_pending()?;
        let mut bytes = Vec::new();
        let mut buffer = vec![0u8; MAX_READ_BYTES];
        loop {
            let read =
                unsafe { (self.ipc_read)(self.ipc, buffer.as_mut_ptr().cast(), buffer.len()) };
            if read > 0 {
                bytes.extend_from_slice(&buffer[..read as usize]);
                if bytes.len() > 1024 * 1024 {
                    return Err("Pear worker emitted more than 1 MiB without a UI drain.".into());
                }
            } else if read == IPC_WOULD_BLOCK {
                break;
            } else if read == 0 {
                return Err("Pear worker IPC reached end-of-stream.".into());
            } else {
                return Err("Pear worker IPC read failed.".into());
            }
        }
        if bytes.is_empty() {
            return Ok(Vec::new());
        }
        decode_events(&mut self.decoder, &bytes)
    }
}

impl Drop for BareKitHost {
    fn drop(&mut self) {
        // Ask the worker to close its stores and swarm cleanly. Flush the close
        // command for a short bounded period before half-closing the IPC side.
        let _ = self.send(&WorkerCommand::Close);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !self.pending_writes.is_empty() && Instant::now() < deadline {
            let _ = self.flush_pending();
            thread::sleep(Duration::from_millis(2));
        }
        unsafe {
            (self.ipc_end)(self.ipc);
        }

        let (lock, wake) = &*self.exit_state;
        let exited = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (mut exited, timeout) = wake
            .wait_timeout_while(exited, Duration::from_secs(3), |exited| !*exited)
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        // Bare Kit destruction is non-blocking. If graceful shutdown did not
        // finish, request termination and still wait for its exit callback
        // before unloading the shared library or releasing callback state.
        unsafe {
            (self.worklet_destroy)(self.worklet);
        }
        if !*exited || timeout.timed_out() {
            while !*exited {
                exited = wake
                    .wait(exited)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
        unsafe {
            (self.ipc_destroy)(self.ipc);
        }
    }
}

unsafe extern "C" fn worklet_exit_callback(_exit_code: c_int, data: *mut c_void) {
    let state = Arc::<(Mutex<bool>, Condvar)>::from_raw(data as *const (Mutex<bool>, Condvar));
    let (lock, wake) = &*state;
    let mut exited = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *exited = true;
    wake.notify_all();
}

fn check_status(status: c_int, action: &str) -> Result<(), String> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("Bare Kit could not {action} (status {status})."))
    }
}

fn load_bare_kit() -> Result<Library, String> {
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["bare-kit.dll", "libbare-kit.dll"]
    } else if cfg!(target_os = "macos") {
        &["libbare-kit.dylib"]
    } else {
        &["libbare-kit.so"]
    };
    let mut candidates: Vec<PathBuf> = if let Some(path) = std::env::var_os("BARE_KIT_LIBRARY") {
        vec![PathBuf::from(path)]
    } else {
        let mut paths = Vec::new();
        if let Some(parent) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
        {
            paths.extend(names.iter().map(|name| parent.join(name)));
        }
        if let Ok(cwd) = std::env::current_dir() {
            paths.extend(names.iter().map(|name| cwd.join(name)));
        }
        paths
    };
    candidates.dedup();
    for candidate in candidates {
        if let Ok(library) = load_bare_kit_library(&candidate) {
            return Ok(library);
        }
    }
    Err(
        "Bare Kit 3.x shared library was not found beside the application or in BARE_KIT_LIBRARY."
            .into(),
    )
}

#[cfg(unix)]
fn load_bare_kit_library(path: &Path) -> Result<Library, String> {
    use libloading::os::unix::{Library as UnixLibrary, RTLD_GLOBAL, RTLD_NOW};
    // Linked Bare addons resolve symbols exported by Bare Kit. RTLD_LOCAL
    // (libloading's default) hides those symbols from subsequently loaded addons.
    let library = unsafe { UnixLibrary::open(Some(path), RTLD_NOW | RTLD_GLOBAL) }
        .map_err(|error| format!("Could not load Bare Kit globally: {error}"))?;
    Ok(library.into())
}

#[cfg(windows)]
fn load_bare_kit_library(path: &Path) -> Result<Library, String> {
    unsafe { Library::new(path) }.map_err(|error| format!("Could not load Bare Kit: {error}"))
}

fn platform_storage_dir() -> Result<PathBuf, String> {
    #[cfg(target_os = "windows")]
    {
        let root = std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| "Windows LOCALAPPDATA is unavailable.".to_string())?;
        Ok(PathBuf::from(root).join("TomChat").join("Pear"))
    }
    #[cfg(target_os = "linux")]
    {
        let root = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .ok_or_else(|| "Could not determine the Linux user data directory.".to_string())?;
        Ok(root.join("tomchat").join("pear"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Err("Pear desktop host currently supports Linux and Windows.".into())
    }
}
