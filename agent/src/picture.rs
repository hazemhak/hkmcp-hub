//! Makes pictures smaller and packs them.
use crate::{
    capture::{self, Frame},
    shared::{Res, fail},
    win,
};
use fast_image_resize as fir;
use hkcua_protocol::{Image, Shot};
use std::time::Instant;

/// The size with the longest side at most `max`, or the same one.
pub fn fit(w: u32, h: u32, max: u32) -> (u32, u32) {
    let long = w.max(h);
    if max == 0 || long <= max {
        return (w, h);
    }
    let f = |n: u32| ((u64::from(n) * u64::from(max) + u64::from(long) / 2) / u64::from(long)).max(1) as u32;
    (f(w), f(h))
}
pub struct Scaler(fir::Resizer);
impl Scaler {
    pub fn new() -> Self {
        Self(fir::Resizer::new())
    }
    pub fn scale(&mut self, data: &[u8], from: (u32, u32), to: (u32, u32)) -> Option<Vec<u8>> {
        let src = fir::images::ImageRef::new(from.0, from.1, data, fir::PixelType::U8x4).ok()?;
        let mut dst = fir::images::Image::new(to.0, to.1, fir::PixelType::U8x4);
        // Text stays readable with this filter, and it is a fast one.
        let o = fir::ResizeOptions::new().use_alpha(false).resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Hamming));
        self.0.resize(&src, &mut dst, &o).ok()?;
        Some(dst.into_vec())
    }
}
pub fn jpeg(data: &[u8], w: u32, h: u32, quality: u8) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() / 16);
    jpeg_encoder::Encoder::new(&mut out, quality.clamp(20, 100)).encode(data, w as u16, h as u16, jpeg_encoder::ColorType::Bgra).ok()?;
    Some(out)
}
fn webp(data: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let rgb: Vec<u8> = data.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
    let mut out = vec![];
    image_webp::WebPEncoder::new(&mut out).encode(&rgb, w, h, image_webp::ColorType::Rgb8).ok()?;
    Some(out)
}
/// Two pictures with the same number are the same, for practical purposes.
pub fn hash(data: &[u8]) -> u64 {
    let mut h = 0x9E37_79B9_7F4A_7C15u64 ^ data.len() as u64;
    let (all, rest) = data.as_chunks::<8>();
    for b in all {
        h = (h ^ u64::from_le_bytes(*b)).wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        h ^= h >> 32;
    }
    rest.iter().for_each(|b| h = (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01B3));
    h
}

pub fn shot(s: &Shot) -> Res<Image> {
    let (f, capture_us) = if let Some(t) = &s.window {
        let Some(w) = win::by_title(t) else { return fail("not_found", format!("There is no window with \"{t}\" in its title.")) };
        capture::window(w)?
    } else if let Some([x, y, w, h]) = s.region {
        if w < 1 || h < 1 || w > 20_000 || h > 20_000 {
            return fail("invalid_request", "region is x, y, width and height in screen pixels");
        }
        capture::region(x, y, w as u32, h as u32)?
    } else {
        let front = win::front().map(win::area);
        // The monitor where the work is, when nobody asked for one.
        let m = s.monitor.or_else(|| {
            let r = front?;
            let (x, y) = (i32::midpoint(r.left, r.right), i32::midpoint(r.top, r.bottom));
            crate::sys::monitors().into_iter().find(|m| x >= m.x && x < m.x + m.width as i32 && y >= m.y && y < m.y + m.height as i32).map(|m| m.index)
        });
        capture::monitor(m.unwrap_or(0))?
    };
    pack(&f, s, capture_us)
}
pub fn pack(f: &Frame, s: &Shot, capture_us: u64) -> Res<Image> {
    let t = Instant::now();
    let hash = format!("{:016x}", hash(&f.data));
    let area = [f.x, f.y, f.w as i32, f.h as i32];
    let mut i = Image { area, hash, source: f.source.into(), capture_us, ..Image::default() };
    if s.unless.as_ref() == Some(&i.hash) {
        i.same = true;
        return Ok(i);
    }
    (i.width, i.height) = fit(f.w, f.h, s.max_side.unwrap_or(1280).min(8192));
    let small = if (i.width, i.height) == (f.w, f.h) { None } else { Scaler::new().scale(&f.data, (f.w, f.h), (i.width, i.height)) };
    let data = small.as_ref().unwrap_or(&f.data);
    let lossless = s.format.as_deref() == Some("webp");
    let out = if lossless { webp(data, i.width, i.height) } else { jpeg(data, i.width, i.height, s.quality.unwrap_or(70)) };
    let Some(out) = out else { return fail("failed", "The picture could not be packed.") };
    i.data = out;
    i.mime = if lossless { "image/webp" } else { "image/jpeg" }.into();
    i.encode_us = t.elapsed().as_micros() as u64;
    Ok(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_formats() {
        assert_eq!(fit(3840, 2160, 1280), (1280, 720));
        assert_eq!(fit(800, 600, 1280), (800, 600));
        assert_eq!(fit(1080, 1920, 1280), (720, 1280));
        let data: Vec<u8> = (0..200 * 100).flat_map(|i| [(i % 251) as u8, 10, 200, 255]).collect();
        let f = Frame { version: 1, x: 5, y: 6, w: 200, h: 100, data, source: "test" };
        let i = pack(&f, &Shot { max_side: Some(100), ..Shot::default() }, 1).unwrap();
        assert_eq!((i.width, i.height, i.area, &i.data[..2]), (100, 50, [5, 6, 200, 100], &[0xFF, 0xD8][..]));
        let again = pack(&f, &Shot { unless: Some(i.hash.clone()), ..Shot::default() }, 1).unwrap();
        assert!(again.same && again.data.is_empty());
        let w = pack(&f, &Shot { format: Some("webp".into()), ..Shot::default() }, 1).unwrap();
        assert_eq!(&w.data[8..12], b"WEBP");
    }

    #[test]
    fn a_full_screen_is_packed_quickly() {
        let data: Vec<u8> = (0..1920 * 1080u32).flat_map(|i| [(i / 7 % 256) as u8, (i / 1920 % 256) as u8, (i % 200) as u8, 255]).collect();
        let f = Frame { version: 1, x: 0, y: 0, w: 1920, h: 1080, data, source: "test" };
        let mut us: Vec<u64> = (0..10).map(|_| pack(&f, &Shot::default(), 1).unwrap().encode_us).collect();
        us.sort_unstable();
        println!("1920x1080 to 1280x720 JPEG: {} µs in the middle, {} µs at most", us[5], us[9]);
    }
}
