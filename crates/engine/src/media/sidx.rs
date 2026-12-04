//! The `sidx` box (ISO/IEC 14496-12, 8.16.3), which lists the segments of a DASH
//! `SegmentBase` representation as byte ranges of its one file (plan D1).

use sluice_protocol::ErrorBody;

use super::{ByteRange, unsupported};

/// The segments the `sidx` box at the start of `bytes` lists, as byte ranges of the same
/// file. `bytes` were read from `index`, the representation's `indexRange`; the references
/// follow one another from the first byte after the box, moved on by its `first_offset`.
pub fn segments(bytes: &[u8], index: ByteRange) -> Result<Vec<ByteRange>, ErrorBody> {
    read(bytes, index).ok_or_else(unreadable)
}

/// A `sidx` box that is missing, truncated, inconsistent or too large to read.
pub(crate) fn unreadable() -> ErrorBody {
    unsupported("The stream's index could not be read")
}

fn read(bytes: &[u8], index: ByteRange) -> Option<Vec<ByteRange>> {
    let mut header = Reader(bytes);
    let size = header.u32()?;
    if header.take(4)? != b"sidx" {
        return None;
    }
    let size = match size {
        1 => header.u64()?,
        // The box runs to the end of what was read.
        0 => u64::try_from(bytes.len()).ok()?,
        size => u64::from(size),
    };
    let header_length = bytes.len() - header.0.len();
    let end = usize::try_from(size).ok()?;
    if end < header_length || end > bytes.len() {
        return None;
    }
    let mut body = Reader(&bytes[header_length..end]);
    let version = body.u8()?;
    body.take(3)?; // flags
    body.take(8)?; // reference_ID, timescale
    let first_offset = match version {
        0 => {
            body.take(4)?; // earliest_presentation_time
            u64::from(body.u32()?)
        }
        1 => {
            body.take(8)?;
            body.u64()?
        }
        _ => return None,
    };
    body.take(2)?; // reserved
    let count = body.u16()?;
    if count == 0 {
        return None;
    }
    let mut next = index.first.checked_add(size)?.checked_add(first_offset)?;
    let mut ranges = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let reference = body.u32()?;
        body.take(8)?; // subsegment_duration, the SAP fields
        // reference_type 1 points at another index, which D1 does not read.
        if reference & 0x8000_0000 != 0 {
            return None;
        }
        let length = u64::from(reference & 0x7FFF_FFFF);
        let last = next.checked_add(length.checked_sub(1)?)?;
        ranges.push(ByteRange { first: next, last });
        next = last.checked_add(1)?;
    }
    Some(ranges)
}

/// Big-endian reads that stop at the end of the bytes.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        self.array::<1>().map(|[byte]| byte)
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_be_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_be_bytes)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sluice_protocol::ErrorCode;

    /// A `sidx` box of `version` whose references are `sizes` bytes long, the first one
    /// `first_offset` bytes after the box.
    pub(crate) fn sidx_box(version: u8, first_offset: u64, sizes: &[u32]) -> Vec<u8> {
        let mut body = vec![version, 0, 0, 0];
        body.extend(1u32.to_be_bytes()); // reference_ID
        body.extend(90_000u32.to_be_bytes()); // timescale
        if version == 0 {
            body.extend(0u32.to_be_bytes());
            body.extend(u32::try_from(first_offset).unwrap().to_be_bytes());
        } else {
            body.extend(0u64.to_be_bytes());
            body.extend(first_offset.to_be_bytes());
        }
        body.extend([0, 0]); // reserved
        body.extend(u16::try_from(sizes.len()).unwrap().to_be_bytes());
        for size in sizes {
            body.extend(size.to_be_bytes()); // reference_type 0: media
            body.extend(180_000u32.to_be_bytes()); // subsegment_duration
            body.extend(0x9000_0000u32.to_be_bytes()); // starts with SAP type 1
        }
        let mut boxed = u32::try_from(body.len() + 8)
            .unwrap()
            .to_be_bytes()
            .to_vec();
        boxed.extend(b"sidx");
        boxed.extend(body);
        boxed
    }

    /// The index range a box read from byte 862 has.
    fn index_of(bytes: &[u8]) -> ByteRange {
        ByteRange {
            first: 862,
            last: 862 + u64::try_from(bytes.len()).unwrap() - 1,
        }
    }

    fn ranges(pairs: &[(u64, u64)]) -> Vec<ByteRange> {
        pairs
            .iter()
            .map(|&(first, last)| ByteRange { first, last })
            .collect()
    }

    /// The references follow one another from the first byte after the box, moved on by
    /// `first_offset`.
    #[test]
    fn both_versions_give_the_byte_ranges_of_the_references() {
        for version in [0, 1] {
            let bytes = sidx_box(version, 0, &[1000, 2000, 500]);
            let after = 862 + u64::try_from(bytes.len()).unwrap();
            assert_eq!(
                segments(&bytes, index_of(&bytes)).unwrap(),
                ranges(&[
                    (after, after + 999),
                    (after + 1000, after + 2999),
                    (after + 3000, after + 3499)
                ]),
                "version {version}"
            );
            let moved = sidx_box(version, 16, &[1000]);
            let after = 862 + u64::try_from(moved.len()).unwrap();
            assert_eq!(
                segments(&moved, index_of(&moved)).unwrap(),
                ranges(&[(after + 16, after + 1015)]),
                "version {version} with an offset"
            );
        }
    }

    fn unreadable(bytes: &[u8]) {
        let error = segments(bytes, index_of(bytes)).unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                ErrorCode::UnsupportedStream,
                "The stream's index could not be read"
            )
        );
    }

    #[test]
    fn a_truncated_box_cannot_be_read() {
        let bytes = sidx_box(0, 0, &[1000, 2000]);
        for length in [0, 4, 8, 20, bytes.len() - 1] {
            unreadable(&bytes[..length]);
        }
    }

    #[test]
    fn a_box_that_is_not_a_sidx_or_lies_about_itself_cannot_be_read() {
        let mut other = sidx_box(0, 0, &[1000]);
        other[4..8].copy_from_slice(b"styp");
        unreadable(&other);

        let mut unknown_version = sidx_box(0, 0, &[1000]);
        unknown_version[8] = 2;
        unreadable(&unknown_version);

        // The box says it holds more references than it has bytes for.
        let mut more = sidx_box(0, 0, &[1000]);
        let count_at = more.len() - 12 - 2;
        more[count_at..count_at + 2].copy_from_slice(&2u16.to_be_bytes());
        unreadable(&more);

        // A size smaller than its own header.
        let mut tiny = sidx_box(0, 0, &[1000]);
        tiny[0..4].copy_from_slice(&7u32.to_be_bytes());
        unreadable(&tiny);
    }

    /// D1 reads one level of index: a reference to another `sidx`, an empty index or an empty
    /// segment is refused.
    #[test]
    fn nested_indexes_and_empty_references_are_refused() {
        let mut nested = sidx_box(0, 0, &[1000]);
        let reference_at = nested.len() - 12;
        nested[reference_at] |= 0x80;
        unreadable(&nested);
        unreadable(&sidx_box(0, 0, &[]));
        unreadable(&sidx_box(1, 0, &[1000, 0]));
    }

    /// A range past the last byte an offset can name is refused, not wrapped.
    #[test]
    fn ranges_past_the_last_nameable_byte_are_refused() {
        let bytes = sidx_box(1, u64::MAX - 1000, &[1000]);
        unreadable(&bytes);
    }
}
