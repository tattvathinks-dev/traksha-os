//! Clean-room Audio HAL — Intel HDA / Smart Sound PCI probe & PIT Ch2 PC Speaker.
//! Traksha OS (TSOS) — Developed by Tattvashila Labs

use core::fmt::Write;
use super::pci::PciDevice;

const PIT_HZ: u32 = 1_193_182;

pub fn probe<W: Write>(pci_devs: &[PciDevice], out: &mut W) -> usize {
    let mut found = 0usize;
    for d in pci_devs {
        if d.class_id == 0x04 && (d.subclass_id == 0x03 || d.subclass_id == 0x01) {
            found += 1;
            let kind = if d.subclass_id == 0x03 { "HDA/SmartSound" } else { "Multimedia" };
            let _ = writeln!(
                out,
                "  [AUDIO] {} @ {:02x}:{:02x}.{} vendor={:04x} device={:04x}",
                kind, d.bus, d.slot, d.func, d.vendor_id, d.device_id
            );
        }
    }
    if found == 0 {
        let _ = writeln!(out, "  [AUDIO] No PCI HDA/SmartSound controller detected.");
    }
    found
}

/// Computes the PIT Channel 2 divisor for a target tone frequency (Hz).
pub const fn pit_divisor(freq_hz: u32) -> u16 {
    if freq_hz == 0 {
        return 0;
    }
    let d = PIT_HZ / freq_hz;
    if d > 0xFFFF { 0xFFFF } else { d as u16 }
}

/// Converts a PIT Channel 2 divisor back to approximate frequency (Hz).
pub const fn pit_freq_hz(divisor: u16) -> u32 {
    if divisor == 0 {
        return 0;
    }
    PIT_HZ / (divisor as u32)
}

/// Reads PC speaker gate status from port 0x61 (bits 0 & 1 both enabled).
pub fn speaker_gate_enabled() -> bool {
    let val: u8;
    unsafe {
        core::arch::asm!("in al, dx", out("al") val, in("dx") 0x61u16, options(nomem, nostack, preserves_flags));
    }
    (val & 0x03) == 0x03
}

/// Safe self-test for PIT Ch2 divisor round-trip math + port 0x61 read (stays silent).
pub fn self_test() -> bool {
    let div_a4 = pit_divisor(440);
    let rt_hz = pit_freq_hz(div_a4);
    let ok_math = (2700..=2720).contains(&div_a4)
        && (439..=441).contains(&rt_hz)
        && pit_divisor(0) == 0
        && pit_freq_hz(0) == 0;
    let _gate_on = speaker_gate_enabled();
    ok_math
}

/// Standard Intel HDA MMIO Register Offsets (HDA Spec Rev 1.0a).
pub const HDA_REG_GCAP: usize = 0x00;
pub const HDA_REG_GCTL: usize = 0x08;
pub const HDA_REG_STATESTS: usize = 0x0E;
pub const HDA_REG_CORBLBASE: usize = 0x40;
pub const HDA_REG_RIRBLBASE: usize = 0x50;

/// Standard Intel HDA Get Parameter (verb 0xF00) parameter IDs.
pub const HDA_VERB_GET_PARAM: u32 = 0xF00;
pub const HDA_PARAM_VENDOR_ID: u32 = 0x00;
pub const HDA_PARAM_SUBORDINATE_NODES: u32 = 0x04;
pub const HDA_PARAM_AUDIO_CAPS: u32 = 0x09;

/// Parsed Intel HDA Global Capabilities (`GCAP`) register summary.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HdaCaps {
    pub output_streams: u8,
    pub input_streams: u8,
    pub bidir_streams: u8,
    pub supports_64bit: bool,
}

impl HdaCaps {
    pub const fn decode(gcap: u16) -> Self {
        Self {
            output_streams: ((gcap >> 12) & 0x0F) as u8,
            input_streams: ((gcap >> 8) & 0x0F) as u8,
            bidir_streams: ((gcap >> 3) & 0x1F) as u8,
            supports_64bit: (gcap & 0x01) != 0,
        }
    }
}

