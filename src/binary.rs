use crate::{Result, invalid};
pub(crate) struct Cursor<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}
impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    pub fn left(&self) -> usize {
        self.data.len() - self.pos
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let value = self
            .data
            .get(self.pos..)
            .and_then(|b| b.get(..n))
            .ok_or_else(|| invalid(format!("truncated field at byte {} (need {n})", self.pos)))?;
        self.pos += n;
        Ok(value)
    }
    pub fn align(&mut self, n: usize) -> Result<()> {
        self.take(self.pos.wrapping_neg() & (n - 1))?;
        Ok(())
    }
    pub fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn u32(&mut self) -> Result<u32> {
        self.align(4)?;
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }
    pub fn u64(&mut self) -> Result<u64> {
        self.align(8)?;
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    pub fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_bits(self.u64()?))
    }
    pub fn string(&mut self) -> Result<Option<String>> {
        let n = self.u32()?;
        if n == u32::MAX {
            return Ok(None);
        }
        let b = self.take(n as usize)?;
        let end = b.iter().rposition(|v| *v != 0).map_or(0, |i| i + 1);
        Ok(Some(
            std::str::from_utf8(&b[..end])
                .map_err(|_| invalid("invalid UTF-8 string"))?
                .to_owned(),
        ))
    }
    pub fn count(&mut self, limit: usize) -> Result<usize> {
        let n = self.u32()? as usize;
        check!(n <= limit, "count exceeds reader limit");
        Ok(n)
    }
    pub fn exact(&self) -> Result<()> {
        check!(
            self.left() < 8 && self.data[self.pos..].iter().all(|&b| b == 0),
            format!(
                "unexpected record tail at byte {} ({} bytes)",
                self.pos,
                self.left()
            )
        );
        Ok(())
    }
}
pub(crate) fn inflate(input: &[u8], limit: usize) -> Result<(Vec<u8>, usize)> {
    // Use the low-level decoder so a truncated stream cannot look like a successful EOF.
    use flate2::{Decompress, FlushDecompress, Status};
    let mut stream = Decompress::new(true);
    let mut out = Vec::new();
    let mut buf = [0u8; 32768];
    loop {
        let start = stream.total_in() as usize;
        let before = stream.total_out() as usize;
        let status = stream
            .decompress(&input[start..], &mut buf, FlushDecompress::None)
            .map_err(|e| invalid(e.to_string()))?;
        let written = stream.total_out() as usize - before;
        check!(written <= limit - out.len(), "decoded byte limit exceeded");
        out.extend_from_slice(&buf[..written]);
        if status == Status::StreamEnd {
            return Ok((out, stream.total_in() as usize));
        }
        check!(
            written > 0 || stream.total_in() as usize > start,
            "truncated zlib stream"
        );
    }
}
pub(crate) fn inflate_exact(input: &[u8], limit: usize) -> Result<Vec<u8>> {
    let (data, n) = inflate(input, limit)?;
    check!(n == input.len(), "unexpected bytes following zlib stream");
    Ok(data)
}
