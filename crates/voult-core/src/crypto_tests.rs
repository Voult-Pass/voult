//! Known-answer constants come from `tests/vectors.py`, which computes them
//! without this crate. Where a value is long it is in `testdata/vectors/`, or the
//! constant is its SHA-256.

use super::*;

const SIGN: [u8; 32] = [1; 32];
const SIGN_PQ: [u8; 32] = [13; 32];
const KEM: [u8; 32] = [2; 32];
const NET: [u8; 32] = [3; 32];
const EPOCH_KEY: [u8; 32] = [4; 32];
const NONCE: [u8; 24] = [5; 24];
const PASSWORD: &str = "Pässwörd \u{fb01} \u{2460} \u{ff21}";

fn salt() -> [u8; 16] {
    std::array::from_fn(|i| i as u8)
}

fn recovery() -> RecoverySecret {
    RecoverySecret::from_bytes(std::array::from_fn(|i| i as u8))
}

fn device() -> DeviceKeys {
    DeviceKeys::from_bytes(SIGN, SIGN_PQ, KEM, NET)
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn unhex<const N: usize>(text: &str) -> [u8; N] {
    hex::decode(text).unwrap().try_into().unwrap()
}

#[test]
fn derive_is_hkdf_sha256_with_the_voult_prefix() {
    let key = Key::from_bytes(EPOCH_KEY).derive("label");
    assert_eq!(
        hex::encode(key.expose()),
        "01c2b6f721c8002b04696739c57696f8e3a9d7adee5217d52175128e0d1eb256"
    );
}

#[test]
fn password_key_at_min_settings() {
    let key = password_key(PASSWORD, &salt(), KdfParams::MIN).unwrap();
    assert_eq!(
        hex::encode(key.expose()),
        "e3eb417392c1933f51ea1073c2f6975f091a3c3de1f52b4b14debc38dff654c3"
    );
}

#[test]
fn password_key_at_default_settings() {
    let key = password_key(PASSWORD, &salt(), KdfParams::DEFAULT).unwrap();
    assert_eq!(
        hex::encode(key.expose()),
        "f2806a31338f268bdc4106da0f5120e38385e7133135fb3b88992b32b742de59"
    );
}

#[test]
fn password_is_nfkd_normalised() {
    // Precomposed and decomposed spellings, typed on different computers.
    let a = password_key("\u{e9}\u{fb01}", &salt(), KdfParams::TEST).unwrap();
    let b = password_key("e\u{301}fi", &salt(), KdfParams::TEST).unwrap();
    assert_eq!(a.expose(), b.expose());
}

#[test]
fn settings_below_min_or_above_max_are_rejected() {
    let (min, max) = (KdfParams::MIN, KdfParams::MAX);
    let bad = [
        KdfParams {
            memory_kib: min.memory_kib - 1,
            ..min
        },
        KdfParams {
            passes: min.passes - 1,
            ..min
        },
        KdfParams {
            lanes: min.lanes - 1,
            ..min
        },
        KdfParams {
            memory_kib: max.memory_kib + 1,
            ..min
        },
        KdfParams {
            passes: max.passes + 1,
            ..min
        },
        KdfParams {
            lanes: max.lanes + 1,
            ..min
        },
        KdfParams {
            memory_kib: u32::MAX,
            passes: u32::MAX,
            lanes: u32::MAX,
        },
        // Only the exact test value is let through, not anything near it.
        KdfParams {
            memory_kib: KdfParams::TEST.memory_kib * 2,
            ..KdfParams::TEST
        },
    ];
    for params in bad {
        assert_eq!(
            password_key("pw", &salt(), params).err(),
            Some(CryptoError::WeakKdf),
            "{params:?}"
        );
        let record = PasswordRecord {
            salt: salt(),
            params,
            password_key: Key::from_bytes([0; 32]),
        };
        assert_eq!(record.matches("pw"), Err(CryptoError::WeakKdf));
    }
}

#[test]
fn a_record_matches_only_its_password() {
    let record = PasswordRecord::cheap("correct horse");
    assert_eq!(record.matches("correct horse"), Ok(true));
    assert_eq!(record.matches("correct horsf"), Ok(false));
    assert_ne!(PasswordRecord::cheap("correct horse").salt, record.salt);
}

#[test]
fn device_public_keys_and_principal_id() {
    let pubs = device().pubs();
    assert_eq!(
        sha256(&pubs.sign[..]),
        "75e0ebe189683f4e34a96bde7ca1a1dd15f5a8ae0e3c2dde461541620ae2d536"
    );
    assert_eq!(
        sha256(&pubs.kem[..]),
        "01eba7f63ebe3bde984385c499280859aac9a8c403804fe47ebbf31982d74353"
    );
    assert_eq!(
        hex::encode(pubs.net),
        "ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d1"
    );
    assert_eq!(
        pubs.id().to_string(),
        "1030b57e8aa5bc5c507b8dd5ab98a8659f50ff4bfcba5e4543b0b4856473026f"
    );
    assert_eq!(device().id(), pubs.id());
    assert_eq!(device().kem_pub(), pubs.kem);
    assert_eq!(device().net_secret().expose(), &NET);
}

#[test]
fn recovery_keys_and_principal_id() {
    let keys = recovery().keys();
    let pubs = keys.pubs();
    assert_eq!(
        sha256(&pubs.sign[..]),
        "6cc3aac67a4eb018850a106b5a3ac46aa93f04e079cd1705c6d839275d4614de"
    );
    assert_eq!(
        sha256(&pubs.kem[..]),
        "e76b631f6499772aee457afc9a9e26fa038c8c7227ca9c6db224eeb8ce6ff449"
    );
    assert_eq!(
        pubs.id().to_string(),
        "a188df4fb5d0d5d1bfff2ebc3016bc7bc53300ca9624fd8fa8433e6abdef4a04"
    );
    assert_eq!(keys.id(), pubs.id());
    assert_eq!(keys.kem_pub(), pubs.kem);
}

#[test]
fn epoch_id_data_key_and_tags() {
    let key = EpochKey(Key::from_bytes(EPOCH_KEY));
    assert_eq!(
        key.id().to_string(),
        "3c9e67a80b05b82b02f914b929a32f15a1ab914554103f3a12a0dcdf2a0f260e"
    );
    assert_eq!(
        hex::encode(key.data_key().expose()),
        "589ae1009b5073e42dc9f2106f5cb1373e41e2fbd9a95052e8749c6a24864275"
    );
    assert_eq!(device_tag(device().id()), "bf6ea35dfa41ae1c");
}

#[test]
fn signature_is_over_context_then_message() {
    // vault, old, new, author and two parents, as in tests/vectors.py.
    let message = crate::member::Cosign::message(
        crate::VaultId([6; 32]),
        crate::PrincipalId([7; 32]),
        crate::PrincipalId([8; 32]),
        crate::PrincipalId([9; 32]),
        &[crate::FrameHash([10; 32]), crate::FrameHash([11; 32])],
    );
    assert_eq!(
        hex::encode(message),
        "0606060606060606060606060606060606060606060606060606060606060606\
         0707070707070707070707070707070707070707070707070707070707070707\
         0808080808080808080808080808080808080808080808080808080808080808\
         0909090909090909090909090909090909090909090909090909090909090909\
         cfdfcbc7bddad79f64457059b7332192adfe709d296919f4b319b8665fad9056"
    );
    // Made with OpenSSL.
    let theirs = include_bytes!("../testdata/vectors/cosign-signature.bin");
    let keys = recovery().keys();
    let public = keys.pubs().sign;
    let ours = keys.sign("voult/1/cosign", &message);
    assert_eq!(ours[..ED_SIGNATURE], theirs[..ED_SIGNATURE]);
    // The ML-DSA half has randomness in it, theirs is the variant without.
    let signed = [b"voult/1/cosign", &message[..], &theirs[..ED_SIGNATURE]].concat();
    let key = pq_key(&keys.sign_pq);
    let without = key.expanded_key().sign_deterministic(&signed, PQ_CONTEXT);
    assert_eq!(without.unwrap().encode()[..], theirs[ED_SIGNATURE..]);

    for signature in [&ours, theirs] {
        assert_eq!(
            verify(&public, "voult/1/cosign", &message, signature),
            Ok(())
        );
        assert_eq!(
            verify(&public, "voult/1/frame", &message, signature),
            Err(CryptoError::Signature)
        );
    }
}

/// The public key and the signature of `b"message"` for two seeds.
fn signed_by(ed: &[u8; 32], pq: &[u8; 32]) -> (Public<SIGN_PUB>, [u8; SIGNATURE]) {
    (sign_public(ed, pq), sign_both(ed, pq, "", b"message"))
}

/// Whoever has broken one of the two algorithms has the key of that half and not
/// the other.
#[test]
fn a_signature_needs_both_keys() {
    let (public, signature) = signed_by(&SIGN, &SIGN_PQ);
    assert_eq!(verify(&public, "", b"message", &signature), Ok(()));
    for (ed, pq) in [([9; 32], SIGN_PQ), (SIGN, [9; 32]), ([9; 32], [9; 32])] {
        let (_, forged) = signed_by(&ed, &pq);
        assert_eq!(
            verify(&public, "", b"message", &forged),
            Err(CryptoError::Signature)
        );
    }
}

/// The second half covers the first: a frame's hash covers both, so nobody may
/// swap one half for another valid one of the same key and message.
#[test]
fn the_halves_of_two_signatures_do_not_mix() {
    // Two Ed25519 signatures that both hold need another nonce. This one is made
    // the way a holder of the key could, with a nonce of its own.
    let (public, signature) = signed_by(&SIGN, &SIGN_PQ);
    let hazmat = ed25519_dalek::hazmat::ExpandedSecretKey::from(&SIGN);
    let mut other_nonce = hazmat;
    other_nonce.hash_prefix = [7; 32];
    let key = SigningKey::from_bytes(&SIGN).verifying_key();
    let other = ed25519_dalek::hazmat::raw_sign::<sha2::Sha512>(&other_nonce, b"message", &key);
    assert!(key.verify_strict(b"message", &other).is_ok());
    let mut mixed = signature;
    mixed[..ED_SIGNATURE].copy_from_slice(&other.to_bytes());
    assert_ne!(mixed, signature);
    assert_eq!(
        verify(&public, "", b"message", &mixed),
        Err(CryptoError::Signature)
    );
}

/// A signature with FIPS 204's empty context is one of another program.
#[test]
fn plain_ml_dsa_signatures_do_not_pass() {
    let (public, mut signature) = signed_by(&SIGN, &SIGN_PQ);
    let signed = [b"message", &signature[..ED_SIGNATURE]].concat();
    let key = pq_key(&SIGN_PQ);
    let plain = key.expanded_key().sign_deterministic(&signed, b"").unwrap();
    signature[ED_SIGNATURE..].copy_from_slice(&plain.encode());
    assert_eq!(
        verify(&public, "", b"message", &signature),
        Err(CryptoError::Signature)
    );
}

#[test]
fn flipping_any_bit_of_a_signature_breaks_it() {
    let (public, signature) = signed_by(&SIGN, &SIGN_PQ);
    let verifier = Verifier::new(&public).unwrap();
    for i in 0..SIGNATURE {
        let mut bad = signature;
        bad[i] ^= 1 << (i % 8);
        assert!(verifier.verify("", b"message", &bad).is_err(), "byte {i}");
    }
}

/// Somebody with a good ML-DSA key may pick an Ed25519 key under which one
/// signature holds for every message. It must not count as a signature.
#[test]
fn verify_rejects_small_order_keys() {
    // R = identity, S = 0 satisfies the cofactorless equation for every message
    // under the identity key, so only the strict check refuses it.
    let mut identity = [0; 32];
    identity[0] = 1;
    let mut first = [0; ED_SIGNATURE];
    first[0] = 1;
    let mut order_two = [0xff; 32];
    order_two[0] = 0xec;
    order_two[31] = 0x7f;
    let signed = [&b"message"[..], &first].concat();
    let second = pq_key(&SIGN_PQ);
    let second = second
        .expanded_key()
        .sign_deterministic(&signed, PQ_CONTEXT);
    let mut signature = [0; SIGNATURE];
    signature[..ED_SIGNATURE].copy_from_slice(&first);
    signature[ED_SIGNATURE..].copy_from_slice(&second.unwrap().encode());
    for weak in [identity, [0; 32], order_two] {
        let mut public = *sign_public(&SIGN, &SIGN_PQ);
        public[..ED_PUB].copy_from_slice(&weak);
        assert_eq!(
            verify(&Public::new(public), "", b"message", &signature),
            Err(CryptoError::Signature)
        );
    }
}

#[test]
fn verify_rejects_a_non_canonical_s() {
    // The group order L, little-endian.
    let order: [u8; 32] = unhex("edd3f55c1a631258d69cf7a2def9de1400000000000000000000000000000010");
    let public = sign_public(&SIGN, &SIGN_PQ);
    let mut first = SigningKey::from_bytes(&SIGN).sign(b"message").to_bytes();
    let mut carry = 0;
    for (byte, add) in first[32..].iter_mut().zip(order) {
        let sum = u16::from(*byte) + u16::from(add) + carry;
        *byte = sum as u8;
        carry = sum >> 8;
    }
    // The ML-DSA half is good, so only the check of the first can refuse it.
    let signed = [&b"message"[..], &first].concat();
    let second = pq_key(&SIGN_PQ);
    let second = second
        .expanded_key()
        .sign_deterministic(&signed, PQ_CONTEXT);
    let mut signature = [0; SIGNATURE];
    signature[..ED_SIGNATURE].copy_from_slice(&first);
    signature[ED_SIGNATURE..].copy_from_slice(&second.unwrap().encode());
    assert_eq!(
        verify(&public, "", b"message", &signature),
        Err(CryptoError::Signature)
    );
}

// draft-irtf-cfrg-xchacha-03, appendix A.3.1.
#[test]
fn xchacha20_poly1305_published_vector() {
    let key = Key::from_bytes(std::array::from_fn(|i| 0x80 + i as u8));
    let nonce: [u8; 24] = std::array::from_fn(|i| 0x40 + i as u8);
    let aad = unhex::<12>("50515253c0c1c2c3c4c5c6c7");
    let plain: &[u8] = b"Ladies and Gentlemen of the class of '99: If I could offer you only one \
tip for the future, sunscreen would be it.";
    let sealed = seal_with_nonce(&key, &nonce, &aad, plain);
    assert_eq!(&sealed[..24], nonce);
    assert_eq!(
        hex::encode(&sealed[24..40]),
        "bd6d179d3e83d43b9576579493c0e939"
    );
    assert_eq!(
        hex::encode(&sealed[sealed.len() - 16..]),
        "c0875924c1c7987947deafd8780acf49"
    );
    assert_eq!(open(&key, &aad, &sealed).unwrap().as_slice(), plain);
}

#[test]
fn seal_is_nonce_ciphertext_tag() {
    let key = Key::from_bytes(EPOCH_KEY);
    let sealed = seal_with_nonce(&key, &NONCE, b"aad", b"plain");
    assert_eq!(
        hex::encode(&sealed),
        "050505050505050505050505050505050505050505050505e46f7e58aa00b5e5bdd8de04c8cdbb134485a13621"
    );
    assert_eq!(open(&key, b"aad", &sealed).unwrap().as_slice(), b"plain");
}

#[test]
fn open_fails_on_any_change() {
    let key = Key::random();
    let sealed = seal(&key, b"aad", b"plain");
    assert_ne!(sealed, seal(&key, b"aad", b"plain"), "nonces must differ");
    for i in 0..sealed.len() {
        let mut bad = sealed.clone();
        bad[i] ^= 1;
        assert_eq!(open(&key, b"aad", &bad).err(), Some(CryptoError::Open));
    }
    for len in 0..sealed.len() {
        assert_eq!(
            open(&key, b"aad", &sealed[..len]).err(),
            Some(CryptoError::Open)
        );
    }
    assert!(open(&key, b"aae", &sealed).is_err());
    assert!(open(&Key::random(), b"aad", &sealed).is_err());
}

/// FIPS 203 section 7.2: a key whose coefficients are not reduced is no key.
#[test]
fn hpke_rejects_an_invalid_ml_kem_key() {
    let mut public = *device().kem_pub();
    assert!(hpke_seal(&Public::new(public), "info", b"", b"plain").is_ok());
    public[..3].fill(0xff);
    assert_eq!(
        hpke_seal(&Public::new(public), "info", b"", b"plain"),
        Err(CryptoError::PublicKey)
    );
}

/// Both halves of X-Wing go into the key: somebody who has one of the two
/// private keys and not the other opens nothing.
#[test]
fn hpke_open_needs_both_halves() {
    let (mine, other) = (kem_public(&KEM), kem_public(&[9; 32]));
    let split = KEM_PUB - 32;
    for (pq, x) in [(&mine, &other), (&other, &mine)] {
        let mut mixed = [0; KEM_PUB];
        mixed[..split].copy_from_slice(&pq[..split]);
        mixed[split..].copy_from_slice(&x[split..]);
        let sealed = hpke_seal(&Public::new(mixed), "info", b"", b"plain").unwrap();
        for private in [&KEM, &[9; 32]] {
            assert!(hpke_open_with(private, "info", b"", &sealed).is_err());
        }
    }
}

#[test]
fn hpke_open_rejects_truncated_and_changed_input() {
    let keys = device();
    let sealed = hpke_seal(&keys.kem_pub(), "info", b"aad", b"plain").unwrap();
    assert_eq!(
        keys.hpke_open("info", b"aad", &sealed).unwrap().as_slice(),
        b"plain"
    );
    for len in 0..sealed.len() {
        assert!(keys.hpke_open("info", b"aad", &sealed[..len]).is_err());
    }
    assert!(keys.hpke_open("other", b"aad", &sealed).is_err());
    assert!(keys.hpke_open("info", b"other", &sealed).is_err());
}

#[test]
fn sealed_epoch_key_matches_the_independent_implementation() {
    let entry = SealedEpochKey {
        epoch: EpochKey(Key::from_bytes(EPOCH_KEY)).id(),
        recipient: device().id(),
        sealed: include_bytes!("../testdata/vectors/sealed-epoch-key.bin").to_vec(),
    };
    assert_eq!(entry.open(&device()).unwrap().0.expose(), &EPOCH_KEY);
}

#[test]
fn sealed_epoch_key_is_bound_to_epoch_and_recipient() {
    let key = EpochKey::random();
    let keys = recovery().keys();
    let entry = SealedEpochKey::seal(&key, keys.id(), &keys.kem_pub()).unwrap();
    assert_eq!(entry.epoch, key.id());
    assert_eq!(entry.open(&keys).unwrap().0.expose(), key.0.expose());
    assert!(entry.open(&device()).is_err());

    let mut other_epoch = entry.clone();
    other_epoch.epoch = EpochKey::random().id();
    assert!(other_epoch.open(&keys).is_err());
    let mut other_recipient = entry;
    other_recipient.recipient = device().id();
    assert!(other_recipient.open(&keys).is_err());
}

#[test]
fn an_opened_key_must_hash_to_the_epoch_id() {
    // A dishonest signer seals a different key under a real epoch's id.
    let keys = device();
    let epoch = EpochKey::random().id();
    let aad = SealedEpochKey::aad(epoch, keys.id());
    let sealed = hpke_seal(&keys.kem_pub(), EPOCH_SEAL_INFO, &aad, &[9; 32]).unwrap();
    let entry = SealedEpochKey {
        epoch,
        recipient: keys.id(),
        sealed,
    };
    assert_eq!(entry.open(&keys).err(), Some(CryptoError::Open));
}

#[test]
fn generated_secrets_are_random_and_independent() {
    let (a, b) = (DeviceKeys::generate(), DeviceKeys::generate());
    let all = [&a, &b].map(DeviceKeys::expose).concat();
    let mut all: Vec<[u8; 32]> = all.into_iter().copied().collect();
    all.extend([*Key::random().0, *Key::random().0]);
    all.extend([*EpochKey::random().0.0, *EpochKey::random().0.0]);
    let count = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), count);
    assert_ne!(
        RecoverySecret::generate().expose(),
        RecoverySecret::generate().expose()
    );
}

