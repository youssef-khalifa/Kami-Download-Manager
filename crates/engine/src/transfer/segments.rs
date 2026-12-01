//! A download's ranges and the bytes received in each: the split rule (plan B5), the
//! connection budget and completion. No I/O.

use std::cmp::Reverse;

use crate::error::EngineError;
use crate::model::SegmentRow;
use crate::store::check_segments;

/// A range handed to one connection: from `from` up to `to` (exclusive; `None` for the rest of
/// a file of unknown size). The connection asks [`SegmentMap::next_piece`] for each request,
/// because a split may move the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claim {
    pub idx: u32,
    pub from: u64,
    pub to: Option<u64>,
}

#[derive(Debug, Clone)]
struct Segment {
    idx: u32,
    start: u64,
    end: Option<u64>,
    received: u64,
    /// A connection is filling this segment.
    owned: bool,
    /// End of the piece its connection has asked for; a split never cuts before it.
    in_flight_end: Option<u64>,
}

impl Segment {
    fn position(&self) -> u64 {
        self.start + self.received
    }

    fn is_done(&self) -> bool {
        self.end.is_some_and(|end| self.position() >= end)
    }

    /// Where a split may begin and where it would end: what is left after the piece in flight.
    fn splittable(&self) -> Option<(u64, u64)> {
        let end = self.end?;
        let from = self.position().max(self.in_flight_end.unwrap_or(0));
        (from < end).then_some((from, end))
    }

    fn row(&self) -> SegmentRow {
        SegmentRow {
            idx: self.idx,
            start: self.start,
            end: self.end,
            received: self.received,
        }
    }
}

/// Which bytes of a download have arrived, and which connection fills which range.
#[derive(Debug, Clone)]
pub struct SegmentMap {
    total: Option<u64>,
    resumable: bool,
    /// In `idx` order.
    segments: Vec<Segment>,
    next_idx: u32,
    /// A claim has cut a segment in two since [`take_split`](Self::take_split) last looked.
    split: bool,
}

impl SegmentMap {
    /// A fresh map: one segment over the whole file, or none for an empty file.
    pub fn new(total: Option<u64>, resumable: bool) -> Self {
        let segments = if total == Some(0) {
            Vec::new()
        } else {
            vec![Segment {
                idx: 0,
                start: 0,
                end: total,
                received: 0,
                owned: false,
                in_flight_end: None,
            }]
        };
        Self {
            total,
            resumable,
            segments,
            next_idx: 1,
            split: false,
        }
    }

    /// The map saved at the last checkpoint. Refuses rows that do not cover the file exactly.
    pub fn from_rows(
        total: Option<u64>,
        resumable: bool,
        rows: &[SegmentRow],
    ) -> Result<Self, EngineError> {
        check_segments(rows, total)?;
        let mut segments: Vec<Segment> = rows
            .iter()
            .map(|row| Segment {
                idx: row.idx,
                start: row.start,
                end: row.end,
                received: row.received,
                owned: false,
                in_flight_end: None,
            })
            .collect();
        segments.sort_by_key(|segment| segment.idx);
        let next_idx = match segments.last() {
            None => 0,
            Some(last) => last.idx.checked_add(1).ok_or_else(|| {
                EngineError::Inconsistent("no segment idx is left for a split".into())
            })?,
        };
        Ok(Self {
            total,
            resumable,
            segments,
            next_idx,
            split: false,
        })
    }

    /// Whether a claim has cut a segment in two since the last call (B10 checkpoints then).
    pub fn take_split(&mut self) -> bool {
        std::mem::take(&mut self.split)
    }

    pub fn total(&self) -> Option<u64> {
        self.total
    }

    pub fn resumable(&self) -> bool {
        self.resumable
    }

    pub fn received(&self) -> u64 {
        self.segments.iter().map(|segment| segment.received).sum()
    }

    /// Bytes still missing, when the size is known.
    pub fn remaining(&self) -> Option<u64> {
        self.total
            .map(|total| total.saturating_sub(self.received()))
    }

    /// True once the size is known and every byte of it has arrived.
    pub fn is_complete(&self) -> bool {
        self.total.is_some() && self.segments.iter().all(Segment::is_done)
    }

