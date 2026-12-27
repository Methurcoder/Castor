//! Strict binary property list (`bplist00`) reader.
//!
//! Every object in the offset table is validated up front, including objects
//! no model field reads, and every reference is checked for cycles. All
//! arithmetic is checked and every collection has a size limit.

use std::collections::HashSet;

use crate::error::{malformed, FormatError, Result};
use crate::{
    MAX_PLIST_COLLECTION_ENTRIES, MAX_PLIST_DEPTH, MAX_PLIST_DICT_ENTRIES, MAX_PLIST_OBJECTS,
    MAX_VALIDATION_KEY_BYTES, MAX_VALIDATION_STEPS,
};

fn be(bytes: &[u8]) -> u64 {
    let mut value = 0u64;
    for &byte in bytes {
        value = (value << 8) | byte as u64;
    }
    value
}

/// One entry of the offset table: a decoded big-endian integer.
#[derive(Clone, Copy)]
pub(crate) struct Refs<'a> {
    bytes: &'a [u8],
    width: usize,
    count: usize,
}

impl Refs<'_> {
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn get(&self, index: usize) -> Result<usize> {
        if index >= self.count || self.width == 0 {
            return malformed("ref");
        }
        let start = index.checked_mul(self.width).ok_or(FormatError::Malformed("ref"))?;
        let end = start.checked_add(self.width).ok_or(FormatError::Malformed("ref"))?;
        let slice = self.bytes.get(start..end).ok_or(FormatError::Malformed("ref"))?;
        usize::try_from(be(slice)).map_err(|_| FormatError::Malformed("ref"))
    }
}

/// Dictionary keys and values as parallel reference lists. Key strings are
/// not decoded until looked up, so hostile dictionaries never allocate large
/// key tables.
#[derive(Clone, Copy)]
pub(crate) struct DictView<'a> {
    keys: Refs<'a>,
    values: Refs<'a>,
    len: usize,
}

impl<'a> DictView<'a> {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn key(&self, index: usize) -> Result<usize> {
        if index >= self.len {
            return malformed("dict");
        }
        self.keys.get(index)
    }

    pub fn value(&self, index: usize) -> Result<usize> {
        if index >= self.len {
            return malformed("dict");
        }
        self.values.get(index)
    }

    /// First value whose key string equals `name` (keys are unique because the
    /// full-table check rejects duplicates).
    pub fn get(&self, bp: &Bp<'a>, name: &str) -> Result<Option<usize>> {
        for index in 0..self.len {
            let key_ref = self.keys.get(index)?;
            if bp.str_equals(key_ref, name)? {
                return Ok(Some(self.values.get(index)?));
            }
        }
        Ok(None)
    }
}

struct CheckBudget {
    steps: usize,
    key_bytes: usize,
}

impl CheckBudget {
    fn new() -> Self {
        Self {
            steps: MAX_VALIDATION_STEPS,
            key_bytes: MAX_VALIDATION_KEY_BYTES,
        }
    }

    fn step(&mut self) -> Result<()> {
        if self.steps == 0 {
            Err(FormatError::Limit("validation steps"))
        } else {
            self.steps -= 1;
            Ok(())
        }
    }

    fn key_bytes(&mut self, bytes: usize) -> Result<()> {
        if bytes > self.key_bytes {
            Err(FormatError::Limit("validation key bytes"))
        } else {
            self.key_bytes -= bytes;
            Ok(())
        }
    }
}

enum Frame<'a> {
    Container {
        obj: usize,
        refs: Refs<'a>,
        next: usize,
        max_child_depth: u16,
    },
}

pub(crate) struct Bp<'a> {
    data: &'a [u8],
    off: usize,
    osz: usize,
    rsz: usize,
    n: usize,
    pub(crate) top: usize,
}

