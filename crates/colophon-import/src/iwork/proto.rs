//! A schema-less Protocol Buffers wire-format reader.
//!
//! iWork's schemas are not published, so messages are read by field number: [`Msg::parse`] splits a
//! message into `(field, value)` pairs and the typed getters below pick fields out by number. Unknown
//! fields are simply never asked for.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Val<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    Fixed32(u32),
}

/// Reads a varint at `*pos` and advances it.
pub fn read_varint(b: &[u8], pos: &mut usize) -> Option<u64> {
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

#[derive(Debug, Clone, Default)]
pub struct Msg<'a> {
    fields: Vec<(u32, Val<'a>)>,
}

impl<'a> Msg<'a> {
    /// Splits `buf` into fields; `None` when it is not a well-formed message.
    pub fn parse(buf: &'a [u8]) -> Option<Msg<'a>> {
        let mut fields = Vec::new();
        let mut i = 0;
        while i < buf.len() {
            let key = read_varint(buf, &mut i)?;
            let num = u32::try_from(key >> 3).ok().filter(|n| *n != 0)?;
            let val = match key & 7 {
                0 => Val::Varint(read_varint(buf, &mut i)?),
                1 => {
                    let b = buf.get(i..i + 8)?;
                    i += 8;
                    Val::Fixed64(u64::from_le_bytes(b.try_into().ok()?))
                }
                2 => {
                    let len = usize::try_from(read_varint(buf, &mut i)?).ok()?;
                    let b = buf.get(i..i.checked_add(len)?)?;
                    i += len;
                    Val::Bytes(b)
                }
                5 => {
                    let b = buf.get(i..i + 4)?;
                    i += 4;
                    Val::Fixed32(u32::from_le_bytes(b.try_into().ok()?))
                }
                _ => return None,
            };
            fields.push((num, val));
        }
        Some(Msg { fields })
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn has(&self, n: u32) -> bool {
        self.fields.iter().any(|(k, _)| *k == n)
    }

    /// Every value of field `n`, in order.
    pub fn all(&self, n: u32) -> impl Iterator<Item = Val<'a>> + '_ {
        self.fields.iter().filter(move |(k, _)| *k == n).map(|(_, v)| *v)
    }

    /// The last value of field `n` (protobuf: the last occurrence wins).
    pub fn get(&self, n: u32) -> Option<Val<'a>> {
        self.all(n).last()
    }

    pub fn u64(&self, n: u32) -> Option<u64> {
        match self.get(n)? {
            Val::Varint(v) | Val::Fixed64(v) => Some(v),
            Val::Fixed32(v) => Some(u64::from(v)),
            Val::Bytes(_) => None,
        }
    }

    pub fn u32(&self, n: u32) -> Option<u32> {
        self.u64(n).and_then(|v| u32::try_from(v).ok())
    }

    pub fn bool(&self, n: u32) -> Option<bool> {
        self.u64(n).map(|v| v != 0)
    }

    pub fn f32(&self, n: u32) -> Option<f32> {
        match self.get(n)? {
            Val::Fixed32(v) => Some(f32::from_bits(v)),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn f64(&self, n: u32) -> Option<f64> {
        match self.get(n)? {
            Val::Fixed64(v) => Some(f64::from_bits(v)),
            _ => None,
        }
    }

    pub fn bytes(&self, n: u32) -> Option<&'a [u8]> {
        match self.get(n)? {
            Val::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn str(&self, n: u32) -> Option<&'a str> {
        std::str::from_utf8(self.bytes(n)?).ok()
    }

    /// All string values of a repeated string field.
    pub fn strs(&self, n: u32) -> Vec<&'a str> {
        self.all(n).filter_map(|v| if let Val::Bytes(b) = v { std::str::from_utf8(b).ok() } else { None }).collect()
    }

    pub fn msg(&self, n: u32) -> Option<Msg<'a>> {
        Msg::parse(self.bytes(n)?)
    }

    pub fn msgs(&self, n: u32) -> Vec<Msg<'a>> {
        self.all(n).filter_map(|v| if let Val::Bytes(b) = v { Msg::parse(b) } else { None }).collect()
    }

    /// A `TSP.Reference` / `TSP.DataReference` field: the object id inside the sub-message.
    pub fn reference(&self, n: u32) -> Option<u64> {
        self.msg(n)?.u64(1)
    }

    pub fn references(&self, n: u32) -> Vec<u64> {
        self.msgs(n).iter().filter_map(|m| m.u64(1)).collect()
    }

    /// `TSP.Point` / `TSP.Size`: two floats in fields 1 and 2.
    pub fn pair(&self, n: u32) -> Option<(f32, f32)> {
        let m = self.msg(n)?;
        Some((m.f32(1).unwrap_or(0.0), m.f32(2).unwrap_or(0.0)))
    }

    /// A packed repeated varint field (or repeated unpacked varints).
    pub fn packed_u64(&self, n: u32) -> Vec<u64> {
        let mut out = vec![];
        for v in self.all(n) {
            match v {
                Val::Varint(x) => out.push(x),
                Val::Bytes(b) => {
                    let mut i = 0;
                    while let Some(x) = read_varint(b, &mut i) {
                        out.push(x);
                    }
                }
                _ => {}
            }
        }
        out
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn varint(mut n: u64) -> Vec<u8> {
        let mut v = vec![];
        loop {
            let c = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                v.push(c);
                return v;
            }
            v.push(c | 0x80);
        }
    }

    /// Test helpers that build messages the way the real files are laid out.
    pub fn field_varint(num: u32, v: u64) -> Vec<u8> {
        let mut o = varint(u64::from(num) << 3);
        o.extend(varint(v));
        o
    }
    pub fn field_bytes(num: u32, b: &[u8]) -> Vec<u8> {
        let mut o = varint((u64::from(num) << 3) | 2);
        o.extend(varint(b.len() as u64));
        o.extend_from_slice(b);
        o
    }
    pub fn field_f32(num: u32, v: f32) -> Vec<u8> {
        let mut o = varint((u64::from(num) << 3) | 5);
        o.extend_from_slice(&v.to_le_bytes());
        o
    }
    pub fn field_f64(num: u32, v: f64) -> Vec<u8> {
        let mut o = varint((u64::from(num) << 3) | 1);
        o.extend_from_slice(&v.to_le_bytes());
        o
    }
    pub fn reference(num: u32, id: u64) -> Vec<u8> {
        field_bytes(num, &field_varint(1, id))
    }

    #[test]
    fn reads_every_wire_type() {
        let mut b = field_varint(1, 300);
        b.extend(field_f32(2, 1.5));
        b.extend(field_f64(3, -2.25));
        b.extend(field_bytes(4, b"hi"));
        b.extend(reference(5, 77));
        b.extend(field_varint(1, 9)); // last wins
        let m = Msg::parse(&b).unwrap();
        assert_eq!(m.u64(1), Some(9));
        assert_eq!(m.all(1).count(), 2);
        assert_eq!(m.f32(2), Some(1.5));
        assert_eq!(m.f64(3), Some(-2.25));
        assert_eq!(m.str(4), Some("hi"));
        assert_eq!(m.reference(5), Some(77));
        assert!(m.has(5) && !m.has(6));
        assert_eq!(m.bool(1), Some(true));
    }

    #[test]
    fn rejects_malformed() {
        assert!(Msg::parse(&[0x08]).is_none()); // varint missing
        assert!(Msg::parse(&[0x12, 5, 1]).is_none()); // truncated bytes
        assert!(Msg::parse(&[0x0b]).is_none()); // group start
        assert!(Msg::parse(&[0x00, 0x01]).is_none()); // field 0
        assert!(Msg::parse(&[]).unwrap().is_empty());
    }

    #[test]
    fn pairs_and_packed() {
        let mut inner = field_f32(1, 3.0);
        inner.extend(field_f32(2, 4.0));
        let mut b = field_bytes(1, &inner);
        let mut packed = varint(1);
        packed.extend(varint(500));
        b.extend(field_bytes(2, &packed));
        let m = Msg::parse(&b).unwrap();
        assert_eq!(m.pair(1), Some((3.0, 4.0)));
        assert_eq!(m.packed_u64(2), vec![1, 500]);
    }
}
