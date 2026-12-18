//! RustDesk cryptographic primitives (NaCl Ed25519 sign, SalsaBox, XSalsa20-Poly1305, KX v0/v1).
//! Reference: hbb_common/src/tcp.rs and rustdesk/src/common.rs.
use anyhow::{anyhow, bail, ensure, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use blake2::{
    digest::{consts::U32, Mac},
    Blake2bMac,
};
use crypto_box::{
    aead::{Aead, OsRng},
    PublicKey as BoxPublicKey, SalsaBox, SecretKey as BoxSecretKey,
};
use crypto_secretbox::{KeyInit, XSalsa20Poly1305};
use ed25519_dalek::{Signature, VerifyingKey};
use rand::RngCore;
use sha2::{Digest, Sha256};

const KX_SPLIT_CONTEXT: &[u8] = b"rdkx-spl";
const KX_SPLIT_INITIATOR: u8 = 1;
const KX_SPLIT_RESPONDER: u8 = 2;
pub const KX_VERSION_LATEST: u32 = 1;

pub fn parse_server_pubkey(key_b64: &str) -> Result<[u8; 32]> {
    let bytes = BASE64
        .decode(key_b64.trim())
        .map_err(|e| anyhow!("invalid base64 server public key: {e}"))?;
    let pk: [u8; 32] = bytes
        .try_into()
        .map_err(|_| anyhow!("server public key must be 32 bytes"))?;
    Ok(pk)
}

/// Verifies a NaCl `crypto_sign` detached+attached blob (`[64-byte sig || payload]`).
pub fn verify_nacl_signed<'a>(signed: &'a [u8], pubkey: &[u8; 32]) -> Result<&'a [u8]> {
    ensure!(signed.len() >= 64, "signed blob too short: {}", signed.len());
    let vk = VerifyingKey::from_bytes(pubkey)
        .map_err(|e| anyhow!("invalid Ed25519 public key: {e}"))?;
    let sig = Signature::from_slice(&signed[..64])
        .map_err(|e| anyhow!("invalid Ed25519 signature bytes: {e}"))?;
    let msg = &signed[64..];
    vk.verify_strict(msg, &sig)
        .map_err(|_| anyhow!("Ed25519 signature mismatch"))?;
    Ok(msg)
}

/// Generates an ephemeral X25519 keypair + random symmetric key, sealing the symmetric key
/// to `their_x25519_pk` with a zero nonce (exact mirror of RustDesk `create_symmetric_key_msg`).
pub fn seal_symmetric_key(their_x25519_pk: [u8; 32]) -> Result<(Vec<u8>, Vec<u8>, [u8; 32])> {
    let our_sk = BoxSecretKey::generate(&mut OsRng);
    let our_pk = our_sk.public_key().as_bytes().to_vec();
    let mut sym_key = [0u8; 32];
    OsRng.fill_bytes(&mut sym_key);

    let salsa = SalsaBox::new(&BoxPublicKey::from(their_x25519_pk), &our_sk);
    let nonce = [0u8; 24];
    let sealed = salsa
        .encrypt((&nonce).into(), sym_key.as_slice())
        .map_err(|_| anyhow!("box encryption failed"))?;
    Ok((our_pk, sealed, sym_key))
}

#[derive(Clone)]
pub struct StreamCipher {
    tx_key: [u8; 32],
    rx_key: [u8; 32],
    tx_seq: u64,
    rx_seq: u64,
}

impl StreamCipher {
    pub fn new_v0(key: [u8; 32]) -> Self {
        Self {
            tx_key: key,
            rx_key: key,
            tx_seq: 0,
            rx_seq: 0,
        }
    }

    pub fn new_v1(
        key: [u8; 32],
        is_initiator: bool,
        initiator_pk: &[u8],
        responder_pk: &[u8],
        advertised: u32,
        picked: u32,
    ) -> Result<Self> {
        let init_key =
            derive_subkey(&key, KX_SPLIT_INITIATOR, initiator_pk, responder_pk, advertised, picked)?;
        let resp_key =
            derive_subkey(&key, KX_SPLIT_RESPONDER, initiator_pk, responder_pk, advertised, picked)?;
        let (tx_key, rx_key) = if is_initiator {
            (init_key, resp_key)
        } else {
            (resp_key, init_key)
        };
        Ok(Self {
            tx_key,
            rx_key,
            tx_seq: 0,
            rx_seq: 0,
        })
    }

    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<Vec<u8>> {
        self.tx_seq += 1;
        let nonce = seq_nonce(self.tx_seq);
        let cipher = XSalsa20Poly1305::new((&self.tx_key).into());
        cipher
            .encrypt((&nonce).into(), plaintext)
            .map_err(|_| anyhow!("secretbox encryption error"))
    }

