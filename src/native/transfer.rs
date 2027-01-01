//! Files on their way from one device to another. They pass in small pieces, so their size does not matter.
use super::Fail;
use bytes::Bytes;
use futures::{Stream, StreamExt, stream::BoxStream};
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio_util::sync::CancellationToken;

pub struct Source {
    pub size: u64,
    pub stream: BoxStream<'static, io::Result<Bytes>>,
}

/// How much has passed, and the checksum at the end.
#[derive(Clone, Default)]
pub struct Meter {
    done: Arc<AtomicU64>,
    sum: Arc<Mutex<Option<String>>>,
}
impl Meter {
    pub fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }
    /// SHA-256 of everything, once the last byte has passed.
    pub fn sha256(&self) -> Option<String> {
        self.sum.lock().unwrap().clone()
    }
}

impl Source {
    pub fn bytes(b: impl Into<Bytes>) -> Self {
        let b = b.into();
        Self { size: b.len() as u64, stream: futures::stream::once(async { Ok(b) }).boxed() }
    }
    pub async fn file(p: &std::path::Path) -> Result<Self, Fail> {
        let f = tokio::fs::File::open(p).await.map_err(Fail::internal)?;
        let size = f.metadata().await.map_err(Fail::internal)?.len();
        Ok(Self { size, stream: tokio_util::io::ReaderStream::with_capacity(f, 256 << 10).boxed() })
    }

    /// Counts and checks what passes. Ends with an error when it is cancelled, or when the size is not what was said.
    pub fn watched(self, ct: CancellationToken) -> (Self, Meter) {
        use sha2::Digest;
        let m = Meter::default();
        let (size, meter) = (self.size, m.clone());
        if size == 0 {
            *m.sum.lock().unwrap() = Some(hex::encode(sha2::Sha256::digest([])));
        }
        let state = (self.stream, sha2::Sha256::new(), 0u64, false);
        let stream = futures::stream::unfold(state, move |(mut s, mut h, mut n, end)| {
            let (ct, meter) = (ct.clone(), meter.clone());
            async move {
                if end {
                    return None;
                }
                let next = tokio::select! {
                    b = s.next() => b,
                    () = ct.cancelled() => Some(Err(io::Error::other("cancelled"))),
                };
                match next {
                    Some(Ok(b)) => {
                        n += b.len() as u64;
                        h.update(&b);
                        meter.done.store(n, Ordering::Relaxed);
                        if n > size {
                            return Some((Err(io::Error::other("the file is larger than it said")), (s, h, n, true)));
                        }
                        if n == size {
                            *meter.sum.lock().unwrap() = Some(hex::encode(h.clone().finalize()));
                        }
                        Some((Ok(b), (s, h, n, false)))
                    }
                    Some(Err(e)) => Some((Err(e), (s, h, n, true))),
                    None if n < size => Some((Err(io::Error::from(io::ErrorKind::UnexpectedEof)), (s, h, n, true))),
                    None => None,
                }
            }
        });
        (Self { size, stream: stream.boxed() }, m)
    }

    /// Replaces bytes at fixed places while they pass. The size stays. Places are in order and do not overlap.
    pub fn patched(self, patches: Vec<(u64, Bytes)>) -> Self {
        let mut at = 0u64;
        let stream = self.stream.map(move |b| {
            let b = b?;
            let (from, to) = (at, at + b.len() as u64);
            at = to;
            let hit: Vec<&(u64, Bytes)> = patches.iter().filter(|(p, d)| *p < to && p + d.len() as u64 > from).collect();
            if hit.is_empty() {
                return Ok(b);
            }
            let mut out = b.to_vec();
            for (p, d) in hit {
                let (s, e) = ((*p).max(from), (p + d.len() as u64).min(to));
                out[(s - from) as usize..(e - from) as usize].copy_from_slice(&d[(s - p) as usize..(e - p) as usize]);
            }
            Ok(Bytes::from(out))
        });
        Self { size: self.size, stream: stream.boxed() }
    }

    pub async fn collect(self, max: usize) -> Result<Vec<u8>, Fail> {
        if self.size > max as u64 {
            return Err(Fail::new("too_large", format!("The file is larger than {} MB.", max >> 20)));
        }
        let mut out = Vec::with_capacity(self.size as usize);
        let mut s = self.stream;
        while let Some(b) = s.next().await {
            let b = b.map_err(|e| Fail::new("closed", format!("The transfer stopped: {e}")))?;
            if out.len() + b.len() > max {
                return Err(Fail::new("too_large", format!("The file is larger than {} MB.", max >> 20)));
            }
            out.extend_from_slice(&b);
        }
        Ok(out)
    }
}

/// The body of a download as a stream.
pub fn of_response(r: reqwest::Response) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    r.bytes_stream().map(|b| b.map_err(|e| io::Error::other(e.without_url().to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(all: &'static [u8], n: usize) -> Source {
        Source { size: all.len() as u64, stream: futures::stream::iter(all.chunks(n).map(|c| Ok(Bytes::from_static(c)))).boxed() }
    }

    #[tokio::test]
    async fn patches_cross_pieces() {
        for n in 1..12 {
            let s = pieces(b"0123456789", n).patched(vec![(2, Bytes::from_static(b"ab")), (5, Bytes::from_static(b"cdefg"))]);
            assert_eq!(s.collect(100).await.unwrap(), b"01ab4cdefg", "{n}");
        }
    }

    #[tokio::test]
    async fn watched_checks_size_and_sum() {
        let (s, m) = pieces(b"hello", 2).watched(CancellationToken::new());
        assert_eq!(s.collect(100).await.unwrap(), b"hello");
        assert_eq!((m.done(), m.sha256().unwrap().as_str()), (5, "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"));
        for size in [4, 6] {
            let (s, m) = Source { size, ..pieces(b"hello", 2) }.watched(CancellationToken::new());
            assert!(s.collect(100).await.is_err() && (size == 4 || m.sha256().is_none()));
        }
        let ct = CancellationToken::new();
        ct.cancel();
        let waits = Source { size: 1, stream: futures::stream::pending().boxed() };
        assert!(waits.watched(ct).0.collect(100).await.is_err());
    }
}
