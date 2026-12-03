//! Windows Pear transport identity storage backed by user-scoped DPAPI.
//! The private X25519 key is never written to disk in plaintext.

use curve25519_dalek::montgomery::MontgomeryPoint;
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, LocalFree},
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN,
    },
};
use zeroize::Zeroize;

const MAGIC: &[u8] = b"TOMCHAT-PEAR-IDENTITY\x01";
const ENTROPY: &[u8] = b"TomChat Pear transport identity v1";
const MAX_PROTECTED: usize = 4096;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(1);

pub struct PearIdentity {
    private_key: [u8; 32],
    public_key: [u8; 32],
}

impl PearIdentity {
    pub fn create() -> Result<Self, String> {
        let path = identity_path()?;
        if path.exists() {
            return Err("A Pear identity already exists; refusing to replace it.".into());
        }
        let mut private_key = [0u8; 32];
        SystemRandom::new()
            .fill(&mut private_key)
            .map_err(|_| "Windows could not generate a secure Pear identity.".to_string())?;
        let public_key = MontgomeryPoint::mul_base_clamped(private_key).to_bytes();
        let identity = Self { private_key, public_key };
        identity.save_new(&path)?;
        Ok(identity)
    }

    pub fn load() -> Result<Self, String> {
        let path = identity_path()?;
        let metadata = fs::metadata(&path)
            .map_err(|error| format!("Could not find the protected Pear identity: {error}"))?;
        if metadata.len() == 0 || metadata.len() as usize > MAX_PROTECTED {
            return Err("Protected Pear identity has an invalid size.".into());
        }
        let mut protected = Vec::with_capacity(metadata.len() as usize);
        OpenOptions::new().read(true).open(&path)
            .and_then(|mut file| file.read_to_end(&mut protected))
            .map_err(|error| format!("Could not read protected Pear identity: {error}"))?;
        if protected.is_empty() || protected.len() > MAX_PROTECTED {
            protected.zeroize();
            return Err("Protected Pear identity changed to an invalid size while being read.".into());
        }
        let plaintext_result = unprotect(&protected);
        protected.zeroize();
        let mut plaintext = plaintext_result?;
        let decoded = Self::decode(&mut plaintext);
        plaintext.zeroize();
        decoded
    }

    pub fn public_key_hex(&self) -> String {
        hex(&self.public_key)
    }

    pub fn secret_key_hex(&self) -> String {
        hex(&self.private_key)
    }

    fn save_new(&self, path: &PathBuf) -> Result<(), String> {
        let mut plaintext = Vec::with_capacity(MAGIC.len() + 64);
        plaintext.extend_from_slice(MAGIC);
        plaintext.extend_from_slice(&self.private_key);
        plaintext.extend_from_slice(&self.public_key);
        let protected_result = protect(&plaintext);
        plaintext.zeroize();
        let mut protected = protected_result?;
        let parent = path.parent().ok_or("Invalid Pear identity path.")?;
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create Pear identity directory: {error}"))?;
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".pear-identity-{}-{sequence}.tmp", std::process::id()));
        let result = (|| {
            let mut file = OpenOptions::new().write(true).create_new(true).open(&temp)
                .map_err(|error| format!("Could not create temporary identity file: {error}"))?;
            file.write_all(&protected).and_then(|_| file.sync_all())
                .map_err(|error| format!("Could not write protected identity: {error}"))?;
            fs::hard_link(&temp, path).map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    "A Pear identity already exists; refusing to replace it.".to_string()
                } else {
                    format!("Could not safely install Pear identity: {error}")
                }
            })?;
            Ok(())
        })();
        let _ = fs::remove_file(&temp);
        protected.zeroize();
        result
    }

    fn decode(bytes: &mut [u8]) -> Result<Self, String> {
        if bytes.len() != MAGIC.len() + 64 || !bytes.starts_with(MAGIC) {
            return Err("Protected Pear identity has an unsupported format.".into());
        }
        let offset = MAGIC.len();
        let mut private_key = [0u8; 32];
        let mut public_key = [0u8; 32];
        private_key.copy_from_slice(&bytes[offset..offset + 32]);
        public_key.copy_from_slice(&bytes[offset + 32..offset + 64]);
        let derived = MontgomeryPoint::mul_base_clamped(private_key).to_bytes();
        if !constant_time_eq(&derived, &public_key) {
            private_key.zeroize();
            return Err("Protected Pear identity key pair is inconsistent.".into());
        }
        Ok(Self { private_key, public_key })
    }
}

