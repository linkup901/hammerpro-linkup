//! Shared-password authentication: SHA-256, HMAC-SHA-256, nonces, constant-time compare.
//!
//! The password never crosses the network. Both sides prove they know it with an HMAC over two fresh nonces
//! (mutual), then every frame carries an HMAC tag under a session key derived from both nonces, with a sequence
//! number, so frames cannot be forged, changed, replayed or reordered. Frames are not encrypted: over the internet
//! the cloud backend runs the protocol inside an SSH tunnel.

use sha2::{Digest, Sha256};

pub type Key = [u8; 32];

pub fn sha256(data: &[u8]) -> Key {
    let mut h = Sha256::new();
    h.update(data);
    to_key(&h.finalize())
}

fn to_key(bytes: &[u8]) -> Key {
    let mut k = [0u8; 32];
    k.copy_from_slice(&bytes[..32]);
    k
}

/// Incremental SHA-256 for big files.
pub struct Hasher(Sha256);

impl Default for Hasher {
    fn default() -> Self {
        Hasher(Sha256::new())
    }
}

impl Hasher {
    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    pub fn finish(self) -> Key {
        to_key(&self.0.finalize())
    }
}

/// Incremental HMAC-SHA-256 (RFC 2104).
pub struct Hmac {
    inner: Sha256,
    outer_pad: [u8; 64],
}

impl Hmac {
    pub fn new(key: &[u8]) -> Hmac {
        let mut block = [0u8; 64];
        if key.len() > 64 {
            block[..32].copy_from_slice(&sha256(key));
        } else {
            block[..key.len()].copy_from_slice(key);
        }
        let mut ipad = [0x36u8; 64];
        let mut opad = [0x5cu8; 64];
        for i in 0..64 {
            ipad[i] ^= block[i];
            opad[i] ^= block[i];
        }
        let mut inner = Sha256::new();
        inner.update(ipad);
        Hmac { inner, outer_pad: opad }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.inner.update(data);
    }

    pub fn finish(self) -> Key {
        let inner = self.inner.finalize();
        let mut outer = Sha256::new();
        outer.update(self.outer_pad);
        outer.update(&inner[..]);
        to_key(&outer.finalize())
    }
}

pub fn hmac(key: &[u8], parts: &[&[u8]]) -> Key {
    let mut h = Hmac::new(key);
    for p in parts {
        h.update(p);
    }
    h.finish()
}

/// The key both sides derive from the shared password.
pub fn password_key(password: &str) -> Key {
    hmac(b"hammerpro-worker/1", &[password.trim().as_bytes()])
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    if getrandom::fill(&mut b).is_err() {
        log::warn!("workers: the system random source failed; using a time-based nonce");
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let s = sha256(format!("{t}{:p}{}", &b, std::process::id()).as_bytes());
        for (i, x) in b.iter_mut().enumerate() {
            *x = s[i % 32];
        }
    }
    b
}

/// A new random password: 24 characters from an alphabet without look-alikes (about 138 bits).
pub fn generate_password() -> String {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut out = String::with_capacity(24);
    while out.len() < 24 {
        for b in random_bytes::<32>() {
            // Rejection sampling keeps every character equally likely.
            if usize::from(b) < 256 - 256 % ALPHABET.len() && out.len() < 24 {
                out.push(ALPHABET[usize::from(b) % ALPHABET.len()] as char);
            }
        }
    }
    out
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || s.len() > 4096 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The client's proof of the password for this pair of nonces.
pub fn client_proof(key: &Key, client_nonce: &[u8], server_nonce: &[u8]) -> Key {
    hmac(key, &[b"client", client_nonce, server_nonce])
}

/// The worker's proof (the client checks it, so a fake worker cannot collect jobs).
pub fn server_proof(key: &Key, client_nonce: &[u8], server_nonce: &[u8]) -> Key {
    hmac(key, &[b"server", client_nonce, server_nonce])
}

pub fn session_key(key: &Key, client_nonce: &[u8], server_nonce: &[u8]) -> Key {
    hmac(key, &[b"session", client_nonce, server_nonce])
}

/// Reads a password file (first line, trimmed). Err when missing, empty or too short to be safe.
pub fn read_password_file(path: &std::path::Path) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let pw = text.lines().next().unwrap_or("").trim().to_owned();
    if pw.chars().count() < 12 {
        return Err(format!("{}: the worker password must have at least 12 characters", path.display()));
    }
    Ok(pw)
}

/// Reads the password file, or creates it with a new random password when it does not exist.
pub fn ensure_password_file(path: &std::path::Path) -> Result<String, String> {
    if path.is_file() {
        return read_password_file(path);
    }
    let pw = generate_password();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, format!("{pw}\n")).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(pw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc4231_case_2() {
        let tag = hmac(b"Jefe", &[b"what do ya want ", b"for nothing?"]);
        assert_eq!(hex(&tag), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn hmac_long_key_rfc4231_case_6() {
        let key = [0xaau8; 131];
        let tag = hmac(&key, &[b"Test Using Larger Than Block-Size Key - Hash Key First"]);
        assert_eq!(hex(&tag), "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54");
    }

    #[test]
    fn proofs_depend_on_password_and_nonces() {
        let k = password_key("correct horse battery");
        let other = password_key("wrong horse battery");
        let (c, s) = ([1u8; 32], [2u8; 32]);
        assert!(ct_eq(&client_proof(&k, &c, &s), &client_proof(&k, &c, &s)));
        assert!(!ct_eq(&client_proof(&k, &c, &s), &client_proof(&other, &c, &s)));
        assert!(!ct_eq(&client_proof(&k, &c, &s), &server_proof(&k, &c, &s)), "the two proofs differ");
        assert!(!ct_eq(&session_key(&k, &c, &s), &session_key(&k, &s, &c)));
    }

    #[test]
    fn hex_round_trip_and_passwords() {
        assert_eq!(unhex(&hex(&[0, 1, 254, 255])).unwrap(), vec![0, 1, 254, 255]);
        assert!(unhex("abc").is_none() && unhex("zz").is_none());
        let a = generate_password();
        assert_eq!(a.chars().count(), 24);
        assert_ne!(a, generate_password());
    }
}