/// Encodes a 32-bit Intel HDA CORB command verb `(CAd[31:28] | NID[27:20] | Verb+Payload[19:0])`.
pub const fn encode_hda_verb(codec_addr: u8, nid: u8, verb_id: u32, payload: u32) -> Option<u32> {
    if codec_addr > 0x0F || nid > 0x7F {
        return None;
    }
    if verb_id > 0xFFF || payload > 0xFF {
        return None;
    }
    Some(((codec_addr as u32) << 28) | ((nid as u32) << 20) | (verb_id << 8) | payload)
}

/// Extracts the 4-bit codec address (`CAd`) from an encoded HDA verb.
pub const fn decode_verb_codec(verb: u32) -> u8 {
    ((verb >> 28) & 0x0F) as u8
}

/// Extracts the 7-bit Node ID (`NID`) from an encoded HDA verb.
pub const fn decode_verb_nid(verb: u32) -> u8 {
    ((verb >> 20) & 0x7F) as u8
}

/// Helper to build a standard Get Parameter (`0xF00`) command verb.
pub const fn verb_get_param(codec_addr: u8, nid: u8, param_id: u32) -> Option<u32> {
    encode_hda_verb(codec_addr, nid, HDA_VERB_GET_PARAM, param_id)
}

/// Pure software self-test for HDA GCAP decoding & CORB/RIRB verb codec (silent, zero MMIO).
pub fn hda_self_test() -> bool {
    let caps = HdaCaps::decode(0x4401);
    let ok_caps = caps.output_streams == 4
        && caps.input_streams == 4
        && caps.bidir_streams == 0
        && caps.supports_64bit;
    let v_vid = match verb_get_param(0, 0, HDA_PARAM_VENDOR_ID) {
        Some(v) => v,
        None => return false,
    };
    let v_nodes = match verb_get_param(1, 0x02, HDA_PARAM_SUBORDINATE_NODES) {
        Some(v) => v,
        None => return false,
    };
    let v_audio = verb_get_param(0, 0x01, HDA_PARAM_AUDIO_CAPS);
    let ok_verbs = v_vid == 0x000F_0000
        && decode_verb_codec(v_nodes) == 1
        && decode_verb_nid(v_nodes) == 0x02
        && v_audio == Some(0x001F_0009);
    let ok_bounds = encode_hda_verb(16, 0, 0, 0).is_none()
        && encode_hda_verb(0, 0x80, 0, 0).is_none();
    let ok_regs = HDA_REG_GCAP == 0x00
        && HDA_REG_GCTL == 0x08
        && HDA_REG_STATESTS == 0x0E
        && HDA_REG_CORBLBASE == 0x40
        && HDA_REG_RIRBLBASE == 0x50;
    ok_caps && ok_verbs && ok_bounds && ok_regs
}

pub const HDA_CORB_ENTRIES: usize = 16;

/// 128-byte aligned CORB (Command Output Ring Buffer) for Intel HDA verbs.
#[repr(C, align(128))]
pub struct HdaCorbRing {
    pub cmds: [u32; HDA_CORB_ENTRIES],
    pub write_ptr: usize,
    pub read_ptr: usize,
}

impl HdaCorbRing {
    pub const fn new() -> Self {
        Self { cmds: [0u32; HDA_CORB_ENTRIES], write_ptr: 0, read_ptr: 0 }
    }

    pub fn enqueue(&mut self, verb: u32) -> bool {
        let next = (self.write_ptr + 1) % HDA_CORB_ENTRIES;
        if next == self.read_ptr {
            return false;
        }
        self.cmds[next] = verb;
        self.write_ptr = next;
        true
    }

    pub fn dequeue(&mut self) -> Option<u32> {
        if self.read_ptr == self.write_ptr {
            return None;
        }
        let next = (self.read_ptr + 1) % HDA_CORB_ENTRIES;
        let verb = self.cmds[next];
        self.read_ptr = next;
        Some(verb)
    }

    pub fn reset(&mut self) {
        self.write_ptr = 0;
        self.read_ptr = 0;
    }
}

/// Intel HDA RIRB (Response Input Ring Buffer) 8-byte hardware entry.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HdaRirbEntry {
    pub response: u32,
    pub response_ex: u32,
}

impl HdaRirbEntry {
    pub const fn codec_addr(&self) -> u8 {
        (self.response_ex & 0x0F) as u8
    }
    pub const fn is_unsolicited(&self) -> bool {
        (self.response_ex & (1 << 4)) != 0
    }
}

