//! Installation media: a small writer for the discs that carry the answers, and a reader that finds where a file lies in
//! an image, so that it can be replaced while the image passes by.
use super::super::Fail;
use bytes::Bytes;
use std::io::{Read, Seek, SeekFrom};

const S: usize = 2048;
fn bad() -> Fail {
    Fail::new("bad_image", "This is not an installation image the hub can read.")
}

// ---- writing ----

fn both16(v: u16) -> [u8; 4] {
    let (l, b) = (v.to_le_bytes(), v.to_be_bytes());
    [l[0], l[1], b[0], b[1]]
}
fn both32(v: u32) -> [u8; 8] {
    let (l, b) = (v.to_le_bytes(), v.to_be_bytes());
    [l[0], l[1], l[2], l[3], b[0], b[1], b[2], b[3]]
}
fn ucs2(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_be_bytes).collect()
}
fn record(id: &[u8], at: u32, size: u32, folder: bool) -> Vec<u8> {
    let len = 33 + id.len() + (id.len() + 1) % 2;
    let mut r = vec![len as u8, 0];
    r.extend(both32(at));
    r.extend(both32(size));
    r.extend([126, 1, 1, 0, 0, 0, 0]);
    r.extend([if folder { 2 } else { 0 }, 0, 0]);
    r.extend(both16(1));
    r.push(id.len() as u8);
    r.extend(id);
    r.resize(len, 0);
    r
}
/// A name for readers that only know the old rules. Nobody looks at it when the long one is there.
fn short(i: usize, name: &str) -> Vec<u8> {
    let ext: String = name.rsplit_once('.').map_or("", |x| x.1).chars().filter(char::is_ascii_alphanumeric).take(3).collect();
    format!("FILE{i:02}.{};1", ext.to_uppercase()).into_bytes()
}

/// A disc with a few files in its root. Linux and Windows both show the names as they are given here.
pub fn write(label: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    let label: String = label.chars().take(11).collect();
    let mut sorted: Vec<&(&str, &[u8])> = files.iter().collect();
    sorted.sort_by_key(|f| f.0);
    // 16 and 17 describe the disc, 18 ends that, then come path tables, both folders and the files.
    let (path_l, path_m, jpath_l, jpath_m, root, jroot, first) = (19u32, 20u32, 21u32, 22u32, 23u32, 24u32, 25u32);
    let mut at = first;
    let places: Vec<u32> = sorted
        .iter()
        .map(|f| {
            let here = at;
            at += f.1.len().div_ceil(S).max(1) as u32;
            here
        })
        .collect();
    let total = at;
    let mut out = vec![0u8; total as usize * S];
    let mut put = |sector: u32, offset: usize, data: &[u8]| out[sector as usize * S + offset..][..data.len()].copy_from_slice(data);
    for joliet in [false, true] {
        let text = |s: &str, n: usize| -> Vec<u8> {
            let mut v = if joliet { ucs2(s) } else { s.as_bytes().to_vec() };
            v.truncate(n);
            while v.len() < n {
                v.extend(if joliet { &[0, b' '][..] } else { &b" "[..] });
            }
            v.truncate(n);
            v
        };
        let (sector, here, l, m) = if joliet { (17, jroot, jpath_l, jpath_m) } else { (16, root, path_l, path_m) };
        let mut d = vec![if joliet { 2 } else { 1 }];
        d.extend(b"CD001\x01\x00");
        d.extend(text("", 32));
        d.extend(text(&label, 32));
        d.extend([0; 8]);
        d.extend(both32(total));
        let mut escape = [0u8; 32];
        if joliet {
            escape[..3].copy_from_slice(b"%/E");
        }
        d.extend(escape);
        d.extend(both16(1));
        d.extend(both16(1));
        d.extend(both16(S as u16));
        d.extend(both32(10));
        d.extend(l.to_le_bytes());
        d.extend([0; 4]);
        d.extend(m.to_be_bytes());
        d.extend([0; 4]);
        d.extend(record(&[0], here, S as u32, true));
        d.extend(text("", 128 * 4));
        d.extend(text("", 37 * 3));
        for _ in 0..4 {
            d.extend(b"0000000000000000\x00");
        }
        d.extend([1, 0]);
        put(sector, 0, &d);
        put(l, 0, &[&[1u8, 0][..], &here.to_le_bytes(), &[1, 0, 0, 0]].concat());
        put(m, 0, &[&[1u8, 0][..], &here.to_be_bytes(), &[0, 1, 0, 0]].concat());
        let mut dir = record(&[0], here, S as u32, true);
        dir.extend(record(&[1], here, S as u32, true));
        for (i, f) in sorted.iter().enumerate() {
            let id = if joliet { ucs2(f.0) } else { short(i, f.0) };
            dir.extend(record(&id, places[i], f.1.len() as u32, false));
        }
        assert!(dir.len() <= S, "too many files for one sector");
        put(here, 0, &dir);
    }
    put(18, 0, b"\xffCD001\x01");
    for (f, p) in sorted.iter().zip(&places) {
        put(*p, 0, f.1);
    }
    out
}

