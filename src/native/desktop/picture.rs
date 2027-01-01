//! Finds what changed on a desktop and packs it for the browser.
//!
//! Text and windows go over exactly as they are. Photos and video go over as JPEG first and again in better quality once
//! they stand still, so that moving pictures stay quick on slow connections.
use std::time::{Duration, Instant};

/// The screen is compared and sent in squares of this size.
const TILE: usize = 64;
/// The largest piece, so that several processors can pack one picture.
const WIDE: usize = 512;
const HIGH: usize = 256;
/// How long a picture stands still before it is sent in better quality.
const STILL: Duration = Duration::from_millis(500);
/// Better pictures that go over at once, in pixels.
const POLISH: usize = 1 << 19;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Exact = 0,
    Quick = 1,
    Fine = 2,
}

/// A part of the screen that is ready to be packed.
pub struct Piece {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub kind: Kind,
    rgb: Vec<u8>,
}

/// What the browser shows, and what it still has to get.
pub struct Screen {
    pub w: usize,
    pub h: usize,
    cols: usize,
    shown: Vec<u8>,
    dirty: Vec<bool>,
    /// Since when a square shows a JPEG that could be better.
    rough: Vec<Option<Instant>>,
    /// The browser has nothing yet, so the comparison must not skip anything.
    empty: bool,
}

impl Screen {
    pub fn new(w: usize, h: usize) -> Self {
        let cols = w.div_ceil(TILE);
        let n = cols * h.div_ceil(TILE);
        Self { w, h, cols, shown: vec![0; w * h * 4], dirty: vec![true; n], rough: vec![None; n], empty: true }
    }
    /// The edges are the last changed pixels.
    pub fn touch(&mut self, left: usize, top: usize, right: usize, bottom: usize) {
        if self.w == 0 || self.h == 0 {
            return;
        }
        for r in top / TILE..=bottom.min(self.h - 1) / TILE {
            for c in left / TILE..=right.min(self.w - 1) / TILE {
                self.dirty[r * self.cols + c] = true;
            }
        }
    }
    pub fn waiting(&self) -> bool {
        self.dirty.contains(&true)
    }
    /// When the next picture that stands still may be sent again.
    pub fn polish_at(&self) -> Option<Instant> {
        self.rough.iter().flatten().min().map(|t| *t + STILL)
    }
    fn tile(&self, i: usize) -> (usize, usize, usize, usize) {
        let (x, y) = (i % self.cols * TILE, i / self.cols * TILE);
        (x, y, TILE.min(self.w - x), TILE.min(self.h - y))
    }

    /// Takes what changed in `now`, which holds four bytes for each pixel.
    pub fn take(&mut self, now: &[u8]) -> Vec<Piece> {
        let mut want: Vec<Option<Kind>> = vec![None; self.dirty.len()];
        let at = Instant::now();
        for (i, want) in want.iter_mut().enumerate() {
            if !std::mem::take(&mut self.dirty[i]) {
                continue;
            }
            let (x, y, w, h) = self.tile(i);
            let (mut same, mut flat) = (true, 0);
            for row in y..y + h {
                let (a, b) = ((row * self.w + x) * 4, (row * self.w + x + w) * 4);
                let line = &now[a..b];
                if self.empty || self.shown[a..b] != *line {
                    same = false;
                    self.shown[a..b].copy_from_slice(line);
                }
                // Text and windows repeat the pixel before them, photos do not.
                flat += line.as_chunks::<4>().0.iter().zip(line[4..].as_chunks::<4>().0).filter(|(p, q)| p[..3] == q[..3]).count();
            }
            if !same {
                let exact = flat * 5 >= w * h * 2;
                self.rough[i] = (!exact).then_some(at);
                *want = Some(if exact { Kind::Exact } else { Kind::Quick });
            }
        }
        self.empty = false;
        self.pieces(now, want)
    }
    /// Takes a part of what stands still and could look better.
    pub fn polish(&mut self, now: &[u8]) -> Vec<Piece> {
        let mut left = POLISH;
        let at = Instant::now();
        let mut want = vec![None; self.dirty.len()];
        for (i, want) in want.iter_mut().enumerate() {
            if left < TILE * TILE {
                break;
            }
            if !self.dirty[i] && self.rough[i].is_some_and(|t| at.duration_since(t) >= STILL) {
                self.rough[i] = None;
                left -= TILE * TILE;
                *want = Some(Kind::Fine);
            }
        }
        self.pieces(now, want)
    }

    /// Joins neighbours of one kind to larger pieces, which pack better.
    fn pieces(&self, now: &[u8], mut want: Vec<Option<Kind>>) -> Vec<Piece> {
        let rows = self.h.div_ceil(TILE);
        let mut out = vec![];
        for r in 0..rows {
            for c in 0..self.cols {
                let Some(kind) = want[r * self.cols + c] else { continue };
                let mut wide = 1;
                while c + wide < self.cols && wide < WIDE / TILE && want[r * self.cols + c + wide] == Some(kind) {
                    wide += 1;
                }
                let mut high = 1;
                while r + high < rows && high < HIGH / TILE && (c..c + wide).all(|c| want[(r + high) * self.cols + c] == Some(kind)) {
                    high += 1;
                }
                for r in r..r + high {
                    want[r * self.cols + c..r * self.cols + c + wide].fill(None);
                }
                let (x, y) = (c * TILE, r * TILE);
                let (w, h) = ((wide * TILE).min(self.w - x), (high * TILE).min(self.h - y));
                let mut rgb = Vec::with_capacity(w * h * 3);
                for row in y..y + h {
                    let line = &now[(row * self.w + x) * 4..][..w * 4];
                    rgb.extend(line.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]));
                }
                out.push(Piece { x, y, w, h, kind, rgb });
            }
        }
        out
    }
}

