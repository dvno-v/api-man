//! Each local file uses its own OS-held key. Encrypting the whole YAML document
//! also handles long cookies and tokens beyond native credential size limits.
use super::{Access, Result, StoreError, read_text, write_file};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use sha2::{Digest, Sha256};
use std::path::Path;

const PREFIX: &str = "api-man:v1:";
const NONCE: usize = 12;

fn unavailable() -> StoreError {
    StoreError("Cannot access the OS credential store. Unlock it and retry. No plaintext fallback is used.".into())
}

fn invalid() -> StoreError {
    StoreError("Cannot decrypt local secrets. Check the original file location, OS account and keyring.".into())
}

#[cfg(not(test))]
fn key_bytes(account: &str, create: bool) -> Result<Vec<u8>> {
    use keyring::v1::{Entry, Error};
    let entry = Entry::new("api-man", account).map_err(|_| unavailable())?;
    match entry.get_secret() {
        Ok(key) => Ok(key),
        Err(Error::NoEntry) if create => {
            let mut key = [0; 32];
            getrandom::fill(&mut key).map_err(|_| unavailable())?;
            entry.set_secret(&key).map_err(|_| unavailable())?;
            if entry.get_secret().map_err(|_| unavailable())? != key {
                return Err(unavailable());
            }
            Ok(key.to_vec())
        }
        Err(Error::NoEntry) => Err(invalid()),
        Err(_) => Err(unavailable()),
    }
}

// Unit tests must never touch a developer's real keychain.
#[cfg(test)]
fn key_bytes(account: &str, _: bool) -> Result<Vec<u8>> {
    Ok(Sha256::digest(account).to_vec())
}

fn key(path: &Path, create: bool) -> Result<LessSafeKey> {
    let dir = path.parent().ok_or_else(invalid)?.canonicalize().map_err(|_| invalid())?;
    let file = dir.join(path.file_name().ok_or_else(invalid)?);
    let account =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(file.as_os_str().as_encoded_bytes()));
    let bytes = key_bytes(&account, create)?;
    Ok(LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &bytes).map_err(|_| invalid())?))
}

pub(super) fn write(path: &Path, text: &str) -> Result<()> {
    if path.is_symlink() {
        return Err(invalid());
    }
    let create = !path.exists() || !read_text(path)?.starts_with("api-man:");
    let key = key(path, create)?;
    let mut nonce = [0; NONCE];
    getrandom::fill(&mut nonce).map_err(|_| unavailable())?;
    let mut bytes = text.as_bytes().to_vec();
    key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(PREFIX), &mut bytes)
        .map_err(|_| invalid())?;
    let data = STANDARD.encode([nonce.as_slice(), &bytes].concat());
    write_file(path, &format!("{PREFIX}{data}\n"), Access::Private)
}

pub(super) fn read(path: &Path) -> Result<String> {
    if path.is_symlink() {
        return Err(invalid());
    }
    let text = read_text(path)?;
    if !text.starts_with("api-man:") {
        return Ok(text); // Legacy plaintext, migrated on save.
    }
    let mut bytes =
        STANDARD.decode(text.trim_end().strip_prefix(PREFIX).ok_or_else(invalid)?).map_err(|_| invalid())?;
    let (nonce, data) = bytes.split_at_mut_checked(NONCE).ok_or_else(invalid)?;
    let plain = key(path, false)?
        .open_in_place(Nonce::try_assume_unique_for_key(nonce).map_err(|_| invalid())?, Aad::from(PREFIX), data)
        .map_err(|_| invalid())?;
    String::from_utf8(plain.to_vec()).map_err(|_| invalid())
}

pub(super) fn migrate(path: &Path) -> Result<()> {
    if path.is_symlink() {
        return Err(invalid());
    }
    let text = read_text(path)?;
    if !text.starts_with("api-man:") {
        write(path, &text)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encrypted_files_are_authenticated_and_bound_to_their_path() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("dev.local.yaml");
        std::fs::write(&file, "token: dummy").unwrap();
        migrate(&file).unwrap();
        let first = read_text(&file).unwrap();
        assert!(!first.contains("dummy"));
        assert_eq!(read(&file).unwrap(), "token: dummy");
        write(&file, "token: dummy").unwrap();
        assert_ne!(first, read_text(&file).unwrap());
        let other = dir.path().join("prod.local.yaml");
        std::fs::copy(&file, &other).unwrap();
        assert!(read(&other).is_err());
        std::fs::write(&file, format!("{PREFIX}AAAA")).unwrap();
        assert!(read(&file).is_err());
    }
}
