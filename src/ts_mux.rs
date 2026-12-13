use std::collections::HashMap;

use crate::h264::{AUD_NAL, starts_with_aud};
pub use crate::h264::{BLACK_H264_IDR_160X90, ParamSets};

pub const TS_PACKET_SIZE: usize = 188;
const PMT_PID: u16 = 0x1000;
const VIDEO_PID: u16 = 0x0100;
const AUDIO_PID: u16 = 0x0101;
const PTS_OFFSET: u64 = 126_000;
const PCR_LEAD: u64 = 18_000;
const PTS_MODULUS: u64 = 1u64 << 33;

const STREAM_TYPE_H264: u8 = 0x1b;
const STREAM_TYPE_ADTS_AAC: u8 = 0x0f;

const AAC_SAMPLE_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleKind {
    Video,
    Audio,
}

#[derive(Debug, Clone)]
pub struct MuxSample {
    pub kind: SampleKind,
    pub pts_us: u64,
    pub dts_us: u64,
    pub data: Vec<u8>,
    pub is_keyframe: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u8,
}

impl Default for AudioFormat {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
        }
    }
}

impl AudioFormat {
    pub fn from_audio_specific_config(extra: &[u8]) -> Option<Self> {
        if extra.len() < 2 {
            return None;
        }
        let rate_index = usize::from(((extra[0] & 0x07) << 1) | ((extra[1] & 0x80) >> 7));
        let sample_rate = *AAC_SAMPLE_RATES.get(rate_index)?;
        let channels = (extra[1] >> 3) & 0x0f;
        if channels == 0 || channels > 7 {
            return None;
        }
        Some(Self {
            sample_rate,
            channels,
        })
    }
}

fn starts_with_adts(data: &[u8]) -> bool {
    data.len() >= 7 && data[0] == 0xff && (data[1] & 0xf0) == 0xf0
}

