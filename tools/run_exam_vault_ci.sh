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
grep -q "BODY_SHA256=${EXPECTED}" /tmp/tsos_ci_qemu.log || { echo "FAIL: kernel BODY_SHA256 mismatch"; cat /tmp/tsos_ci_qemu.log; exit 1; }
grep -q "ACCEPTED_LIVE" /tmp/tsos_ci_qemu.log || { echo "FAIL: upload not accepted"; cat /tmp/tsos_ci_qemu.log; exit 1; }
curl -sf http://127.0.0.1:8080/admin | grep -q "VERIFIED" || { echo "FAIL: /admin missing VERIFIED badge"; exit 1; }
curl -sf http://127.0.0.1:8080/export.csv | grep -q "CI-2026,200,PASS (1/1),${EXPECTED}" || { echo "FAIL: /export.csv mismatch"; exit 1; }
echo "PASS: Exam Vault E2E CI (SHA-256=${EXPECTED}, ACCEPTED_LIVE, /admin VERIFIED, /export.csv OK)"

curl -sf "http://127.0.0.1:8080/submit?id=BAD-HASH&ans=200&paper=deadbeef00000000&sha256=00&denies=0" > /dev/null
curl -sf "http://127.0.0.1:8080/submit?id=TAMPER-1&ans=200&paper=${EXPECTED}&sha256=00&denies=2" > /dev/null
curl -sf "http://127.0.0.1:8080/submit?id=CI-2026&ans=200&paper=${EXPECTED}&sha256=00&denies=0" > /dev/null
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
