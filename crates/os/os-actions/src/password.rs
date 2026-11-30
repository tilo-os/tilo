//! The SHA-512-crypt record Linux account tooling reads, made here because the
//! account actions are what ask for it.
//!
//! The `tilo-crypto` binary compiles this same file for its `hash-password`
//! verb, which the installer calls: one implementation, two callers.

use sha_crypt::{PasswordHasher, ShaCrypt};
use zeroize::Zeroize;

/// Create a salted SHA-512-crypt record accepted by Linux account tooling.
///
/// The caller's buffer is scrubbed on every return path.
pub fn hash_account_password(password: &mut [u8]) -> Result<String, String> {
    if password.len() < 10 || password.len() > 1024 || password.contains(&b'\n') {
        password.zeroize();
        return Err("password must contain 10\u{2013}1024 bytes and no newline".into());
    }

    // `PasswordHasher::hash_password` generates 16 random bytes, which this
    // crate serializes as a 22-character salt. Linux crypt(5) limits SHA-crypt
    // salts to 16 characters. Twelve random bytes encode to exactly that limit
    // while retaining 96 bits of entropy.
    let mut salt = [0_u8; 12];
    if let Err(error) = getrandom::fill(&mut salt) {
        salt.zeroize();
        password.zeroize();
        return Err(format!("cannot generate account password salt: {error}"));
    }
    let result = ShaCrypt::default()
        .hash_password_with_salt(password, &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| format!("cannot hash account password: {error}"));
    salt.zeroize();
    password.zeroize();
    result
}

#[cfg(test)]
mod tests {
    use sha_crypt::{PasswordHashRef, PasswordVerifier, ShaCrypt};

    use super::hash_account_password;

    #[test]
    fn account_hash_is_compatible_and_scrubs_input() {
        let original = b"correct horse battery staple";
        let mut password = original.to_vec();
        let hash = hash_account_password(&mut password).expect("hash password");

        assert!(hash.starts_with("$6$"));
        assert!(password.iter().all(|byte| *byte == 0));
        let fields: Vec<_> = hash.split('$').collect();
        assert_eq!(fields.len(), 5);
        assert_eq!(fields[2], "rounds=5000");
        assert_eq!(fields[3].len(), 16);
        assert_eq!(fields[4].len(), 86);
        let parsed = PasswordHashRef::new(&hash).expect("parse generated hash");
        ShaCrypt::default()
            .verify_password(original, parsed)
            .expect("verify generated hash");
    }

    #[test]
    fn invalid_input_is_also_scrubbed() {
        let mut password = b"short".to_vec();
        assert!(hash_account_password(&mut password).is_err());
        assert!(password.iter().all(|byte| *byte == 0));
    }
}