fn crc32_mpeg(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            if crc & 0x8000_0000 != 0 {
                crc = (crc << 1) ^ 0x04c1_1db7;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

pub fn to_pts_90k(timestamp_us: u64) -> u64 {
    let ticks = (u128::from(timestamp_us) * 9 + 50) / 100;
    let shifted = (ticks + u128::from(PTS_OFFSET)) % u128::from(PTS_MODULUS);
    u64::try_from(shifted).unwrap_or(0)
}

fn encode_timestamp(marker: u8, value: u64) -> [u8; 5] {
    let b0 = marker | u8::try_from(((value >> 30) & 0x07) << 1).unwrap_or(0) | 0x01;
    let b1 = u8::try_from((value >> 22) & 0xff).unwrap_or(0);
    let b2 = u8::try_from(((value >> 15) & 0x7f) << 1).unwrap_or(0) | 0x01;
    let b3 = u8::try_from((value >> 7) & 0xff).unwrap_or(0);
    let b4 = u8::try_from((value & 0x7f) << 1).unwrap_or(0) | 0x01;
    [b0, b1, b2, b3, b4]
}

fn encode_pcr(base: u64) -> [u8; 6] {
    [
        u8::try_from((base >> 25) & 0xff).unwrap_or(0),
        u8::try_from((base >> 17) & 0xff).unwrap_or(0),
        u8::try_from((base >> 9) & 0xff).unwrap_or(0),
        u8::try_from((base >> 1) & 0xff).unwrap_or(0),
        u8::try_from(((base & 1) << 7) | 0x7e).unwrap_or(0x7e),
        0,
    ]
}

fn adts_header(format: AudioFormat, payload_len: usize) -> Option<[u8; 7]> {
    let rate_idx = AAC_SAMPLE_RATES
        .iter()
        .position(|&rate| rate == format.sample_rate)?;
    let total_len = payload_len.checked_add(7)?;
    let rate_bits = u8::try_from(rate_idx).ok()?;
    let chan = format.channels;
    Some([
        0xff,
        0xf1,
        (1 << 6) | (rate_bits << 2) | ((chan >> 2) & 1),
        ((chan & 3) << 6) | u8::try_from((total_len >> 11) & 0x03).ok()?,
        u8::try_from((total_len >> 3) & 0xff).ok()?,
        (u8::try_from(total_len & 0x07).ok()? << 5) | 0x1f,
        0xfc,
    ])
}

pub struct TsMuxer {
    continuity: HashMap<u16, u8>,
    audio: Option<AudioFormat>,
    include_video: bool,
}

impl TsMuxer {
    pub fn new(audio: Option<AudioFormat>) -> Self {
        Self {
            continuity: HashMap::new(),
            audio,
            include_video: true,
        }
    }

    pub fn new_audio_only(audio: AudioFormat) -> Self {
        Self {
            continuity: HashMap::new(),
            audio: Some(audio),
            include_video: false,
        }
    }

    pub fn set_audio_format(&mut self, audio: Option<AudioFormat>) {
        self.audio = audio;
    }

    pub fn segment(&mut self, samples: &[MuxSample]) -> Vec<u8> {
        let mut order: Vec<usize> = (0..samples.len()).collect();
        order.sort_by(|&left, &right| {
            samples[left]
                .dts_us
                .cmp(&samples[right].dts_us)
                .then_with(|| match (samples[left].kind, samples[right].kind) {
                    (SampleKind::Video, SampleKind::Audio) => std::cmp::Ordering::Less,
                    (SampleKind::Audio, SampleKind::Video) => std::cmp::Ordering::Greater,
                    _ => left.cmp(&right),
                })
        });

        let approx_bytes: usize = samples.iter().map(|sample| sample.data.len()).sum();
        let mut out = Vec::with_capacity(approx_bytes + approx_bytes / 12 + TS_PACKET_SIZE * 8);
        let pat = self.pat();
        self.write_psi(0x0000, &pat, &mut out);
        let pmt = self.pmt();
        self.write_psi(PMT_PID, &pmt, &mut out);

        let mut first_audio = true;
        for idx in order {
            let sample = &samples[idx];
            match sample.kind {
                SampleKind::Video if self.include_video => self.write_video_pes(sample, &mut out),
                SampleKind::Video => {}
                SampleKind::Audio => {
                    if let Some(format) = self.audio {
                        let emit_pcr = !self.include_video && first_audio;
                        self.write_audio_pes(sample, format, emit_pcr, &mut out);
                        first_audio = false;
                    }
                }
            }
        }
        out
    }

    fn next_cc(&mut self, pid: u16) -> u8 {
        let entry = self.continuity.entry(pid).or_insert(0);
        let current = *entry;
        *entry = (current + 1) & 0x0f;
        current
    }

    fn pat(&self) -> Vec<u8> {
        let body = [
            0x00,
            0x01,
            0xe0 | u8::try_from((PMT_PID >> 8) & 0x1f).unwrap_or(0),
            u8::try_from(PMT_PID & 0xff).unwrap_or(0),
        ];
        Self::section(0x00, 1, &body)
    }

    fn pmt(&self) -> Vec<u8> {
        let pcr_pid = if self.include_video {
            VIDEO_PID
        } else {
            AUDIO_PID
        };
        let mut body = vec![
            0xe0 | u8::try_from((pcr_pid >> 8) & 0x1f).unwrap_or(0),
            u8::try_from(pcr_pid & 0xff).unwrap_or(0),
            0xf0,
            0x00,
        ];
        if self.include_video {
            body.extend_from_slice(&[
                STREAM_TYPE_H264,
                0xe0 | u8::try_from((VIDEO_PID >> 8) & 0x1f).unwrap_or(0),
                u8::try_from(VIDEO_PID & 0xff).unwrap_or(0),
                0xf0,
                0x00,
            ]);
        }
        if self.audio.is_some() {
            body.extend_from_slice(&[
                STREAM_TYPE_ADTS_AAC,
                0xe0 | u8::try_from((AUDIO_PID >> 8) & 0x1f).unwrap_or(0),
                u8::try_from(AUDIO_PID & 0xff).unwrap_or(0),
                0xf0,
                0x00,
            ]);
        }
        Self::section(0x02, 1, &body)
    }

    fn section(table_id: u8, table_id_ext: u16, body: &[u8]) -> Vec<u8> {
        let length = 5 + body.len() + 4;
        let mut out = Vec::with_capacity(3 + length);
        out.push(table_id);
        out.push(0xb0 | u8::try_from((length >> 8) & 0x0f).unwrap_or(0));
        out.push(u8::try_from(length & 0xff).unwrap_or(0));
        out.push(u8::try_from(table_id_ext >> 8).unwrap_or(0));
        out.push(u8::try_from(table_id_ext & 0xff).unwrap_or(0));
        out.push(0xc1);
        out.push(0x00);
        out.push(0x00);
        out.extend_from_slice(body);
        let crc = crc32_mpeg(&out);
        out.extend_from_slice(&crc.to_be_bytes());
        out
    }

    fn write_psi(&mut self, pid: u16, section: &[u8], out: &mut Vec<u8>) {
        let mut packet = [0xffu8; TS_PACKET_SIZE];
        packet[0] = 0x47;
        packet[1] = 0x40 | u8::try_from((pid >> 8) & 0x1f).unwrap_or(0);
        packet[2] = u8::try_from(pid & 0xff).unwrap_or(0);
        packet[3] = 0x10 | self.next_cc(pid);
        packet[4] = 0x00;
        let copy_len = section.len().min(TS_PACKET_SIZE - 5);
        packet[5..5 + copy_len].copy_from_slice(&section[..copy_len]);
        out.extend_from_slice(&packet);
    }

    fn write_video_pes(&mut self, sample: &MuxSample, out: &mut Vec<u8>) {
        let pts = to_pts_90k(sample.pts_us);
        let dts = to_pts_90k(sample.dts_us);
        let has_dts = pts != dts;
        let needs_aud = !starts_with_aud(&sample.data);
        let header_extra = if has_dts { 10usize } else { 5usize };
        let mut pes =
            Vec::with_capacity(9 + header_extra + usize::from(needs_aud) * 6 + sample.data.len());
        pes.extend_from_slice(&[
            0x00,
            0x00,
            0x01,
            0xe0,
            0x00,
            0x00,
            0x80,
            if has_dts { 0xc0 } else { 0x80 },
            u8::try_from(header_extra).unwrap_or(5),
        ]);
        if has_dts {
            pes.extend_from_slice(&encode_timestamp(0x30, pts));
            pes.extend_from_slice(&encode_timestamp(0x10, dts));
        } else {
            pes.extend_from_slice(&encode_timestamp(0x20, pts));
        }
        if needs_aud {
            pes.extend_from_slice(&AUD_NAL);
        }
        pes.extend_from_slice(&sample.data);
        let pcr = dts.saturating_sub(PCR_LEAD);
        self.packetize(VIDEO_PID, &pes, Some(pcr), sample.is_keyframe, out);
    }

    fn write_audio_pes(
        &mut self,
        sample: &MuxSample,
        format: AudioFormat,
        emit_pcr: bool,
        out: &mut Vec<u8>,
    ) {
        let has_adts = starts_with_adts(&sample.data);
        let adts = if has_adts {
            None
        } else {
            adts_header(format, sample.data.len())
        };
        if !has_adts && adts.is_none() {
            return;
        }
        let frame_len = sample.data.len() + if adts.is_some() { 7 } else { 0 };
        let pes_len = 8 + frame_len;
        let pes_len_field = if pes_len > 0xffff {
            0u16
        } else {
            u16::try_from(pes_len).unwrap_or(0)
        };
        let pts = to_pts_90k(sample.pts_us);
        let mut pes = Vec::with_capacity(14 + frame_len);
        pes.extend_from_slice(&[
            0x00,
            0x00,
            0x01,
            0xc0,
            u8::try_from(pes_len_field >> 8).unwrap_or(0),
            u8::try_from(pes_len_field & 0xff).unwrap_or(0),
            0x80,
            0x80,
            5,
        ]);
        pes.extend_from_slice(&encode_timestamp(0x20, pts));
        if let Some(header) = adts {
            pes.extend_from_slice(&header);
        }
        pes.extend_from_slice(&sample.data);
        let pcr = emit_pcr.then(|| pts.saturating_sub(PCR_LEAD));
        self.packetize(AUDIO_PID, &pes, pcr, emit_pcr, out);
    }

    fn packetize(
        &mut self,
        pid: u16,
        pes: &[u8],
        pcr: Option<u64>,
        random_access: bool,
        out: &mut Vec<u8>,
    ) {
        let mut offset = 0usize;
        let mut is_first = true;
        while offset < pes.len() {
            let mut adapt_fields = [0u8; 7];
            let mut adapt_data_len = 0usize;
            if is_first && (pcr.is_some() || random_access) {
                let flags =
                    (if random_access { 0x40 } else { 0 }) | (if pcr.is_some() { 0x10 } else { 0 });
                adapt_fields[0] = flags;
                adapt_data_len = 1;
                if let Some(pcr_base) = pcr {
                    let encoded = encode_pcr(pcr_base);
                    adapt_fields[1..7].copy_from_slice(&encoded);
                    adapt_data_len = 7;
                }
            }
            let mut adapt_size = if adapt_data_len > 0 {
                adapt_data_len + 1
            } else {
                0
            };
            let remaining = pes.len() - offset;
            if remaining < 184 - adapt_size {
                adapt_size = 184 - remaining;
            }
            let mut packet = [0xffu8; TS_PACKET_SIZE];
            packet[0] = 0x47;
            packet[1] =
                (if is_first { 0x40 } else { 0 }) | u8::try_from((pid >> 8) & 0x1f).unwrap_or(0);
            packet[2] = u8::try_from(pid & 0xff).unwrap_or(0);
            packet[3] = (if adapt_size > 0 { 0x30 } else { 0x10 }) | self.next_cc(pid);
            let mut cursor = 4usize;
            if adapt_size > 0 {
                packet[cursor] = u8::try_from(adapt_size - 1).unwrap_or(0);
                cursor += 1;
                if adapt_size > 1 {
                    if adapt_data_len > 0 {
                        packet[cursor..cursor + adapt_data_len]
                            .copy_from_slice(&adapt_fields[..adapt_data_len]);
                    } else {
                        packet[cursor] = 0x00;
                    }
                    cursor = 4 + adapt_size;
                }
            }
            let take = TS_PACKET_SIZE - cursor;
            packet[cursor..cursor + take].copy_from_slice(&pes[offset..offset + take]);
            offset += take;
            is_first = false;
            out.extend_from_slice(&packet);
        }
    }
}
