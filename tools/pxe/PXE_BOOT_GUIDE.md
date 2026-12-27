# Traksha OS (TSOS) — Zero-USB Exam-Hall PXE Boot Guide

**Traksha OS (TSOS) — Developed by Tattvashila Labs**  
Runbook for booting **100+ exam-hall PCs with zero USB sticks** from a single LAN server using ProxyDHCP (`dnsmasq`), TFTP, and read-only HTTP delivery.

> **Single ISO Rule:** Always serve `~/traksha-os/tsos.iso` (Windows mirror: `/mnt/c/Users/Dell/TrakshaOS-ISO/traksha-os-latest.iso`). Never create versioned ISO copies or place ISOs in Desktop/Downloads.  
> **Zero-GPL Runtime Posture:** `dnsmasq` is strictly **external host-side provisioning** (alongside host `python3` and optional `nginx` on the LAN server). Zero GPL code is added to the TSOS kernel or runtime.

---

## 1. Prerequisites

- **LAN Server** (Linux, static IPv4 on the exam VLAN, Gigabit NIC recommended):
  - `bash`, `sha256sum`, `python3` (zero external Python dependencies)
  - `dnsmasq` (for `--apply` ProxyDHCP + TFTP; not needed for dry-run)
  - Optional: `nginx` (commented read-only config included in `serve_http.sh`)
- **Canonical ISO & Bootloader Artifacts** (verified against `verify.sh`):
  - `~/traksha-os/tsos.iso` (~5.1 MB hybrid BIOS/UEFI image)
  - `iso_root/boot/limine/limine-bios-cd.bin` and `iso_root/boot/limine/limine-uefi-cd.bin`
  - `iso_root/boot/limine/limine.conf` (`protocol: limine`, `path: boot():/boot/tsos-kernel`)
  - `iso_root/boot/tsos-kernel`
  - PXE loaders for TFTP root (`/srv/tftp/tsos/`):
    - Legacy BIOS: `limine-bios-pxe.bin`
    - UEFI x86_64: `BOOTX64.EFI`
    - `setup_pxe.sh` auto-detects these under `iso_root/` or `limine/` and warns if missing.
- **Exam Vault Proctor Server:**
  - `tools/exam_server.py` running with TLS certificate & private key on port `8443`
  - Record the server leaf certificate **64-hex SHA-256 pin** for candidate machines
  - Set `TSOS_CHECKPOINT_FILE` to durable storage (e.g. `/var/lib/tsos/checkpoints.json`; default is `/tmp/tsos_checkpoints.json`)
- **Client PCs:**
  - Wired Ethernet on the exam VLAN with PXE/Network Boot enabled in BIOS/UEFI
  - Supported live NIC path in TSOS shell (`e1000` for HTTPS/TLS exam commands; `r8169` and `e1000e` native drivers are queued in `docs/UPGRADE_ROADMAP.md` — run `tools/hw_survey.sh` first to flag non-`e1000` lab NICs)

---

## 1.5 Pre-Pilot Hardware Survey

Before deploying to a real exam hall, run the strictly read-only hardware readiness survey on representative lab PCs (one per hardware batch/model) using [`tools/hw_survey.sh`](../hw_survey.sh):

```bash
# Verify survey script logic (mock NIC + fallback + live read-only scan)
./tools/hw_survey.sh --selftest

# Collect a read-only report for a pilot PC
./tools/hw_survey.sh --out /tmp/tsos_hw_survey_$(hostname).txt
```

`hw_survey.sh` never writes to NVMe/SATA disks, EFI variables, or network state. It records:
- CPU architecture, Firmware Mode (**UEFI vs Legacy BIOS**), and **Secure Boot state**
- **RAM**, **storage controllers**, and **display / `fb0`** framebuffer info
- **Ethernet / Network PCI IDs** via `lspci -nn` (with `/sys/class/net` fallback), explicitly flagging **non-`e1000` NICs** (such as Realtek `r8169` RTL8111/8168 and Intel `e1000e` I219-V) so driver readiness is verified before exam day

---

## 2. Quick Dry-Run

Run from the repository root (`~/traksha-os`). Default mode writes only to `/tmp/tsos_pxe_stage/` and requires no `sudo`:

```bash
# 1. Verify scripts and generated artifacts
./tools/pxe/pxe_selftest.sh

# 2. Generate staging configs for your exam-hall LAN server
./tools/pxe/setup_pxe.sh \
  --iso ~/traksha-os/tsos.iso \
  --iface eth0 \
  --server-ip 192.168.50.10 \
  --http-port 8000
```

