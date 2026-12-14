//! Video encoder abstraction.
//!
//! Two implementations:
//! - [`SoftwareEncoder`]: OpenH264 software H.264. Works on any
//!   machine; used to validate the pipeline on development hardware.
//! - [`NvencEncoder`]: NVIDIA NVENC hardware encoder, fed directly
//!   from captured D3D11 textures (zero-copy GPU-to-GPU). Loaded at
//!   runtime so the binary runs on machines without NVIDIA support.

use std::time::Instant;

/// Encoded access unit, ready for the network.
pub struct EncodedPacket {
    pub data: Vec<u8>,
    /// True for decodable-on-own frames (IDR / keyframe).
    pub is_keyframe: bool,
    /// Capture timestamp of the source frame.
    pub captured_at: Instant,
}

/// Configuration shared by both encoder implementations.
#[derive(Clone, Debug)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Target bits per second.
    pub bitrate_bps: u32,
    /// 0 = fastest, 100 = best quality.
    pub quality: u32,
    /// Low-latency mode: no B-frames, no lookahead.
    pub low_latency: bool,
}

impl Default for EncoderConfig {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_bps: 20_000_000,
            quality: 60,
            low_latency: true,
        }
    }
}

/// An H.264 encoder producing self-contained packets.
pub trait FrameEncoder: Send {
    /// Encode one BGRA frame (row-major, tightly packed).
    fn encode_bgra(
        &mut self,
        bgra: &[u8],
        captured_at: Instant,
    ) -> Result<Vec<EncodedPacket>, String>;

    /// Force the next encoded frame to be a keyframe.
    fn force_keyframe(&mut self);
}

mod software;
pub use software::SoftwareEncoder;
