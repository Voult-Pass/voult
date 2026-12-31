#!/usr/bin/env python3
"""Known-answer vectors for voult-core, -store and -sync, computed without any of
their code.

Run `python3 tests/vectors.py` (needs `cryptography` 44 or newer and the `openssl`
command 3.5 or newer, for ML-DSA and ML-KEM) and compare the output with the
constants in voult-core's src/{crypto_tests,frame_tests,fold_tests,import/tests}.rs,
voult-store's src/keys.rs and voult-sync's src/lib.rs and src/join_tests.rs. With
`--write` it also writes testdata/export-v1.voult and testdata/vectors/, which
holds what is too long for a constant. The core formats are those of
DESIGN.md sections 1 and 2. XChaCha20, X-Wing and HPKE are written
out here from their specifications, and checked against the published vectors
before anything is printed.
"""

import hashlib
import hmac
import json
import pathlib
import struct
import subprocess
import sys
import tempfile
import unicodedata

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.argon2 import Argon2id


def sha256(*parts):
    return hashlib.sha256(b"".join(parts)).digest()


def extract(salt, ikm):
    return hmac.new(salt or bytes(32), ikm, hashlib.sha256).digest()


def expand(prk, info, length):
    out, block = b"", b""
    counter = 1
    while len(out) < length:
        block = hmac.new(prk, block + info + bytes([counter]), hashlib.sha256).digest()
        out += block
        counter += 1
    return out[:length]


def hkdf32(ikm, info):
    return expand(extract(b"", ikm), info.encode(), 32)


def derive(key, label):
    return hkdf32(key, "voult/1/" + label)


def hchacha20(key, nonce):
    """draft-irtf-cfrg-xchacha section 2.2."""
    state = list(struct.unpack("<4I", b"expand 32-byte k"))
    state += struct.unpack("<8I", key)
    state += struct.unpack("<4I", nonce)

    def rotl(v, n):
        return ((v << n) | (v >> (32 - n))) & 0xFFFFFFFF

    def quarter(a, b, c, d):
        for x, y, z, n in ((a, b, d, 16), (c, d, b, 12), (a, b, d, 8), (c, d, b, 7)):
            state[x] = (state[x] + state[y]) & 0xFFFFFFFF
            state[z] = rotl(state[z] ^ state[x], n)

    for _ in range(10):
        for column in range(4):
            quarter(column, 4 + column, 8 + column, 12 + column)
        for i in range(4):
            quarter(i, 4 + (i + 1) % 4, 8 + (i + 2) % 4, 12 + (i + 3) % 4)
    return struct.pack("<8I", *(state[:4] + state[12:]))


def xchacha_seal(key, nonce, aad, plain):
    """nonce || ciphertext || tag"""
    subkey = hchacha20(key, nonce[:16])
    return nonce + ChaCha20Poly1305(subkey).encrypt(bytes(4) + nonce[16:], plain, aad)


def x25519_public(private):
    return X25519PrivateKey.from_private_bytes(private).public_key().public_bytes_raw()


def ed25519_public(seed):
    return Ed25519PrivateKey.from_private_bytes(seed).public_key().public_bytes_raw()


def openssl(command, stdin=b"", want=None, **files):
    """Runs openssl in an empty folder that holds `files`; returns its output, or
    the file `want` that it wrote."""
    with tempfile.TemporaryDirectory() as folder:
        folder = pathlib.Path(folder)
        for name, content in files.items():
            (folder / name).write_bytes(content)
        done = subprocess.run(["openssl", *command.split()], input=stdin, cwd=folder, capture_output=True)
        assert done.returncode == 0, done.stderr.decode()
        return done.stdout if want is None else ((folder / want).read_bytes(), done.stdout)


def pq_private(kind, seed):
    return openssl(f"genpkey -algorithm {kind} -pkeyopt hexseed:{seed.hex()}")


def pq_public(kind, seed):
    """The bare public key: what follows the fixed DER header."""
    size = {"ML-DSA-65": 1952, "ML-KEM-768": 1184}[kind]
    return openssl("pkey -pubout -outform DER", stdin=pq_private(kind, seed))[-size:]


def sign_public(ed, pq):
    return ed25519_public(ed) + pq_public("ML-DSA-65", pq)


def sign(ed, pq, context, message):
    """Ed25519, then ML-DSA-65 over the same and the first signature. The crate
    adds randomness to the second; here it is the deterministic variant."""
    signed = context + message
    first = Ed25519PrivateKey.from_private_bytes(ed).sign(signed)
    second = openssl(
        "pkeyutl -sign -rawin -in message -inkey key -pkeyopt deterministic:1 "
        f"-pkeyopt hexcontext-string:{b'voult/1/hybrid'.hex()}",
        message=signed + first,
        key=pq_private("ML-DSA-65", pq),
    )
    assert len(second) == 3309
    return first + second