Outputs in `/tmp/tsos_pxe_stage/`:
- `dnsmasq.conf` — ProxyDHCP (`dhcp-range=<subnet>.0,proxy`, `port=0`) + TFTP root
- `tsos.iso.sha256` — exact `sha256sum` of `~/traksha-os/tsos.iso`
- `http_manifest.json` — read-only ISO delivery manifest
- `serve_http.sh` — zero-dep read-only HTTP server (`python3 -m http.server`)
- `http/tsos.iso` — symlink to `~/traksha-os/tsos.iso` (no ISO copy)
- `tftp/` — staged `limine.conf`, `boot/tsos-kernel` link, and detected PXE loaders

Apply on the production exam-hall server only after reviewing the dry-run summary:

```bash
sudo ./tools/pxe/setup_pxe.sh \
  --iso ~/traksha-os/tsos.iso \
  --iface eth0 \
  --server-ip 192.168.50.10 \
  --http-port 8000 \
  --apply
sudo systemctl restart dnsmasq
/tmp/tsos_pxe_stage/serve_http.sh
```

Start the proctor server in a separate session:

```bash
TSOS_CHECKPOINT_FILE=/var/lib/tsos/checkpoints.json \
python3 tools/exam_server.py \
  --paper <paper.txt> --key <key.txt> \
  --port 8443 --tls-cert <cert.pem> --tls-key <key.pem>
```

---

## 3. VLAN & Firewall Isolation

Place all exam-hall PCs and the LAN server on a **dedicated exam VLAN** with:
- **No WAN / internet routing**
- **Switch port isolation** (block client-to-client east-west traffic; clients only reach the server IP)
- **Strict server ingress allowlist** — allow ONLY:
  - `TCP 8443` — `exam_server.py` TLS 1.3 (papers, checkpoints, resumes, submissions)
  - `UDP 67` & `UDP 4011` — ProxyDHCP (`dnsmasq`)
  - `UDP 69` (plus kernel ephemeral UDP return ports) — read-only TFTP boot
  - `TCP 8000` (or `--http-port`) — read-only HTTP ISO delivery (`tsos.iso`, `tsos.iso.sha256`)
- Do **not** expose `HTTP 8080` plaintext exam endpoints on the exam VLAN when TLS `8443` is active.

Example `ufw` policy on the LAN server (adjust subnet/interface):

```bash
sudo ufw default deny incoming
sudo ufw default allow outgoing
sudo ufw allow in on eth0 from 192.168.50.0/24 to any port 8443 proto tcp   # exam_server.py TLS
sudo ufw allow in on eth0 from 192.168.50.0/24 to any port 67 proto udp     # ProxyDHCP
sudo ufw allow in on eth0 from 192.168.50.0/24 to any port 4011 proto udp   # PXE ProxyDHCP
sudo ufw allow in on eth0 from 192.168.50.0/24 to any port 69 proto udp     # TFTP
sudo ufw allow in on eth0 from 192.168.50.0/24 to any port 8000 proto tcp   # Read-only HTTP ISO
```

---

## 4. BIOS vs UEFI PXE Notes

`dnsmasq.conf` (strictly **external host-side provisioning**) classifies clients using RFC 4578 DHCP option 93 (`client-arch`):

| Firmware Mode | DHCP Option 93 | Boot File Served | Notes |
|---|---|---|---|
| **Legacy BIOS PXE** | `0` (`X86PC`) | `limine-bios-pxe.bin` | Disable Fast Boot; enable Legacy/CSM PXE ROM |
| **UEFI x86_64 PXE** | `7` / `9` (`BC_EFI` / `X86-64_EFI`) | `BOOTX64.EFI` | Disable Secure Boot (or enroll your lab signing key); enable IPv4 UEFI Network Stack |

- Both modes read `limine.conf` (`path: boot():/boot/tsos-kernel`) from the TFTP root.
- ProxyDHCP **does not assign IP addresses** (`dhcp-range=<subnet>.0,proxy`), so the exam hall's existing DHCP router stays authoritative and zero address conflicts occur.
- `port=0` disables DNS in `dnsmasq` so the hall DNS resolver is untouched.

### UEFI Secure Boot BIOS-Prep SOP

Use these vendor keys to configure lab PCs prior to PXE rollout:

| Vendor | BIOS/UEFI Setup Key | One-Time Boot Menu Key | Notes |
|---|---|---|---|
| **Dell** | `F2` | `F12` | Enable *UEFI Network Stack* under *Integrated NIC* |
| **HP** | `F10` | `F9` | Enable *Network (PXE) Boot* and *IPv4 UEFI* |
| **Lenovo** | `F1` | `F12` | Some consumer IdeaPad models use `F2` / Novo button |
| **Acer** | `F2` | `F12` | Enable *F12 Boot Menu* in BIOS Setup if disabled |

