#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
(pkill -f exam_server.py 2>/dev/null || true)
rm -f tools/exam_submissions.jsonl /tmp/tsos_ci_srv.log /tmp/tsos_ci_qemu.log
python3 -u tools/exam_server.py --paper tools/sample_paper.txt --key tools/sample_key.txt > /tmp/tsos_ci_srv.log 2>&1 &
SRV_PID=$!
trap 'kill $SRV_PID 2>/dev/null || true' EXIT
sleep 1

(sleep 3; printf 'exam id CI-2026\r\n'; sleep 1; printf 'exam lock 10.0.2.2\r\n'; sleep 1; printf 'exam fetch\r\n'; sleep 1; printf 'exam ans B\r\n'; sleep 1; printf 'exam upload\r\n'; sleep 2) | \
  timeout 20 qemu-system-x86_64 -m 512M -cdrom tsos.iso -display none -serial stdio -monitor none > /tmp/tsos_ci_qemu.log 2>&1 || true

EXPECTED="8f99675dfa5e6411"
CI_EXPECTED="$(python3 -c 'import hashlib,sys; sys.path.insert(0,"tools"); import parametric_exam, exam_server; p=parametric_exam.generate_paper("TSOS-2027-S1","CI-2026"); print(hashlib.sha256(exam_server.render_parametric_paper(p).encode()).hexdigest()[:16])')"
CI_SCORE="$(python3 -c 'import sys; sys.path.insert(0,"tools"); import parametric_exam; p=parametric_exam.generate_paper("TSOS-2027-S1","CI-2026"); print("PASS (1/1)" if p["answer_key"][0]=="B" else "0/1 (0%)")')"
grep -q "BODY_SHA256=${CI_EXPECTED}" /tmp/tsos_ci_qemu.log || { echo "FAIL: kernel BODY_SHA256 mismatch (expected ${CI_EXPECTED})"; cat /tmp/tsos_ci_qemu.log; exit 1; }
grep -q "ACCEPTED_LIVE" /tmp/tsos_ci_qemu.log || { echo "FAIL: upload not accepted"; cat /tmp/tsos_ci_qemu.log; exit 1; }
curl -sf http://127.0.0.1:8080/admin | grep -q "VERIFIED" || { echo "FAIL: /admin missing VERIFIED badge"; exit 1; }
curl -sf http://127.0.0.1:8080/export.csv | grep -q "CI-2026,2000,${CI_SCORE},${CI_EXPECTED}" || { echo "FAIL: /export.csv mismatch"; curl -sf http://127.0.0.1:8080/export.csv; exit 1; }
echo "PASS: Exam Vault E2E CI (Parametric CI-2026 SHA-256=${CI_EXPECTED}, ACCEPTED_LIVE, /admin VERIFIED, /export.csv OK)"

curl -sf "http://127.0.0.1:8080/submit?id=BAD-HASH&ans=200&paper=deadbeef00000000&sha256=00&denies=0" > /dev/null
curl -sf "http://127.0.0.1:8080/submit?id=TAMPER-1&ans=200&paper=${EXPECTED}&sha256=00&denies=2" > /dev/null
curl -sf "http://127.0.0.1:8080/submit?id=CI-2026&ans=200&paper=${CI_EXPECTED}&sha256=00&denies=0" > /dev/null
CSV="$(curl -sf http://127.0.0.1:8080/export.csv)"
echo "$CSV" | grep -q "BAD-HASH,.*HASH MISMATCH" || { echo "FAIL: missing HASH MISMATCH"; exit 1; }
echo "$CSV" | grep -q "TAMPER-1,.*TAMPER (2)" || { echo "FAIL: missing TAMPER (2)"; exit 1; }
echo "$CSV" | grep -q "CI-2026,.*DUPLICATE" || { echo "FAIL: missing DUPLICATE"; exit 1; }
echo "PASS: Negative Security CI (HASH MISMATCH, TAMPER (2), DUPLICATE all caught)"

curl -sf "http://127.0.0.1:8080/submit?id=ORIG-R&ans=200&paper=${EXPECTED}&sha256=aaaa1111bbbb2222&denies=0" > /dev/null
curl -sf "http://127.0.0.1:8080/submit?id=REPLAY-1&ans=200&paper=${EXPECTED}&sha256=aaaa1111bbbb2222&denies=0" > /dev/null
CSV2="$(curl -sf http://127.0.0.1:8080/export.csv)"
echo "$CSV2" | grep -q "REPLAY-1,.*REPLAY" || { echo "FAIL: missing REPLAY detection"; exit 1; }
echo "PASS: Anti-Replay Security CI (replayed receipt SHA-256 flagged as REPLAY)"