    pub fn decrypt(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>> {
        if ciphertext.len() <= 1 {
            return Ok(ciphertext.to_vec());
        }
        self.rx_seq += 1;
        let nonce = seq_nonce(self.rx_seq);
        let cipher = XSalsa20Poly1305::new((&self.rx_key).into());
        cipher
            .decrypt((&nonce).into(), ciphertext)
            .map_err(|_| anyhow!("secretbox decryption error (rx_seq={})", self.rx_seq))
    }
}

fn derive_subkey(
    key: &[u8; 32],
    direction: u8,
    initiator_pk: &[u8],
    responder_pk: &[u8],
    advertised: u32,
    picked: u32,
) -> Result<[u8; 32]> {
    if initiator_pk.len() != 32 || responder_pk.len() != 32 {
        bail!("key exchange transcript has a public key of the wrong length");
    }
    let mut mac = <Blake2bMac<U32> as Mac>::new_from_slice(key)
        .map_err(|_| anyhow!("key derivation init failed"))?;
    mac.update(KX_SPLIT_CONTEXT);
    mac.update(&[direction]);
    mac.update(&advertised.to_le_bytes());
    mac.update(&picked.to_le_bytes());
    mac.update(initiator_pk);
    mac.update(responder_pk);
    let out = mac.finalize().into_bytes();
    let mut subkey = [0u8; 32];
    subkey.copy_from_slice(&out);
    Ok(subkey)
}

fn seq_nonce(seq: u64) -> [u8; 24] {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&seq.to_le_bytes());
    nonce
}

/// RustDesk double SHA-256 login password hashing:
/// `sha256(sha256(password || salt) || challenge)`.
pub fn hash_password(password: &str, salt: &str, challenge: &str) -> Vec<u8> {
    if password.is_empty() {
        return Vec::new();
    }
    let mut h1 = Sha256::new();
    h1.update(password.as_bytes());
    h1.update(salt.as_bytes());
    let first = h1.finalize();

    let mut h2 = Sha256::new();
    h2.update(first);
    h2.update(challenge.as_bytes());
    h2.finalize().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn verifies_nacl_signed_blob() {
        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let pk = sk.verifying_key().to_bytes();
        let payload = b"hello rustdesk";
        let sig = sk.sign(payload);
        let mut blob = Vec::with_capacity(64 + payload.len());
        blob.extend_from_slice(&sig.to_bytes());
        blob.extend_from_slice(payload);
        assert_eq!(verify_nacl_signed(&blob, &pk).unwrap(), payload);

        blob[70] ^= 0xff;
        assert!(verify_nacl_signed(&blob, &pk).is_err());
    }

    #[test]
    fn seal_symmetric_key_roundtrips_with_salsa_box() {
        let peer_sk = BoxSecretKey::generate(&mut OsRng);
        let peer_pk = peer_sk.public_key().to_bytes();
        let (our_pk, sealed, sym_key) = seal_symmetric_key(peer_pk).unwrap();
        let our_pk_arr: [u8; 32] = our_pk.try_into().unwrap();
        let dec = SalsaBox::new(&BoxPublicKey::from(our_pk_arr), &peer_sk)
            .decrypt((&[0u8; 24]).into(), sealed.as_slice())
            .unwrap();
        assert_eq!(dec.as_slice(), &sym_key);
    }

    #[test]
    fn stream_cipher_v0_and_v1_roundtrip_and_short_passthrough() {
        let key = [42u8; 32];
        let mut tx = StreamCipher::new_v0(key);
        let mut rx = StreamCipher::new_v0(key);
        assert_eq!(rx.decrypt(&[]).unwrap(), Vec::<u8>::new());
        assert_eq!(rx.decrypt(&[0x55]).unwrap(), vec![0x55]);
        let ct = tx.encrypt(b"video frame payload").unwrap();
        assert_eq!(rx.decrypt(&ct).unwrap(), b"video frame payload");

        let init_pk = [1u8; 32];
        let resp_pk = [2u8; 32];
        let mut init = StreamCipher::new_v1(key, true, &init_pk, &resp_pk, 1, 1).unwrap();
        let mut resp = StreamCipher::new_v1(key, false, &init_pk, &resp_pk, 1, 1).unwrap();
        let ct1 = init.encrypt(b"from initiator").unwrap();
        assert_eq!(resp.decrypt(&ct1).unwrap(), b"from initiator");
        let ct2 = resp.encrypt(b"from responder").unwrap();
        assert_eq!(init.decrypt(&ct2).unwrap(), b"from responder");
        // Opposite direction key must not decrypt
        assert!(init.decrypt(&ct1).is_err());
    }

    #[test]
    fn hash_password_matches_double_sha256() {
        let digest = hash_password("SECRET12", "salt1", "chal2");
        assert_eq!(digest.len(), 32);
        let mut h1 = Sha256::new();
        h1.update(b"SECRET12salt1");
        let r1 = h1.finalize();
        let mut h2 = Sha256::new();
        h2.update(r1);
        h2.update(b"chal2");
        assert_eq!(digest, h2.finalize().to_vec());
        assert!(hash_password("", "salt1", "chal2").is_empty());
    }
}
