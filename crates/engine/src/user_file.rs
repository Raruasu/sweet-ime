//! Encryption at rest for files that hold the user's own text: the learning
//! history, the user dictionary and the conversion reports.
//!
//! Windows protects these files with DPAPI for the signed-in user. macOS and
//! Linux encrypt them with ChaCha20-Poly1305 under a random key kept in the
//! login keychain or in the Secret Service (GNOME Keyring, KWallet). Where no
//! key store is available (Android, which keeps the files in app-private
//! storage, or a Linux session without an unlocked keyring) the files stay
//! plain text.
//!
//! Plain text files are still read, so files from older versions and files
//! written by hand keep working. They are encrypted the next time they are
//! saved, or by [`protect_existing`].
//!
//! An encrypted file starts with [`MAGIC`], a format byte and a scheme byte.
//! A file that is encrypted but cannot be decrypted is an error with
//! [`io::ErrorKind::PermissionDenied`], and the callers keep it untouched
//! instead of saving over it.

use std::io;
use std::path::Path;

const MAGIC: &[u8; 12] = b"SWEETIME\0ENC";
const FORMAT: u8 = 1;
#[cfg(any(windows, test))]
const SCHEME_DPAPI: u8 = 1;
#[cfg(any(target_os = "macos", target_os = "linux", test))]
const SCHEME_KEY_STORE: u8 = 2;
const HEADER_LEN: usize = MAGIC.len() + 2;

/// How this build protects the user's files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protection {
    /// Windows Data Protection API for the signed-in user.
    Dpapi,
    /// A key in the macOS login keychain.
    Keychain,
    /// A key in the Secret Service of the desktop session.
    SecretService,
    /// No key store: files are plain text.
    None,
}

impl Protection {
    /// A label for the settings app.
    pub fn label(self) -> &'static str {
        match self {
            Self::Dpapi => "DPAPI",
            Self::Keychain => "キーチェーン",
            Self::SecretService => "キーリング",
            Self::None => "暗号化なし",
        }
    }
}

/// Lets this process keep the encryption key in the system key store, which
/// macOS and Linux need for encryption. Frontends and the settings app call
/// it; tests and tools that do not call it read and write plain text, so
/// they never wait on a keychain prompt.
pub fn enable_key_store() {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    key_store::enable();
}

/// How files written now are protected. On macOS and Linux this reaches the
/// key store, which can take a moment the first time.
pub fn protection() -> Protection {
    #[cfg(windows)]
    return Protection::Dpapi;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    return if key_store::key(true).is_some() {
        key_store::PROTECTION
    } else {
        Protection::None
    };
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    return Protection::None;
}

/// Whether `bytes` are an encrypted user file.
pub fn is_encrypted_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

/// Whether the file at `path` is encrypted. A missing file is not.
pub fn is_encrypted(path: &Path) -> io::Result<bool> {
    use std::io::Read;
    let mut head = [0; MAGIC.len()];
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut read = 0;
    while read < head.len() {
        match file.read(&mut head[read..])? {
            0 => break,
            n => read += n,
        }
    }
    Ok(is_encrypted_bytes(&head[..read]))
}

/// The text of a user file, decrypted if needed.
pub fn read(path: &Path) -> io::Result<String> {
    decode(&std::fs::read(path)?)
}

/// The text of user file contents, decrypted if needed. Plain text must be
/// UTF-8.
pub fn decode(bytes: &[u8]) -> io::Result<String> {
    let plain = if is_encrypted_bytes(bytes) {
        decrypt(bytes)?
    } else {
        bytes.to_vec()
    };
    String::from_utf8(plain)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "the file is not UTF-8"))
}

/// Writes `text` to `path`, encrypted where this platform can, through a
/// temporary file so readers never see half a file.
pub fn write(path: &Path, text: &str) -> io::Result<()> {
    let bytes = encode(path, text)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    if let Err(e) = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Encrypts a plain text file in place. Returns whether it did.
pub fn protect_existing(path: &Path) -> io::Result<bool> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    if is_encrypted_bytes(&bytes) || protection() == Protection::None {
        return Ok(false);
    }
    let text = decode(&bytes)?;
    write(path, &text)?;
    Ok(true)
}