Per-PC checklist:
1. Run `tools/hw_survey.sh` first to confirm UEFI mode, Secure Boot state, and wired NIC PCI ID.
2. Enter BIOS/UEFI Setup and **enable UEFI IPv4 Network Stack / PXE Boot** (disable Fast Boot so the NIC option ROM initializes reliably).
3. **Disable Secure Boot** (or enroll your lab's authorized UEFI signing key if institutional policy requires Secure Boot to stay enabled).
4. Set a BIOS/UEFI administrator password after prep so candidates cannot alter boot order or re-enable USB boot during the exam.
5. Verify one canary boot per hardware batch using the one-time boot menu key above.

> **Multi-VLAN PXE Relay Note:** ProxyDHCP/DHCP broadcast discovery (`UDP 67` / `UDP 4011`) does **not** cross Layer-3 VLAN boundaries by default. For multi-VLAN exam halls, either run an external host-side provisioning interface per exam VLAN or configure switch/router DHCP relay (`ip helper-address`) forwarding `UDP 67` to the ProxyDHCP server IP, and permit `UDP 4011` (unicast ProxyDHCP), `UDP 69` (TFTP), `TCP 8000` (read-only HTTP ISO), and `TCP 8443` (pinned TLS 1.3 `exam_server.py`) in inter-VLAN ACLs while keeping client-to-client east-west traffic blocked and zero WAN routing.

---

## 5. 100-PC Rollout & Rollback

### Rollout (100+ PCs)
1. **Pre-flight:** Run `./tools/pxe/pxe_selftest.sh`, confirm `tsos.iso.sha256` matches the master release hash, and verify `exam_server.py` TLS responds on `8443`.
2. **Canary (2 PCs):** Boot 1 Legacy BIOS PC and 1 UEFI x86_64 PC. Verify Limine loads `tsos-kernel`, `NVMe Guard: Read-Only OK`, and `exam fetch` / `exam savetls` work.
3. **Wave Boot (4 × 25 PCs):** Power on (or Wake-on-LAN) in waves of ~25 machines spaced 20–30 seconds apart to avoid TFTP/switch microbursts. At ~5.1 MB per ISO, 100 clients transfer ~510 MB total (< 5 s aggregate on a 1 Gbps switch).
4. **Lockdown:** Confirm `/admin` shows connected check-ins and proctors keep `serve_http.sh` read-only.

### Rollback
To immediately return the exam hall to normal network boot with zero residual DHCP state:

```bash
sudo systemctl stop dnsmasq
sudo rm -f /etc/dnsmasq.d/tsos-pxe.conf
pkill -f "http.server" || true
```

No client disks are ever modified (host NVMe remains strictly read-only under TSOS).

---

## 6. Power-Cut Spare-PC Recovery

TSOS supports TLS 1.3 checkpoint/resume against `exam_server.py` (with optional 64-hex leaf certificate SHA-256 pinning).

1. **During the exam (periodic checkpoint):**  
   From the candidate TSOS console (or proctor policy), run:
   ```text
   exam savetls <server-ip> 8443 <64-hex-leaf-cert-pin>
   ```
   This calls `GET /checkpoint?ans=<digits>&id=<candidate-id>` and persists the checkpoint to an **atomic server-side disk store via pinned TLS 1.3** (`TSOS_CHECKPOINT_FILE`, using write-temp + `os.replace`).

2. **After a power cut or hardware failure (spare PC):**
   1. PXE-boot any clean spare PC on the exam VLAN (zero USB stick needed).
   2. Set the candidate ID and lock to the proctor server:
      ```text
      exam id <CANDIDATE_ID>
      exam lock <server-ip>
      exam fetch <server-ip>
      ```
   3. Restore the candidate's saved answers over pinned TLS:
      ```text
      exam resumetls <server-ip> 8443 <64-hex-leaf-cert-pin>
      ```
      This calls `GET /resume?id=<candidate-id>` and prints `[EXAM-RESUME-TLS] Restored <n> answered / <total> total`.
   4. Confirm the proctor logs the hardware swap and remaining time before the candidate continues.

3. **Final submission (one-way until reboot):**
   ```text
   exam uploadtls <server-ip> 8443 <64-hex-leaf-cert-pin>
   ```
   Verify the receipt appears as `VERIFIED` on `https://<server-ip>:8443/admin` and back up `/export.csv` plus the submission JSONL log.
