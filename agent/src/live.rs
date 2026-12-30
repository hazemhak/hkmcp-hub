//! The live view: sends only what changed, and never more than the connection takes.
use crate::{
    capture,
    picture::{Scaler, fit, hash, jpeg},
    shared::SHARED,
};
use hkcua_protocol::{Picture, Tile, ToHub};
use std::{
    collections::VecDeque,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

pub enum Order {
    Watch(u32, Picture),
    End,
    Whole,
    Shown(u64),
}
const TILE: u32 = 64;
/// Pictures that may be on their way.
const AHEAD: usize = 2;

/// Rectangles around the tiles that changed: runs in a row, joined with equal runs in the row above.
pub fn changed(old: &[u64], new: &[u64], columns: u32) -> Vec<[u32; 4]> {
    let mut done: Vec<[u32; 4]> = vec![];
    let mut open: Vec<[u32; 4]> = vec![];
    for (y, (o, n)) in old.chunks(columns as usize).zip(new.chunks(columns as usize)).enumerate() {
        let y = y as u32;
        let mut runs: Vec<[u32; 4]> = vec![];
        for x in 0..n.len() {
            if o[x] == n[x] {
                continue;
            }
            match runs.last_mut() {
                Some(r) if r[0] + r[2] == x as u32 => r[2] += 1,
                _ => runs.push([x as u32, y, 1, 1]),
            }
        }
        for r in &mut runs {
            if let Some(i) = open.iter().position(|p| p[0] == r[0] && p[2] == r[2]) {
                let p = open.swap_remove(i);
                *r = [p[0], p[1], p[2], p[3] + 1];
            }
        }
        done.append(&mut open);
        open = runs;
    }
    done.append(&mut open);
    done
}
fn hashes(data: &[u8], w: u32, h: u32) -> Vec<u64> {
    let mut v = vec![];
    let mut buffer = vec![];
    for y in (0..h).step_by(TILE as usize) {
        for x in (0..w).step_by(TILE as usize) {
            cut(data, w, [x, y, TILE.min(w - x), TILE.min(h - y)], &mut buffer);
            v.push(hash(&buffer));
        }
    }
    v
}
fn cut(data: &[u8], w: u32, [x, y, cw, ch]: [u32; 4], out: &mut Vec<u8>) {
    out.clear();
    for r in y..y + ch {
        let s = ((r * w + x) * 4) as usize;
        out.extend_from_slice(&data[s..s + (cw * 4) as usize]);
    }
}

struct View {
    monitor: u32,
    want: Picture,
    /// What the connection takes now.
    quality: u8,
    side: u32,
    seq: u64,
    sent: VecDeque<(u64, Instant)>,
    known: Vec<u64>,
    size: (u32, u32),
    version: u64,
    pointer: Option<(i32, i32, isize)>,
    whole: bool,
    /// The last pictures had less quality than wanted, and the screen has been still since.
    rough_since: Option<Instant>,
    slow: f64,
    adjusted: Instant,
}

pub fn run(orders: &Receiver<Order>) {
    let mut scaler = Scaler::new();
    loop {
        // Nobody watches: this costs nothing.
        let (monitor, want) = match orders.recv() {
            Ok(Order::Watch(m, p)) => (m, p),
            Ok(_) => continue,
            Err(_) => return,
        };
        SHARED.watched.store(true, std::sync::atomic::Ordering::SeqCst);
        crate::ui::refresh();
        let mut v = View::new(monitor, want);
        let mut next = Instant::now();
        loop {
            match orders.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Order::Watch(m, p)) => {
                    let seq = v.seq;
                    v = View::new(m, p);
                    v.seq = seq;
                    next = Instant::now();
                    continue;
                }
                Ok(Order::End) => break,
                Ok(Order::Whole) => v.whole = true,
                Ok(Order::Shown(n)) => v.shown(n),
                Err(RecvTimeoutError::Timeout) => {
                    let step = Duration::from_secs(1) / u32::from(v.want.fps.clamp(1, 60));
                    next = (next + step).max(Instant::now());
                    if v.sent.len() < AHEAD || v.sent.front().is_some_and(|s| s.1.elapsed() > Duration::from_secs(5)) {
                        v.send(&mut scaler);
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        SHARED.watched.store(false, std::sync::atomic::Ordering::SeqCst);
        crate::ui::refresh();
    }
}

impl View {
    fn new(monitor: u32, want: Picture) -> Self {
        Self {
            monitor,
            want,
            quality: want.quality,
            side: want.max_side,
            seq: 0,
            sent: VecDeque::new(),
            known: vec![],
            size: (0, 0),
            version: 0,
            pointer: None,
            whole: true,
            rough_since: None,
            slow: 0.0,
            adjusted: Instant::now(),
        }
    }
    /// Adapts to the time that pictures need to arrive.
    fn shown(&mut self, n: u64) {
        while let Some((seq, at)) = self.sent.front().copied().filter(|s| s.0 <= n) {
            self.sent.pop_front();
            if seq == n {
                let ms = at.elapsed().as_secs_f64() * 1000.0;
                self.slow = if self.slow == 0.0 { ms } else { self.slow * 0.7 + ms * 0.3 };
            }
        }
        if !self.want.adaptive || self.adjusted.elapsed() < Duration::from_millis(700) {
            return;
        }
        let budget = 2000.0 / f64::from(self.want.fps);
        if self.slow > budget.max(120.0) && self.quality > 35 {
            self.quality = (self.quality - 10).max(35);
        } else if self.slow > budget.max(250.0) && (self.side == 0 || self.side > 800) {
            self.side = if self.side == 0 { 1600 } else { (self.side * 3 / 4).max(800) };
        } else if self.slow < budget.max(120.0) / 2.0 && self.quality < self.want.quality {
            self.quality = (self.quality + 5).min(self.want.quality);
        } else {
            return;
        }
        self.adjusted = Instant::now();
    }
    fn send(&mut self, scaler: &mut Scaler) {
        let Ok((f, capture_us)) = capture::monitor(self.monitor) else { return };
        let pointer = capture::pointer();
        // A still screen that was sent with less quality is sent once more as it should be.
        let refine = self.rough_since.is_some_and(|t| t.elapsed() > Duration::from_millis(800));
        if f.version == self.version && pointer == self.pointer && !self.whole && !refine {
            return;
        }
        let t = Instant::now();
        let mut with = None;
        if let Some(p) = pointer {
            let mut d = f.data.clone();
            capture::draw_pointer(&f, &mut d, p);
            with = Some(d);
        }
        let data = with.as_ref().unwrap_or(&f.data);
        let (quality, side) = if refine { (self.want.quality, self.want.max_side) } else { (self.quality, self.side) };
        let size = fit(f.w, f.h, side);
        let small = if size == (f.w, f.h) { None } else { scaler.scale(data, (f.w, f.h), size) };
        let data = small.as_ref().unwrap_or(data);
        let new = hashes(data, size.0, size.1);
        let whole = self.whole || refine || size != self.size || new.len() != self.known.len();
        let columns = size.0.div_ceil(TILE);
        let mut parts = if whole { vec![[0, 0, columns, size.1.div_ceil(TILE)]] } else { changed(&self.known, &new, columns) };
        // One big picture is quicker than many that cover most of it.
        if !whole && parts.iter().map(|p| p[2] * p[3]).sum::<u32>() * 10 > new.len() as u32 * 6 {
            parts = vec![[0, 0, columns, size.1.div_ceil(TILE)]];
        }
        (self.version, self.pointer) = (f.version, pointer);
        if parts.is_empty() {
            return;
        }
        let mut buffer = vec![];
        let tiles: Option<Vec<Tile>> = parts
            .iter()
            .map(|[x, y, w, h]| {
                let (x, y) = (x * TILE, y * TILE);
                let (w, h) = ((w * TILE).min(size.0 - x), (h * TILE).min(size.1 - y));
                cut(data, size.0, [x, y, w, h], &mut buffer);
                Some(Tile { x, y, w, h, mime: "image/jpeg".into(), data: jpeg(&buffer, w, h, quality)? })
            })
            .collect();
        let Some(tiles) = tiles else { return };
        self.known = new;
        self.size = size;
        self.whole = false;
        self.rough_since = (!refine && (quality < self.want.quality || side != self.want.max_side)).then(Instant::now);
        self.seq += 1;
        self.sent.push_back((self.seq, Instant::now()));
        let encode_us = t.elapsed().as_micros() as u64;
        SHARED.tell(ToHub::Frame { seq: self.seq, monitor: self.monitor, width: size.0, height: size.1, whole, tiles, capture_us, encode_us });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changed_parts() {
        let old = vec![0u64; 12];
        let mut new = old.clone();
        assert!(changed(&old, &new, 4).is_empty());
        for i in [1, 2, 5, 6, 11] {
            new[i] = 1;
        }
        let mut c = changed(&old, &new, 4);
        c.sort_unstable();
        assert_eq!(c, [[1, 0, 2, 2], [3, 2, 1, 1]]);
        let data: Vec<u8> = (0..100 * 70 * 4).map(|i| (i % 253) as u8).collect();
        let a = hashes(&data, 100, 70);
        assert_eq!(a.len(), 4);
        let mut other = data.clone();
        other[(69 * 100 + 99) * 4] ^= 1;
        assert_eq!(changed(&a, &hashes(&other, 100, 70), 2), [[1, 1, 1, 1]]);
    }
}
