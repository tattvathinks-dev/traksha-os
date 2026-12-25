#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Time-Locked Paper Sealing & Deterministic Variant Engine
Developed by Tattvashila Labs (clean-room, pure stdlib, zero GPL)

1. Experts finalize external JSON bank (zero hardcoded questions in OS binary).
2. `seal` strips answer keys into a separate server-only file and encrypts the
   master pool into a single tamper-evident `.tsospkg` (Encrypt-then-MAC:
   HMAC-SHA256-CTR + HMAC-SHA256 over AAD header + ciphertext).
3. `open` enforces a trusted UTC time-lock before decrypting.
4. `generate` derives HMAC-SHA256(master_key, exam_id:student_id) so 1 sealed
   package produces millions of unique, reproducible digital CBT papers.
"""
import argparse
import base64
import datetime
import hashlib
import hmac
import json
import os
import random
import sys
import tempfile
import time

FORMAT_TAG = "TSOSPKG-1"
LABELS = ("A", "B", "C", "D")


def _parse_utc(ts: str) -> datetime.datetime:
    dt = datetime.datetime.fromisoformat(ts.replace("Z", "+00:00"))
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=datetime.timezone.utc)
    return dt.astimezone(datetime.timezone.utc)


def _derive_subkeys(master_key: bytes) -> tuple[bytes, bytes]:
    enc_key = hmac.new(master_key, b"tsos-paper-enc-v1", hashlib.sha256).digest()
    mac_key = hmac.new(master_key, b"tsos-paper-mac-v1", hashlib.sha256).digest()
    return enc_key, mac_key


def _ctr_xor(enc_key: bytes, nonce: bytes, data: bytes) -> bytes:
    out = bytearray(len(data))
    blocks = (len(data) + 31) // 32
    for blk in range(blocks):
        ks = hmac.new(enc_key, nonce + blk.to_bytes(8, "big"), hashlib.sha256).digest()
        start = blk * 32
        end = min(start + 32, len(data))
        for i in range(start, end):
            out[i] = data[i] ^ ks[i - start]
    return bytes(out)


def _canonical_json(obj: dict) -> bytes:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")


def seal_bank(bank_path: str, out_pkg: str, master_key: bytes, key_out: str | None = None) -> dict:
    with open(bank_path, "r", encoding="utf-8") as f:
        bank = json.load(f)

    answer_key = {}
    safe_questions = []
    for q in bank["questions"]:
        qid = q["id"]
        if q.get("correct") not in LABELS:
            raise ValueError(f"Invalid correct option in {qid}")
        answer_key[qid] = q["correct"]
        sq = {k: v for k, v in q.items() if k != "correct"}
        safe_questions.append(sq)

    safe_pool = {
        "exam_id": bank["exam_id"],
        "exam_name": bank["exam_name"],
        "unlock_utc": bank["unlock_utc"],
        "duration_secs": bank["duration_secs"],
        "marking": bank["marking"],
        "questions": safe_questions,
    }
    plaintext = _canonical_json(safe_pool)
    assert all("correct" not in q for q in safe_questions), "Answer key leak detected in sealed questions!"

    nonce = os.urandom(16)
    enc_key, mac_key = _derive_subkeys(master_key)
    ciphertext = _ctr_xor(enc_key, nonce, plaintext)

    header = {
        "format": FORMAT_TAG,
        "exam_id": bank["exam_id"],
        "exam_name": bank["exam_name"],
        "unlock_utc": bank["unlock_utc"],
        "duration_secs": bank["duration_secs"],
        "marking": bank["marking"],
        "question_count": len(safe_questions),
        "nonce_b64": base64.b64encode(nonce).decode("ascii"),
    }
    header_bytes = _canonical_json(header)
    tag = hmac.new(mac_key, header_bytes + b"\x00" + ciphertext, hashlib.sha256).hexdigest()

    pkg = {
        "header": header,
        "ciphertext_b64": base64.b64encode(ciphertext).decode("ascii"),
        "tag_hmac_sha256": tag,
    }
    with open(out_pkg, "w", encoding="utf-8") as f:
        json.dump(pkg, f, indent=2, sort_keys=True)

    ans_path = key_out or (out_pkg + ".answer_key.json")
    with open(ans_path, "w", encoding="utf-8") as f:
        json.dump({"exam_id": bank["exam_id"], "answers": answer_key}, f, indent=2, sort_keys=True)

    return {"pkg": out_pkg, "answer_key": ans_path, "questions": len(safe_questions), "tag": tag[:16]}


def open_pkg(pkg_path: str, master_key: bytes, now_utc: str) -> dict:
    with open(pkg_path, "r", encoding="utf-8") as f:
        pkg = json.load(f)

    header = pkg["header"]
    if header.get("format") != FORMAT_TAG:
        raise ValueError("Unsupported package format")

    unlock_dt = _parse_utc(header["unlock_utc"])
    now_dt = _parse_utc(now_utc)
    if now_dt < unlock_dt:
        raise PermissionError(f"TIME-LOCK ACTIVE: unlocks at {unlock_dt.isoformat()}, current {now_dt.isoformat()}")

    header_bytes = _canonical_json(header)
    ciphertext = base64.b64decode(pkg["ciphertext_b64"])
    nonce = base64.b64decode(header["nonce_b64"])
    enc_key, mac_key = _derive_subkeys(master_key)
    expected_tag = hmac.new(mac_key, header_bytes + b"\x00" + ciphertext, hashlib.sha256).hexdigest()
    if not hmac.compare_digest(expected_tag, pkg["tag_hmac_sha256"]):
        raise ValueError("INTEGRITY FAILURE: HMAC-SHA256 tag mismatch (tampered or wrong key)")

    plaintext = _ctr_xor(enc_key, nonce, ciphertext)
    return json.loads(plaintext.decode("utf-8"))


def generate_student_paper(pool: dict, master_key: bytes, student_id: str) -> dict:
    exam_id = pool["exam_id"]
    seed_digest = hmac.new(master_key, f"{exam_id}:{student_id}".encode("utf-8"), hashlib.sha256).digest()
    rng = random.Random(int.from_bytes(seed_digest[:8], "big"))

    # Group by section while preserving section order
    section_order = []
    sections: dict[str, list[dict]] = {}
    for q in pool["questions"]:
        sec = q.get("section", "General")
        if sec not in sections:
            section_order.append(sec)
            sections[sec] = []
        sections[sec].append(q)

    rendered = []
    qno = 1
    for sec in section_order:
        items = list(sections[sec])
        rng.shuffle(items)
        for q in items:
            opts_dict = q["options"]
            if q.get("shuffle_options", True):
                pairs = [(k, opts_dict[k]) for k in LABELS]
                rng.shuffle(pairs)
            else:
                pairs = [(k, opts_dict[k]) for k in LABELS]
            rendered.append({
                "qno": qno,
                "canonical_id": q["id"],
                "section": sec,
                "archetype": q.get("archetype", "MCQ"),
                "prompt": q["prompt"],
                "options": {LABELS[i]: pairs[i][1] for i in range(4)},
                "option_map": {LABELS[i]: pairs[i][0] for i in range(4)},
            })
            qno += 1

    paper_sha256 = hashlib.sha256(_canonical_json({
        "exam_id": exam_id,
        "student_id": student_id,
        "seed_sha16": seed_digest.hex()[:16],
        "questions": rendered,
    })).hexdigest()
    return {
        "exam_id": exam_id,
        "exam_name": pool["exam_name"],
        "student_id": student_id,
        "seed_sha16": seed_digest.hex()[:16],
        "paper_sha256": paper_sha256,
        "marking": pool["marking"],
        "questions": rendered,
    }


def run_selftest(bank_path: str) -> None:
    master_key = os.urandom(32)
    with tempfile.TemporaryDirectory() as td:
        pkg_path = os.path.join(td, "exam.tsospkg")
        info = seal_bank(bank_path, pkg_path, master_key)
        raw_pkg = open(pkg_path, "r", encoding="utf-8").read()
        assert '"correct":"' not in raw_pkg and "answer_key" not in raw_pkg, "Answer key leaked in sealed package!"

        # 1. Time-lock refusal
        try:
            open_pkg(pkg_path, master_key, "2027-05-02T08:29:59Z")
            raise AssertionError("Time-lock failed to block early open!")
        except PermissionError:
            pass

        # 2. Tamper detection
        tampered_path = os.path.join(td, "tampered.tsospkg")
        tp = json.loads(raw_pkg)
        ct = bytearray(base64.b64decode(tp["ciphertext_b64"]))
        ct[0] ^= 0x01
        tp["ciphertext_b64"] = base64.b64encode(bytes(ct)).decode("ascii")
        open(tampered_path, "w", encoding="utf-8").write(json.dumps(tp))
        try:
            open_pkg(tampered_path, master_key, "2027-05-02T08:30:00Z")
            raise AssertionError("Tampered package was accepted!")
        except ValueError:
            pass

        # 3. Exact unlock + determinism + uniqueness
        pool = open_pkg(pkg_path, master_key, "2027-05-02T08:30:00Z")
        p1a = generate_student_paper(pool, master_key, "CAND-0001")
        p1b = generate_student_paper(pool, master_key, "CAND-0001")
        p2 = generate_student_paper(pool, master_key, "CAND-0002")
        assert p1a["paper_sha256"] == p1b["paper_sha256"], "Not deterministic!"
        assert p1a["paper_sha256"] != p2["paper_sha256"], "Different students got identical paper!"

        # 4. Option-lock check for Statement/Assertion items
        locked_ids = {q["id"] for q in pool["questions"] if not q.get("shuffle_options", True)}
        for q in p1a["questions"]:
            if q["canonical_id"] in locked_ids:
                assert q["option_map"] == {"A": "A", "B": "B", "C": "C", "D": "D"}, f"Locked options shuffled: {q['canonical_id']}"

        # 5. Speed audit (1,000 students on 1 core)
        t0 = time.perf_counter()
        seen = set()
        for i in range(1000):
            seen.add(generate_student_paper(pool, master_key, f"NEET-{i:07d}")["paper_sha256"])
        dt = time.perf_counter() - t0
        rate = 1000.0 / max(dt, 1e-6)
        print(f"SELFTEST PASS | sealed={info['questions']}Q | tag={info['tag']}")
        print(f"Time-lock=OK | Tamper-MAC=OK | No-Answer-Key=OK | Locked-Options=OK")
        print(f"Uniqueness={len(seen)}/1000 | Speed={rate:,.0f} papers/sec (1 core)")


def main():
    ap = argparse.ArgumentParser(description="TSOS Time-Locked Paper Sealing CLI")
    sub = ap.add_subparsers(dest="cmd", required=True)

    p_st = sub.add_parser("selftest")
    p_st.add_argument("--bank", default="tools/sample_exam_bank.json")

    p_seal = sub.add_parser("seal")
    p_seal.add_argument("--in", dest="inp", required=True)
    p_seal.add_argument("--out", required=True)
    p_seal.add_argument("--key-hex", required=True)

    p_gen = sub.add_parser("generate")
    p_gen.add_argument("--pkg", required=True)
    p_gen.add_argument("--key-hex", required=True)
    p_gen.add_argument("--student", required=True)
    p_gen.add_argument("--now-utc", required=True)

    args = ap.parse_args()
    if args.cmd == "selftest":
        run_selftest(args.bank)
    elif args.cmd == "seal":
        print(json.dumps(seal_bank(args.inp, args.out, bytes.fromhex(args.key_hex)), indent=2))
    elif args.cmd == "generate":
        key = bytes.fromhex(args.key_hex)
        pool = open_pkg(args.pkg, key, args.now_utc)
        print(json.dumps(generate_student_paper(pool, key, args.student), indent=2))


if __name__ == "__main__":
    main()