/// Intel HDA Buffer Descriptor List (BDL) 16-byte DMA entry (Spec Rev 1.0a §3.6.3).
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HdaBdlEntry {
    pub addr: u64,
    pub length: u32,
    pub ioc: u32,
}

impl HdaBdlEntry {
    pub const fn new(addr: u64, length: u32, interrupt_on_complete: bool) -> Self {
        Self { addr, length, ioc: if interrupt_on_complete { 1 } else { 0 } }
    }
}

/// Pure software self-test for HDA CORB ring, RIRB entry & BDL descriptor ABI.
pub fn hda_ring_self_test() -> bool {
    let mut corb = HdaCorbRing::new();
    let ok_align = core::mem::align_of::<HdaCorbRing>() == 128
        && core::mem::size_of::<HdaRirbEntry>() == 8
        && core::mem::size_of::<HdaBdlEntry>() == 16;
    let v1 = match verb_get_param(0, 0, HDA_PARAM_VENDOR_ID) {
        Some(v) => v,
        None => return false,
    };
    let ok_corb = corb.enqueue(v1) && corb.dequeue() == Some(v1) && corb.dequeue().is_none();
    for i in 0..(HDA_CORB_ENTRIES - 1) {
        if !corb.enqueue(i as u32) {
            return false;
        }
    }
    let ok_full = !corb.enqueue(0xDEAD);
    corb.reset();
    let ok_reset = corb.dequeue().is_none();
    let rirb = HdaRirbEntry { response: 0x10EC_0256, response_ex: 0x12 };
    let ok_rirb = rirb.codec_addr() == 2 && rirb.is_unsolicited();
    let bdl = HdaBdlEntry::new(0x10_0000, 4096, true);
    let ok_bdl = bdl.addr == 0x10_0000 && bdl.length == 4096 && bdl.ioc == 1;
    ok_align && ok_corb && ok_full && ok_reset && ok_rirb && ok_bdl
}

/// Supported base sample rates for Intel HDA Stream Format (`SDnFMT`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HdaSampleRate {
    Hz48000,
    Hz44100,
}

impl HdaSampleRate {
    pub const fn hz(self) -> u32 {
        match self {
            Self::Hz48000 => 48_000,
            Self::Hz44100 => 44_100,
        }
    }
    pub const fn fmt_base_bit(self) -> u16 {
        match self {
            Self::Hz48000 => 0,
            Self::Hz44100 => 1 << 14,
        }
    }
}

/// Supported PCM bit depths for Intel HDA Stream Format (`SDnFMT`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HdaBitDepth {
    Bits16,
    Bits24,
    Bits32,
}

impl HdaBitDepth {
    pub const fn container_bytes(self) -> usize {
        match self {
            Self::Bits16 => 2,
            Self::Bits24 | Self::Bits32 => 4,
        }
    }
    pub const fn fmt_bits(self) -> u16 {
        match self {
            Self::Bits16 => 0b001 << 4,
            Self::Bits24 => 0b011 << 4,
            Self::Bits32 => 0b100 << 4,
        }
    }
}

/// Encodes the 16-bit Intel HDA `SDnFMT` register value (Spec Rev 1.0a §3.7.1).
pub const fn encode_hda_stream_fmt(rate: HdaSampleRate, bits: HdaBitDepth, channels: u8) -> Option<u16> {
    if channels == 0 || channels > 16 {
        return None;
    }
    Some(rate.fmt_base_bit() | bits.fmt_bits() | ((channels - 1) as u16))
}

/// Calculates DMA buffer byte size for `duration_ms` milliseconds of interleaved PCM.
pub const fn pcm_buffer_bytes(rate: HdaSampleRate, bits: HdaBitDepth, channels: u8, duration_ms: u32) -> usize {
    let frames = (rate.hz() as usize * duration_ms as usize) / 1000;
    frames * bits.container_bytes() * (channels as usize)
}

/// Pure integer `#![no_std]` triangle waveform generator (`phase` in `0..=65535`).
pub const fn pcm_triangle_i16(phase: u16, amp: i16) -> i16 {
    let a = amp as i32;
    let p = phase as i32;
    let sample = if p < 16_384 {
        (a * p) / 16_384
    } else if p < 49_152 {
        a - (a * (p - 16_384)) / 16_384
    } else {
        -a + (a * (p - 49_152)) / 16_384
    };
    sample as i16
}

