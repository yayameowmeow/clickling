// SPDX-License-Identifier: GPL-3.0-or-later
//! The `.cvclk` / `.cvpart` container and the at-rest image protection used by
//! BUG Clicker, implemented byte-for-byte compatibly.
//!
//! Container layout:
//! ```text
//! magic (8 bytes: "BCVCLK2\n" or "BCVPART1")
//! u32 BE header length (<= 4096)
//! header JSON  {"format":..,"version":..,"locked":..,"owner"?:{s,h},"pc"?:{s,h}}
//! 16-byte salt
//! 12-byte nonce | 16-byte GCM tag | ciphertext   (AES-256-GCM, AAD = header bytes)
//! ```
//! The key is HKDF-SHA256(ikm = TRANSPORT, salt, info = "cvclk-v2" | "cvpart-v1"),
//! and the plaintext is the gzip of the bundle JSON.
//!
//! "Locked" is a policy flag, not cryptography: every compatible reader can
//! open the container. A reader honours the flag by keeping received images
//! sealed at rest (`.bcp`), refusing re-export, and refusing the edits the
//! creator disallowed. Clickling implements exactly those rules.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use hkdf::Hkdf;
use rand::RngCore;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use subtle::ConstantTimeEq;
use unicode_normalization::UnicodeNormalization;

pub const TRANSPORT: [u8; 32] = [
    0x73, 0xca, 0x62, 0x07, 0x90, 0x26, 0xeb, 0xb6, 0x16, 0x63, 0x05, 0x8e, 0x0d, 0x16, 0xe3, 0x2b,
    0xe6, 0x88, 0xbc, 0x36, 0xa8, 0x67, 0x72, 0x99, 0xb7, 0x52, 0x51, 0xa2, 0x7d, 0x6e, 0xa2, 0xba,
];

pub const CLK_MAGIC: &[u8; 8] = b"BCVCLK2\n";
pub const PART_MAGIC: &[u8; 8] = b"BCVPART1";
const REST_MAGIC: &[u8; 4] = b"BCP1";
const LOCAL_MAGIC: &[u8; 5] = b"BCPL1";

/// Largest decompressed payload accepted for a character bundle (400 MiB).
pub const CLK_MAX_PLAIN: usize = 419_430_400;
/// Largest decompressed payload accepted for a part bundle (64 MiB).
pub const PART_MAX_PLAIN: usize = 67_108_864;

#[derive(Debug, thiserror::Error)]
pub enum ProtectError {
    #[error("this file can't be read. Check that it is a .cvclk exported by a clicker app.")]
    Unreadable,
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Clk,
    Part,
}

impl Kind {
    pub fn magic(self) -> &'static [u8; 8] {
        match self {
            Kind::Clk => CLK_MAGIC,
            Kind::Part => PART_MAGIC,
        }
    }
    pub fn format(self) -> &'static str {
        match self {
            Kind::Clk => "bug-clicker",
            Kind::Part => "bug-clicker-part",
        }
    }
    pub fn version(self) -> u32 {
        match self {
            Kind::Clk => 2,
            Kind::Part => 1,
        }
    }
    pub fn info(self) -> &'static [u8] {
        match self {
            Kind::Clk => b"cvclk-v2",
            Kind::Part => b"cvpart-v1",
        }
    }
    fn max_plain(self) -> usize {
        match self {
            Kind::Clk => CLK_MAX_PLAIN,
            Kind::Part => PART_MAX_PLAIN,
        }
    }
}

/// Which container a buffer holds, if any.
pub fn kind_of(buf: &[u8]) -> Option<Kind> {
    [Kind::Clk, Kind::Part].into_iter().find(|k| {
        let m = k.magic();
        buf.len() > m.len() + 4 && &buf[..m.len()] == m
    })
}

fn hkdf32(ikm: &[u8], salt: &[u8], info: &[u8]) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(Some(salt), ikm);
    let mut out = [0u8; 32];
    hk.expand(info, &mut out).expect("32 bytes is a valid HKDF length");
    out
}

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    rand::rng().fill_bytes(&mut b);
    b
}

