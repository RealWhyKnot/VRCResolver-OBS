pub(crate) const AUD_NAL: [u8; 6] = [0, 0, 0, 1, 9, 0xf0];

pub const BLACK_H264_IDR_160X90: [u8; 103] = [
    0x00, 0x00, 0x00, 0x01, 0x09, 0x10, 0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0xc0, 0x1e, 0xd9, 0x02,
    0x8d, 0xf9, 0x30, 0x11, 0x00, 0x00, 0x03, 0x00, 0x01, 0x00, 0x00, 0x03, 0x00, 0x30, 0x0f, 0x16,
    0x2e, 0x48, 0x00, 0x00, 0x00, 0x01, 0x68, 0xcb, 0x83, 0xcb, 0x20, 0x00, 0x00, 0x01, 0x65, 0x88,
    0x84, 0x0a, 0xf2, 0x62, 0x80, 0x00, 0xa7, 0xbc, 0x9c, 0x9c, 0x9c, 0x9c, 0x9c, 0x9c, 0x9c, 0x9c,
    0x9d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d,
    0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75,
    0xd7, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xe0,
];

#[derive(Debug, Default)]
pub struct ParamSets {
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    avcc_nal_len: Option<usize>,
}

impl ParamSets {
    pub fn load_extra_data(&mut self, extra: &[u8]) {
        if extra.is_empty() {
            return;
        }
        if has_annex_b_start(extra) {
            self.capture_annex_b(extra);
            return;
        }
        if extra.len() >= 7 && extra[0] == 1 {
            let nal_len = usize::from((extra[4] & 0x03) + 1);
            self.avcc_nal_len = Some(nal_len);
            let mut cursor = 5usize;
            let sps_count = usize::from(extra[cursor] & 0x1f);
            cursor += 1;
            for _ in 0..sps_count {
                if cursor + 2 > extra.len() {
                    return;
                }
                let length = usize::from(u16::from_be_bytes([extra[cursor], extra[cursor + 1]]));
                cursor += 2;
                if cursor + length > extra.len() {
                    return;
                }
                let mut nal = Vec::with_capacity(4 + length);
                nal.extend_from_slice(&[0, 0, 0, 1]);
                nal.extend_from_slice(&extra[cursor..cursor + length]);
                self.sps = Some(nal);
                cursor += length;
            }
            if cursor >= extra.len() {
                return;
            }
            let pps_count = usize::from(extra[cursor]);
            cursor += 1;
            for _ in 0..pps_count {
                if cursor + 2 > extra.len() {
                    return;
                }
                let length = usize::from(u16::from_be_bytes([extra[cursor], extra[cursor + 1]]));
                cursor += 2;
                if cursor + length > extra.len() {
                    return;
                }
                let mut nal = Vec::with_capacity(4 + length);
                nal.extend_from_slice(&[0, 0, 0, 1]);
                nal.extend_from_slice(&extra[cursor..cursor + length]);
                self.pps = Some(nal);
                cursor += length;
            }
        }
    }

    pub fn normalize(&mut self, raw: &[u8], is_keyframe: bool) -> Vec<u8> {
        let annex_b = if has_annex_b_start(raw) {
            raw.to_vec()
        } else if let Some(nal_len) = self.avcc_nal_len {
            avcc_to_annex_b(raw, nal_len).unwrap_or_else(|| raw.to_vec())
        } else {
            raw.to_vec()
        };

        if !is_keyframe {
            return annex_b;
        }
        self.capture_annex_b(&annex_b);
        let nals = split_annex_b(&annex_b);
        let has_sps = nals.iter().any(|(nal_type, _, _)| *nal_type == 7);
        let has_pps = nals.iter().any(|(nal_type, _, _)| *nal_type == 8);
        if has_sps && has_pps {
            return annex_b;
        }
        let (Some(sps), Some(pps)) = (&self.sps, &self.pps) else {
            return annex_b;
        };
        if let Some(&(9, start, end)) = nals.first() {
            let mut out = Vec::with_capacity(annex_b.len() + sps.len() + pps.len());
            out.extend_from_slice(&annex_b[start..end]);
            out.extend_from_slice(sps);
            out.extend_from_slice(pps);
            out.extend_from_slice(&annex_b[end..]);
            out
        } else {
            let mut out = Vec::with_capacity(sps.len() + pps.len() + annex_b.len());
            out.extend_from_slice(sps);
            out.extend_from_slice(pps);
            out.extend_from_slice(&annex_b);
            out
        }
    }

    fn capture_annex_b(&mut self, data: &[u8]) {
        for (nal_type, start, end) in split_annex_b(data) {
            if nal_type == 7 {
                self.sps = Some(data[start..end].to_vec());
            } else if nal_type == 8 {
                self.pps = Some(data[start..end].to_vec());
            }
        }
    }
}

pub(crate) fn starts_with_aud(data: &[u8]) -> bool {
    let mut idx = 0usize;
    while idx < data.len() && data[idx] == 0 {
        idx += 1;
    }
    idx >= 2 && data.get(idx) == Some(&1) && (data.get(idx + 1).copied().unwrap_or(0) & 0x1f) == 9
}

fn has_annex_b_start(data: &[u8]) -> bool {
    (data.len() >= 3 && data[0] == 0 && data[1] == 0 && data[2] == 1)
        || (data.len() >= 4 && data[0] == 0 && data[1] == 0 && data[2] == 0 && data[3] == 1)
}

fn avcc_to_annex_b(raw: &[u8], nal_len: usize) -> Option<Vec<u8>> {
    if !(1..=4).contains(&nal_len) {
        return None;
    }
    let mut out = Vec::with_capacity(raw.len() + 16);
    let mut cursor = 0usize;
    while cursor + nal_len <= raw.len() {
        let mut length = 0usize;
        for byte in &raw[cursor..cursor + nal_len] {
            length = (length << 8) | usize::from(*byte);
        }
        cursor += nal_len;
        if length == 0 || cursor + length > raw.len() {
            return None;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&raw[cursor..cursor + length]);
        cursor += length;
    }
    (cursor == raw.len() && !out.is_empty()).then_some(out)
}

fn split_annex_b(data: &[u8]) -> Vec<(u8, usize, usize)> {
    let mut starts = Vec::new();
    let mut idx = 0usize;
    while idx + 2 < data.len() {
        if data[idx] == 0 && data[idx + 1] == 0 {
            if data[idx + 2] == 1 {
                starts.push((idx, 3usize));
                idx += 3;
                continue;
            }
            if idx + 3 < data.len() && data[idx + 2] == 0 && data[idx + 3] == 1 {
                starts.push((idx, 4usize));
                idx += 4;
                continue;
            }
        }
        idx += 1;
    }
    let mut nals = Vec::with_capacity(starts.len());
    for (pos, &(start, prefix)) in starts.iter().enumerate() {
        let end = starts
            .get(pos + 1)
            .map_or(data.len(), |&(next_start, _)| next_start);
        let nal_type = data.get(start + prefix).copied().unwrap_or(0) & 0x1f;
        nals.push((nal_type, start, end));
    }
    nals
}
