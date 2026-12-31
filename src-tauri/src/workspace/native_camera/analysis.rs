//! Sample original JPEGs away from the UI, socket and control tasks.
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
type Pixels = [u8; 40 * 30];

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
    if decoder.dimensions()? != (320, 240) || decoder.output_dimensions()? != (40, 30) {
        return None;
    }
    let mut pixels = [0; 1200];
    decoder.decode_into(&mut pixels).ok()?;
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
                    .nth(37)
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
    fn motion_accumulates_but_noise_and_a_failed_decode_do_not_mark_motion_as_quiet() {
        let mut scene = Scene::default();
        let now = Instant::now();
        let id = Uuid::new_v4();
        scene.update(id, now, Some([20; 1200]));
        let mut pixels = [35; 1200];
        pixels[0] = 255;
        scene.update(id, now + INTERVAL, Some(pixels));
        assert_eq!(scene.reference.as_ref().unwrap().1, now);
        scene.update(id, now + INTERVAL * 2, Some([42; 1200]));
        assert_eq!(scene.reference.as_ref().unwrap().1, now + INTERVAL * 2);
        scene.update(id, now + INTERVAL * 3, thumbnail(&[255, 216, 255, 217]));
        assert!(scene.reference.is_none());
    }
}