/// AES-256-GCM seal: nonce(12) | tag(16) | ciphertext.
fn seal(key: &[u8; 32], plain: &[u8], aad: Option<&[u8]>) -> Vec<u8> {
    let cipher = Aes256Gcm::new(key.into());
    let nonce = random::<12>();
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: plain, aad: aad.unwrap_or(&[]) })
        .expect("AES-GCM encryption does not fail");
    // aes-gcm appends the tag; the format stores it in front of the ciphertext.
    let (body, tag) = ct.split_at(ct.len() - 16);
    let mut out = Vec::with_capacity(28 + body.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(tag);
    out.extend_from_slice(body);
    out
}

fn open(key: &[u8; 32], sealed: &[u8], aad: Option<&[u8]>) -> Option<Vec<u8>> {
    if sealed.len() < 28 {
        return None;
    }
    let (nonce, rest) = sealed.split_at(12);
    let (tag, body) = rest.split_at(16);
    let mut ct = Vec::with_capacity(body.len() + 16);
    ct.extend_from_slice(body);
    ct.extend_from_slice(tag);
    Aes256Gcm::new(key.into())
        .decrypt(Nonce::from_slice(nonce), Payload { msg: &ct, aad: aad.unwrap_or(&[]) })
        .ok()
}

// ---------------------------------------------------------------------------
// Local machine identity (same derivation as the original, on every OS).
// ---------------------------------------------------------------------------

/// Identity of this machine + user. Binds the at-rest key and the
/// "exported from this PC" marker.
#[derive(Debug, Clone)]
pub struct LocalIdentity {
    pub machine_id: String,
    pub user_tag: String,
}

impl LocalIdentity {
    pub fn detect() -> Self {
        let mut machine_id = String::new();
        for p in ["/etc/machine-id", "/var/lib/dbus/machine-id"] {
            if let Ok(s) = std::fs::read_to_string(p) {
                let t = s.trim();
                if t.len() == 32 && t.chars().all(|c| c.is_ascii_hexdigit()) {
                    machine_id = t.to_ascii_lowercase();
                    break;
                }
            }
        }
        if machine_id.is_empty() {
            machine_id = format!("host:{}", hostname());
        }
        LocalIdentity { machine_id, user_tag: format!("{}:{}", uid_string(), username()) }
    }

    pub fn secret(&self) -> Vec<u8> {
        let mut v = TRANSPORT.to_vec();
        v.extend_from_slice(format!("\n{}\n{}", self.machine_id, self.user_tag).as_bytes());
        v
    }

    /// 32 hex chars identifying this machine/user pair.
    pub fn fingerprint(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"bug-clicker-protect-id\n");
        h.update(self.secret());
        hex::encode(h.finalize())[..32].to_string()
    }

    fn pc_hash(&self, salt: &[u8]) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(b"bug-clicker-maker-pc\n");
        h.update(salt);
        h.update(self.fingerprint().as_bytes());
        h.finalize().into()
    }
}

pub fn hostname() -> String {
    gethostname::gethostname().to_string_lossy().into_owned()
}

pub fn username() -> String {
    #[cfg(unix)]
    unsafe {
        // Same source as Node's os.userInfo(): the passwd entry of the euid.
        let pw = libc::getpwuid(libc::geteuid());
        if !pw.is_null() && !(*pw).pw_name.is_null() {
            return std::ffi::CStr::from_ptr((*pw).pw_name).to_string_lossy().into_owned();
        }
    }
    whoami::username()
}

fn uid_string() -> String {
    #[cfg(unix)]
    {
        // SAFETY: getuid has no preconditions.
        unsafe { libc::getuid().to_string() }
    }
    #[cfg(not(unix))]
    {
        String::new()
    }
}

// ---------------------------------------------------------------------------
// Owner password / maker-PC markers
// ---------------------------------------------------------------------------

fn owner_hash(code: &str, salt: &[u8]) -> [u8; 32] {
    let pw: String = code.nfc().collect();
    let params = scrypt::Params::new(14, 8, 1, 32).expect("valid scrypt params");
    let mut out = [0u8; 32];
    scrypt::scrypt(pw.as_bytes(), salt, &params, &mut out).expect("scrypt output length ok");
    out
}

fn salted(s: &[u8], h: &[u8]) -> Value {
    json!({ "s": B64.encode(s), "h": B64.encode(h) })
}

fn read_salted(v: Option<&Value>) -> Option<(Vec<u8>, Vec<u8>)> {
    let o = v?.as_object()?;
    let s = B64.decode(o.get("s")?.as_str()?).ok()?;
    let h = B64.decode(o.get("h")?.as_str()?).ok()?;
    Some((s, h))
}

