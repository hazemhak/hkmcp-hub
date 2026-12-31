//! Hears in a stream of sound when somebody speaks, and packs what was said.

/// Samples a second, one channel.
pub const RATE: u32 = 16_000;
/// Samples that are looked at together: 50 ms.
pub const PIECE: usize = RATE as usize / 20;
const BEFORE: usize = 8;
/// Quiet pieces after which a sentence is over.
const AFTER: u32 = 20;
const LONGEST: usize = 20 * 90;

#[derive(Debug, PartialEq)]
pub enum Heard {
    /// Nobody speaks.
    Quiet,
    Speaking,
    /// Somebody spoke and is done.
    Done,
}
pub struct Ears {
    /// How loud the room is when nobody speaks.
    floor: f32,
    /// The last pieces: the beginning of a word is quiet.
    said: Vec<i16>,
    loud: u32,
    quiet: u32,
    speaking: bool,
}
impl Ears {
    pub fn new() -> Self {
        Self { floor: 150.0, said: vec![], loud: 0, quiet: 0, speaking: false }
    }
    pub fn hear(&mut self, piece: &[i16]) -> Heard {
        let n = level(piece);
        let loud = n > (self.floor * 3.0).max(250.0);
        self.said.extend_from_slice(piece);
        if !self.speaking {
            // Follows a louder room slowly and a quieter one fast.
            self.floor += (n - self.floor) * if n < self.floor { 0.3 } else { 0.02 };
            // A single loud piece is a click or a knock.
            self.loud = if loud { self.loud + 1 } else { self.loud.saturating_sub(1) };
            if self.loud >= 3 {
                self.speaking = true;
                self.quiet = 0;
                return Heard::Speaking;
            }
            let extra = self.said.len().saturating_sub((BEFORE + self.loud as usize) * PIECE);
            self.said.drain(..extra);
            return Heard::Quiet;
        }
        self.quiet = if loud { 0 } else { self.quiet + 1 };
        if self.quiet >= AFTER || self.said.len() >= LONGEST * PIECE { Heard::Done } else { Heard::Speaking }
    }
    pub fn take(self) -> Vec<i16> {
        self.said
    }
}
fn level(p: &[i16]) -> f32 {
    (p.iter().map(|s| f32::from(*s) * f32::from(*s)).sum::<f32>() / p.len().max(1) as f32).sqrt()
}

/// A WAV file with one channel of 16 bits.
pub fn wav(samples: &[i16], rate: u32) -> Vec<u8> {
    let n = samples.len() as u32 * 2;
    let mut v = Vec::with_capacity(44 + n as usize);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + n).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * 2).to_le_bytes());
    v.extend_from_slice(b"\x02\0\x10\0data");
    v.extend_from_slice(&n.to_le_bytes());
    v.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    v
}
/// How long a WAV file plays, in milliseconds.
pub fn length(wav: &[u8]) -> u64 {
    let rate = wav.get(28..32).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if rate == 0 { 0 } else { wav.len().saturating_sub(44) as u64 * 1000 / u64::from(rate) }
}

/// Text for reading aloud: without the signs that only make it look better.
pub fn plain(text: &str) -> String {
    let mut out = vec![];
    let mut code = false;
    for l in text.lines() {
        if l.trim_start().starts_with("```") {
            code = !code;
            continue;
        }
        if !code {
            out.push(l.trim_start_matches(['#', '>', '-', '*', ' ']).replace(['*', '`', '|'], ""));
        }
    }
    out.join("\n").trim().into()
}
pub fn arabic(text: &str) -> bool {
    let n = text.chars().filter(|c| matches!(c, '\u{600}'..='\u{6FF}')).count();
    n * 2 > text.chars().filter(|c| c.is_alphabetic()).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(loud: f32) -> Vec<i16> {
        (0..PIECE).map(|i| ((i as f32 * 0.2).sin() * loud) as i16).collect()
    }
    #[test]
    fn a_sentence_is_found() {
        let mut e = Ears::new();
        for _ in 0..40 {
            assert_eq!(e.hear(&tone(60.0)), Heard::Quiet);
        }
        // A knock is not speech.
        assert_eq!(e.hear(&tone(9000.0)), Heard::Quiet);
        for _ in 0..5 {
            assert_eq!(e.hear(&tone(60.0)), Heard::Quiet);
        }
        for i in 0..30 {
            assert_eq!(e.hear(&tone(4000.0)), if i < 2 { Heard::Quiet } else { Heard::Speaking });
        }
        // A short pause belongs to it.
        for _ in 0..10 {
            assert_eq!(e.hear(&tone(60.0)), Heard::Speaking);
        }
        for _ in 0..5 {
            assert_eq!(e.hear(&tone(4000.0)), Heard::Speaking);
        }
        let n = (0..100).take_while(|_| e.hear(&tone(60.0)) != Heard::Done).count();
        assert_eq!(n, AFTER as usize - 1);
        let pieces = e.take().len() / PIECE;
        assert!((65..=75).contains(&pieces), "{pieces}");
    }
    #[test]
    fn a_noisy_room_is_not_speech() {
        let mut e = Ears::new();
        // A fan that was there from the start.
        let mut spoke = 0;
        for i in 0..400 {
            let loud = 300.0 + (i as f32 / 5.0).min(80.0) * 10.0;
            spoke += u32::from(e.hear(&tone(loud)) != Heard::Quiet);
        }
        assert_eq!(spoke, 0);
    }
    #[test]
    fn files_and_texts() {
        let w = wav(&[1, -1], RATE);
        assert_eq!((w.len(), &w[40..], length(&wav(&vec![0; 8000], RATE))), (48, &[4, 0, 0, 0, 1, 0, 255, 255][..], 500));
        assert_eq!(plain("# Done\n**Saved** `a.txt`\n```\ncode\n```\n- one"), "Done\nSaved a.txt\none");
        assert!(arabic("تم حفظ الملف a.txt") && !arabic("Saved") && !arabic(""));
    }
}