/// The bytes to store for `text` at `path`.
fn encode(path: &Path, text: &str) -> io::Result<Vec<u8>> {
    #[cfg(windows)]
    {
        let _ = path;
        let mut out = header(SCHEME_DPAPI).to_vec();
        out.extend(dpapi::protect(text.as_bytes())?);
        Ok(out)
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        if let Some(key) = key_store::key(true) {
            let mut out = header(SCHEME_KEY_STORE).to_vec();
            out.extend(seal(&key, &header(SCHEME_KEY_STORE), text.as_bytes())?);
            return Ok(out);
        }
        // Without a key, never turn an encrypted file back into plain text.
        if is_encrypted(path)? {
            return Err(key_unavailable());
        }
        Ok(text.as_bytes().to_vec())
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        Ok(text.as_bytes().to_vec())
    }
}

#[cfg_attr(
    not(any(windows, target_os = "macos", target_os = "linux", test)),
    allow(dead_code)
)]
fn header(scheme: u8) -> [u8; HEADER_LEN] {
    let mut h = [0; HEADER_LEN];
    h[..MAGIC.len()].copy_from_slice(MAGIC);
    h[MAGIC.len()] = FORMAT;
    h[MAGIC.len() + 1] = scheme;
    h
}

fn decrypt(bytes: &[u8]) -> io::Result<Vec<u8>> {
    if bytes.len() < HEADER_LEN || bytes[MAGIC.len()] != FORMAT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the file is encrypted in a format this version cannot read",
        ));
    }
    let (head, body) = bytes.split_at(HEADER_LEN);
    match head[MAGIC.len() + 1] {
        #[cfg(windows)]
        SCHEME_DPAPI => dpapi::unprotect(body),
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        SCHEME_KEY_STORE => {
            let key = key_store::key(false).ok_or_else(key_unavailable)?;
            match open(&key, head, body) {
                Ok(plain) => Ok(plain),
                // The key may have changed since it was cached.
                Err(_) => {
                    let key = key_store::reload().ok_or_else(key_unavailable)?;
                    open(&key, head, body)
                }
            }
        }
        _ => {
            let _ = body;
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the file was encrypted on another kind of system",
            ))
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn key_unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "the file is encrypted and its key is not available; unlock the keychain or keyring",
    )
}

/// ChaCha20-Poly1305 with a random nonce stored in front of the ciphertext.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn seal(key: &[u8; 32], aad: &[u8], plain: &[u8]) -> io::Result<Vec<u8>> {
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    let cipher = chacha20poly1305::ChaCha20Poly1305::new(key.into());
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut nonce).map_err(|e| io::Error::other(e.to_string()))?;
    let sealed = cipher
        .encrypt((&nonce).into(), Payload { msg: plain, aad })
        .map_err(|_| io::Error::other("encryption failed"))?;
    Ok([nonce.as_slice(), &sealed].concat())
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn open(key: &[u8; 32], aad: &[u8], body: &[u8]) -> io::Result<Vec<u8>> {
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "the encrypted file is damaged or uses another key",
        )
    };
    if body.len() < 12 {
        return Err(invalid());
    }
    let (nonce, sealed) = body.split_at(12);
    let cipher = chacha20poly1305::ChaCha20Poly1305::new(key.into());
    cipher
        .decrypt(nonce.into(), Payload { msg: sealed, aad })
        .map_err(|_| invalid())
}

