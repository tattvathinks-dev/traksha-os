#!/usr/bin/env bash
set -euo pipefail
# Traksha OS (TSOS) — UEFI Secure Boot Signing & Verification Pipeline
# Developed by Tattvashila Labs (dev/local db key; keys live outside repo)

KEY_DIR="${TSOS_SB_KEY_DIR:-$HOME/tsos-keys}"
EFI_IN="${1:-iso_root/EFI/BOOT/BOOTX64.EFI}"
WORK_DIR="/tmp/tsos_sb"
mkdir -p "$KEY_DIR" "$WORK_DIR"
chmod 700 "$KEY_DIR"

KEY="$KEY_DIR/tsos-db.key"
CRT="$KEY_DIR/tsos-db.crt"
DER="$KEY_DIR/tsos-db.cer"

if [[ ! -f "$KEY" || ! -f "$CRT" ]]; then
  openssl req -newkey rsa:2048 -nodes -keyout "$KEY" -new -x509 -sha256 -days 3650 \
    -subj "/CN=Traksha OS (TSOS) UEFI db - Tattvashila Labs/" -out "$CRT" >/dev/null 2>&1
  chmod 600 "$KEY"
  openssl x509 -in "$CRT" -outform DER -out "$DER"
  echo "[SB] Generated dev db keypair in $KEY_DIR (outside git)"
else
  echo "[SB] Reusing existing dev db keypair in $KEY_DIR"
fi

[[ -f "$EFI_IN" ]] || { echo "FAIL: EFI binary not found: $EFI_IN"; exit 1; }

SIGNED="$WORK_DIR/BOOTX64.signed.EFI"
TAMPER="$WORK_DIR/BOOTX64.tampered.EFI"
rm -f "$SIGNED" "$TAMPER"

sbsign --key "$KEY" --cert "$CRT" --output "$SIGNED" "$EFI_IN" >/dev/null
sbverify --cert "$CRT" "$SIGNED" >/dev/null
echo "PASS: UEFI Secure Boot sign & verify OK ($SIGNED)"

cp -f "$SIGNED" "$TAMPER"
python3 - << 'PYEOF'
p = "/tmp/tsos_sb/BOOTX64.tampered.EFI"
b = bytearray(open(p, "rb").read())
b[len(b) // 2] ^= 0x01
open(p, "wb").write(b)
PYEOF

if sbverify --cert "$CRT" "$TAMPER" >/dev/null 2>&1; then
  echo "FAIL: sbverify accepted tampered EFI binary!"
  exit 1
fi
echo "PASS: Negative Secure Boot CI (1-byte tampered EFI REJECTED)"

FP="$(openssl x509 -in "$CRT" -noout -fingerprint -sha256 | cut -d= -f2)"
echo "[SB] Enroll cert (DER): $DER"
echo "[SB] Cert SHA-256 FP : $FP"
echo "[SB] Signed EFI SHA256: $(sha256sum "$SIGNED" | awk '{print $1}')"