    /// The body of a download of unknown size has ended: its size is what arrived, and its
    /// open segment closes there (N7). An empty body leaves no segment, as for a known size
    /// of 0. A map whose size is known stays as it is.
    pub fn close_open_ended(&mut self) {
        if self.total.is_some() {
            return;
        }
        let received = self.received();
        self.total = Some(received);
        if received == 0 {
            self.segments.clear();
            return;
        }
        for segment in &mut self.segments {
            if segment.end.is_none() {
                segment.end = Some(segment.start + segment.received);
            }
        }
    }

    /// Segments a connection is filling.
    pub fn connections(&self) -> u32 {
        let owned = self.segments.iter().filter(|segment| segment.owned).count();
        u32::try_from(owned).unwrap_or(u32::MAX)
    }

    /// The rows a checkpoint stores, in `idx` order.
    pub fn to_rows(&self) -> Vec<SegmentRow> {
        self.segments.iter().map(Segment::row).collect()
    }

    /// How many connections the download should have: none once complete; one without range
    /// support or a known size; otherwise one per `min_segment` bytes still missing (at least
    /// one), capped by `max_connections` and by `host_slots`, the connections the host allows
    /// this download (those it holds plus the host's free slots).
    pub fn budget(&self, max_connections: u32, host_slots: u32, min_segment: u64) -> u32 {
        if self.is_complete() {
            return 0;
        }
        let wanted = match self.remaining() {
            Some(left) if self.resumable => u32::try_from(left / min_segment.max(1))
                .unwrap_or(u32::MAX)
                .max(1),
            _ => 1,
        };
        wanted.min(max_connections).min(host_slots)
    }

    /// Hands a range to a new connection. First an unfinished segment nobody fills (the one
    /// that starts lowest); else, with range support, a split of the filled segment with the
    /// most bytes left after its piece in flight, cut in the middle of those bytes, when both
    /// halves keep at least `min_segment`. `None` when neither is possible.
    pub fn claim(&mut self, min_segment: u64) -> Option<Claim> {
        if let Some(segment) = self
            .segments
            .iter_mut()
            .filter(|segment| !segment.owned && !segment.is_done())
            .min_by_key(|segment| segment.start)
        {
            segment.owned = true;
            segment.in_flight_end = None;
            return Some(Claim {
                idx: segment.idx,
                from: segment.position(),
                to: segment.end,
            });
        }
        if !self.resumable {
            return None;
        }
        let smallest_split = min_segment.max(1).saturating_mul(2);
        let (index, from, end) = self
            .segments
            .iter()
            .enumerate()
            .filter(|(_, segment)| segment.owned)
            .filter_map(|(index, segment)| {
                segment.splittable().map(|(from, end)| (index, from, end))
            })
            .filter(|&(_, from, end)| end - from >= smallest_split)
            .min_by_key(|&(_, from, end)| Reverse(end - from))?;
        let idx = self.next_idx;
        self.next_idx = idx.checked_add(1)?;
        let cut = from + (end - from) / 2;
        self.split = true;
        self.segments[index].end = Some(cut);
        self.segments.push(Segment {
            idx,
            start: cut,
            end: Some(end),
            received: 0,
            owned: true,
            in_flight_end: None,
        });
        Some(Claim {
            idx,
            from: cut,
            to: Some(end),
        })
    }

    /// The next request for the connection filling `idx`: up to `piece` bytes from where the
    /// segment stands, or the whole rest without range support or a known size. `None` once
    /// the segment is done.
    pub fn next_piece(&mut self, idx: u32, piece: u64) -> Option<(u64, Option<u64>)> {
        let resumable = self.resumable;
        let segment = self.segment_mut(idx)?;
        if segment.is_done() {
            segment.in_flight_end = None;
            return None;
        }
        let from = segment.position();
        let to = match segment.end {
            Some(end) if resumable => Some(end.min(from.saturating_add(piece.max(1)))),
            end => end,
        };
        segment.in_flight_end = to;
        Some((from, to))
    }

