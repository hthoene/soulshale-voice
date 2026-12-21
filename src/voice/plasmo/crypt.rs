//! The audio encryption the mod expects: AES-CBC with PKCS#5 padding, the 16-byte IV in front
//! of the ciphertext. Each player gets its own random 128-bit key, sent over the game
//! connection encrypted with the RSA public key the client generated (PKCS#1 v1.5, as Java's
//! `Cipher.getInstance("RSA")`). The mod does not authenticate the frames: the server binds a
//! player's datagrams to the address that first sent its secret and decrypts each frame once.

use aes::Aes128;
use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockDecryptMut, BlockEncrypt, BlockEncryptMut, KeyInit, KeyIvInit};
use rsa::pkcs8::DecodePublicKey;

/// The IV in front of every frame.
pub(crate) const IV_LEN: usize = 16;

/// A player's audio key.
pub(crate) struct AudioKey {
    key: [u8; 16],
    /// For the IVs: each is the key's encryption of a never repeating counter block.
    block: Aes128,
}

impl std::fmt::Debug for AudioKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AudioKey")
    }
}

impl AudioKey {
    pub(crate) fn new(key: [u8; 16]) -> AudioKey {
        AudioKey {
            key,
            block: Aes128::new(&key.into()),
        }
    }

    /// A new random key; `None` when the system's generator fails.
    pub(crate) fn random() -> Option<AudioKey> {
        Some(AudioKey::new(super::super::rand_bytes()?))
    }

    /// The key, for the client.
    pub(crate) fn bytes(&self) -> &[u8; 16] {
        &self.key
    }

    /// Decrypts a frame (IV, ciphertext) into `out`; `false` when it is no frame of this key.
    pub(crate) fn decrypt(&self, frame: &[u8], out: &mut Vec<u8>) -> bool {
        let Some((iv, sealed)) = frame.split_at_checked(IV_LEN) else {
            return false;
        };
        if sealed.is_empty() || sealed.len() % IV_LEN != 0 {
            return false;
        }
        let Ok(dec) = cbc::Decryptor::<Aes128>::new_from_slices(&self.key, iv) else {
            return false;
        };
        out.clear();
        out.extend_from_slice(sealed);
        let Ok(plain) = dec.decrypt_padded_mut::<Pkcs7>(out) else {
            return false;
        };
        let n = plain.len();
        out.truncate(n);
        true
    }

    /// Encrypts `plain` into `out` (IV, ciphertext); `nonce` must never repeat for this key.
    pub(crate) fn encrypt(&self, plain: &[u8], nonce: [u8; 12], out: &mut Vec<u8>) -> bool {
        let mut iv = [0u8; IV_LEN];
        if let Some(head) = iv.get_mut(..12) {
            head.copy_from_slice(&nonce);
        }
        let mut block = iv.into();
        self.block.encrypt_block(&mut block);
        let padded = (plain.len() / IV_LEN + 1) * IV_LEN;
        out.clear();
        out.extend_from_slice(&block);
        out.resize(IV_LEN + padded, 0);
        let Ok(enc) = cbc::Encryptor::<Aes128>::new_from_slices(&self.key, &block) else {
            return false;
        };
        let Some(body) = out.get_mut(IV_LEN..) else {
            return false;
        };
        enc.encrypt_padded_b2b_mut::<Pkcs7>(plain, body).is_ok()
    }
}

/// `key` encrypted with the client's public key (an X.509 `SubjectPublicKeyInfo` in DER, as
/// Java's `PublicKey.getEncoded`); `None` for anything else.
pub(crate) fn seal_key(public_key: &[u8], key: &[u8; 16]) -> Option<Vec<u8>> {
    let public = rsa::PublicKey::from_public_key_der(public_key).ok()?;
    public.pkcs1v15_encrypt(key).ok()
}

/// Whether `public_key` is an RSA public key [`seal_key`] can use.
pub(crate) fn valid_public_key(public_key: &[u8]) -> bool {
    rsa::PublicKey::from_public_key_der(public_key).is_ok()
}