/// The creator password check (`header.owner`). Codes shorter than 4
/// characters (after trimming) never match, as in the original.
pub fn owner_ok(header: &Value, code: &str) -> bool {
    let code = crate::js::trim(code);
    if code.encode_utf16().count() < 4 {
        return false;
    }
    let Some((s, h)) = read_salted(header.get("owner")) else { return false };
    let got = owner_hash(code, &s);
    h.len() == got.len() && bool::from(h.ct_eq(&got))
}

/// True if the file was exported on this machine by this user.
pub fn pc_ok(header: &Value, id: &LocalIdentity) -> bool {
    if std::env::var("BUG_CLICKER_TEST_OTHER_PC").as_deref() == Ok("1") {
        return false;
    }
    let Some((s, h)) = read_salted(header.get("pc")) else { return false };
    let got = id.pc_hash(&s);
    h.len() == got.len() && bool::from(h.ct_eq(&got))
}

// ---------------------------------------------------------------------------
// Pack / unpack
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct PackOptions {
    /// Forbid re-export by the receiver (the default for exports).
    pub locked: bool,
    /// Creator password (>= 4 chars) that lets the creator regain full control.
    pub owner: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Unpacked {
    pub kind: Kind,
    pub header: Value,
    pub text: String,
}

impl Unpacked {
    pub fn locked(&self) -> bool {
        self.header.get("locked").and_then(Value::as_bool).unwrap_or(false)
    }
    pub fn has_owner(&self) -> bool {
        self.header.get("owner").is_some_and(|v| !v.is_null())
    }
}

/// Serialize a bundle into a container.
pub fn pack(bundle: &Value, kind: Kind, opts: &PackOptions, id: &LocalIdentity) -> Vec<u8> {
    let mut header = Map::new();
    header.insert("format".into(), kind.format().into());
    header.insert("version".into(), kind.version().into());
    header.insert("locked".into(), opts.locked.into());
    if let Some(code) = opts.owner.as_deref() {
        let code = crate::js::trim(code);
        if code.encode_utf16().count() >= 4 {
            let s = random::<16>();
            header.insert("owner".into(), salted(&s, &owner_hash(code, &s)));
        }
    }
    if opts.locked {
        let s = random::<16>();
        header.insert("pc".into(), salted(&s, &id.pc_hash(&s)));
    }
    let header_bytes = crate::json::stringify(&Value::Object(header)).into_bytes();
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(crate::json::stringify(bundle).as_bytes()).expect("gzip to memory");
    let plain = gz.finish().expect("gzip to memory");
    let salt = random::<16>();
    let key = hkdf32(&TRANSPORT, &salt, kind.info());
    let body = seal(&key, &plain, Some(&header_bytes));

    let mut out = Vec::with_capacity(8 + 4 + header_bytes.len() + 16 + body.len());
    out.extend_from_slice(kind.magic());
    out.extend_from_slice(&(header_bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(&header_bytes);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&body);
    out
}

pub fn unpack(buf: &[u8]) -> Result<Unpacked, ProtectError> {
    let kind = kind_of(buf).ok_or(ProtectError::Unreadable)?;
    let mut n = 8;
    let hlen = u32::from_be_bytes(buf[n..n + 4].try_into().unwrap()) as usize;
    n += 4;
    if hlen > 4096 || buf.len() < n + hlen + 16 + 28 {
        return Err(ProtectError::Unreadable);
    }
    let header_bytes = &buf[n..n + hlen];
    n += hlen;
    let salt = &buf[n..n + 16];
    n += 16;
    let key = hkdf32(&TRANSPORT, salt, kind.info());
    let plain = open(&key, &buf[n..], Some(header_bytes)).ok_or(ProtectError::Unreadable)?;
    let mut text = Vec::new();
    GzDecoder::new(&plain[..])
        .take(kind.max_plain() as u64 + 1)
        .read_to_end(&mut text)
        .map_err(|_| ProtectError::Unreadable)?;
    if text.len() > kind.max_plain() {
        return Err(ProtectError::Unreadable);
    }
    let header: Value = serde_json::from_slice(header_bytes).map_err(|_| ProtectError::Unreadable)?;
    let text = String::from_utf8(text).map_err(|_| ProtectError::Unreadable)?;
    Ok(Unpacked { kind, header, text })
}

// ---------------------------------------------------------------------------
// At-rest key (`.bcp` sealed images)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestMode {
    /// Key stored in `keys/protect-local.bin`, bound to machine-id + user.
    Machine,
    /// Derived from `user@host` (the last-resort fallback).
    Fallback,
}

/// The key that seals received images on disk (`BCP1` + AES-GCM).
#[derive(Clone)]
pub struct RestKey {
    key: [u8; 32],
    pub mode: RestMode,
}

impl std::fmt::Debug for RestKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RestKey({:?})", self.mode)
    }
}

