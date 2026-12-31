//! Sample preview and original JPEGs away from the UI, socket and control tasks.
//! A busy feed skips analysis. No work queue or periodic timer is needed.
use super::Frame;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use uuid::Uuid;
use zune_jpeg::{
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
    JpegDecoder, JpegScale,
};

const INTERVAL: Duration = Duration::from_millis(450);
const MAX_GAP: Duration = Duration::from_millis(1200);
type Pixels = [u8; 20 * 15];

fn thumbnail(jpeg: &[u8]) -> Option<Pixels> {
    let opts = DecoderOptions::default()
        .set_max_width(320)
        .set_max_height(240)
        .set_strict_mode(true)
        .jpeg_set_max_scans(1)
        .jpeg_set_scale(JpegScale::Eighth)
        .jpeg_set_out_colorspace(ColorSpace::Luma);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), opts);
    decoder.decode_headers().ok()?;
    // Compare the same spatial cells across all three Kiosk profiles.
    // Average reduced-IDCT luma only, without decoding full RGB images.
    let block = match decoder.dimensions()? {
        (320, 240) => 2,
        (240, 180) => {
            decoder.set_options(opts.jpeg_set_scale(JpegScale::Quarter));
            3
        }
        (160, 120) => 1,
        _ => return None,
    };
    let width = 20 * block;
    if decoder.output_dimensions()? != (width, 15 * block) {
        return None;
    }
    let mut scratch = [0; 60 * 45];
    decoder
        .decode_into(&mut scratch[..width * 15 * block])
        .ok()?;
    let mut pixels = [0; 20 * 15];
    for (i, pixel) in pixels.iter_mut().enumerate() {
        let start = ((i / 20) * width + i % 20) * block;
        let mut sum = 0usize;
        for y in 0..block {
            let row = start + y * width;
            for &luma in &scratch[row..row + block] {
                sum += usize::from(luma);
            }
        }
        *pixel = (sum / (block * block)) as u8;
    }
    Some(pixels)
}

#[derive(Default)]
pub(super) struct Scene {
    reference: Option<(Pixels, Instant)>,
    last: Option<(Uuid, Instant)>,
    next: Option<Instant>,
    pending: Option<oneshot::Receiver<(Uuid, Instant, Option<Pixels>)>>,
}

impl Scene {
    fn update(&mut self, id: Uuid, at: Instant, pixels: Option<Pixels>) {
        if let Some(pixels) = pixels {
            // Compare against the last change so slow movement accumulates.
            // About 3 percent of the luma samples must change by over 20.
            if self.reference.as_ref().is_none_or(|(old, _)| {
                old.iter()
                    .zip(&pixels)
                    .filter(|(a, b)| a.abs_diff(**b) > 20)
                    .nth(9)
                    .is_some()
            }) {
                self.reference = Some((pixels, at));
            }
            self.last = Some((id, at));
        } else {
            self.reference = None;
            self.last = None;
        }
    }

    pub(super) fn observe(&mut self, frame: &Frame) -> bool {
        let at = frame.captured;
        if let Some(rx) = &mut self.pending {
            match rx.try_recv() {
                Ok((id, stamp, pixels)) => {
                    self.pending = None;
                    self.update(id, stamp, pixels);
                }
                Err(oneshot::error::TryRecvError::Closed) => *self = Self::default(),
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }
        if self
            .last
            .is_some_and(|(_, t)| at.saturating_duration_since(t) > MAX_GAP)
        {
            self.reference = None;
            self.last = None;
        }
        if frame.previous_ms.is_none()
            && self.pending.is_none()
            && self.next.is_none_or(|t| t <= at)
        {
            self.next = Some(at + INTERVAL);
            let id = frame.id;
            if self.last.is_some_and(|(last, _)| last == id) {
                self.last = Some((id, at));
            } else {
                let (tx, rx) = oneshot::channel();
                self.pending = Some(rx);
                let jpeg = frame.jpeg.clone();
                tokio::task::spawn_blocking(move || {
                    if !tx.is_closed() && at.elapsed() < Duration::from_millis(500) {
                        let _ = tx.send((id, at, thumbnail(&jpeg)));
                    }
                });
            }
        }
        self.reference.as_ref().is_some_and(|(_, start)| {
            at.saturating_duration_since(*start) >= Duration::from_secs(2)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_changes_keep_a_stationary_reference_until_motion() {
        use jpeg_encoder::{ColorType, Encoder};
        let mut scene = Scene::default();
        let now = Instant::now();
        for (i, (w, h, quality)) in [
            (320, 240, 80),
            (240, 180, 32),
            (160, 120, 24),
            (320, 240, 80),
            (240, 180, 32),
            (160, 120, 24),
        ]
        .into_iter()
        .enumerate()
        {
            let mut rgb = Vec::new();
            for y in 0..h {
                for x in 0..w {
                    let bright = (x >= w / 2) ^ (y >= h / 2) ^ (i == 5);
                    rgb.extend([if bright { 190 } else { 50 }; 3]);
                }
            }
            let mut bytes = Vec::new();
            Encoder::new(&mut bytes, quality)
                .encode(&rgb, w, h, ColorType::Rgb)
                .unwrap();
            let at = now + Duration::from_millis(i as u64 * 500);
            scene.update(Uuid::new_v4(), at, thumbnail(&bytes));
            assert_eq!(
                scene.reference.as_ref().unwrap().1,
                if i == 5 { at } else { now }
            );
        }
    }

    #[test]
    fn motion_accumulates_but_noise_and_a_failed_decode_do_not_mark_motion_as_quiet() {
        let mut scene = Scene::default();
        let now = Instant::now();
        let id = Uuid::new_v4();
        scene.update(id, now, Some([20; 20 * 15]));
        let mut pixels = [35; 20 * 15];
        pixels[0] = 255;
        scene.update(id, now + INTERVAL, Some(pixels));
        assert_eq!(scene.reference.as_ref().unwrap().1, now);
        scene.update(id, now + INTERVAL * 2, Some([42; 20 * 15]));
        assert_eq!(scene.reference.as_ref().unwrap().1, now + INTERVAL * 2);
        scene.update(id, now + INTERVAL * 3, thumbnail(&[255, 216, 255, 217]));
        assert!(scene.reference.is_none());
    }
}
