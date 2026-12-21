//! Lock-free multi-reader interleaved float32 PCM broadcast ring buffer over shared memory.
//! Never allocate `AudioRingRegion` on the stack — always map and initialize in place.

use crate::win32_ipc::MappedView;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const AUDIO_RING_MAGIC: u32 = 0x414E_4D4C; // "LMNA"
pub const AUDIO_RING_VERSION: u32 = 1;
pub const AUDIO_RING_FRAMES: usize = 65_536;
pub const MAX_AUDIO_CHANNELS: usize = 8;

#[repr(C, align(64))]
pub struct AudioRingHeader {
    pub magic: u32,
    pub version: u32,
    pub sample_rate: u32,
    pub channels: u32,
    pub ring_frames: u32,
    pub _pad: u32,
    pub write_cursor_frames: u64,
    pub last_timestamp_ns: u64,
    pub _reserved: [u8; 24],
}

pub const AUDIO_RING_BYTES: usize =
    std::mem::size_of::<AudioRingHeader>() + AUDIO_RING_FRAMES * MAX_AUDIO_CHANNELS * 4;

pub struct AudioRingWriter {
    view: MappedView,
    sample_rate: u32,
    channels: u32,
}

impl AudioRingWriter {
    pub fn create(name: &str, sample_rate: u32, channels: u32) -> Option<Self> {
        let ch = channels.clamp(1, MAX_AUDIO_CHANNELS as u32);
        let (view, _) = MappedView::create_rw_w(name, AUDIO_RING_BYTES)?;
        unsafe {
            let hdr = view.ptr as *mut AudioRingHeader;
            std::ptr::write_bytes(hdr.cast::<u8>(), 0, std::mem::size_of::<AudioRingHeader>());
            std::ptr::addr_of_mut!((*hdr).magic).write(AUDIO_RING_MAGIC);
            std::ptr::addr_of_mut!((*hdr).version).write(AUDIO_RING_VERSION);
            std::ptr::addr_of_mut!((*hdr).sample_rate).write(sample_rate);
            std::ptr::addr_of_mut!((*hdr).channels).write(ch);
            std::ptr::addr_of_mut!((*hdr).ring_frames).write(AUDIO_RING_FRAMES as u32);
        }
        Some(Self {
            view,
            sample_rate,
            channels: ch,
        })
    }

    pub fn matches(&self, sample_rate: u32, channels: u32) -> bool {
        self.sample_rate == sample_rate && self.channels == channels
    }

    /// Writes interleaved `f32` PCM frames without locking.
    pub fn push(&mut self, interleaved_f32: &[f32], timestamp_ns: u64) {
        let ch = self.channels as usize;
        if ch == 0 {
            return;
        }
        let frames = interleaved_f32.len() / ch;
        if frames == 0 {
            return;
        }
        unsafe {
            let hdr = self.view.ptr as *mut AudioRingHeader;
            let samples_base = self
                .view
                .ptr
                .add(std::mem::size_of::<AudioRingHeader>())
                .cast::<f32>();
            let cursor_atomic =
                &*(std::ptr::addr_of!((*hdr).write_cursor_frames) as *const AtomicU64);
            let ts_atomic = &*(std::ptr::addr_of!((*hdr).last_timestamp_ns) as *const AtomicU64);
            let start_frame = cursor_atomic.load(Ordering::Relaxed);

            // Only copy up to AUDIO_RING_FRAMES if caller sends an oversized chunk.
            let take_frames = frames.min(AUDIO_RING_FRAMES);
            let skip_frames = frames - take_frames;
            let src = &interleaved_f32[skip_frames * ch..];

            let stride = MAX_AUDIO_CHANNELS;
            for f in 0..take_frames {
                let slot = ((start_frame + f as u64) as usize) % AUDIO_RING_FRAMES;
                let dst_ptr = samples_base.add(slot * stride);
                let src_frame = &src[f * ch..(f + 1) * ch];
                std::ptr::copy_nonoverlapping(src_frame.as_ptr(), dst_ptr, ch);
            }
            ts_atomic.store(timestamp_ns, Ordering::Release);
            cursor_atomic.store(start_frame.wrapping_add(frames as u64), Ordering::Release);
        }
    }
}

