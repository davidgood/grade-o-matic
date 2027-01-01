use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier},
};

/// Hash a password with Argon2id and a fresh random salt.
pub fn hash_password(password: &str) -> argon2::password_hash::Result<String> {
    let hash = Argon2::default().hash_password(password.as_bytes())?;
    Ok(hash.to_string())
}

/// Verify a password against a PHC string, rejecting malformed hashes.
pub fn verify_password(password_hash: &str, password: &str) -> bool {
    Argon2::default()
        .verify_password(password.as_bytes(), password_hash)
        .is_ok()
}
