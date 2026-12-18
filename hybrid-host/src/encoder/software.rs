//! Software H.264 encoder (OpenH264). Development fallback for
//! machines without NVIDIA hardware; also proves the pipeline
//! end-to-end before the NVENC path is validated on the gaming PC.

use std::time::Instant;

use super::{EncodedPacket, EncoderConfig, FrameEncoder};
use openh264::encoder::{Encoder, EncoderConfig as Oh264Config};
use openh264::formats::BgraSliceU8;
use openh264::OpenH264API;

pub struct SoftwareEncoder {
    encoder: Encoder,
    width: u32,
    height: u32,
}

impl SoftwareEncoder {
    pub fn new(config: &EncoderConfig) -> Result<Self, String> {
        let oh264 = Oh264Config::new()
            .bitrate(openh264::encoder::BitRate::from_bps(config.bitrate_bps))
            .max_frame_rate(openh264::encoder::FrameRate::from_hz(config.fps as f32))
            .usage_type(openh264::encoder::UsageType::ScreenContentRealTime)
            .rate_control_mode(openh264::encoder::RateControlMode::Bitrate);
        let encoder = Encoder::with_api_config(OpenH264API::from_source(), oh264)
            .map_err(|e| format!("openh264 init: {e}"))?;
        Ok(Self {
            encoder,
            width: config.width,
            height: config.height,
        })
    }
}

impl FrameEncoder for SoftwareEncoder {
    fn encode_bgra(
        &mut self,
        bgra: &[u8],
        captured_at: Instant,
    ) -> Result<Vec<EncodedPacket>, String> {
        let w = self.width as usize;
        let h = self.height as usize;
        let expected = w * h * 4;
        if bgra.len() < expected {
            return Err(format!("frame too small: {} < {}", bgra.len(), expected));
        }

        let source = openh264::formats::YUVBuffer::from_bgra8_source(BgraSliceU8::new(
            &bgra[..expected],
            (w, h),
        ));
        let bitstream = self
            .encoder
            .encode(&source)
            .map_err(|e| format!("encode: {e}"))?;

        // A bitstream of zero layers means the encoder skipped this
        // frame (VBV timing); not an error.
        if bitstream.num_layers() == 0 {
            return Ok(vec![]);
        }

        let frame_type = bitstream.frame_type();
        let is_keyframe = matches!(frame_type, openh264::encoder::FrameType::IDR);

        let data = bitstream.to_vec();
        if data.is_empty() {
            return Ok(vec![]);
        }

        Ok(vec![EncodedPacket {
            data,
            is_keyframe,
            captured_at,
        }])
    }

    fn force_keyframe(&mut self) {
        self.encoder.force_intra_frame();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn software_baseline_emits_decodable_h264() {
        let config = EncoderConfig {
            width: 64,
            height: 48,
            ..EncoderConfig::default()
        };
        let mut encoder = SoftwareEncoder::new(&config).unwrap();
        let packets = encoder
            .encode_bgra(&vec![128; 64 * 48 * 4], Instant::now())
            .unwrap();
        let mut decoder = openh264::decoder::Decoder::new().unwrap();
        use openh264::formats::YUVSource;
        let decoded = decoder.decode(&packets[0].data).unwrap().unwrap();
        assert_eq!(decoded.dimensions(), (64, 48));
    }
}
