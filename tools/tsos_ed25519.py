#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Pure-Python RFC 8032 Ed25519 Helper (v34.14.0)
Developed by Tattvashila Labs
Zero external dependencies (Python stdlib only); zero GPL code.

Supports:
  - RFC 8032 Ed25519 key derivation, signing, and verification
  - RFC 8410 PEM (PKCS#8 PRIVATE KEY / SPKI PUBLIC KEY), 64-hex, and raw 32-byte files
  - SHA-256 public-key fingerprinting (16-hex short ID matching TSOS convention)

Security: Never prints, logs, or embeds private key material in error messages.
"""
from __future__ import annotations

import base64
import hashlib
import re
import secrets

_P = (1 << 255) - 19
_L = (1 << 252) + 27742317777372353535851937790883648493


def _modp_inv(x: int) -> int:
    return pow(x, _P - 2, _P)


_D = (-121665 * _modp_inv(121666)) % _P
_I = pow(2, (_P - 1) // 4, _P)


def _recover_x(y: int, sign: int):
    if y >= _P:
        return None
    x2 = ((y * y - 1) * _modp_inv(_D * y * y + 1)) % _P
    if x2 == 0:
        return 0 if sign == 0 else None
    x = pow(x2, (_P + 3) // 8, _P)
    if (x * x - x2) % _P != 0:
        x = (x * _I) % _P
    if (x * x - x2) % _P != 0:
        return None
    if (x & 1) != sign:
        x = _P - x
    return x


_BY = (4 * _modp_inv(5)) % _P
_BX = _recover_x(_BY, 0)
if _BX is None:
    raise RuntimeError("Ed25519 base point initialization failed")

_G = (_BX % _P, _BY % _P, 1, (_BX * _BY) % _P)
_NEUTRAL = (0, 1, 1, 0)

_SPKI_PREFIX = bytes.fromhex("302a300506032b6570032100")
_PKCS8_V1_PREFIX = bytes.fromhex("302e020100300506032b657004220420")
_PKCS8_ALG_AND_OCTET = bytes.fromhex("300506032b657004220420")


def _point_add(p1: tuple[int, int, int, int], p2: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    x1, y1, z1, t1 = p1
    x2, y2, z2, t2 = p2
    a = ((y1 - x1) * (y2 - x2)) % _P
    b = ((y1 + x1) * (y2 + x2)) % _P
    c = (2 * t1 * t2 * _D) % _P
    d = (2 * z1 * z2) % _P
    e = (b - a) % _P
    f = (d - c) % _P
    g = (d + c) % _P
    h = (b + a) % _P
    return ((e * f) % _P, (g * h) % _P, (f * g) % _P, (e * h) % _P)


def _point_mul(s: int, pt: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    q = _NEUTRAL
    r = pt
    while s > 0:
        if s & 1:
            q = _point_add(q, r)
        r = _point_add(r, r)
        s >>= 1
    return q


def _point_equal(p1: tuple[int, int, int, int], p2: tuple[int, int, int, int]) -> bool:
    if (p1[0] * p2[2] - p2[0] * p1[2]) % _P != 0:
        return False
    if (p1[1] * p2[2] - p2[1] * p1[2]) % _P != 0:
        return False
    return True


def _point_compress(pt: tuple[int, int, int, int]) -> bytes:
    zinv = _modp_inv(pt[2])
    x = (pt[0] * zinv) % _P
    y = (pt[1] * zinv) % _P
    return int.to_bytes(y | ((x & 1) << 255), 32, "little")


def _point_decompress(data: bytes):
    if len(data) != 32:
        return None
    y = int.from_bytes(data, "little")
    sign = y >> 255
    y &= (1 << 255) - 1
    x = _recover_x(y, sign)
    if x is None:
        return None
    return (x, y, 1, (x * y) % _P)


def _secret_expand(seed: bytes) -> tuple[int, bytes]:
    if len(seed) != 32:
        raise ValueError("Ed25519 private seed must be exactly 32 bytes")
    h = hashlib.sha512(seed).digest()
    a = int.from_bytes(h[:32], "little")
    a &= (1 << 254) - 8
    a |= 1 << 254
    return a, h[32:]


def generate_keypair() -> tuple[bytes, bytes]:
    """Return (seed_32b, pubkey_32b)."""
    seed = secrets.token_bytes(32)
    return seed, public_key_from_seed(seed)


def public_key_from_seed(seed: bytes) -> bytes:
    a, _prefix = _secret_expand(seed)
    return _point_compress(_point_mul(a, _G))


def pubkey_fingerprint(pubkey: bytes) -> str:
    if len(pubkey) != 32:
        raise ValueError("Ed25519 public key must be exactly 32 bytes")
    return hashlib.sha256(pubkey).hexdigest()[:16]


def sign(seed: bytes, msg: bytes) -> bytes:
    """Return 64-byte RFC 8032 Ed25519 signature."""
    a, prefix = _secret_expand(seed)
    pub = _point_compress(_point_mul(a, _G))
    r = int.from_bytes(hashlib.sha512(prefix + msg).digest(), "little") % _L
    r_bytes = _point_compress(_point_mul(r, _G))
    h = int.from_bytes(hashlib.sha512(r_bytes + pub + msg).digest(), "little") % _L
    s = (r + h * a) % _L
    return r_bytes + int.to_bytes(s, 32, "little")


def verify(pubkey: bytes, msg: bytes, signature: bytes) -> bool:
    """Verify 64-byte RFC 8032 Ed25519 signature using 32-byte public key."""
    if len(pubkey) != 32 or len(signature) != 64:
        return False
    pt_a = _point_decompress(pubkey)
    if pt_a is None:
        return False
    r_bytes = signature[:32]
    pt_r = _point_decompress(r_bytes)
    if pt_r is None:
        return False
    s = int.from_bytes(signature[32:], "little")
    if s >= _L:
        return False
    h = int.from_bytes(hashlib.sha512(r_bytes + pubkey + msg).digest(), "little") % _L
    lhs = _point_mul(s, _G)
    rhs = _point_add(pt_r, _point_mul(h, pt_a))
    return _point_equal(lhs, rhs)


def _pem_encode(label: str, der: bytes) -> str:
    b64 = base64.b64encode(der).decode("ascii")
    lines = [b64[i : i + 64] for i in range(0, len(b64), 64)]
    return f"-----BEGIN {label}-----\n" + "\n".join(lines) + f"\n-----END {label}-----\n"


def _pem_decode(text: str, label: str) -> bytes:
    pattern = rf"-----BEGIN {re.escape(label)}-----\s*(.*?)\s*-----END {re.escape(label)}-----"
    m = re.search(pattern, text, re.DOTALL)
    if not m:
        raise ValueError(f"Missing PEM {label} block")
    body = "".join(m.group(1).split())
    try:
        return base64.b64decode(body, validate=True)
    except Exception as exc:
        raise ValueError(f"Invalid base64 encoding in PEM {label} block") from exc


def seed_to_pem(seed: bytes) -> str:
    if len(seed) != 32:
        raise ValueError("Ed25519 private seed must be exactly 32 bytes")
    return _pem_encode("PRIVATE KEY", _PKCS8_V1_PREFIX + seed)


def pubkey_to_pem(pubkey: bytes) -> str:
    if len(pubkey) != 32:
        raise ValueError("Ed25519 public key must be exactly 32 bytes")
    return _pem_encode("PUBLIC KEY", _SPKI_PREFIX + pubkey)


def load_private_key_file(path: str) -> bytes:
    """Load a 32-byte Ed25519 private seed from PKCS#8 PEM, 64-hex, or raw 32-byte file."""
    with open(path, "rb") as f:
        raw = f.read()

    if raw.lstrip().startswith(b"-----BEGIN"):
        text = raw.decode("ascii", errors="strict")
        if "ENCRYPTED PRIVATE KEY" in text:
            raise ValueError("Encrypted Ed25519 private keys are not supported")
        der = _pem_decode(text, "PRIVATE KEY")
        if len(der) >= 48 and der[0] == 0x30 and der[2:5] in (b"\x02\x01\x00", b"\x02\x01\x01") and der[5:16] == _PKCS8_ALG_AND_OCTET:
            return der[16:48]
        raise ValueError("Unsupported or malformed Ed25519 PKCS#8 private key PEM")

    if len(raw) == 32:
        return raw

    try:
        stripped = raw.decode("ascii").strip()
    except UnicodeDecodeError as exc:
        raise ValueError("Unrecognized Ed25519 private key format") from exc

    if len(stripped) == 64 and re.fullmatch(r"[0-9a-fA-F]{64}", stripped):
        return bytes.fromhex(stripped)

    raise ValueError("Unrecognized Ed25519 private key format (expected PKCS#8 PEM, 64-hex, or raw 32-byte file)")


def load_public_key_file(path: str) -> bytes:
    """Load a 32-byte Ed25519 public key from SPKI PEM, 64-hex, or raw 32-byte file."""
    with open(path, "rb") as f:
        raw = f.read()

    if raw.lstrip().startswith(b"-----BEGIN"):
        text = raw.decode("ascii", errors="strict")
        der = _pem_decode(text, "PUBLIC KEY")
        if len(der) == 44 and der.startswith(_SPKI_PREFIX):
            return der[12:44]
        raise ValueError("Unsupported or malformed Ed25519 SPKI public key PEM")

    if len(raw) == 32:
        return raw

    try:
        stripped = raw.decode("ascii").strip()
    except UnicodeDecodeError as exc:
        raise ValueError("Unrecognized Ed25519 public key format") from exc

    if len(stripped) == 64 and re.fullmatch(r"[0-9a-fA-F]{64}", stripped):
        return bytes.fromhex(stripped)

    raise ValueError("Unrecognized Ed25519 public key format (expected SPKI PEM, 64-hex, or raw 32-byte file)")