def xwing_seeds(private):
    """draft-connolly-cfrg-xwing-kem: the ML-KEM seed and the X25519 key."""
    expanded = hashlib.shake_256(private).digest(96)
    return expanded[:64], expanded[64:]


def xwing_public(private):
    pq, x = xwing_seeds(private)
    return pq_public("ML-KEM-768", pq) + x25519_public(x)


def xwing_encapsulate(private, randomness):
    """The shared secret and what is sent, for the public key of `private`."""
    public = xwing_public(private)
    pq_key = openssl("pkey -pubout", stdin=pq_private("ML-KEM-768", xwing_seeds(private)[0]))
    ephemeral = randomness[32:]
    ct_pq, ss_pq = openssl(
        "pkeyutl -encap -pubin -inkey key -secret /dev/stdout -out sent "
        f"-pkeyopt hexikme:{randomness[:32].hex()}",
        want="sent",
        key=pq_key,
    )
    ct_x, pk_x = x25519_public(ephemeral), public[1184:]
    ss_x = X25519PrivateKey.from_private_bytes(ephemeral).exchange(X25519PublicKey.from_public_bytes(pk_x))
    label = b"\\.//^\\"
    return hashlib.sha3_256(ss_pq + ss_x + ct_x + pk_x + label).digest(), ct_pq + ct_x


def hpke_key(kem_id, shared, info):
    """RFC 9180 base mode with HKDF-SHA256 and ChaCha20-Poly1305: key and nonce."""
    suite = b"HPKE" + struct.pack(">HHH", kem_id, 0x01, 0x03)
    context = b"\x00"
    context += labeled_extract(suite, b"", b"psk_id_hash", b"")
    context += labeled_extract(suite, b"", b"info_hash", info)
    secret = labeled_extract(suite, shared, b"secret", b"")
    key = labeled_expand(suite, secret, b"key", context, 32)
    return key, labeled_expand(suite, secret, b"base_nonce", context, 12)


def labeled_extract(suite, salt, label, ikm):
    return extract(salt, b"HPKE-v1" + suite + label + ikm)


def labeled_expand(suite, prk, label, context, length):
    return expand(prk, struct.pack(">H", length) + b"HPKE-v1" + suite + label + context, length)


def hpke_seal(private, info, aad, plain):
    """To the X-Wing public key of `private`, with fixed randomness."""
    shared, enc = xwing_encapsulate(private, bytes([9]) * 64)
    key, nonce = hpke_key(0x647A, shared, info)
    return enc + ChaCha20Poly1305(key).encrypt(nonce, plain, aad)


def check_published_vectors():
    # draft-irtf-cfrg-xchacha-03, appendix A.3.1
    sealed = xchacha_seal(
        bytes(range(0x80, 0xA0)),
        bytes(range(0x40, 0x58)),
        bytes.fromhex("50515253c0c1c2c3c4c5c6c7"),
        b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip "
        b"for the future, sunscreen would be it.",
    )
    assert sealed[24:40].hex() == "bd6d179d3e83d43b9576579493c0e939"
    assert sealed[-16:].hex() == "c0875924c1c7987947deafd8780acf49"

    # RFC 9180, appendix A.2.1, for all of HPKE but the KEM.
    ephemeral = bytes.fromhex("f4ec9b33b792c372c1d2c2063507b684ef925b8c75a42dbcbf57d63ccd381600")
    recipient = bytes.fromhex("4310ee97d88cc1f088a5576c77ab0cf5c3ac797f3d95139c6c84b5429c59662a")
    kem = b"KEM" + struct.pack(">H", 0x20)
    enc = x25519_public(ephemeral)
    dh = X25519PrivateKey.from_private_bytes(ephemeral).exchange(X25519PublicKey.from_public_bytes(recipient))
    eae = labeled_extract(kem, b"", b"eae_prk", dh)
    shared = labeled_expand(kem, eae, b"shared_secret", enc + recipient, 32)
    key, nonce = hpke_key(0x20, shared, b"Ode on a Grecian Urn")
    out = ChaCha20Poly1305(key).encrypt(nonce, b"Beauty is truth, truth beauty", b"Count-0")
    assert out.hex() == (
        "1c5250d8034ec2b784ba2cfd69dbdb8af406cfe3ff938e131f0def8c8b60b4db"
        "21993c62ce81883d2dd1b51a28"
    )

    # draft-connolly-cfrg-xwing-kem, appendix C, the first vector.
    seed = bytes.fromhex("7f9c2ba4e88f827d616045507605853ed73b8093f6efbc88eb1a6eacfa66ef26")
    randomness = bytes.fromhex(
        "3cb1eea988004b93103cfb0aeefd2a686e01fa4a58e8a3639ca8a1e3f9ae57e2"
        "35b8cc873c23dc62b8d260169afa2f75ab916a58d974918835d25e6a435085b2"
    )
    shared, sent = xwing_encapsulate(seed, randomness)
    assert shared.hex() == "d2df0522128f09dd8e2c92b1e905c793d8f57a54c3da25861f10bf4ca613e384"
    assert sha256(xwing_public(seed)).hex() == "2e816deebcd76c5c80d0cd2d174478871658e8e2ff42bc9d4a6e486372e856bb"
    assert sha256(sent).hex() == "17cd532d657e44c897ca6583e548a5424fc70bf54f99515a4d2bcf99e3469f33"