impl Piece {
    fn pack(&self) -> Option<(u8, Vec<u8>)> {
        let mut out = Vec::with_capacity(self.rgb.len() / 8);
        if self.kind == Kind::Exact {
            image_webp::WebPEncoder::new(&mut out).encode(&self.rgb, self.w as u32, self.h as u32, image_webp::ColorType::Rgb8).ok()?;
            return Some((0, out));
        }
        let mut e = jpeg_encoder::Encoder::new(&mut out, if self.kind == Kind::Fine { 92 } else { 72 });
        if self.kind == Kind::Fine {
            e.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
        }
        e.encode(&self.rgb, self.w as u16, self.h as u16, jpeg_encoder::ColorType::Rgb).ok()?;
        Some((1, out))
    }
}

/// One message for the browser: 1, the number, the size of the screen, and each piece with its place, format and length.
pub fn message(seq: u32, w: usize, h: usize, pieces: &[Piece]) -> Option<Vec<u8>> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2)).min(4).min(pieces.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut mine = vec![];
        while let Some(p) = pieces.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            mine.push((p, p.pack()));
        }
        mine
    };
    let packed = std::thread::scope(|s| {
        let others: Vec<_> = (1..threads).map(|_| s.spawn(work)).collect();
        let mut all = work();
        for o in others {
            all.extend(o.join().ok()?);
        }
        Some(all)
    })?;
    let mut m = vec![1];
    m.extend(seq.to_le_bytes());
    for n in [w, h, packed.len()] {
        m.extend((n as u16).to_le_bytes());
    }
    for (p, data) in packed {
        let (format, data) = data?;
        for n in [p.x, p.y, p.w, p.h] {
            m.extend((n as u16).to_le_bytes());
        }
        m.push(format);
        m.extend((data.len() as u32).to_le_bytes());
        m.extend(data);
    }
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cover(p: &[Piece]) -> usize {
        p.iter().map(|p| p.w * p.h).sum()
    }

    #[test]
    fn sends_everything_once_and_then_only_changes() {
        let (w, h) = (1000, 700);
        let mut now = vec![200u8; w * h * 4];
        let mut s = Screen::new(w, h);
        let p = s.take(&now);
        assert_eq!(cover(&p), w * h, "the whole screen, without overlaps");
        assert!(p.iter().all(|p| p.kind == Kind::Exact && p.w <= WIDE && p.h <= HIGH));
        // Windows repaints more than it changes.
        s.touch(0, 0, w - 1, h - 1);
        assert!(s.waiting() && s.take(&now).is_empty() && !s.waiting());
        now[(699 * w + 999) * 4] = 0;
        s.touch(990, 690, 5000, 5000);
        let p = s.take(&now);
        assert_eq!((p.len(), p[0].x, p[0].y, p[0].w, p[0].h), (1, 960, 640, 40, 60));
    }

    #[test]
    fn photos_come_quickly_first_and_then_better() {
        let (w, h) = (256, 128);
        let now: Vec<u8> = (0..w * h * 4).map(|i| (i * 7919 / 13) as u8).collect();
        let mut s = Screen::new(w, h);
        let p = s.take(&now);
        assert!(p.iter().all(|p| p.kind == Kind::Quick));
        assert!(s.polish(&now).is_empty(), "it only just came");
        for t in s.rough.iter_mut().flatten() {
            *t -= STILL;
        }
        let p = s.polish(&now);
        assert!(cover(&p) == w * h && p.iter().all(|p| p.kind == Kind::Fine) && s.polish_at().is_none());
        let m = message(7, w, h, &p).unwrap();
        assert_eq!((m[0], m[1], u16::from_le_bytes([m[5], m[6]]), m[9] as usize), (1, 7, 256, p.len()));
    }

    /// `cargo test --release picture -- --ignored --nocapture`
    #[test]
    #[ignore = "measures"]
    fn speed() {
        let (w, h) = (1920, 1080);
        let text: Vec<u8> = (0..w * h).flat_map(|i| if (i / 3 * 31 + i / w / 2 * 17) % 11 < 2 { [20, 20, 20, 255] } else { [250, 250, 250, 255] }).collect();
        let photo: Vec<u8> = (0..w * h).flat_map(|i| [(i % w / 8) as u8 ^ (i % 7) as u8, (i / w / 5) as u8, (i / 999) as u8 ^ (i % 5) as u8, 255]).collect();
        for (name, now) in [("text", text), ("photo", photo)] {
            let mut s = Screen::new(w, h);
            let t = Instant::now();
            let p = s.take(&now);
            let took = t.elapsed();
            let m = message(1, w, h, &p).unwrap();
            println!("{name}: compare {took:?}, all {:?}, {} bytes, {:?}", t.elapsed(), m.len(), p[0].kind);
        }
    }
}
