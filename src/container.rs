use crate::{
    Result,
    binary::{Cursor, inflate, inflate_exact},
    invalid,
};
use serde::Serialize;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::Mutex,
};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Maximum decoded bytes in a chunk, indexed block, or individual record.
    pub decoded_bytes: usize,
    /// Maximum entries in a collection, including definitions in an object graph.
    pub objects: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            decoded_bytes: 2 << 30,
            objects: 32 * 1024 * 1024,
        }
    }
}
#[derive(Debug, Serialize)]
pub struct Chunk {
    pub name: String,
    pub flags: u32,
    pub offset: u64,
    pub size: u64,
    pub prefix_bytes: u32,
    pub index_bytes: u32,
}
pub struct Document {
    file: Mutex<File>,
    chunks: Vec<Chunk>,
    version: u32,
    header: String,
    pub(crate) limits: Limits,
}
fn read_at(file: &mut File, offset: u64, size: usize) -> Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut b = vec![0; size];
    file.read_exact(&mut b)?;
    Ok(b)
}
fn u64_at(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}
const DIR_LIMIT: usize = 64 << 20;
impl Document {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::with_limits(path, Limits::default())
    }
    pub fn with_limits(path: impl AsRef<Path>, limits: Limits) -> Result<Self> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        check!(size >= 132, "input too small for an NWD container");
        let first = read_at(&mut file, 0, 60)?;
        check!(
            first.starts_with(b"#LcUStream-V1.1"),
            "unsupported file signature"
        );
        let legacy = first[..52].windows(11).any(|w| w == b"lichunk-007");
        let mut lizlib = false;
        let (start, end) = if legacy {
            (60, u64_at(&first[52..]))
        } else {
            check!(
                first[..52].windows(11).any(|w| w == b"lichunk-008"),
                "unsupported container revision"
            );
            let footer = read_at(&mut file, size - 68, 68)?;
            check!(footer[16..] == first[..52], "invalid directory footer");
            let mut at = u64_at(&footer[8..]);
            if at == 0 {
                let begin = size.saturating_sub(DIR_LIMIT as u64 + 512);
                let tail = read_at(&mut file, begin, (size - 52 - begin) as usize)?;
                let marker = b"#LcUStream-V1.1 binary double release utf8 ";
                let pos = tail
                    .windows(marker.len())
                    .rposition(|w| w == marker)
                    .ok_or_else(|| invalid("missing lizlib directory header"))?;
                at = begin + pos as u64;
                lizlib = true;
            }
            (at, if lizlib { size - 60 } else { size - 68 })
        };
        check!(
            start >= 52 && start < end && end <= size && end - start <= DIR_LIMIT as u64 + 65536,
            "invalid directory extent"
        );
        let packed = read_at(&mut file, start, (end - start) as usize)?;
        let line = packed
            .iter()
            .take(256)
            .position(|&x| x == 10)
            .ok_or_else(|| invalid("missing directory header"))?;
        let header = std::str::from_utf8(&packed[..line])
            .map_err(|_| invalid("bad directory header"))?
            .to_string();
        check!(
            !lizlib || header.ends_with(" lizlib"),
            "invalid lizlib directory"
        );
        let version = header
            .split_ascii_whitespace()
            .find_map(|s| s.strip_prefix("navisworks:"))
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| invalid("missing wire version"))?;
        let z = (line + 1..(line + 32).min(packed.len().saturating_sub(1)))
            .find(|&i| {
                packed[i] & 15 == 8 && (u16::from_be_bytes([packed[i], packed[i + 1]]) % 31 == 0)
            })
            .ok_or_else(|| invalid("missing directory compression header"))?;
        let decoded = inflate_exact(&packed[z..], DIR_LIMIT)?;
        let mut r = Cursor::new(&decoded);
        check!(r.u32()? == u32::MAX, "bad directory marker");
        let count = r.count(limits.objects.min(999999))?;
        let ext = if legacy {
            let bytes = count * 16 + 8;
            check!(
                end + 8 + bytes as u64 <= size,
                "invalid legacy extent table"
            );
            read_at(&mut file, end + 8, bytes)?
        } else {
            Vec::new()
        };
        let mut previous = if legacy {
            end + 8 + ext.len() as u64
        } else {
            52
        };
        let mut chunks = Vec::new();
        for i in 0..count {
            let name = r.string()?.unwrap_or_default();
            let flags = r.u32()?;
            let (offset, len, prefix, index) = if legacy {
                let b = &ext[i * 16..];
                let off = u64_at(b);
                let next = u64_at(&b[16..]);
                (
                    off,
                    next.checked_sub(off)
                        .ok_or_else(|| invalid("inverted legacy extent"))?,
                    u32::from_le_bytes(b[8..12].try_into().unwrap()),
                    u32::from_le_bytes(b[12..16].try_into().unwrap()),
                )
            } else {
                let off = r.u64()?;
                if lizlib && i + 1 == count && r.left() == 2 {
                    (
                        off,
                        u16::from_le_bytes(r.take(2)?.try_into().unwrap()) as u64,
                        0,
                        0,
                    )
                } else {
                    let len = r.u64()?;
                    let pre = r.u32()?;
                    let idx = if pre != 0 { r.u32()? } else { 0 };
                    r.align(8)?;
                    (off, len, pre, idx)
                }
            };
            check!(
                offset == previous
                    && offset <= size
                    && len <= size - offset
                    && prefix as u64 + index as u64 <= len,
                "invalid chunk extent"
            );
            previous = offset + len;
            chunks.push(Chunk {
                name,
                flags,
                offset,
                size: len,
                prefix_bytes: prefix,
                index_bytes: index,
            });
        }
        r.exact()?;
        check!(
            previous == if legacy { size } else { start },
            "directory does not cover payload"
        );
        Ok(Self {
            file: Mutex::new(file),
            chunks,
            version,
            header,
            limits,
        })
    }
    pub fn version(&self) -> u32 {
        self.version
    }
    pub fn header(&self) -> &str {
        &self.header
    }
    pub fn chunks(&self) -> &[Chunk] {
        &self.chunks
    }
    pub fn chunk(&self, index: usize) -> Result<&Chunk> {
        self.chunks
            .get(index)
            .ok_or_else(|| invalid("chunk index outside directory"))
    }
    pub(crate) fn range(&self, offset: u64, size: usize) -> Result<Vec<u8>> {
        let mut file = self
            .file
            .lock()
            .map_err(|_| invalid("file lock poisoned"))?;
        read_at(&mut file, offset, size)
    }
    pub fn read_chunk(&self, index: usize) -> Result<Vec<u8>> {
        let c = self.chunk(index)?;
        let skip = if c.flags == 1 { c.prefix_bytes } else { 0 };
        let size =
            usize::try_from(c.size - u64::from(skip)).map_err(|_| invalid("chunk too large"))?;
        check!(size <= self.limits.decoded_bytes, "chunk byte limit");
        let data = self.range(c.offset + u64::from(skip), size)?;
        if c.flags != 1 || data.is_empty() {
            return Ok(data);
        }
        let (mut out, mut pos) = inflate(&data, self.limits.decoded_bytes)?;
        while pos < data.len() {
            let (b, n) = inflate(&data[pos..], self.limits.decoded_bytes - out.len())?;
            out.extend(b);
            pos += n
        }
        Ok(out)
    }
    pub fn read_resource(&self, index: usize) -> Result<Vec<u8>> {
        check!(
            self.chunk(index)?.name.starts_with("nwd:"),
            "chunk is not an embedded resource"
        );
        let data = self.read_chunk(index)?;
        let mut r = Cursor::new(&data);
        let len = usize::try_from(r.u64()?).map_err(|_| invalid("resource too large"))?;
        r.u32()?;
        let bytes = r.take(len)?.to_vec();
        r.exact()?;
        Ok(bytes)
    }
    pub(crate) fn named(&self, scope: &str, leaf: &str) -> Result<Option<usize>> {
        let full = if scope.is_empty() {
            leaf.to_owned()
        } else {
            format!("{scope}\\{leaf}")
        };
        let mut matches = self
            .chunks
            .iter()
            .enumerate()
            .filter(|(_, c)| c.name == full);
        let first = matches.next().map(|(i, _)| i);
        check!(matches.next().is_none(), format!("duplicate {leaf}"));
        Ok(first)
    }
    pub fn model_names(&self) -> Vec<&str> {
        let anchor = if self.version < 28 {
            "LcOpNwdPartition"
        } else {
            "LcOpNwdGeometry"
        };
        self.chunks
            .iter()
            .filter_map(|c| {
                let (scope, leaf) = c.name.rsplit_once('\\').unwrap_or(("", &c.name));
                (leaf == anchor).then_some(scope)
            })
            .collect()
    }
    pub(crate) fn block_index(&self, c: &Chunk) -> Result<Vec<u8>> {
        check!(
            c.flags == 1 && c.index_bytes > 0 && c.prefix_bytes > 0,
            "expected indexed zlib chunk"
        );
        inflate_exact(
            &self.range(
                c.offset + c.size - u64::from(c.index_bytes),
                c.index_bytes as usize,
            )?,
            self.limits.decoded_bytes,
        )
    }
}