# -- fixed inputs, repeated in the Rust tests ---------------------------------

SIGN, KEM, NET = bytes([1]) * 32, bytes([2]) * 32, bytes([3]) * 32
SIGN_PQ = bytes([13]) * 32
EPOCH_KEY = bytes([4]) * 32
NONCE = bytes([5]) * 24
RECOVERY_SECRET = bytes(range(20))
PASSWORD = "Pässwörd \ufb01 \u2460 \uff21"
SALT = bytes(range(16))


def write(name, value):
    """Too long for a constant: a file, and its hash to compare by eye."""
    show(f"{name} sha256", sha256(value))
    if "--write" in sys.argv[1:]:
        folder = pathlib.Path(__file__).parent.parent / "testdata" / "vectors"
        folder.mkdir(exist_ok=True)
        (folder / f"{name}.bin").write_bytes(value)


def show(name, value):
    print(f"{name} = {value.hex() if isinstance(value, bytes) else value}")


def varint(n):
    out = b""
    while n >= 0x80:
        out += bytes([n & 0x7F | 0x80])
        n >>= 7
    return out + bytes([n])


def frame(vault_id, kind, author, parents, depth, epoch, created_ms, body_of):
    header = bytes([1]) + vault_id + varint(kind) + author
    header += varint(len(parents)) + b"".join(parents) + varint(depth)
    header += b"\x00" if epoch is None else b"\x01" + epoch
    header += varint(created_ms)
    body = body_of(header)
    signed = header + varint(len(body)) + body
    return signed + sign(SIGN, SIGN_PQ, b"voult/1/frame", signed)


def join_vectors(pubs):
    session, r_n = bytes([0x11]) * 16, bytes([9]) * 32
    name = "Läptop".encode()
    commitment = sha256(b"voult/1/join-commit", session, *pubs, struct.pack("<I", len(name)), name, r_n)
    show("join commitment", commitment)
    # postcard: variant 0, the version byte, then both arrays as they are.
    hello = bytes([0, 1]) + session + commitment
    show("join hello", hello)

    def number(reveal):
        digest = sha256(b"voult/1/join-number", hello, b"reply", reveal)
        return f"{int.from_bytes(digest[:8], 'big') % 1_000_000:06d}"

    show("join number(hello, 'reply', 'reveal')", number(b"reveal"))
    n = next(n for n in range(10_000) if number(f"reveal {n}".encode())[0] == "0")
    show(f"join number(hello, 'reply', 'reveal {n}')", number(f"reveal {n}".encode()))


def export_file():
    """A .voult export of one item in one folder, for the fixed recovery secret."""
    recovery_kem = hkdf32(RECOVERY_SECRET, "voult/1/recovery-kem")
    folder = (bytes([7]) * 16).hex()
    item = {
        "kind": "login",
        "title": "Example",
        "username": "ada",
        "password": "correct horse",
        "urls": ["https://example.com"],
        "sso": [{"provider": "github", "account": "ada"}],
        "notes": "a note, [with] {marks}",
        "folder": folder,
        "favicon": "",
        "created_ms": 1_700_000_000_000,
        "modified_ms": 1_700_000_000_001,
    }
    plain = json.dumps({"items": [item], "folders": [[folder, "Work"]]}).encode()
    header = b"VOULTEXP\x01" + bytes([6]) * 32
    key = bytes([12]) * 32
    sealed = hpke_seal(recovery_kem, b"voult/1/export-key", header, key)
    out = header + struct.pack("<H", len(sealed)) + sealed
    return out + xchacha_seal(key, NONCE, out, plain)


