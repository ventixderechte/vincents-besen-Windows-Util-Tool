//! SHA-256 from Windows itself (CNG).

use crate::Result;
use windows::Win32::Security::Cryptography::{
    BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash,
    BCryptFinishHash, BCryptHashData,
};

pub type Digest = [u8; 32];

pub struct Sha256(BCRYPT_HASH_HANDLE);

impl Sha256 {
    /// # Errors
    /// Fails if Windows cannot provide the algorithm.
    pub fn new() -> Result<Self> {
        let mut hash = BCRYPT_HASH_HANDLE::default();
        // SAFETY: the pseudo handle needs no opening. Without a buffer Windows allocates the
        // memory itself and frees it in BCryptDestroyHash.
        unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut hash, None, None, 0) }.ok()?;
        Ok(Self(hash))
    }

    /// # Errors
    /// Fails if Windows reports an internal error.
    pub fn update(&mut self, data: &[u8]) -> Result<()> {
        // SAFETY: the handle is open and `data` is only read.
        Ok(unsafe { BCryptHashData(self.0, data, 0) }.ok()?)
    }

    /// # Errors
    /// Fails if Windows reports an internal error.
    pub fn finish(self) -> Result<Digest> {
        let mut digest = [0; 32];
        // SAFETY: the handle is open and not used afterwards; 32 bytes is the length of SHA-256.
        unsafe { BCryptFinishHash(self.0, &mut digest, 0) }.ok()?;
        Ok(digest)
    }
}

impl Drop for Sha256 {
    fn drop(&mut self) {
        // SAFETY: created in `new` and destroyed exactly once.
        let _ = unsafe { BCryptDestroyHash(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_published_examples() {
        // FIPS 180 examples for "" and "abc".
        let hex = |parts: &[&str]| {
            let mut hash = Sha256::new().unwrap();
            for part in parts {
                hash.update(part.as_bytes()).unwrap();
            }
            let digest = hash.finish().unwrap();
            digest.map(|b| format!("{b:02x}")).concat()
        };
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(hex(&["abc"]), abc);
        assert_eq!(hex(&["a", "", "bc"]), abc);
        assert_eq!(
            hex(&[]),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
