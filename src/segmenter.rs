use crate::ts_mux::{
    AudioFormat, BLACK_H264_IDR_160X90, MuxSample, ParamSets, SampleKind, TsMuxer,
};

const TARGET_SEGMENT_US: u64 = 1_000_000;
const MIN_VIDEO_SEGMENT_US: u64 = 400_000;
const MAX_SEGMENT_US: u64 = 4_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureMode {
    Video,
    AudioOnly,
    AudioOnlyPure,
}

#[derive(Debug, Clone)]
pub struct ReadySegment {
    pub duration_ms: u32,
    pub ts_bytes: Vec<u8>,
}

pub struct Segmenter {
    mode: CaptureMode,
    muxer: TsMuxer,
    param_sets: ParamSets,
    base_dts_us: Option<i64>,
    segment_start_us: Option<u64>,
    last_video_dts_us: u64,
    last_audio_dts_us: u64,
    seen_first_keyframe: bool,
    pending: Vec<MuxSample>,
}

impl Segmenter {
    pub fn new(mode: CaptureMode, audio: AudioFormat) -> Self {
        let muxer = match mode {
            CaptureMode::AudioOnlyPure => TsMuxer::new_audio_only(audio),
            CaptureMode::Video | CaptureMode::AudioOnly => TsMuxer::new(Some(audio)),
        };
        Self {
            mode,
            muxer,
            param_sets: ParamSets::default(),
            base_dts_us: None,
            segment_start_us: None,
            last_video_dts_us: 0,
            last_audio_dts_us: 0,
            seen_first_keyframe: mode != CaptureMode::Video,
            pending: Vec::with_capacity(128),
        }
    }

    pub fn set_audio_format(&mut self, format: AudioFormat) {
        self.muxer.set_audio_format(Some(format));
    }

    pub fn load_video_extra_data(&mut self, extra: &[u8]) {
        self.param_sets.load_extra_data(extra);
    }

    pub fn push_video(
        &mut self,
        pts_raw: i64,
        dts_raw: i64,
        timebase_num: i32,
        timebase_den: i32,
        is_keyframe: bool,
        data: &[u8],
    ) -> Option<ReadySegment> {
        if self.mode != CaptureMode::Video || data.is_empty() {
            return None;
        }
        if !self.seen_first_keyframe {
            if !is_keyframe {
                return None;
            }
            self.seen_first_keyframe = true;
        }

        let (pts_us, dts_us) = self.normalize_ts(pts_raw, dts_raw, timebase_num, timebase_den);
        let normalized = self.param_sets.normalize(data, is_keyframe);
        let mut ready = None;

        if is_keyframe
            && let Some(start_us) = self.segment_start_us
            && !self.pending.is_empty()
            && dts_us.saturating_sub(start_us) >= MIN_VIDEO_SEGMENT_US
        {
            ready = self.flush_internal(dts_us);
        }

        if self.segment_start_us.is_none() {
            self.segment_start_us = Some(dts_us);
        }
        self.last_video_dts_us = self.last_video_dts_us.max(dts_us);
        self.pending.push(MuxSample {
            kind: SampleKind::Video,
            pts_us,
            dts_us,
            data: normalized,
            is_keyframe,
        });

        if ready.is_none()
            && let Some(start_us) = self.segment_start_us
            && dts_us.saturating_sub(start_us) >= MAX_SEGMENT_US
        {
            ready = self.flush_internal(dts_us);
        }
        ready
    }

    pub fn push_audio(
        &mut self,
        pts_raw: i64,
        dts_raw: i64,
        timebase_num: i32,
        timebase_den: i32,
        data: &[u8],
    ) -> Option<ReadySegment> {
        if data.is_empty() {
            return None;
        }
        if self.mode == CaptureMode::Video && !self.seen_first_keyframe {
            return None;
        }
        let (pts_us, dts_us) = self.normalize_ts(pts_raw, dts_raw, timebase_num, timebase_den);
        let mut ready = None;

        if self.mode != CaptureMode::Video
            && let Some(start_us) = self.segment_start_us
            && !self.pending.is_empty()
            && dts_us.saturating_sub(start_us) >= TARGET_SEGMENT_US
        {
            ready = self.flush_internal(dts_us);
        }

        if self.segment_start_us.is_none() {
            self.segment_start_us = Some(dts_us);
        }
        self.last_audio_dts_us = self.last_audio_dts_us.max(dts_us);
        self.pending.push(MuxSample {
            kind: SampleKind::Audio,
            pts_us,
            dts_us,
            data: data.to_vec(),
            is_keyframe: false,
        });
        ready
    }

    pub fn flush(&mut self) -> Option<ReadySegment> {
        let end_us = self.last_video_dts_us.max(self.last_audio_dts_us);
        self.flush_internal(end_us.saturating_add(33_333))
    }

    fn flush_internal(&mut self, end_us: u64) -> Option<ReadySegment> {
        let start_us = self.segment_start_us.take()?;
        if self.pending.is_empty() {
            return None;
        }
        let mut samples = std::mem::take(&mut self.pending);
        let duration_us = end_us.saturating_sub(start_us).clamp(100_000, 9_500_000);
        if self.mode == CaptureMode::AudioOnly {
            let step_us = 41_667u64;
            let count = (duration_us / step_us).max(1);
            let mut cursor = start_us;
            for _ in 0..count {
                samples.push(MuxSample {
                    kind: SampleKind::Video,
                    pts_us: cursor,
                    dts_us: cursor,
                    data: BLACK_H264_IDR_160X90.to_vec(),
                    is_keyframe: true,
                });
                cursor = cursor.saturating_add(step_us);
            }
        }
        let duration_ms = u32::try_from(duration_us / 1_000).unwrap_or(1_000).max(100);
        let ts_bytes = self.muxer.segment(&samples);
        Some(ReadySegment {
            duration_ms,
            ts_bytes,
        })
    }

    fn normalize_ts(
        &mut self,
        pts_raw: i64,
        dts_raw: i64,
        timebase_num: i32,
        timebase_den: i32,
    ) -> (u64, u64) {
        let pts_abs = raw_to_us(pts_raw, timebase_num, timebase_den);
        let dts_abs = raw_to_us(dts_raw, timebase_num, timebase_den).min(pts_abs);
        let base = *self.base_dts_us.get_or_insert(dts_abs);
        let dts_rel = u64::try_from(dts_abs.saturating_sub(base).max(0)).unwrap_or(0);
        let pts_rel = u64::try_from(pts_abs.saturating_sub(base).max(0)).unwrap_or(dts_rel);
        (pts_rel.max(dts_rel), dts_rel)
    }
}

fn raw_to_us(value: i64, num: i32, den: i32) -> i64 {
    if den <= 0 || num <= 0 {
        return value;
    }
    let scaled = i128::from(value) * 1_000_000 * i128::from(num) / i128::from(den);
    i64::try_from(scaled).unwrap_or(0)
}