curl -sf "http://127.0.0.1:8080/submit?id=MULTI-3&ans=BBB&paper=${EXPECTED}&sha256=cccc3333dddd4444&denies=0" > /dev/null
curl -sf "http://127.0.0.1:8080/submit?id=MULTI-2&ans=BAB&paper=${EXPECTED}&sha256=eeee5555ffff6666&denies=0" > /dev/null
CSV3="$(curl -sf http://127.0.0.1:8080/export.csv)"
echo "$CSV3" | grep -q "MULTI-3,BBB,3/3 (100%)" || { echo "FAIL: MULTI-3 scoring mismatch"; exit 1; }
echo "$CSV3" | grep -q "MULTI-2,BAB,2/3 (67%)" || { echo "FAIL: MULTI-2 scoring mismatch"; exit 1; }
echo "PASS: Multi-Question Key Scoring CI (BBB=3/3 100%, BAB=2/3 67%)"

python3 - << 'PYEOF'
import hashlib, hmac, json
with open("tools/exam_submissions.jsonl", "r", encoding="utf-8") as f:
    rec = json.loads(f.readline())
msg = f"{rec['ts']}|{rec['id']}|{rec['ans']}|{rec['paper']}|{rec['sha256']}|{rec['denies']}"
exp = hmac.new(b"tsos-proctor-default-secret", msg.encode(), hashlib.sha256).hexdigest()[:16]
assert rec.get("sig") == exp, f"sig mismatch: {rec.get('sig')} != {exp}"
print(f"PASS: HMAC-SHA256 Signed Receipt CI (sig={exp})")
PYEOF

python3 tools/verify_receipts.py tools/exam_submissions.jsonl
cp -f tools/exam_submissions.jsonl /tmp/tsos_tampered.jsonl
sed -i 's/"ans": "200"/"ans": "100"/' /tmp/tsos_tampered.jsonl
if python3 tools/verify_receipts.py /tmp/tsos_tampered.jsonl > /dev/null 2>&1; then
  echo "FAIL: verifier missed tampered audit log"; exit 1
fi
rm -f /tmp/tsos_tampered.jsonl
echo "PASS: Offline Audit Verifier CI (clean PASS + 1-byte post-exam tamper CAUGHT)"

python3 - << 'PYEOF'
import hashlib, sys, urllib.error, urllib.request
sys.path.insert(0, "tools")
import parametric_exam

def fetch(url):
    with urllib.request.urlopen(url, timeout=5) as r:
        return r.status, r.read().decode("utf-8"), dict(r.headers)

s1, b1, h1 = fetch("http://127.0.0.1:8080/exam.txt?student=ST-001")
s2, b2, h2 = fetch("http://127.0.0.1:8080/exam.txt?student=ST-002")
assert s1 == 200 and s2 == 200
assert b1 != b2, "ST-001 and ST-002 got identical papers!"
assert "[ANS=" not in b1 and "[ANS=" not in b2, "Answer key leaked in paper!"
sha1 = hashlib.sha256(b1.encode("utf-8")).hexdigest()[:16]
sha2 = hashlib.sha256(b2.encode("utf-8")).hexdigest()[:16]
assert h1.get("X-Paper-SHA256") == sha1, "X-Paper-SHA256 mismatch for ST-001"
assert sha1 != sha2, "Parametric hashes collided!"

# Invalid student ID rejected
try:
    fetch("http://127.0.0.1:8080/exam.txt?student=../bad")
    raise AssertionError("Invalid student ID was not rejected!")
except urllib.error.HTTPError as e:
    assert e.code == 400, f"Expected 400, got {e.code}"

# Valid ST-001 submission scored against ST-001 locked key
k1 = parametric_exam.generate_paper("TSOS-2027-S1", "ST-001")["answer_key"]
fetch(f"http://127.0.0.1:8080/submit?id=ST-001&ans={k1}&paper={sha1}&sha256=1111aaaa2222bbbb&denies=0")
# Cross-student paper swap: ST-002 submits ST-001's paper hash
fetch(f"http://127.0.0.1:8080/submit?id=ST-002&ans={k1}&paper={sha1}&sha256=3333cccc4444dddd&denies=0")

_, csv_out, _ = fetch("http://127.0.0.1:8080/export.csv")
assert f"ST-001,{k1},4/4 (100%),{sha1},1111aaaa2222bbbb,0,VERIFIED" in csv_out, f"ST-001 verify failed: {csv_out}"
assert f"ST-002,{k1}," in csv_out and "HASH MISMATCH" in csv_out.split("ST-002,")[1].splitlines()[0], "Cross-student swap not caught!"
print(f"PASS: Parametric Per-Student Exam CI (ST-001={sha1} 4/4 VERIFIED, ST-002={sha2} swap CAUGHT, invalid ID 400)")
PYEOF