pub struct AudioRingReader {
    view: MappedView,
    read_cursor: Option<u64>,
    sample_rate: u32,
    channels: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioChunkMeta {
    pub sample_rate: u32,
    pub channels: u32,
    pub frames: usize,
    pub timestamp_ns: u64,
}

impl AudioRingReader {
    pub fn open(name: &str) -> Option<Self> {
        let view = MappedView::open_w(name, false, AUDIO_RING_BYTES)?;
        if view.size < AUDIO_RING_BYTES {
            return None;
        }
        unsafe {
            let hdr = view.ptr as *const AudioRingHeader;
            if std::ptr::addr_of!((*hdr).magic).read() != AUDIO_RING_MAGIC
                || std::ptr::addr_of!((*hdr).version).read() != AUDIO_RING_VERSION
            {
                return None;
            }
            let sr = (&*(std::ptr::addr_of!((*hdr).sample_rate) as *const AtomicU32))
                .load(Ordering::Acquire);
            let ch = (&*(std::ptr::addr_of!((*hdr).channels) as *const AtomicU32))
                .load(Ordering::Acquire);
            if sr == 0 || ch == 0 || ch as usize > MAX_AUDIO_CHANNELS {
                return None;
            }
            Some(Self {
                view,
                read_cursor: None,
                sample_rate: sr,
                channels: ch,
            })
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> u32 {
        self.channels
    }

    /// Reads newly available interleaved frames into `out` (appended after clearing `out`).
    /// Never blocks; multiple independent readers receive identical samples.
    pub fn read_available(
        &mut self,
        out: &mut Vec<f32>,
        max_frames: usize,
    ) -> Option<AudioChunkMeta> {
        out.clear();
        unsafe {
            let hdr = self.view.ptr as *const AudioRingHeader;
            let cursor_atomic =
                &*(std::ptr::addr_of!((*hdr).write_cursor_frames) as *const AtomicU64);
            let ts_atomic = &*(std::ptr::addr_of!((*hdr).last_timestamp_ns) as *const AtomicU64);
            let write_cursor = cursor_atomic.load(Ordering::Acquire);
            let ts = ts_atomic.load(Ordering::Acquire);

            let mut read_cursor = match self.read_cursor {
                None => write_cursor.saturating_sub(1024),
                Some(c) => {
                    // Resync if overrun past half the ring.
                    if write_cursor.wrapping_sub(c) > (AUDIO_RING_FRAMES as u64 / 2) {
                        write_cursor.saturating_sub(1024)
                    } else {
                        c
                    }
                }
            };
            if write_cursor <= read_cursor {
                self.read_cursor = Some(write_cursor);
                return None;
            }
            let avail = (write_cursor - read_cursor) as usize;
            let take = avail.min(max_frames.max(1));
            let ch = self.channels as usize;
            out.resize(take * ch, 0.0);

            let samples_base = self
                .view
                .ptr
                .add(std::mem::size_of::<AudioRingHeader>())
                .cast::<f32>();
            for f in 0..take {
                let slot = ((read_cursor + f as u64) as usize) % AUDIO_RING_FRAMES;
                let src_ptr = samples_base.add(slot * MAX_AUDIO_CHANNELS);
                let dst_slice = &mut out[f * ch..(f + 1) * ch];
                std::ptr::copy_nonoverlapping(src_ptr, dst_slice.as_mut_ptr(), ch);
            }
            read_cursor += take as u64;
            self.read_cursor = Some(read_cursor);
            Some(AudioChunkMeta {
                sample_rate: self.sample_rate,
                channels: self.channels,
                frames: take,
                timestamp_ns: ts,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_ring_multi_reader_and_overrun_resync() {
        let name = format!(r"Local\Laminar_AudioTest_{}", std::process::id());
        let mut writer = AudioRingWriter::create(&name, 48_000, 2).expect("create writer");
        let mut r1 = AudioRingReader::open(&name).expect("open r1");
        let mut r2 = AudioRingReader::open(&name).expect("open r2");

        // Prime readers so cursor sits at 0.
        let mut buf1 = Vec::new();
        let mut buf2 = Vec::new();
        assert!(r1.read_available(&mut buf1, 4096).is_none());
        assert!(r2.read_available(&mut buf2, 4096).is_none());

        let mut samples = Vec::with_capacity(512 * 2);
        for i in 0..512 {
            samples.push(i as f32 * 0.001);
            samples.push(-(i as f32 * 0.001));
        }
        writer.push(&samples, 123_456);

        let m1 = r1.read_available(&mut buf1, 4096).expect("r1 data");
        let m2 = r2.read_available(&mut buf2, 4096).expect("r2 data");
        assert_eq!(m1.frames, 512);
        assert_eq!(m2.frames, 512);
        assert_eq!(m1.timestamp_ns, 123_456);
        assert_eq!(buf1, samples);
        assert_eq!(buf2, samples);

        // Overrun past half the ring forces clean resync without panic.
        let chunk = vec![0.25f32; 4096 * 2];
        for _ in 0..10 {
            writer.push(&chunk, 999);
        }
        let m_resync = r1.read_available(&mut buf1, 2048).expect("resync read");
        assert!(m_resync.frames > 0 && m_resync.frames <= 2048);
    }
}
