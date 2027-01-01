//! The MP4 file: H.264 from the graphics card if it can, and AAC.

use super::gpu::{Gpu, H, W};
use super::sound::RATE;
use std::path::Path;
use windows::Win32::Graphics::Direct3D11::D3D11_BIND_RENDER_TARGET;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{HSTRING, Interface, Result};

pub struct File {
    writer: IMFSinkWriter,
    samples: IMFVideoSampleAllocatorEx,
    video: u32,
    audio: Option<u32>,
    fps: u32,
}

fn attributes() -> Result<IMFAttributes> {
    let mut a = None;
    // SAFETY: valid out pointer.
    unsafe { MFCreateAttributes(&mut a, 6)? };
    a.ok_or_else(windows::core::Error::from_thread)
}

fn picture(kind: &windows::core::GUID, fps: u32) -> Result<IMFMediaType> {
    // SAFETY: plain COM calls.
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, kind)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, (W as u64) << 32 | H as u64)?;
        t.SetUINT64(&MF_MT_FRAME_RATE, (fps as u64) << 32 | 1)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        // Without these, players guess, and reds turn orange.
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(t)
    }
}

fn sound(kind: &windows::core::GUID, bytes_per_second: u32) -> Result<IMFMediaType> {
    // SAFETY: plain COM calls.
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, kind)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_second)?;
        Ok(t)
    }
}

impl File {
    pub fn create(g: &Gpu, path: &Path, fps: u32, bits: u32, with_sound: bool) -> Result<File> {
        // SAFETY: plain COM calls.
        unsafe {
            let a = attributes()?;
            a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            a.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            a.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &g.manager)?;
            a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &a)?;

            let out = picture(&MFVideoFormat_H264, fps)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bits)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            out.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, fps)?; // easy to cut and to scrub through
            let video = writer.AddStream(&out)?;
            let raw = picture(&MFVideoFormat_NV12, fps)?;
            writer.SetInputMediaType(video, &raw, None)?;
            let audio = if with_sound {
                let i = writer.AddStream(&sound(&MFAudioFormat_AAC, 24_000)?)?; // 192 kbit/s
                let t = sound(&MFAudioFormat_PCM, RATE * 4)?;
                t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
                writer.SetInputMediaType(i, &t, None)?;
                Some(i)
            } else {
                None
            };

            let mut samples: Option<IMFVideoSampleAllocatorEx> = None;
            MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut samples as *mut _ as *mut _)?;
            let samples = samples.ok_or_else(windows::core::Error::from_thread)?;
            samples.SetDirectXManager(&g.manager)?;
            let a = attributes()?;
            a.SetUINT32(&MF_SA_D3D11_BINDFLAGS, D3D11_BIND_RENDER_TARGET.0 as u32)?;
            a.SetUINT32(&MF_SA_BUFFERS_PER_SAMPLE, 1)?;
            samples.InitializeSampleAllocatorEx(4, 16, &a, &raw)?;
            writer.BeginWriting()?;
            Ok(File { writer, samples, video, audio, fps })
        }
    }

    /// Writes the composed picture as number `n`. Returns `false` if the encoder is too far behind.
    pub fn picture(&self, g: &Gpu, n: i64) -> Result<bool> {
        // SAFETY: plain COM calls.
        unsafe {
            let Ok(s) = self.samples.AllocateSample() else { return Ok(false) };
            g.convert(&s)?;
            // A fresh buffer claims to be empty, and the writer believes it.
            let b = s.GetBufferByIndex(0)?;
            b.SetCurrentLength(b.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
            let at = |n: i64| n * 10_000_000 / self.fps as i64;
            s.SetSampleTime(at(n))?;
            s.SetSampleDuration(at(n + 1) - at(n))?;
            self.writer.WriteSample(self.video, &s)?;
            Ok(true)
        }
    }

    /// Writes stereo sound that begins with frame `first`.
    pub fn sound(&self, first: i64, data: &[i16]) -> Result<()> {
        let Some(i) = self.audio else { return Ok(()) };
        // SAFETY: the buffer is as large as the data copied into it.
        unsafe {
            let bytes = size_of_val(data) as u32;
            let b = MFCreateMemoryBuffer(bytes)?;
            let mut p = std::ptr::null_mut();
            b.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr() as *const u8, p, bytes as usize);
            b.Unlock()?;
            b.SetCurrentLength(bytes)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&b)?;
            let at = |n: i64| n * 10_000_000 / RATE as i64;
            s.SetSampleTime(at(first))?;
            s.SetSampleDuration(at(first + data.len() as i64 / 2) - at(first))?;
            self.writer.WriteSample(i, &s)
        }
    }

    /// Until this has happened, the file cannot be played.
    pub fn finish(self) -> Result<()> {
        // SAFETY: plain COM call.
        unsafe { self.writer.Finalize() }
    }
}