impl<'a> Bp<'a> {
    pub fn new(data: &'a [u8]) -> Result<Self> {
        if data.len() < 40 || &data[..8] != b"bplist00" {
            return malformed("header");
        }
        let trailer = &data[data.len() - 32..];
        let osz = trailer[6] as usize;
        let rsz = trailer[7] as usize;
        if !(1..=8).contains(&osz) || !(1..=8).contains(&rsz) {
            return malformed("trailer");
        }
        let n_raw = be(&trailer[8..16]);
        let top_raw = be(&trailer[16..24]);
        let off_raw = be(&trailer[24..32]);
        if n_raw == 0 {
            return malformed("trailer");
        }
        let n = usize::try_from(n_raw).map_err(|_| FormatError::Malformed("trailer"))?;
        let top = usize::try_from(top_raw).map_err(|_| FormatError::Malformed("trailer"))?;
        let off = usize::try_from(off_raw).map_err(|_| FormatError::Malformed("trailer"))?;
        if n > MAX_PLIST_OBJECTS {
            return Err(FormatError::Limit("plist objects"));
        }
        if top >= n || off < 8 {
            return malformed("trailer");
        }
        let table_end = n
            .checked_mul(osz)
            .and_then(|size| size.checked_add(off))
            .and_then(|end| end.checked_add(32));
        if table_end != Some(data.len()) {
            return malformed("table");
        }
        Ok(Self {
            data,
            off,
            osz,
            rsz,
            n,
            top,
        })
    }

    /// Every object in the table must be well formed, also under keys nobody
    /// reads and objects nothing references. Shared sub-objects (a DAG) are
    /// fine; reference cycles are rejected. The walk is iterative so deeply
    /// nested input cannot overflow the stack; its depth, visited edges and
    /// decoded key bytes are bounded.
    pub fn check(&self) -> Result<()> {
        let mut seen = Vec::new();
        seen.try_reserve_exact(self.n).map_err(|_| FormatError::Allocation)?;
        seen.resize(self.n, 0u8);
        let mut depths: Vec<u16> = Vec::new();
        depths
            .try_reserve_exact(self.n)
            .map_err(|_| FormatError::Allocation)?;
        depths.resize(self.n, 0u16);
        let mut stack: Vec<Frame<'a>> = Vec::new();
        stack
            .try_reserve(MAX_PLIST_DEPTH.min(self.n).max(1))
            .map_err(|_| FormatError::Allocation)?;
        let mut budget = CheckBudget::new();
        for root in 0..self.n {
            if seen[root] == 2 {
                continue;
            }
            self.enter(root, &mut seen, &mut depths, &mut stack, &mut budget)?;
            while let Some(frame) = stack.last_mut() {
                let next = match frame {
                    Frame::Container { refs, next, .. } => {
                        if *next >= refs.len() {
                            None
                        } else {
                            let index = *next;
                            *next += 1;
                            Some(refs.get(index))
                        }
                    }
                };
                match next {
                    None => {
                        let (obj, height) = {
                            let frame = stack.last().expect("frame exists");
                            let height = match frame {
                                Frame::Container {
                                    obj,
                                    max_child_depth,
                                    ..
                                } => {
                                    let height = max_child_depth.saturating_add(1);
                                    (*obj, height)
                                }
                            };
                            height
                        };
                        if height as usize > MAX_PLIST_DEPTH {
                            return Err(FormatError::Limit("plist depth"));
                        }
                        depths[obj] = height;
                        seen[obj] = 2;
                        stack.pop();
                        if let Some(Frame::Container {
                            max_child_depth: parent_max,
                            ..
                        }) = stack.last_mut()
                        {
                            if height > *parent_max {
                                *parent_max = height;
                            }
                        }
                    }
                    Some(Ok(child)) => {
                        budget.step()?;
                        if let Some(height) =
                            self.enter(child, &mut seen, &mut depths, &mut stack, &mut budget)?
                        {
                            if let Some(Frame::Container {
                                max_child_depth: parent_max,
                                ..
                            }) = stack.last_mut()
                            {
                                if height > *parent_max {
                                    *parent_max = height;
                                }
                            }
                        }
                    }
                    Some(Err(error)) => return Err(error),
                }
            }
        }
        Ok(())
    }

