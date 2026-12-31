# Post-quantum keys and signatures

Status: built on `feat/post-quantum`. Decisions were settled with the user on 2026-12-31. A ticked box in section 6 was checked on 2026-12-31; an open one says what is missing. Section 9 lists where the code differs from this plan.

Base: a new branch `feat/post-quantum` from `main` (`77bc4b7`). Line numbers are for that commit. The open pull requests 24 and 25 touch `voult-core` only in `generator.rs`, `items.rs` and one line of its DESIGN, so the order of merging does not matter. It must land **before the first public release**: it changes every format, and afterwards that would need a migration.

---

## 1. Why

### 1.1 What happened

| Date (2026) | Event |
|---|---|
| 27 Oct | NIST publishes [IR 8547](https://csrc.nist.gov/pubs/ir/8547/final): RSA and elliptic curves deprecated after 2030, disallowed after 2035 |
| 30 Nov | Anthropic publishes papers on lattices, the maths behind ML-KEM and ML-DSA. [Cloudflare](https://blog.cloudflare.com/pq-is-still-safe/) and the UK's NCSC: no practical threat |
| 2 Dec | [ONCD, NSA and CISA](https://www.cisa.gov/news-events/news/joint-statement-recent-advances-cryptographic-and-cybersecurity-capabilities): AI models made advances that affect cryptography in use. No "immediate and widespread threat", but upgrade quickly |
| 5 Dec | [Anthropic and OpenAI](https://www.anthropic.com/news/joint-statement-cryptography): weaknesses found in the mathematics of some cryptography. Not named. NIST's post-quantum standards are not affected |
| 7 to 9 Dec | The New York Times, from unnamed sources: it is elliptic curves, and an attack would cost hundreds of millions of dollars or more |
| 18 Dec | [BSI](https://www.bsi.bund.de/DE/Service-Navi/Presse/Alle-Meldungen-News/Meldungen/2026/KI-Modelle_Kryptografie_261215.html): move off 256-bit curves soon; even 384 bits may not be enough; post-quantum is the real fix |
| 30 Dec | [NIST](https://csrc.nist.gov/News/2026/accelerating-cryptographic-algorithm-transition): curves under 384 bits, **Ed25519 named**, are deprecated now and disallowed after 2027. A [second joint statement](https://www.nist.gov/news-events/news/usg-follow-joint-statement-post-quantum-cryptography) lists them among what to replace first |

**What is not known.** No attack is public, and nobody official has said that Curve25519 is broken. NIST does not mention X25519, but it is the same curve as Ed25519. [Filippo Valsorda](https://words.filippo.io/nsa-advisory/) reads the NSA's advisory as covering both. This plan does not depend on the reports being true: NIST's dates alone require the change.

**How this was checked.** The relevant sections of IR 8547 were read in the original. The other linked pages were read through a summarising tool, not word for word. The NSA advisory (PP-26-4956) and the New York Times articles could not be opened and are known from others' reports.

### 1.2 What Voult uses

| Where | Today | Verdict |
|---|---|---|
| Items and all stored data | XChaCha20-Poly1305, 256-bit keys (`crypto.rs`, `seal`) | **Keep** |
| Master password | Argon2id, 256 MiB, 3 passes (`KdfParams::DEFAULT`) | **Keep** |
| Hashes and derivation | SHA-256, HKDF-SHA256 | **Keep.** NIST: acceptable with no end date |
| Recovery secret | 160 random bits | **Keep.** More than the 128 bits NIST counts as category 1 |
| Vault (epoch) keys sealed to computers and recovery file | HPKE with X25519 (`crypto.rs`, `HpkeKem`) | **Replace, most urgent** |
| Recovery slot: the local root sealed to the recovery file | The same (`voult-store/src/keys.rs:119`) | **Replace** |
| `.voult` export | The same (`import/voult.rs`, `seal_export`) | **Replace** |
| Signature on every frame, cosignature of recovery files | Ed25519 | **Replace** |
| Local network connection | iroh with `tls-ring`: X25519 only | **Replace the key exchange** |
| Identity of a computer on the local network | Ed25519 `net` key | Keep, see 2.6 |
| Number shown when joining | SHA-256 commitment | **Keep.** No curve involved |
| HTTPS to Drive and Dropbox | rustls with aws-lc-rs, `X25519MLKEM768` offered first | **Already right.** All six Google and Dropbox hosts tried chose it on 2026-12-31. Add a test |
| Release signature | GPG, key not made yet | **Decide the key type now**, see 2.7 |

### 1.3 What somebody could do if Curve25519 fell

- **With a copy of the mailbox:** the log holds every computer's X25519 public key and the vault keys sealed to it. Break one key and read the whole vault, without the master password. A copy made today can be opened later, so this comes first.
- **With a computer's disk:** open the recovery slot instead of guessing the password. That bypasses Argon2id.
- **With write access to the mailbox:** forge a signature, add their own computer, and own the vault.

---

## 2. Decisions

### 2.1 Sealing keys: X-Wing

**ML-KEM-768 with X25519** ("X-Wing"), through the `hpke` crate Voult already uses (`hpke::kem::XWing`, feature `mlkem`). It holds as long as either half does.

- NIST's default is ML-KEM-768. BSI and ANSSI require a hybrid. ANSSI accepts a 256-bit curve in one for a transition only; that limit does not matter here, because the ML-KEM half carries the security.
- Private keys stay 32 bytes, so device keys, recovery keys, page locking and the store hardly change.

| Rejected | Why |
|---|---|
| ML-KEM-1024 with P-384 | What the NSA wants for government systems. Larger, slower, and 768 is NIST's default |
| ML-KEM alone | One mistake in a young library would open the vault |
| P-384 instead of X25519 | BSI warns that it may not be enough, and NIST deprecates it after 2028 |

### 2.2 Signatures: Ed25519 and ML-DSA-65 together (user's choice)

Both must verify. ML-DSA-65 is NIST's default. The library has never been independently audited, so Ed25519 covers a mistake in it.

The ML-DSA signature also covers the Ed25519 one:

```
ed  = Ed25519(context ‖ message)
pq  = ML-DSA-65(context ‖ message ‖ ed, ctx = "voult/1/hybrid")
signature = ed (64) ‖ pq (3309)          3,373 bytes
```

Without that nesting, somebody who breaks Ed25519 could give an existing frame a second valid Ed25519 half. The frame hash covers the signature, so each variant would be a new frame, without limit.

| Rejected | Why |
|---|---|
| ML-DSA-65 alone | Simpler, but nothing behind it if the library has a bug |
| ML-DSA-44 | 2,420-byte signatures, but BSI recommends 65 or 87 |
| FN-DSA (Falcon) | 666-byte signatures, but no final standard was found |
| SLH-DSA | At least 7,856 bytes per signature |
| One signature for many changes | Every frame must be checkable by itself: frames travel separately |

### 2.3 Libraries: RustCrypto

`ml-dsa` 0.1.3 and, through `hpke`, `x-wing` 0.1.1 and `ml-kem` 0.3.8. Pure Rust, no I/O, the same family as the present crates. All state that they were never audited, which is why both halves are kept.

Rejected: `aws-lc-rs` in `voult-core`. It is better reviewed, but it is C, keeps keys in memory we cannot wipe or lock, and adds a C build to the portable crate. It is used for TLS only.

`ml-dsa` had one advisory, a timing leak (RUSTSEC-2025-0144), fixed before 0.1.3; `ctutils` had RUSTSEC-2026-0385, fixed in 0.4.5. So `cargo audit` becomes a CI job.

### 2.4 Old vaults: start fresh (user's choice)

No reader, converter or version bump. Formats change in place. The two vaults now on the user's computer will show as **Damaged** and can be removed there. `voult-store/src/adopt.rs`, which moved a vault of an older Voult, has no purpose any more and is deleted.

### 2.5 Performance

Measured on the user's laptop (12 threads, on battery), 20,000 changes:

| | Ed25519 | ML-DSA-65 | Both |
|---|---|---|---|
| Check all signatures | 152 ms | 285 ms | 437 ms |
| Size of a small change | 503 bytes | | about 3.8 KB |
| Whole log | 9.6 MiB | | about 73 MiB |
| Load, decrypt, fold | 250 ms | | about 550 ms, estimated |

- The budget goes from 500 to **800 ms** for 20,000 changes. A vault of 2,000 changes takes about a tenth of that.
- Signatures are checked when the daemon starts, while the vault is still locked, so this is not added to the wait after the password.
- Signing takes 0.6 ms. Sealing a key is no slower than now (82 µs against 107 µs).
- Rejected: remembering which stored frames were checked. While locked there is no key to protect such a note, so somebody who can write to the disk could forge it.

### 2.6 Local network

iroh identifies computers by Ed25519 and has no post-quantum identity. **The key exchange becomes `X25519MLKEM768`, and nothing else is accepted.** The Ed25519 identity stays.

What that leaves: somebody on the same network who can break Ed25519 could pose as one of your computers. They would get the sealed log, which is what Google or Dropbox already have, and could send frames, which the engine refuses without a valid signature. They get no passwords and cannot join. This goes into the DESIGN as a known limit.

Rejected: a second, post-quantum handshake inside the connection. It needs another key that stays in memory while locked, to protect data that is already sealed.

### 2.7 Release signature

The GPG release key must be **RSA-4096**. GnuPG 2.4.8, on the user's Ubuntu 26.04, has no ML-DSA, and GPG's usual default is Ed25519, which is what NIST now deprecates. NIST accepts RSA until the end of 2028. No release has been made and no `release` environment exists on GitHub, so nothing has to be replaced. `sign.sh` refuses any other kind of key.

---

## 3. Formats

Changes to `crates/voult-core/DESIGN.md` section 1 and 2. All labels stay `voult/1/`.

| Thing | New definition |
|---|---|
| `sign` public key | Ed25519 (32) ‖ ML-DSA-65 (1952) = 1,984 bytes |
| `kem` public key | X-Wing, 1,216 bytes |
| `net` public key | Ed25519, 32 bytes, unchanged |
| Device private keys | Four independent 32-byte seeds: `sign`, `sign_pq`, `kem`, `net` |
| Recovery keys | HKDF of the 20 secret bytes: `voult/1/recovery-sign`, **`voult/1/recovery-sign-pq`**, `voult/1/recovery-kem` (now the X-Wing seed) |
| Principal id | The same formula over the longer keys. The id therefore fixes both halves of each key |
| Sealed key | HPKE base mode, X-Wing, HKDF-SHA256, ChaCha20-Poly1305. `enc` (1120) ‖ ciphertext (48) = 1,168 bytes for a 32-byte key |
| Signature | Section 2.2, 3,373 bytes |
| ML-DSA signing | Randomised ("hedged"), with bytes from `crypto::random`, so seeded tests still replay |

The rule "HPKE with an all-zero shared secret must fail" is replaced: X-Wing mixes the X25519 public key and ciphertext into its result, and a bad X25519 half leaves the ML-KEM half standing. An ML-KEM public key that fails its input check is refused.

The recovery PDF does not change: it holds the 160-bit secret and the vault id.

### 3.1 Room in a frame

A frame holds at most 1 MiB, and an entry in `sealed` grows from about 146 to 1,234 bytes, a computer in `Reset.members` from 96 to 3,232. Lowering the constants is not enough:

> **New attack this would open.** A hostile computer adds 850 made-up computers. `Remove` seals the new key to every member in one frame (`remove_device`, `vault.rs`), which no longer fits, so **the user cannot remove it**. With 325, a recovery file that is not current can no longer merge heads (`write_reset`), so **Take back control can fail**. Today both limits are in the thousands.

So:

1. `SEALED_PER_FRAME` goes from 4000 to **400** (494 KB). With a full `keep` (350 KB) that leaves about 200 KB.
2. `MAX_KEEP` stays **10,922**, written as a number and no longer as `MAX_FRAME / 96`.
3. **Every** operation that makes an epoch (`Remove`, `Epoch`, `RotateRecovery`, `Reset`) carries at most `SEALED_PER_FRAME` entries. The author and the current recovery key come first. The rest follow in `Share`s, as `rotate_recovery` already does.
4. Exception: a computer removing itself may not write a `Share` afterwards. The computers that did get the key hand it on through `share_missing`.
5. `Reset.members` becomes a list of

   ```rust
   enum ResetMember {
       /// A member in the Reset's own view: its keys are already in the log.
       Known(PrincipalId),
       New(DevicePubs),
   }
   ```

   `authorise` refuses a `Known` id that is not a member in the own view. The graph replaces `Known` by the keys from that view once, at admission, so sections 4.3 to 4.6 of the DESIGN work on the same data as before. Writers use `Known` wherever they can: 33 bytes instead of 3,233.

### 3.2 Other limits

| Constant | From | To | Reason |
|---|---|---|---|
| `join.rs` and `mailbox/join.rs` `MAX_REQUEST` | 1,024 | 4,096 | `Reveal` carries public keys: up to 3,475 bytes |
| `join.rs` `MAX_WELCOME_BYTES` | 128 MiB | 384 MiB | Otherwise a log of about 35,000 changes could not be joined |
| `join.rs` `MAX_WELCOME_FRAMES` | 200,000 | 100,000 | What 384 MiB can hold |
| `voult-store` `MAX_PENDING_BYTES_PER_PEER` | 32 MiB | 64 MiB | Keeps 10,000 waiting frames possible |
| `unpack.rs` `MAX_PIECES` | `MAX_PACK / 128` | `MAX_PACK / 2048` | The smallest frame is now over 3.4 KB |

`MAX_FRAME`, `MAX_PACK`, `MAX_PARENTS` and the padding steps stay.

---

## 4. Code

### 4.1 `voult-core/src/crypto.rs`

```rust
pub const SIGN_PUB: usize = 32 + 1952;
pub const KEM_PUB: usize = 1216;
pub const SIGNATURE: usize = 64 + 3309;

/// A public key. Shared: membership is copied for every view, and a computer's
/// keys now take 3 KB.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Public<const N: usize>(Arc<[u8; N]>);   // serde as Bytes<N>: exactly N bytes, no length

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]   // no longer Copy
pub struct DevicePubs { pub sign: Public<SIGN_PUB>, pub kem: Public<KEM_PUB>, pub net: [u8; 32] }

/// Both halves unpacked. Unpacking ML-DSA costs more than one check, so a loader
/// makes one per author.
pub struct Verifier { .. }
impl Verifier {
    pub fn new(key: &Public<SIGN_PUB>) -> Result<Self, CryptoError>;
    pub fn verify(&self, context: &str, message: &[u8], sig: &[u8; SIGNATURE]) -> Result<(), CryptoError>;
}
```

- `verify` keeps `verify_strict` for Ed25519, checks both halves and returns one error that does not say which failed.
- `Public`'s `Debug` prints the first four bytes only.
- `DeviceKeys` gets `sign_pq: Bytes<32>`; `expose` returns four arrays, and `pin` in `voultd/src/engine/mod.rs:388` expects five pages instead of four.
- The unpacked ML-DSA private key (4,032 bytes of secrets) is made for one signature and dropped. The crate's `zeroize` feature is on, and the daemon wipes 1 MiB of stack below its engine loop (`engine/stack.rs`). Signing was measured at 240 KB.

### 4.2 Files

| File | Change |
|---|---|
| `Cargo.toml` | `opt-level = 3` in dev for `ml-dsa`, `ml-kem`, `x-wing`, `keccak`, `sha3`, `shake` |
| `crates/voult-core/Cargo.toml` | `hpke` feature `mlkem`; new `ml-dsa` with `zeroize` |
| `voult-core/src/crypto.rs`, `frame.rs` | 3, 4.1. `SIGNATURE_LEN` = `crypto::SIGNATURE` |
| `voult-core/src/member.rs`, `member/follow.rs` | `ResetMember`, `MAX_KEEP`, length of the cosignature, no `Copy` |
| `voult-core/src/graph.rs` | `verify_signatures` with one `Verifier` per author; `data_author`; resolving `Known` |
| `voult-core/src/vault.rs` | 3.1 |
| `voult-core/src/testkit.rs` | Fourth seed; stand-in signatures (5.1) |
| `voult-core/tests/vectors.py`, `testdata/export-v1.voult`, `fuzz/` | New vectors, test export and seeds |
| `voult-store/src/keys.rs` | Test rows. The 128-byte buffer for the device keys is now filled exactly |
| `voult-store/src/adopt.rs` | Delete, with its call at `voultd/src/hub/mod.rs:250` and its tests |
| `voult-store/src/lib.rs`, `voult-sync/src/{join,unpack}.rs`, `mailbox/join.rs` | 3.2; the commitment over the longer keys |
| `voult-sync/Cargo.toml`, `lan.rs:169` | iroh `tls-aws-lc-rs` instead of `tls-ring`, `rustls` as a direct dependency (already in the tree); one `CryptoProvider` with `kx_groups: vec![X25519MLKEM768]`, for syncing and joining |
| `voultd/src/sync/mitm.rs` | `Reply` is 3,313 bytes instead of 177, new offsets |
| `scripts/test-daemon/{scenario,memory,budget}.py` | Look for the new seeds too; budget 800 ms |
| `packaging/linux/sign.sh` | Refuse a key that is not RSA of at least 4,096 bits |
| `.github/workflows/ci.yml` | `cargo audit` job; check that release programs do not contain `testkit` |
| `crates/*/DESIGN.md`, `plans/local-first-redesign.md` 4.2, 5 and 6.4, `docs/notes/iroh.md`, `AGENTS.md`, `README.md` | Say what the code does |

**Do not touch:** `seal`/`open`, `KdfParams`, `password_key`, the recovery PDF, `voult-proto`, the extension, the tray, and the rules in core DESIGN 4.3 to 4.8.

---

## 5. Trust boundaries

Unchanged, and to be checked in review:

- Only `voultd` holds private keys. Locking drops `sign`, `sign_pq` and `kem`; only `net` stays.
- Everything received is hostile. The new keys and signatures have fixed lengths, so nothing is allocated from a claimed one.
- Every computer must reach the same result. Verification is a pure function of the bytes: no local setting decides whether a half is checked.
- There is no switch, fallback or negotiation back to curves alone. An old frame fails to parse.
- Nothing new is logged.

### 5.1 New risks

| Risk | What is done |
|---|---|
| Bug in an unaudited library | Both halves must hold; known-answer tests against OpenSSL; `cargo audit` |
| Larger keys let a hostile computer block a removal | 3.1, with tests |
| Slow signing makes the random-history tests too slow: the nightly run already takes about ten CPU hours | In `testkit` builds only, `testkit::stand_in_signatures()` replaces the ML-DSA half by a hash. Only `convergence.rs` and `adversary.rs` call it: they test merging, not cryptography. CI checks with `cargo tree -e normal,features` that the four shipped programs do not have `testkit` |
| More data in Drive or Dropbox | About 3.4 KB more per change. Accepted (2.5) |

---

## 6. Phases

### M0. New primitives, not used yet

`Public`, `Verifier`, hybrid sign and verify, and X-Wing sealing next to the old functions, with vectors.

- [x] `vectors.py` checks the results without our code: ML-DSA-65 and ML-KEM-768 through the `openssl` command (3.5 or newer), the X-Wing combiner and seed expansion through `hashlib`. It first checks the published X-Wing vectors.
- [x] A signature with one bit changed in either half is refused. So is one half taken from another message, and a valid Ed25519 half swapped under an unchanged ML-DSA half.
- [x] A sealed key with one bit changed in either half does not open.
- [x] The stack used by signing and opening is measured, and `DEPTH` is over twice that (240 KB of 1 MiB; a test measures it).

### M1. The vault

Formats, membership, store, limits, export. The old functions are deleted.

- [x] All Rust tests pass. `Graph::load` and one-by-one `insert` still agree.
- [x] New tests: with 1,000 and with 5,000 computers added by a hostile one, `remove_device`, `rotate_recovery`, `apply` and `take_back_control` succeed, the last also with more than 64 heads and a file that is not current. Afterwards the user's other computer and the recovery file can read new data.
- [x] A `Reset` with a `Known` id that is not a member is refused, the same on every computer.
- [x] `cargo run --release -p voult-core --example budget` stays under 800 ms, on an otherwise idle computer.
- [x] `cargo tree -i x25519-dalek` shows it only below `hpke` and `x-wing`; nothing calls X25519 alone.
- [ ] 100,000 cases of each nightly test pass, in no more CPU time than before. *10,000 cases of each pass; the full number was not run.*

### M2. Between computers

Joining, local network, mailbox limits.

- [x] `test_two_daemons.py`, `test_mailbox.py`, `test_sync.py`, `test_daemon_lan.py` pass.
- [x] A test client that offers only X25519 cannot connect. A capture of the handshake shows group `0x11ec`.
- [x] A test server sees `X25519MLKEM768` first in the offer of the client used for Drive and Dropbox.
- [ ] By hand: join a second computer on the same network and through the fake cloud. Both show the same number, and an item saved on one appears on the other. *Not by hand: `test_walkthrough.py second` does it with two real daemons and the fake cloud, `test_daemon_lan.py` over a network.*
- [ ] A log of 50,000 changes can be joined. *Not run.*

### M3. Fresh start and release

Delete `adopt.rs`; `sign.sh`; CI jobs; documents.

- [x] With a **copy** of today's data directory, the new daemon starts, shows both vaults as Damaged, removes them, and creates a new one. Nothing panics.
- [x] `sign.sh` refuses an Ed25519 and an RSA-2048 key and accepts an RSA-4096 one.
- [ ] The CI check fails when `testkit` is added to `voultd`'s normal dependencies. *CI is switched off, so the job is written but commented out.*

### M4. Hardening

- [ ] Everything in `AGENTS.md`: CI commands, all end-to-end scripts, the fuzz targets, and `packaging/linux/test-vm.py`. *Not run: `cargo audit`, lintian, shellcheck and coverage-guided fuzzing (not installed here), macOS.*
- [x] `memory.py` finds none of the four seeds, epoch keys or passwords after locking. It is first shown to find them while unlocked.
- [ ] Create, restore from the recovery file, reset the password with it, replace it, remove a computer, take back control, export and import `.voult`: once each through the app. *Only by the desktop tests, not by hand.*
- [ ] A review of `crypto.rs`, `member.rs` and `vault.rs` by somebody who did not write them. *Open.*

---

## 7. What the user does

1. **Before installing the new version**, check that nothing in the two vaults is needed. If something is, export it as CSV (**Settings**), import it into the new vault, then delete the file: a CSV is not encrypted.
2. Install, remove the two old vaults, create new ones and save the new recovery files. The old files open nothing any more.
3. If an old vault was connected to Drive or Dropbox, delete its data there. Drive: Settings, Manage apps, Voult, **Delete hidden app data**. Dropbox: the folder `Apps/<app name>`. The old copy has the old protection for as long as it exists.
4. If real passwords were in a connected vault, change the important ones when convenient. New encryption cannot protect a copy somebody already has. There is no sign that anybody does.
5. Make the release key as RSA-4096 when setting up the `release` environment.

---

## 8. Assumptions and fallbacks

| Assumption | If it is wrong |
|---|---|
| ML-KEM and ML-DSA hold, as NIST, NSA, BSI, ANSSI and NCSC say | The curve half is still there. A break of both needs another change of format |
| The X-Wing draft may still change | Voult does not talk to other programs. Our vectors fix the format, and `hpke`, `x-wing`, `ml-kem` and `ml-dsa` are pinned to exact versions |
| Opening takes about 550 ms for 20,000 changes (estimated from separate measurements) | Over 800 ms, unpacking and hashing are moved to all cores as well. No check is dropped |
| iroh works with a provider that has one group (its documentation shows exactly this) | `tls-ring-ml-kem` offers the hybrid first, and the connection is closed if another group was chosen |
| Google and Dropbox keep accepting the hybrid exchange | HTTPS falls back to X25519 and syncing goes on. What is sent is sealed. The sign-in token would have the old protection |
| Web certificates stay on classical signatures for now | Outside our control; browsers and providers are moving |

---

## 9. Where the code differs

| What | Why |
|---|---|
| A `Reset` writes no `Share`s itself: keys that do not fit are left to the caller, who shares afterwards. A merging `Reset` names the computers it can see by id; a root line key also brings in up to 200 staying computers with their keys | After a `Reset` its signer may not be allowed to write a `Share`. A computer that stays must not be out while the batch is half received |
| Private keys used while joining run in `stack::wiped` | `memory.py` found the unpacked keys on the stack of a network thread, which has no loop that wipes |
| Stack wipe 1 MiB, not 512 KiB | Room for a handler above the 240 KB of signing |
| Mailbox join `MAX_LOG` 384 MiB, `MIN_FRAME` = one signature | The same reasons as in 3.2 |
| `voult-core` itself has `opt-level = 2` in dev | The post-quantum code is generic and is compiled there; without it tests are about 25 times slower |
| Test-only dependencies `noq` and the `hazmat` feature of `ed25519-dalek` | To see the handshake group, and to build half-valid signatures |
| `test_extension.py` and `test_walkthrough.py` load a copy of the extension that asks for the host `app.voult.test` | Chrome prefers the host of an installed Voult package, so the tests did not test this tree |