#[cfg(windows)]
mod dpapi {
    use std::io;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    /// Ties the data to Sweet IME, so other programs that unprotect DPAPI
    /// blobs for the user do not read it by accident.
    const ENTROPY: &[u8] = b"Sweet IME user data";

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        }
    }

    fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        // SAFETY: DPAPI returned `cbData` bytes at `pbData`, allocated with
        // LocalAlloc, which we free after copying them.
        unsafe {
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData.cast());
            bytes
        }
    }

    pub fn protect(plain: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: the input blobs point at live slices, and `out` receives a
        // buffer that `take` frees.
        let ok = unsafe {
            CryptProtectData(
                &blob(plain),
                std::ptr::null(),
                &blob(ENTROPY),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(take(out))
    }

    pub fn unprotect(sealed: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: as in `protect`.
        let ok = unsafe {
            CryptUnprotectData(
                &blob(sealed),
                std::ptr::null_mut(),
                &blob(ENTROPY),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            // Another user's or another computer's file.
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("the file was encrypted for another Windows user or computer: {error}"),
            ));
        }
        Ok(take(out))
    }
}

/// The key in the system key store, cached for the process.
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod key_store {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// How long to wait before asking an unavailable key store again.
    const RETRY: Duration = Duration::from_secs(30);

    struct State {
        enabled: bool,
        key: Option<[u8; 32]>,
        failed_at: Option<Instant>,
    }

    static STATE: Mutex<State> = Mutex::new(State {
        enabled: false,
        key: None,
        failed_at: None,
    });

    #[cfg(target_os = "macos")]
    pub const PROTECTION: super::Protection = super::Protection::Keychain;
    #[cfg(target_os = "linux")]
    pub const PROTECTION: super::Protection = super::Protection::SecretService;

    pub fn enable() {
        STATE.lock().unwrap_or_else(|e| e.into_inner()).enabled = true;
    }

    /// The key, creating it first when `create` is set and there is none.
    pub fn key(create: bool) -> Option<[u8; 32]> {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if !state.enabled {
            return None;
        }
        if state.key.is_some() {
            return state.key;
        }
        if state.failed_at.is_some_and(|at| at.elapsed() < RETRY) {
            return None;
        }
        match fetch(create) {
            Ok(Some(key)) => {
                state.key = Some(key);
                state.failed_at = None;
            }
            Ok(None) => {}
            Err(()) => state.failed_at = Some(Instant::now()),
        }
        state.key
    }

    /// Fetches the key again, bypassing the cache.
    pub fn reload() -> Option<[u8; 32]> {
        {
            let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
            state.key = None;
            state.failed_at = None;
        }
        key(false)
    }

    fn new_key() -> Result<[u8; 32], ()> {
        let mut key = [0; 32];
        getrandom::fill(&mut key).map_err(|_| ())?;
        Ok(key)
    }

    fn to_key(bytes: &[u8]) -> Result<[u8; 32], ()> {
        bytes.try_into().map_err(|_| ())
    }

    const SERVICE: &str = "Sweet IME";
    const ACCOUNT: &str = "user-data-key";

    /// The login keychain entry. Adding fails when another process added
    /// the key first, and then that key is used, so every process agrees.
    #[cfg(target_os = "macos")]
    fn fetch(create: bool) -> Result<Option<[u8; 32]>, ()> {
        use security_framework::os::macos::keychain::SecKeychain;
        use security_framework::os::macos::passwords::find_generic_password;
        const NOT_FOUND: i32 = -25300;
        const DUPLICATE: i32 = -25299;
        match find_generic_password(None, SERVICE, ACCOUNT) {
            Ok((password, _)) => return to_key(password.as_ref()).map(Some),
            Err(e) if e.code() == NOT_FOUND && create => {}
            Err(e) if e.code() == NOT_FOUND => return Ok(None),
            Err(_) => return Err(()),
        }
        let key = new_key()?;
        let keychain = SecKeychain::default().map_err(|_| ())?;
        match keychain.add_generic_password(SERVICE, ACCOUNT, &key) {
            Ok(()) => Ok(Some(key)),
            Err(e) if e.code() == DUPLICATE => {
                let (password, _) =
                    find_generic_password(None, SERVICE, ACCOUNT).map_err(|_| ())?;
                to_key(password.as_ref()).map(Some)
            }
            Err(_) => Err(()),
        }
    }

    /// The item in the default collection. A locked collection counts as
    /// unavailable, so the IME never raises an unlock prompt. When two
    /// processes create the key at once, both items stay and every process
    /// picks the oldest one.
    #[cfg(target_os = "linux")]
    fn fetch(create: bool) -> Result<Option<[u8; 32]>, ()> {
        use secret_service::EncryptionType;
        use secret_service::blocking::SecretService;
        use std::collections::HashMap;
        let attributes = || HashMap::from([("application", "sweet-ime"), ("purpose", ACCOUNT)]);
        let service = SecretService::connect(EncryptionType::Dh).map_err(|_| ())?;
        let collection = service.get_default_collection().map_err(|_| ())?;
        if collection.is_locked().map_err(|_| ())? {
            return Err(());
        }
        let oldest = |items: Vec<secret_service::blocking::Item>| -> Result<Option<[u8; 32]>, ()> {
            let mut found: Option<(u64, [u8; 32])> = None;
            for item in items {
                if item.is_locked().unwrap_or(true) {
                    continue;
                }
                let (Ok(created), Ok(secret)) = (item.get_created(), item.get_secret()) else {
                    continue;
                };
                let Ok(key) = to_key(&secret) else { continue };
                if found.is_none_or(|f| (created, key) < f) {
                    found = Some((created, key));
                }
            }
            Ok(found.map(|(_, key)| key))
        };
        if let Some(key) = oldest(collection.search_items(attributes()).map_err(|_| ())?)? {
            return Ok(Some(key));
        }
        if !create {
            return Ok(None);
        }
        let key = new_key()?;
        collection
            .create_item(
                SERVICE,
                attributes(),
                &key,
                false,
                "application/octet-stream",
            )
            .map_err(|_| ())?;
        oldest(collection.search_items(attributes()).map_err(|_| ())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("sweet-ime-user-file-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("data.tsv")
    }

    #[test]
    fn reads_plain_text_and_round_trips_writes() {
        let path = temp("round-trip");
        std::fs::write(&path, "よみ\t読み\n").unwrap();
        assert_eq!(read(&path).unwrap(), "よみ\t読み\n");
        write(&path, "かき\t書き\n").unwrap();
        assert_eq!(read(&path).unwrap(), "かき\t書き\n");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(is_encrypted_bytes(&bytes), protection() != Protection::None);
        if is_encrypted_bytes(&bytes) {
            assert!(!String::from_utf8_lossy(&bytes).contains("書き"));
        }
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn protects_an_existing_plain_file() {
        let path = temp("protect");
        std::fs::write(&path, "ほご\t保護\n").unwrap();
        let protected = protect_existing(&path).unwrap();
        assert_eq!(protected, protection() != Protection::None);
        assert_eq!(is_encrypted(&path).unwrap(), protected);
        assert_eq!(read(&path).unwrap(), "ほご\t保護\n");
        assert!(!protect_existing(&path).unwrap());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn rejects_damaged_and_foreign_files() {
        let mut bytes = header(SCHEME_KEY_STORE + 40).to_vec();
        bytes.extend(b"xxxx");
        assert_eq!(
            decode(&bytes).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        let mut newer = header(SCHEME_DPAPI).to_vec();
        newer[MAGIC.len()] = FORMAT + 1;
        assert_eq!(
            decode(&newer).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            decode(&[0xff, 0xfe]).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn sealed_text_needs_the_same_key_and_header() {
        let key = [7; 32];
        let head = header(SCHEME_KEY_STORE);
        let sealed = seal(&key, &head, "ひみつ".as_bytes()).unwrap();
        assert_eq!(open(&key, &head, &sealed).unwrap(), "ひみつ".as_bytes());
        assert!(open(&[8; 32], &head, &sealed).is_err());
        assert!(open(&key, &header(SCHEME_DPAPI), &sealed).is_err());
        let mut tampered = sealed.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(open(&key, &head, &tampered).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_files_do_not_hold_the_text() {
        let path = temp("dpapi");
        write(&path, "ひみつ\t秘密\n").unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(&header(SCHEME_DPAPI)));
        assert!(!bytes.windows("秘密".len()).any(|w| w == "秘密".as_bytes()));
        assert_eq!(read(&path).unwrap(), "ひみつ\t秘密\n");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