#[test]
fn public_keys_are_written_without_a_length() {
    let pubs = device().pubs();
    let bytes = postcard::to_allocvec(&pubs).unwrap();
    assert_eq!(bytes, include_bytes!("../testdata/vectors/device-pubs.bin"));
    assert_eq!(postcard::from_bytes::<DevicePubs>(&bytes).unwrap(), pubs);
    assert!(postcard::from_bytes::<DevicePubs>(&bytes[..bytes.len() - 1]).is_err());
}

/// The limits decide which stored records open, so changing one is a format
/// change. Checked without running Argon2 at the maximum.
#[test]
fn accepted_settings_are_min_to_max_inclusive() {
    let fields = |p: KdfParams| (p.memory_kib, p.passes, p.lanes);
    assert_eq!(fields(KdfParams::DEFAULT), (262_144, 3, 4));
    assert_eq!(fields(KdfParams::MIN), (65_536, 3, 1));
    assert_eq!(fields(KdfParams::MAX), (2_097_152, 16, 16));
    assert!(KdfParams::MIN.accepted());
    assert!(KdfParams::MAX.accepted());
}

#[test]
fn a_new_record_uses_the_default_settings() {
    let record = PasswordRecord::create("correct horse").unwrap();
    assert_eq!(record.params, KdfParams::DEFAULT);
    assert_eq!(record.matches("correct horse"), Ok(true));
}
