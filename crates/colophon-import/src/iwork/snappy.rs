//! Snappy decompression, as used by `.iwa` files.
//!
//! An `.iwa` file is a run of chunks: a zero byte, a 3-byte little-endian length, then a raw
//! Snappy block of that length (Apple's variant: no stream identifier, no CRCs).

/// Largest block this reader will expand; real iWork chunks are 64 KB.
const MAX_BLOCK: usize = 64 * 1024 * 1024;

fn varint(b: &[u8], pos: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    let mut shift = 0;
    loop {
        let c = *b.get(*pos)?;
        *pos += 1;
        v |= u64::from(c & 0x7f) << shift;
        if c & 0x80 == 0 {
            return Some(v);
        }
        shift += 7;
        if shift > 63 {
            return None;
        }
    }
}

/// Decompresses one raw Snappy block.
pub fn decompress_block(src: &[u8]) -> Result<Vec<u8>, String> {
    let mut i = 0;
    let want = varint(src, &mut i).ok_or("bad Snappy length")? as usize;
    if want > MAX_BLOCK {
        return Err(format!("Snappy block claims {want} bytes"));
    }
    let mut out: Vec<u8> = Vec::with_capacity(want);
    while i < src.len() {
        let tag = src[i];
        i += 1;
        match tag & 3 {
            0 => {
                let mut len = usize::from(tag >> 2);
                if len >= 60 {
                    let extra = len - 59;
                    let bytes = src.get(i..i + extra).ok_or("truncated Snappy literal length")?;
                    len = bytes.iter().rev().fold(0usize, |a, b| (a << 8) | usize::from(*b));
                    i += extra;
                }
                len += 1;
                let lit = src.get(i..i + len).ok_or("truncated Snappy literal")?;
                out.extend_from_slice(lit);
                i += len;
            }
            kind => {
                let (len, offset) = match kind {
                    1 => {
                        let b = *src.get(i).ok_or("truncated Snappy copy")?;
                        i += 1;
                        (usize::from((tag >> 2) & 7) + 4, (usize::from(tag >> 5) << 8) | usize::from(b))
                    }
                    2 => {
                        let b = src.get(i..i + 2).ok_or("truncated Snappy copy")?;
                        i += 2;
                        (usize::from(tag >> 2) + 1, usize::from(u16::from_le_bytes([b[0], b[1]])))
                    }
                    _ => {
                        let b = src.get(i..i + 4).ok_or("truncated Snappy copy")?;
                        i += 4;
                        (usize::from(tag >> 2) + 1, u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
                    }
                };
                if offset == 0 || offset > out.len() {
                    return Err("bad Snappy copy offset".into());
                }
                if out.len() + len > want {
                    return Err("Snappy output longer than declared".into());
                }
                let start = out.len() - offset;
                // The ranges may overlap (run-length style), so copy byte by byte.
                for k in 0..len {
                    let b = out[start + k];
                    out.push(b);
                }
            }
        }
        if out.len() > want {
            return Err("Snappy output longer than declared".into());
        }
    }
    if out.len() != want {
        return Err(format!("Snappy block is {} bytes, expected {want}", out.len()));
    }
    Ok(out)
}

/// Decompresses a whole `.iwa` file (a run of chunks) into the archive stream.
pub fn decompress_iwa(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(data.len() * 3);
    let mut i = 0;
    while i < data.len() {
        if data[i] != 0 {
            return Err(format!("unexpected chunk header byte {} at offset {i}", data[i]));
        }
        let head = data.get(i + 1..i + 4).ok_or("truncated chunk header")?;
        let len = usize::from(head[0]) | (usize::from(head[1]) << 8) | (usize::from(head[2]) << 16);
        i += 4;
        let block = data.get(i..i + len).ok_or("truncated chunk")?;
        out.extend_from_slice(&decompress_block(block)?);
        i += len;
    }
    Ok(out)
}

/// Test-only compressor: literals only, enough to wrap fixtures in the `.iwa` framing.
#[cfg(test)]
pub fn literal_block(data: &[u8]) -> Vec<u8> {
    let mut v = vec![];
    let mut n = data.len();
    loop {
        let c = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            v.push(c);
            break;
        }
        v.push(c | 0x80);
    }
    let l = data.len().max(1) - 1;
    if data.is_empty() {
        v.push(0);
        return v;
    }
    if l < 60 {
        v.push((l as u8) << 2);
    } else if l < 256 {
        v.push(60 << 2);
        v.push(l as u8);
    } else {
        v.push(61 << 2);
        v.extend_from_slice(&(l as u16).to_le_bytes());
    }
    v.extend_from_slice(data);
    v
}

/// Test-only: an archive stream wrapped as an `.iwa` file (chunks of at most 60,000 bytes).
#[cfg(test)]
pub fn iwa_file(stream: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    for part in stream.chunks(60_000) {
        let block = literal_block(part);
        out.extend_from_slice(&[0, block.len() as u8, (block.len() >> 8) as u8, (block.len() >> 16) as u8]);
        out.extend_from_slice(&block);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals() {
        assert_eq!(decompress_block(&literal_block(b"hello iWork")).unwrap(), b"hello iWork");
        let big: Vec<u8> = (0..200u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(decompress_block(&literal_block(&big)).unwrap(), big);
    }

    #[test]
    fn overlapping_copy_repeats_bytes() {
        // "ab" then a copy of length 6 at offset 2 -> "abababab".
        let mut b = vec![8u8, (1 << 2), b'a', b'b'];
        // tag type 1: len = ((tag>>2)&7)+4 = 6 -> (2<<2)|1, offset high bits 0, low byte 2
        b.push((2 << 2) | 1);
        b.push(2);
        assert_eq!(decompress_block(&b).unwrap(), b"abababab");
    }

    #[test]
    fn rejects_garbage() {
        assert!(decompress_block(&[5, 0x00, b'a']).is_err()); // declared 5, got 1
        assert!(decompress_block(&[4, (3 << 2) | 1, 9]).is_err()); // offset beyond output
        assert!(decompress_iwa(&[1, 0, 0, 0]).is_err());
        assert!(decompress_iwa(&[0, 9, 0, 0]).is_err());
    }

    #[test]
    fn iwa_chunks_concatenate() {
        let mut file = vec![];
        for part in [&b"one "[..], &b"two"[..]] {
            let block = literal_block(part);
            file.extend_from_slice(&[0, block.len() as u8, 0, 0]);
            file.extend_from_slice(&block);
        }
        assert_eq!(decompress_iwa(&file).unwrap(), b"one two");
    }
}