def store_vectors(device, device_id):
    """The rows of voult-store's `local` table for a fixed local root."""
    root, vault_id = bytes([13]) * 32, bytes([6]) * 32
    params = (64 * 1024, 3, 1)
    raw = Argon2id(salt=SALT, length=32, iterations=params[1], lanes=params[2], memory_cost=params[0]).derive(
        unicodedata.normalize("NFKD", PASSWORD).encode()
    )
    aad = b"voult/1/password-slot" + SALT + struct.pack("<III", *params)
    sealed = xchacha_seal(derive(raw, "password-slot"), NONCE, aad, root)
    # postcard: the salt, three varints, then the length-prefixed sealed root.
    show("password slot", SALT + b"".join(map(varint, params)) + varint(len(sealed)) + sealed)

    recovery_kem = hkdf32(RECOVERY_SECRET, "voult/1/recovery-kem")
    write("recovery-slot", hpke_seal(recovery_kem, b"voult/1/recovery-slot", device_id, root))
    write("device-pubs", b"".join(device))
    show("device keys", xchacha_seal(derive(root, "device-keys"), NONCE, vault_id, SIGN + SIGN_PQ + KEM + NET))
    show("secret/token", xchacha_seal(derive(root, "local-secret"), NONCE, b"token", b"s3cret"))


def main():
    check_published_vectors()

    show("derive(EPOCH_KEY, label)", derive(EPOCH_KEY, "label"))

    nfkd = unicodedata.normalize("NFKD", PASSWORD).encode()
    for name, memory, passes, lanes in (("MIN", 64 * 1024, 3, 1), ("DEFAULT", 256 * 1024, 3, 4)):
        raw = Argon2id(salt=SALT, length=32, iterations=passes, lanes=lanes, memory_cost=memory).derive(nfkd)
        show(f"password key ({name})", derive(raw, "password-slot"))

    device = (sign_public(SIGN, SIGN_PQ), xwing_public(KEM), ed25519_public(NET))
    device_id = sha256(b"voult/1/device", *device)
    show("device sign pub sha256", sha256(device[0]))
    show("device kem pub sha256", sha256(device[1]))
    show("device net pub", device[2])
    show("device id", device_id)

    recovery_sign = hkdf32(RECOVERY_SECRET, "voult/1/recovery-sign")
    recovery_kem = hkdf32(RECOVERY_SECRET, "voult/1/recovery-kem")
    recovery_sign_pq = hkdf32(RECOVERY_SECRET, "voult/1/recovery-sign-pq")
    recovery = (sign_public(recovery_sign, recovery_sign_pq), xwing_public(recovery_kem))
    show("recovery sign pub sha256", sha256(recovery[0]))
    show("recovery kem pub sha256", sha256(recovery[1]))
    show("recovery id", sha256(b"voult/1/recovery-id", *recovery))

    epoch_id = sha256(b"voult/1/epoch", EPOCH_KEY)
    show("epoch id", epoch_id)
    show("data key", derive(EPOCH_KEY, "data"))
    show("device tag", sha256(b"voult/1/device-tag", device_id)[:8])

    # vault, old, new, author, then SHA-256 of the two parent hashes.
    cosign = b"".join(bytes([n]) * 32 for n in (6, 7, 8, 9))
    cosign += sha256(bytes([10]) * 32, bytes([11]) * 32)
    show("cosign message", cosign)
    write("cosign-signature", sign(recovery_sign, recovery_sign_pq, b"voult/1/cosign", cosign))
    show("seal(EPOCH_KEY, NONCE, 'aad', 'plain')", xchacha_seal(EPOCH_KEY, NONCE, b"aad", b"plain"))
    write("sealed-epoch-key", hpke_seal(KEM, b"voult/1/epoch-seal", epoch_id + device_id, EPOCH_KEY))

    def data_body(header):
        plain = b"hello"
        padded = (struct.pack("<I", len(plain)) + plain).ljust(256, b"\x00")
        return xchacha_seal(derive(EPOCH_KEY, "data"), NONCE, header, padded)

    data = frame(
        bytes([6]) * 32, 1, device_id, [bytes([7]) * 32], 1, epoch_id, 1_700_000_000_000, data_body
    )
    write("data-frame", data)

    member = frame(bytes(32), 0, device_id, [], 0, None, 0, lambda _: b"abc")
    write("genesis-frame", member)

    join_vectors(device)
    show("sync vault tag", sha256(b"voult/1/tag", bytes([6]) * 32)[:8])
    show("sync device tag", sha256(b"voult/1/tag", bytes([6]) * 32, device_id)[:8])
    for n in (0, 258):
        show(f"copy id({n})", sha256(b"voult/1/copy", bytes([9]) * 16, struct.pack("<Q", n))[:16])
    export = export_file()
    show("export sha256", sha256(export))
    if "--write" in sys.argv[1:]:
        (pathlib.Path(__file__).parent.parent / "testdata" / "export-v1.voult").write_bytes(export)
    store_vectors(device, device_id)


if __name__ == "__main__":
    main()