/// Pure software self-test for HDA `SDnFMT` PCM format encoding, buffer sizing & integer waveform.
pub fn hda_fmt_self_test() -> bool {
    let fmt_48k_16_2 = encode_hda_stream_fmt(HdaSampleRate::Hz48000, HdaBitDepth::Bits16, 2);
    let fmt_44k_24_2 = encode_hda_stream_fmt(HdaSampleRate::Hz44100, HdaBitDepth::Bits24, 2);
    let fmt_48k_32_1 = encode_hda_stream_fmt(HdaSampleRate::Hz48000, HdaBitDepth::Bits32, 1);
    let ok_fmt = fmt_48k_16_2 == Some(0x0011)
        && fmt_44k_24_2 == Some(0x4031)
        && fmt_48k_32_1 == Some(0x0040)
        && encode_hda_stream_fmt(HdaSampleRate::Hz48000, HdaBitDepth::Bits16, 0).is_none()
        && encode_hda_stream_fmt(HdaSampleRate::Hz48000, HdaBitDepth::Bits16, 17).is_none();
    let ok_buf = pcm_buffer_bytes(HdaSampleRate::Hz48000, HdaBitDepth::Bits16, 2, 10) == 1920
        && pcm_buffer_bytes(HdaSampleRate::Hz44100, HdaBitDepth::Bits24, 2, 10) == 3528;
    let ok_wave = pcm_triangle_i16(0, 1000) == 0
        && pcm_triangle_i16(16_384, 1000) == 1000
        && pcm_triangle_i16(32_768, 1000) == 0
        && pcm_triangle_i16(49_152, 1000) == -1000;
    ok_fmt && ok_buf && ok_wave
}

/// Zero-alloc power-of-two HDA PCM descriptor ring cursor backed by `tsos_identity::RingCursor`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HdaPcmQueue {
    cursor: tsos_identity::RingCursor,
}

impl HdaPcmQueue {
    pub const fn new(depth: usize) -> Option<Self> {
        match tsos_identity::RingCursor::new(depth) {
            Some(cursor) => Some(Self { cursor }),
            None => None,
        }
    }

    pub fn enqueue(&mut self) -> Option<usize> {
        self.cursor.push_slot()
    }

    pub fn dequeue(&mut self) -> Option<usize> {
        self.cursor.pop_slot()
    }

    pub const fn pending(&self) -> usize {
        self.cursor.len()
    }
}

/// Self-test proving `audio.rs` delegates DMA ring indexing to `tsos_identity::RingCursor`.
pub fn audio_ring_wired_self_test() -> bool {
    if HdaPcmQueue::new(3).is_some() {
        return false;
    }
    let Some(mut q) = HdaPcmQueue::new(4) else { return false; };
    let ok_push = q.enqueue() == Some(0) && q.enqueue() == Some(1) && q.pending() == 2;
    let ok_pop = q.dequeue() == Some(0) && q.dequeue() == Some(1) && q.dequeue().is_none();
    ok_push && ok_pop
}


/// Bounded stereo `i16` PCM sample ring backed by `HdaPcmQueue` with saturating gain control.
pub struct HdaPcmSampleRing<const N: usize> {
    queue: HdaPcmQueue,
    left: [i16; N],
    right: [i16; N],
}

impl<const N: usize> HdaPcmSampleRing<N> {
    pub fn new() -> Option<Self> {
        let queue = HdaPcmQueue::new(N)?;
        Some(Self { queue, left: [0i16; N], right: [0i16; N] })
    }

    pub fn push_stereo(&mut self, l: i16, r: i16, gain_pct: u8) -> bool {
        let Some(idx) = self.queue.enqueue() else { return false; };
        let g = (gain_pct as i32).min(100);
        self.left[idx] = ((l as i32 * g) / 100) as i16;
        self.right[idx] = ((r as i32 * g) / 100) as i16;
        true
    }

    pub fn pop_stereo(&mut self) -> Option<(i16, i16)> {
        let idx = self.queue.dequeue()?;
        Some((self.left[idx], self.right[idx]))
    }
}