// ---- reading ----

/// Where a file lies: its first byte, its size, and where its folder entries keep that size.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub at: u64,
    pub size: u32,
    entries: Vec<u64>,
}
impl Place {
    /// How much fits without touching the next file.
    pub fn room(&self) -> usize {
        (self.size as usize).div_ceil(S).max(1) * S
    }
    /// The changes that put other content in place of the file's.
    pub fn replace(&self, data: &[u8]) -> Result<Vec<(u64, Bytes)>, Fail> {
        if data.len() > self.room() {
            return Err(Fail::new("bad_image", "The image has no room for the hub's start settings."));
        }
        let mut full = data.to_vec();
        full.resize(self.room(), 0);
        let mut out = vec![(self.at, Bytes::from(full))];
        out.extend(self.entries.iter().map(|e| (*e + 10, Bytes::copy_from_slice(&both32(data.len() as u32)))));
        out.sort_by_key(|x| x.0);
        Ok(out)
    }
}

pub struct Image<R> {
    r: R,
    /// The root folder of each naming scheme: whether it is Joliet, place and size.
    roots: Vec<(bool, u32, u32)>,
    pub label: String,
}
impl<R: Read + Seek> Image<R> {
    pub fn open(mut r: R) -> Result<Self, Fail> {
        let (mut roots, mut label) = (vec![], String::new());
        for n in 16..48u64 {
            let mut b = [0u8; S];
            r.seek(SeekFrom::Start(n * S as u64)).and_then(|_| r.read_exact(&mut b)).map_err(|_| bad())?;
            if &b[1..6] != b"CD001" {
                return Err(bad());
            }
            let root = (u32::from_le_bytes(b[158..162].try_into().expect("four bytes")), u32::from_le_bytes(b[166..170].try_into().expect("four bytes")));
            match b[0] {
                1 => {
                    label = String::from_utf8_lossy(&b[40..72]).trim().to_string();
                    roots.push((false, root.0, root.1));
                }
                2 if b[88] == b'%' && b[89] == b'/' => roots.push((true, root.0, root.1)),
                255 => break,
                _ => {}
            }
        }
        if roots.is_empty() { Err(bad()) } else { Ok(Self { r, roots, label }) }
    }
    fn folder(&mut self, at: u32, size: u32) -> Result<Vec<u8>, Fail> {
        if size > 4 << 20 {
            return Err(bad());
        }
        let mut b = vec![0u8; size as usize];
        self.r.seek(SeekFrom::Start(u64::from(at) * S as u64)).and_then(|_| self.r.read_exact(&mut b)).map_err(|_| bad())?;
        Ok(b)
    }
    /// Looks a file up in every naming scheme of the image, because systems and boot loaders prefer different ones.
    pub fn find(&mut self, path: &str) -> Result<Option<Place>, Fail> {
        let mut found: Option<Place> = None;
        for (joliet, at, size) in self.roots.clone() {
            let (mut at, mut size) = (at, size);
            let parts: Vec<&str> = path.split('/').collect();
            for (i, want) in parts.iter().enumerate() {
                let Some((entry, a, s, folder)) = self.entry(at, size, joliet, want)? else { break };
                (at, size) = (a, s);
                let last = i + 1 == parts.len();
                if last == folder {
                    break;
                }
                if last {
                    let p = found.get_or_insert(Place { at: u64::from(a) * S as u64, size: s, entries: vec![] });
                    // Both schemes point at the same bytes in every image seen. One that does not is left alone.
                    if p.at != u64::from(a) * S as u64 || p.size != s {
                        return Err(bad());
                    }
                    p.entries.push(entry);
                }
            }
        }
        Ok(found)
    }
    fn entry(&mut self, at: u32, size: u32, joliet: bool, want: &str) -> Result<Option<(u64, u32, u32, bool)>, Fail> {
        let b = self.folder(at, size)?;
        let mut i = 0;
        while i < b.len() {
            let len = b[i] as usize;
            if len == 0 {
                i = (i / S + 1) * S;
                continue;
            }
            let Some(r) = b.get(i..i + len).filter(|r| len >= 34 && 33 + r[32] as usize <= len) else { return Err(bad()) };
            let id = &r[33..33 + r[32] as usize];
            let name = if joliet {
                String::from_utf16_lossy(&id.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>())
            } else {
                rock_ridge(&r[33 + id.len() + (id.len() + 1) % 2..]).unwrap_or_else(|| String::from_utf8_lossy(id).into_owned())
            };
            let name = name.split(';').next().unwrap_or("").trim_end_matches('.');
            if name.eq_ignore_ascii_case(want) {
                let n = |o: usize| u32::from_le_bytes(r[o..o + 4].try_into().expect("four bytes"));
                return Ok(Some((u64::from(at) * S as u64 + i as u64, n(2), n(10), r[25] & 2 != 0)));
            }
            i += len;
        }
        Ok(None)
    }
    pub fn read(&mut self, p: &Place) -> Result<Vec<u8>, Fail> {
        if p.size > 4 << 20 {
            return Err(bad());
        }
        let mut b = vec![0u8; p.size as usize];
        self.r.seek(SeekFrom::Start(p.at)).and_then(|_| self.r.read_exact(&mut b)).map_err(|_| bad())?;
        Ok(b)
    }
}
/// The long name that Unix systems store next to the short one.
fn rock_ridge(mut s: &[u8]) -> Option<String> {
    let mut out = vec![];
    while s.len() >= 5 && s[2] as usize >= 4 && s[2] as usize <= s.len() {
        let len = s[2] as usize;
        if &s[..2] == b"NM" && len > 5 {
            out.extend(&s[5..len]);
        }
        s = &s[len..];
    }
    (!out.is_empty()).then(|| String::from_utf8_lossy(&out).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn written_discs_can_be_read_and_changed() {
        let big = vec![7u8; 5000];
        let d = write("CIDATA", &[("user-data", b"hello"), ("meta-data", b""), ("Autounattend.xml", &big)]);
        assert_eq!(d.len() % S, 0);
        let mut i = Image::open(Cursor::new(d.clone())).unwrap();
        assert_eq!(i.label, "CIDATA");
        let p = i.find("user-data").unwrap().unwrap();
        assert_eq!((i.read(&p).unwrap(), p.room(), p.entries.len()), (b"hello".to_vec(), S, 1));
        let p = i.find("Autounattend.xml").unwrap().unwrap();
        assert_eq!((i.read(&p).unwrap(), p.room()), (big, 3 * S));
        assert!(i.find("nope").unwrap().is_none() && i.find("user-data/x").unwrap().is_none());
        let p = i.find("user-data").unwrap().unwrap();
        let mut new = d;
        for (at, b) in p.replace(b"other text").unwrap() {
            new[at as usize..at as usize + b.len()].copy_from_slice(&b);
        }
        let mut i = Image::open(Cursor::new(new)).unwrap();
        let p = i.find("user-data").unwrap().unwrap();
        assert_eq!(i.read(&p).unwrap(), b"other text");
        assert!(p.replace(&[0; S + 1]).is_err());
    }

    #[test]
    fn broken_images_are_refused() {
        assert!(Image::open(Cursor::new(vec![0u8; 100])).is_err());
        assert!(Image::open(Cursor::new(vec![0u8; 100 * S])).is_err());
        let mut d = write("X", &[("a", b"1")]);
        // An entry that claims to be longer than its folder.
        d[24 * S + 68] = 255;
        d[24 * S + 68 + 32] = 255;
        let _ = Image::open(Cursor::new(d)).unwrap().find("zz");
    }
}