impl Drop for PearIdentity {
    fn drop(&mut self) {
        self.private_key.zeroize();
    }
}

fn identity_path() -> Result<PathBuf, String> {
    let root = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| "Windows LOCALAPPDATA is unavailable.".to_string())?;
    Ok(PathBuf::from(root).join("TomChat").join("pear-transport.dpapi"))
}

fn protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    if plaintext.is_empty() || plaintext.len() > MAX_PROTECTED {
        return Err("Pear identity data is outside the permitted size.".into());
    }
    let input = CRYPT_INTEGER_BLOB { cbData: plaintext.len() as u32, pbData: plaintext.as_ptr() as *mut u8 };
    let entropy = CRYPT_INTEGER_BLOB { cbData: ENTROPY.len() as u32, pbData: ENTROPY.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe { CryptProtectData(&input, std::ptr::null(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output) };
    if ok == 0 {
        return Err(format!("Windows DPAPI could not protect the Pear identity (error {}).", unsafe { GetLastError() }));
    }
    let result = if output.pbData.is_null() || output.cbData == 0 || output.cbData as usize > MAX_PROTECTED {
        Err("Windows DPAPI returned an invalid protected identity size.".into())
    } else {
        Ok(unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec())
    };
    unsafe {
        if !output.pbData.is_null() {
            std::ptr::write_bytes(output.pbData, 0, output.cbData as usize);
            LocalFree(output.pbData as _);
        }
    }
    result
}

fn unprotect(protected: &[u8]) -> Result<Vec<u8>, String> {
    if protected.is_empty() || protected.len() > MAX_PROTECTED {
        return Err("Protected Pear identity data is outside the permitted size.".into());
    }
    let input = CRYPT_INTEGER_BLOB { cbData: protected.len() as u32, pbData: protected.as_ptr() as *mut u8 };
    let entropy = CRYPT_INTEGER_BLOB { cbData: ENTROPY.len() as u32, pbData: ENTROPY.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe { CryptUnprotectData(&input, std::ptr::null_mut(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output) };
    if ok == 0 {
        return Err(format!("Windows DPAPI could not unlock the Pear identity for this user (error {}).", unsafe { GetLastError() }));
    }
    let result = if output.pbData.is_null() || output.cbData == 0 || output.cbData as usize > MAX_PROTECTED {
        Err("Windows DPAPI returned invalid Pear identity data.".into())
    } else {
        Ok(unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec())
    };
    unsafe {
        if !output.pbData.is_null() {
            std::ptr::write_bytes(output.pbData, 0, output.cbData as usize);
            LocalFree(output.pbData as _);
        }
    }
    result
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() { return false; }
    left.iter().zip(right).fold(0u8, |diff, (a, b)| diff | (a ^ b)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded_identity(private_key: [u8; 32], public_key: [u8; 32]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(MAGIC.len() + 64);
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&private_key);
        bytes.extend_from_slice(&public_key);
        bytes
    }

    #[test]
    fn decodes_a_consistent_pear_transport_keypair() {
        let private_key = [0x42; 32];
        let public_key = MontgomeryPoint::mul_base_clamped(private_key).to_bytes();
        let mut bytes = encoded_identity(private_key, public_key);
        let identity = PearIdentity::decode(&mut bytes).expect("valid identity");
        assert_eq!(identity.public_key_hex(), hex(&public_key));
        bytes.zeroize();
    }

    #[test]
    fn rejects_a_mismatched_pear_public_key() {
        let private_key = [0x24; 32];
        let mut bytes = encoded_identity(private_key, [0x99; 32]);
        assert!(PearIdentity::decode(&mut bytes).is_err());
        bytes.zeroize();
    }

    #[test]
    fn rejects_unknown_identity_format_and_truncated_data() {
        let mut wrong_magic = vec![0u8; MAGIC.len() + 64];
        assert!(PearIdentity::decode(&mut wrong_magic).is_err());
        let mut truncated = MAGIC.to_vec();
        truncated.extend_from_slice(&[1, 2, 3]);
        assert!(PearIdentity::decode(&mut truncated).is_err());
    }
}
