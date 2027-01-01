//! The password of the control port. It does not travel, nor is it kept: the engine keeps
//! something made from it, and whoever comes proves to be able to make the same.

use crate::t;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

pub const PASSWORD_MIN: usize = 8;
/// So that trying passwords one after another is slow.
const ROUNDS: u32 = 200_000;
/// What a false engine may make an interface work.
const ROUNDS_MAX: u32 = 2_000_000;

/// What the engine keeps. Whoever has it can come in: it is as private as the password.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lock {
    pub salt: String,
    pub rounds: u32,
    key: String,
}

impl std::fmt::Debug for Lock {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Lock")
    }
}

/// Bytes nobody can guess, as text.
pub fn random() -> std::io::Result<String> {
    use std::io::Read;
    let mut bytes = [0; 24];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(STANDARD.encode(bytes))
}

fn key(password: &str, salt: &str, rounds: u32) -> String {
    STANDARD.encode(pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(password.as_bytes(), salt.as_bytes(), rounds.clamp(1, ROUNDS_MAX)))
}

fn seal(key: &str, nonce: &str) -> Hmac<Sha256> {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key.as_bytes()).expect("vale cualquier longitud");
    m.update(b"pixelswitch ");
    m.update(nonce.as_bytes());
    m
}

/// The answer to `nonce` of someone who knows the password. It takes a while.
pub fn prove(password: &str, salt: &str, rounds: u32, nonce: &str) -> String {
    STANDARD.encode(seal(&key(password, salt, rounds), nonce).finalize().into_bytes())
}

impl Lock {
    /// It takes a while.
    pub fn new(password: &str) -> Result<Lock, String> {
        if password.chars().count() < PASSWORD_MIN {
            return Err(t!("la contraseña necesita al menos {PASSWORD_MIN} caracteres", "the password needs at least {PASSWORD_MIN} characters"));
        }
        let salt = random().map_err(|e| e.to_string())?;
        Ok(Lock { key: key(password, &salt, ROUNDS), salt, rounds: ROUNDS })
    }

    pub fn proved(&self, nonce: &str, proof: &str) -> bool {
        STANDARD.decode(proof).is_ok_and(|p| seal(&self.key, nonce).verify_slice(&p).is_ok())
    }

    /// It takes a while.
    pub fn opens(&self, password: &str) -> bool {
        self.proved("", &prove(password, &self.salt, self.rounds, ""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_with_the_password() {
        assert!(Lock::new("corta").is_err());
        let lock = Lock::new("contraseña ñ").unwrap();
        let proof = prove("contraseña ñ", &lock.salt, lock.rounds, "uno");
        assert!(lock.proved("uno", &proof));
        // Heard on the network, it is of no use the next time.
        assert!(!lock.proved("dos", &proof) && !lock.proved("uno", "") && !lock.proved("uno", "%"));
        assert!(lock.opens("contraseña ñ") && !lock.opens("contraseña n"));
        assert!(!format!("{lock:?}").contains(&lock.key));
    }
}