impl RestKey {
    /// Load or create the key under `<data_dir>/keys/protect-local.bin`, in the
    /// same format BUG Clicker writes for its "machine" mode.
    pub fn init(data_dir: &Path, id: &LocalIdentity) -> RestKey {
        let path = Self::local_path(data_dir);
        if path.exists() {
            match Self::open_local(&path, id) {
                Some(key) => return RestKey { key, mode: RestMode::Machine },
                None => {
                    // Bound to another machine/user: keep it aside rather than lose it.
                    let ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    let _ = std::fs::rename(&path, path.with_file_name(format!("protect-local.other-{ms}.bin")));
                }
            }
        }
        let key = random::<32>();
        let salt = random::<16>();
        let mut file = LOCAL_MAGIC.to_vec();
        file.extend_from_slice(&salt);
        file.extend_from_slice(&seal(&hkdf32(&id.secret(), &salt, b"rest-linux-machine-v1"), &key, None));
        if write_private(&path, &file).is_ok() {
            RestKey { key, mode: RestMode::Machine }
        } else {
            Self::fallback()
        }
    }

    /// Open another installation's key file (to migrate its characters).
    pub fn open_existing(data_dir: &Path, id: &LocalIdentity) -> Option<RestKey> {
        Self::open_local(&Self::local_path(data_dir), id).map(|key| RestKey { key, mode: RestMode::Machine })
    }

    pub fn fallback() -> RestKey {
        let salt = format!("{}@{}", username(), hostname());
        RestKey { key: hkdf32(&TRANSPORT, salt.as_bytes(), b"rest-fallback"), mode: RestMode::Fallback }
    }

    fn local_path(data_dir: &Path) -> PathBuf {
        data_dir.join("keys").join("protect-local.bin")
    }

    fn open_local(path: &Path, id: &LocalIdentity) -> Option<[u8; 32]> {
        let buf = std::fs::read(path).ok()?;
        if buf.len() < LOCAL_MAGIC.len() + 16 || &buf[..LOCAL_MAGIC.len()] != LOCAL_MAGIC {
            return None;
        }
        let salt = &buf[LOCAL_MAGIC.len()..LOCAL_MAGIC.len() + 16];
        let k = open(&hkdf32(&id.secret(), salt, b"rest-linux-machine-v1"), &buf[LOCAL_MAGIC.len() + 16..], None)?;
        k.try_into().ok()
    }

    pub fn seal(&self, data: &[u8]) -> Vec<u8> {
        let mut v = REST_MAGIC.to_vec();
        v.extend_from_slice(&seal(&self.key, data, None));
        v
    }

    pub fn open(&self, data: &[u8]) -> Option<Vec<u8>> {
        if data.len() < 4 || &data[..4] != REST_MAGIC {
            return None;
        }
        open(&self.key, &data[4..], None)
    }
}

fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ident() -> LocalIdentity {
        LocalIdentity { machine_id: "0123456789abcdef0123456789abcdef".into(), user_tag: "1000:test".into() }
    }

    #[test]
    fn roundtrip() {
        let id = ident();
        let v = json!({"format":"bug-clicker","version":1,"characters":[{"name":"a"}]});
        let packed = pack(&v, Kind::Clk, &PackOptions { locked: true, owner: Some("secret1".into()) }, &id);
        let u = unpack(&packed).unwrap();
        assert!(u.locked());
        assert!(owner_ok(&u.header, " secret1 "));
        assert!(!owner_ok(&u.header, "nope1"));
        assert!(pc_ok(&u.header, &id));
        let other = LocalIdentity { user_tag: "1001:x".into(), ..id };
        assert!(!pc_ok(&u.header, &other));
        assert_eq!(serde_json::from_str::<Value>(&u.text).unwrap(), v);
    }

    #[test]
    fn rest_roundtrip() {
        let k = RestKey::fallback();
        let s = k.seal(b"hello");
        assert_eq!(k.open(&s).unwrap(), b"hello");
    }
}