    /// Records `bytes` written at the segment's position. Refuses bytes past its end, which
    /// would belong to another segment.
    pub fn advance(&mut self, idx: u32, bytes: u64) -> Result<(), EngineError> {
        let segment = self
            .segment_mut(idx)
            .ok_or_else(|| EngineError::Inconsistent(format!("there is no segment {idx}")))?;
        let fits = match (segment.position().checked_add(bytes), segment.end) {
            (Some(next), Some(end)) => next <= end,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if !fits {
            return Err(EngineError::Inconsistent(format!(
                "{bytes} more bytes do not fit in segment {idx}"
            )));
        }
        segment.received += bytes;
        Ok(())
    }

    /// Gives a segment back when its connection ends; the next claim hands it out again.
    pub fn release(&mut self, idx: u32) {
        if let Some(segment) = self.segment_mut(idx) {
            segment.owned = false;
            segment.in_flight_end = None;
        }
    }

    fn segment_mut(&mut self, idx: u32) -> Option<&mut Segment> {
        self.segments.iter_mut().find(|segment| segment.idx == idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    fn row(idx: u32, start: u64, end: Option<u64>, received: u64) -> SegmentRow {
        SegmentRow {
            idx,
            start,
            end,
            received,
        }
    }

    #[test]
    fn an_unknown_size_gives_one_open_segment() {
        let mut map = SegmentMap::new(None, false);
        assert_eq!(map.to_rows(), vec![row(0, 0, None, 0)]);
        assert_eq!(map.budget(8, 8, MIB), 1);
        assert_eq!(
            map.claim(MIB),
            Some(Claim {
                idx: 0,
                from: 0,
                to: None
            })
        );
        assert_eq!(map.claim(MIB), None, "nothing to split without a size");
        map.advance(0, 5000).unwrap();
        assert!(!map.is_complete(), "only the end of the body completes it");
        // The open row every checkpoint stores until the body ends (N7).
        assert_eq!(map.to_rows(), vec![row(0, 0, None, 5000)]);
    }

    /// N7: when the body of a download of unknown size ends, its size is what arrived and its
    /// segment closes there. An empty body leaves no segment; a known size is left alone.
    #[test]
    fn the_end_of_a_body_of_unknown_size_closes_its_segment() {
        let mut map = SegmentMap::new(None, false);
        map.advance(0, 5000).unwrap();
        map.close_open_ended();
        assert_eq!(map.total(), Some(5000));
        assert!(map.is_complete());
        assert_eq!(map.to_rows(), vec![row(0, 0, Some(5000), 5000)]);

        let mut empty = SegmentMap::new(None, false);
        empty.close_open_ended();
        assert_eq!((empty.total(), empty.is_complete()), (Some(0), true));
        assert_eq!(empty.to_rows(), vec![]);

        let mut known = SegmentMap::new(Some(9000), true);
        known.advance(0, 5000).unwrap();
        known.close_open_ended();
        assert_eq!((known.total(), known.is_complete()), (Some(9000), false));
        assert_eq!(known.to_rows(), vec![row(0, 0, Some(9000), 5000)]);
    }

    #[test]
    fn a_split_is_reported_once() {
        let mut map = SegmentMap::new(Some(100 * MIB), true);
        map.claim(MIB).unwrap();
        assert!(!map.take_split(), "claiming the free segment cuts nothing");
        map.next_piece(0, 4 * MIB);
        map.claim(MIB).unwrap();
        assert!(map.take_split());
        assert!(!map.take_split(), "reported once");
    }

    #[test]
    fn a_split_takes_the_segment_with_most_left_and_cuts_after_the_piece_in_flight() {
        let mut map = SegmentMap::new(Some(100 * MIB), true);
        let first = map.claim(MIB).unwrap();
        assert_eq!(
            first,
            Claim {
                idx: 0,
                from: 0,
                to: Some(100 * MIB)
            }
        );
        assert_eq!(map.next_piece(0, 4 * MIB), Some((0, Some(4 * MIB))));

        // The only segment is busy: halve what remains after its piece in flight (4 + 96 / 2).
        let second = map.claim(MIB).unwrap();
        assert_eq!(
            second,
            Claim {
                idx: 1,
                from: 52 * MIB,
                to: Some(100 * MIB)
            }
        );
        assert_eq!(map.next_piece(1, 4 * MIB), Some((52 * MIB, Some(56 * MIB))));

        // Segment 0 has 52 MiB left, segment 1 has 48: segment 0 is cut at 4 + 48 / 2.
        let third = map.claim(MIB).unwrap();
        assert_eq!(
            third,
            Claim {
                idx: 2,
                from: 28 * MIB,
                to: Some(52 * MIB)
            }
        );
        assert_eq!(
            map.to_rows(),
            vec![
                row(0, 0, Some(28 * MIB), 0),
                row(1, 52 * MIB, Some(100 * MIB), 0),
                row(2, 28 * MIB, Some(52 * MIB), 0),
            ]
        );
    }

    #[test]
    fn no_split_leaves_a_segment_under_the_minimum() {
        let mut map = SegmentMap::new(Some(3 * MIB), true);
        map.claim(MIB).unwrap();
        map.next_piece(0, MIB).unwrap();
        // 2 MiB remain after the piece in flight: two halves of exactly 1 MiB are allowed.
        assert_eq!(
            map.claim(MIB),
            Some(Claim {
                idx: 1,
                from: 2 * MIB,
                to: Some(3 * MIB)
            })
        );
        // Each segment now has 1 MiB beyond its piece in flight: too little to halve.
        assert_eq!(map.claim(MIB), None);
    }

    #[test]
    fn the_budget_is_the_smallest_limit() {
        let big = SegmentMap::new(Some(100 * MIB), true);
        assert_eq!(big.budget(8, 8, MIB), 8);
        assert_eq!(big.budget(8, 3, MIB), 3, "free host slots");
        assert_eq!(big.budget(2, 8, MIB), 2, "max connections");
        assert_eq!(
            SegmentMap::new(Some(5 * MIB), true).budget(8, 8, MIB),
            5,
            "one per MiB left"
        );
        assert_eq!(
            SegmentMap::new(Some(MIB / 2), true).budget(8, 8, MIB),
            1,
            "at least one while anything is missing"
        );
        assert_eq!(
            SegmentMap::new(Some(100 * MIB), false).budget(8, 8, MIB),
            1,
            "no range support: one connection"
        );
        let mut done = SegmentMap::new(Some(10), true);
        done.claim(MIB).unwrap();
        done.advance(0, 10).unwrap();
        assert_eq!(done.budget(8, 8, MIB), 0);
    }

    #[test]
    fn completion_needs_every_byte() {
        let mut map = SegmentMap::new(Some(10), true);
        let claim = map.claim(1).unwrap();
        map.advance(claim.idx, 9).unwrap();
        assert!(!map.is_complete());
        assert!(
            map.advance(claim.idx, 2).is_err(),
            "bytes past the end are refused"
        );
        map.advance(claim.idx, 1).unwrap();
        assert!(map.is_complete());
        assert_eq!(map.next_piece(claim.idx, 4), None);
        assert!(
            SegmentMap::new(Some(0), true).is_complete(),
            "an empty file is complete at once"
        );
        assert!(SegmentMap::new(Some(0), true).to_rows().is_empty());
    }

    #[test]
    fn a_released_segment_is_handed_out_again() {
        let mut map = SegmentMap::new(Some(10 * MIB), true);
        let claim = map.claim(MIB).unwrap();
        map.advance(claim.idx, MIB).unwrap();
        map.release(claim.idx);
        assert_eq!(
            map.claim(MIB),
            Some(Claim {
                idx: 0,
                from: MIB,
                to: Some(10 * MIB)
            })
        );
        assert_eq!(map.connections(), 1);
    }

    #[test]
    fn without_range_support_the_one_piece_is_the_rest_of_the_file() {
        let mut map = SegmentMap::new(Some(100 * MIB), false);
        map.claim(MIB).unwrap();
        assert_eq!(map.next_piece(0, MIB), Some((0, Some(100 * MIB))));
        assert_eq!(map.claim(MIB), None, "no splits without ranges");
    }

    #[test]
    fn stored_rows_load_back() {
        let rows = vec![row(0, 0, Some(50), 20), row(3, 50, Some(100), 50)];
        let mut map = SegmentMap::from_rows(Some(100), true, &rows).unwrap();
        assert_eq!(map.to_rows(), rows);
        assert_eq!(map.received(), 70);
        assert_eq!(map.remaining(), Some(30));
        // After a restart nobody fills anything: the unfinished segment is handed out first.
        assert_eq!(
            map.claim(1),
            Some(Claim {
                idx: 0,
                from: 20,
                to: Some(50)
            })
        );
        // A new segment gets an idx above every stored one.
        assert_eq!(map.claim(1).unwrap().idx, 4);

        let overlapping = [row(0, 0, Some(60), 0), row(1, 50, Some(100), 0)];
        assert!(SegmentMap::from_rows(Some(100), true, &overlapping).is_err());
        let outside = [row(0, 0, Some(200), 0)];
        assert!(SegmentMap::from_rows(Some(100), true, &outside).is_err());
    }
}