    /// Returns `Some(height)` when the object was already validated or is a
    /// scalar, and `None` when a container frame was pushed for it.
    fn enter(
        &self,
        obj: usize,
        seen: &mut [u8],
        depths: &mut [u16],
        stack: &mut Vec<Frame<'a>>,
        budget: &mut CheckBudget,
    ) -> Result<Option<u16>> {
        budget.step()?;
        if obj >= self.n {
            return malformed("ref");
        }
        if seen[obj] == 2 {
            return Ok(Some(depths[obj]));
        }
        if seen[obj] == 1 {
            return malformed("cycle");
        }
        seen[obj] = 1;
        let (marker, payload) = self.at(obj)?;
        match marker {
            0x08 | 0x09 => {
                seen[obj] = 2;
                depths[obj] = 0;
                Ok(Some(0))
            }
            0x10..=0x13 => {
                self.span(payload, 1usize << (marker & 15))?;
                seen[obj] = 2;
                depths[obj] = 0;
                Ok(Some(0))
            }
            0x22 => {
                self.span(payload, 4)?;
                seen[obj] = 2;
                depths[obj] = 0;
                Ok(Some(0))
            }
            0x23 | 0x33 => {
                self.span(payload, 8)?;
                seen[obj] = 2;
                depths[obj] = 0;
                Ok(Some(0))
            }
            0x40..=0x4f => {
                self.data_range(obj)?;
                seen[obj] = 2;
                depths[obj] = 0;
                Ok(Some(0))
            }
            0x50..=0x6f => {
                self.validate_text(obj)?;
                seen[obj] = 2;
                depths[obj] = 0;
                Ok(Some(0))
            }
            0xa0..=0xaf => {
                let refs = self.array(obj)?;
                if stack.len() >= MAX_PLIST_DEPTH {
                    return Err(FormatError::Limit("plist depth"));
                }
                stack.try_reserve(1).map_err(|_| FormatError::Allocation)?;
                stack.push(Frame::Container {
                    obj,
                    refs,
                    next: 0,
                    max_child_depth: 0,
                });
                Ok(None)
            }
            0xd0..=0xdf => {
                let view = self.dict_view(obj)?;
                self.validate_dict_keys(&view, budget)?;
                if stack.len() >= MAX_PLIST_DEPTH {
                    return Err(FormatError::Limit("plist depth"));
                }
                stack.try_reserve(1).map_err(|_| FormatError::Allocation)?;
                stack.push(Frame::Container {
                    obj,
                    refs: view.values,
                    next: 0,
                    max_child_depth: 0,
                });
                Ok(None)
            }
            _ => malformed("marker"),
        }
    }

    fn validate_dict_keys(&self, view: &DictView<'a>, budget: &mut CheckBudget) -> Result<()> {
        let mut keys: HashSet<String> = HashSet::new();
        for index in 0..view.len {
            let key_ref = view.key(index)?;
            let (high, _, count) = self.text_raw(key_ref)?;
            // Upper bound on decoded UTF-8 bytes plus bookkeeping overhead.
            let cost = if high == 0x50 {
                count.checked_add(8)
            } else {
                count.checked_mul(3).and_then(|bytes| bytes.checked_add(8))
            }
            .ok_or(FormatError::Limit("validation key bytes"))?;
            budget.key_bytes(cost)?;
            let key = self.text(key_ref)?;
            if key == "$null" {
                return malformed("null key");
            }
            keys.try_reserve(1).map_err(|_| FormatError::Allocation)?;
            if !keys.insert(key) {
                return malformed("duplicate key");
            }
        }
        Ok(())
    }

    fn offset_at(&self, obj: usize) -> Result<usize> {
        if obj >= self.n {
            return malformed("ref");
        }
        let pos = obj
            .checked_mul(self.osz)
            .and_then(|offset| offset.checked_add(self.off))
            .ok_or(FormatError::Malformed("offset"))?;
        let end = pos.checked_add(self.osz).ok_or(FormatError::Malformed("offset"))?;
        let slot = self.data.get(pos..end).ok_or(FormatError::Malformed("offset"))?;
        let offset = usize::try_from(be(slot)).map_err(|_| FormatError::Malformed("offset"))?;
        if offset < 8 || offset >= self.off {
            return malformed("offset");
        }
        Ok(offset)
    }

    fn at(&self, obj: usize) -> Result<(u8, usize)> {
        let offset = self.offset_at(obj)?;
        let marker = *self.data.get(offset).ok_or(FormatError::Malformed("marker"))?;
        let payload = offset.checked_add(1).ok_or(FormatError::Malformed("marker"))?;
        Ok((marker, payload))
    }