/// Live self-test verifying stereo PCM enqueue/dequeue, gain scaling, and full-ring rejection.
pub fn audio_pcm_ring_self_test() -> bool {
    let Some(mut ring) = HdaPcmSampleRing::<2>::new() else { return false; };
    let ok1 = ring.push_stereo(1000, -2000, 50);
    let ok2 = ring.push_stereo(400, -800, 100);
    let deny_full = !ring.push_stereo(1, 2, 100);
    let p1 = ring.pop_stereo() == Some((500, -1000));
    let p2 = ring.pop_stereo() == Some((400, -800));
    let p_empty = ring.pop_stereo().is_none();
    ok1 && ok2 && deny_full && p1 && p2 && p_empty
}


/// Integer-only PCM amplitude and clipping telemetry for 16-bit signed audio buffers.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct AudioSampleStats {
    pub peak: u16,
    pub clipped: usize,
    pub mean_abs: u16,
}

/// Analyzes signed 16-bit PCM samples safely (including `i16::MIN` via `unsigned_abs()`).
pub fn analyze_pcm_i16(samples: &[i16]) -> AudioSampleStats {
    if samples.is_empty() {
        return AudioSampleStats { peak: 0, clipped: 0, mean_abs: 0 };
    }
    let mut peak: u16 = 0;
    let mut clipped: usize = 0;
    let mut sum: u64 = 0;
    for &s in samples {
        let mag = s.unsigned_abs();
        if mag > peak {
            peak = mag;
        }
        if s == i16::MIN || s == i16::MAX {
            clipped += 1;
        }
        sum += mag as u64;
    }
    let mean_abs = (sum / (samples.len() as u64)) as u16;
    AudioSampleStats { peak, clipped, mean_abs }
}

pub fn audio_pcm_stats_self_test() -> bool {
    let empty = analyze_pcm_i16(&[]);
    let buf = [0i16, 1000, -1000, i16::MAX, i16::MIN];
    let st = analyze_pcm_i16(&buf);
    empty == AudioSampleStats { peak: 0, clipped: 0, mean_abs: 0 }
        && st.peak == 32768
        && st.clipped == 2
        && st.mean_abs > 10000
}


/// Scales a signed 16-bit PCM sample by linear gain `0..=255` with zero floats or overflow.
pub fn audio_scale_sample_i16(sample: i16, gain_u8: u8) -> i16 {
    ((sample as i32) * (gain_u8 as i32) / 255) as i16
}

pub fn audio_volume_scale_self_test() -> bool {
    audio_scale_sample_i16(1000, 0) == 0
        && audio_scale_sample_i16(1000, 255) == 1000
        && audio_scale_sample_i16(i16::MIN, 255) == i16::MIN
        && audio_scale_sample_i16(i16::MAX, 0) == 0
}


/// Returns `true` for standard PCM audio sample rates (Hz).
pub fn audio_is_standard_sample_rate(hz: u32) -> bool {
    matches!(hz, 8000 | 16000 | 22050 | 44100 | 48000 | 96000)
}

pub fn audio_sample_rate_self_test() -> bool {
    audio_is_standard_sample_rate(44100)
        && audio_is_standard_sample_rate(48000)
        && audio_is_standard_sample_rate(16000)
        && !audio_is_standard_sample_rate(0)
        && !audio_is_standard_sample_rate(12345)
}


/// Returns `true` for supported PCM channel layouts (`1` = mono, `2` = stereo).
pub fn audio_is_supported_channels(ch: u8) -> bool {
    matches!(ch, 1 | 2)
}

pub fn audio_channels_self_test() -> bool {
    audio_is_supported_channels(1)
        && audio_is_supported_channels(2)
        && !audio_is_supported_channels(0)
        && !audio_is_supported_channels(6)
}


/// Returns `true` for standard PCM bit depths (`8`, `16`, `24`, `32`).
pub fn audio_is_valid_bit_depth(bits: u16) -> bool {
    matches!(bits, 8 | 16 | 24 | 32)
}

pub fn audio_bit_depth_self_test() -> bool {
    audio_is_valid_bit_depth(8)
        && audio_is_valid_bit_depth(16)
        && audio_is_valid_bit_depth(24)
        && audio_is_valid_bit_depth(32)
        && !audio_is_valid_bit_depth(12)
        && !audio_is_valid_bit_depth(0)
}