    fn span(&self, start: usize, length: usize) -> Result<&'a [u8]> {
        let end = start
            .checked_add(length)
            .ok_or(FormatError::Malformed("len"))?;
        if end > self.off {
            return malformed("len");
        }
        self.data
            .get(start..end)
            .ok_or(FormatError::Malformed("len"))
    }

    fn count(&self, marker: u8, payload: usize) -> Result<(usize, usize)> {
        let low = (marker & 15) as usize;
        if low != 15 {
            return Ok((low, payload));
        }
        let marker_pos = payload;
        let count_marker = *self.data.get(marker_pos).ok_or(FormatError::Malformed("count"))?;
        if count_marker & 0xf0 != 0x10 || count_marker & 15 > 3 {
            return malformed("count");
        }
        let width = 1usize << (count_marker & 15);
        let start = marker_pos.checked_add(1).ok_or(FormatError::Malformed("count"))?;
        let bytes = self.span(start, width)?;
        let count = usize::try_from(be(bytes)).map_err(|_| FormatError::Malformed("count"))?;
        let next = start.checked_add(width).ok_or(FormatError::Malformed("count"))?;
        Ok((count, next))
    }

    pub fn int(&self, obj: usize) -> Result<i64> {
        let (marker, payload) = self.at(obj)?;
        match marker {
            0x10..=0x13 => {
                let width = 1usize << (marker & 15);
                let bytes = self.span(payload, width)?;
                // 8-byte values are two's complement; narrower ones are
                // positive and fit i64 directly.
                Ok(be(bytes) as i64)
            }
            _ => malformed("int"),
        }
    }

    /// Double for CGRect / Double fields: 8-byte real, 4-byte real (Swift's
    /// decoder accepts it), or an integer (also accepted by Swift).
    pub fn real(&self, obj: usize) -> Result<f64> {
        let (marker, payload) = self.at(obj)?;
        match marker {
            0x22 => {
                let bytes = self.span(payload, 4)?;
                Ok(f32::from_bits(be(bytes) as u32) as f64)
            }
            0x23 => {
                let bytes = self.span(payload, 8)?;
                Ok(f64::from_bits(be(bytes)))
            }
            0x10..=0x13 => {
                let width = 1usize << (marker & 15);
                let bytes = self.span(payload, width)?;
                Ok(be(bytes) as i64 as f64)
            }
            _ => malformed("real"),
        }
    }

    /// Float field: 4-byte real, or an 8-byte real exactly representable as
    /// Float. An 8-byte NaN is rejected too (Swift would read it, so rejecting
    /// only sends the file back to Swift).
    pub fn f32(&self, obj: usize) -> Result<f32> {
        let (marker, payload) = self.at(obj)?;
        match marker {
            0x22 => {
                let bytes = self.span(payload, 4)?;
                Ok(f32::from_bits(be(bytes) as u32))
            }
            0x23 => {
                let bytes = self.span(payload, 8)?;
                let value = f64::from_bits(be(bytes));
                let narrowed = value as f32;
                if value.is_nan() || narrowed as f64 != value {
                    return malformed("inexact float");
                }
                Ok(narrowed)
            }
            _ => malformed("real"),
        }
    }

    pub fn data_range(&self, obj: usize) -> Result<(usize, usize)> {
        let (marker, payload) = self.at(obj)?;
        if marker & 0xf0 != 0x40 {
            return malformed("data");
        }
        let (count, start) = self.count(marker, payload)?;
        self.span(start, count)?;
        Ok((start, count))
    }

    #[allow(dead_code)]
    pub fn data(&self, obj: usize) -> Result<&'a [u8]> {
        let (start, count) = self.data_range(obj)?;
        let end = start.checked_add(count).ok_or(FormatError::Malformed("len"))?;
        self.data.get(start..end).ok_or(FormatError::Malformed("len"))
    }

    fn text_raw(&self, obj: usize) -> Result<(u8, usize, usize)> {
        let (marker, payload) = self.at(obj)?;
        let high = marker & 0xf0;
        if high != 0x50 && high != 0x60 {
            return malformed("string");
        }
        let (count, start) = self.count(marker, payload)?;
        Ok((high, start, count))
    }

    /// Upper bound on the UTF-8 byte length the string will decode to.
    pub fn text_max_utf8_len(&self, obj: usize) -> Result<usize> {
        let (high, _, count) = self.text_raw(obj)?;
        if high == 0x50 {
            Ok(count)
        } else {
            count.checked_mul(3).ok_or(FormatError::Limit("string"))
        }
    }

    fn validate_text(&self, obj: usize) -> Result<()> {
        let (high, start, count) = self.text_raw(obj)?;
        if high == 0x50 {
            let bytes = self.span(start, count)?;
            if !bytes.is_ascii() {
                return malformed("ascii");
            }
            return Ok(());
        }
        let byte_len = count.checked_mul(2).ok_or(FormatError::Malformed("utf16"))?;
        let bytes = self.span(start, byte_len)?;
        for decoded in
            char::decode_utf16(bytes.chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]])))
        {
            if decoded.is_err() {
                return malformed("utf16");
            }
        }
        Ok(())
    }

    pub fn text(&self, obj: usize) -> Result<String> {
        let (high, start, count) = self.text_raw(obj)?;
        if high == 0x50 {
            let bytes = self.span(start, count)?;
            if !bytes.is_ascii() {
                return malformed("ascii");
            }
            let mut text = String::new();
            text.try_reserve_exact(count).map_err(|_| FormatError::Allocation)?;
            text.push_str(std::str::from_utf8(bytes).map_err(|_| FormatError::Malformed("ascii"))?);
            return Ok(text);
        }
        let byte_len = count.checked_mul(2).ok_or(FormatError::Malformed("utf16"))?;
        let bytes = self.span(start, byte_len)?;
        let capacity = count.checked_mul(3).ok_or(FormatError::Malformed("utf16"))?;
        let mut text = String::new();
        text.try_reserve(capacity).map_err(|_| FormatError::Allocation)?;
        for decoded in
            char::decode_utf16(bytes.chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]])))
        {
            let ch = decoded.map_err(|_| FormatError::Malformed("utf16"))?;
            text.push(ch);
        }
        Ok(text)
    }

    /// Required or optional string read through `str`: a literal "$null"
    /// string is the property list null marker and is rejected.
    pub fn str(&self, obj: usize) -> Result<String> {
        let text = self.text(obj)?;
        if text == "$null" {
            return malformed("null string");
        }
        Ok(text)
    }

    /// Compare a plist string object with `target` without allocating.
    pub fn str_equals(&self, obj: usize, target: &str) -> Result<bool> {
        let (high, start, count) = self.text_raw(obj)?;
        if high == 0x50 {
            let bytes = self.span(start, count)?;
            if !bytes.is_ascii() {
                return malformed("ascii");
            }
            return Ok(bytes == target.as_bytes());
        }
        let byte_len = count.checked_mul(2).ok_or(FormatError::Malformed("utf16"))?;
        let bytes = self.span(start, byte_len)?;
        let mut chars = target.chars();
        for decoded in
            char::decode_utf16(bytes.chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]])))
        {
            let ch = decoded.map_err(|_| FormatError::Malformed("utf16"))?;
            match chars.next() {
                Some(expected) if expected == ch => {}
                _ => return Ok(false),
            }
        }
        Ok(chars.next().is_none())
    }

    pub fn array(&self, obj: usize) -> Result<Refs<'a>> {
        let (marker, payload) = self.at(obj)?;
        if marker & 0xf0 != 0xa0 {
            return malformed("array");
        }
        let (count, start) = self.count(marker, payload)?;
        if count > MAX_PLIST_COLLECTION_ENTRIES {
            return Err(FormatError::Limit("array entries"));
        }
        let byte_len = count.checked_mul(self.rsz).ok_or(FormatError::Malformed("array"))?;
        let bytes = self.span(start, byte_len)?;
        Ok(Refs {
            bytes,
            width: self.rsz,
            count,
        })
    }

    pub fn dict_view(&self, obj: usize) -> Result<DictView<'a>> {
        let (marker, payload) = self.at(obj)?;
        if marker & 0xf0 != 0xd0 {
            return malformed("dict");
        }
        let (count, start) = self.count(marker, payload)?;
        if count > MAX_PLIST_DICT_ENTRIES {
            return Err(FormatError::Limit("dict entries"));
        }
        let width = count.checked_mul(self.rsz).ok_or(FormatError::Malformed("dict"))?;
        let keys = self.span(start, width)?;
        let values_start = start.checked_add(width).ok_or(FormatError::Malformed("dict"))?;
        let values = self.span(values_start, width)?;
        Ok(DictView {
            keys: Refs {
                bytes: keys,
                width: self.rsz,
                count,
            },
            values: Refs {
                bytes: values,
                width: self.rsz,
                count,
            },
            len: count,
        })
    }
}
