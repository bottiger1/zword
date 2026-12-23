//! Whether two texts are the same as far as they are known.
//!
//! A text is read up to its first zero byte. A wide text of Latin letters
//! ends there after one letter, and a list of texts after the first of them;
//! nothing in the file says that more belongs to it. What is known is where
//! the next thing begins that has a name or that code or data refers to.

use super::facts::Build;
use crate::image::MAX_MAPPED_BYTE_READ;

/// Bytes of one text that are compared.
const MAX_BYTES: u64 = 256 * 1024;
/// Bytes read at once for the end of a wide text.
const WIDE_STEP: u64 = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Texts {
    Same,
    Differ,
    /// Equal up to the first zero byte. What follows is not, and may be of
    /// the text or of something else.
    Open,
}

impl Build<'_> {
    /// Where the next thing begins, at `from` or behind it: what has a name
    /// or what code or data refers to.
    fn next_thing(&self, from: u64) -> Option<u64> {
        let (places, strings) = (&self.features.places, &self.features.strings);
        let place = places.partition_point(|place| place.address < from);
        let string = strings.partition_point(|string| string.0 < from);
        [
            places.get(place).map(|place| place.address),
            strings.get(string).map(|string| string.0),
            self.names().data.range(from..).next().map(|(at, _)| *at),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The bytes from `start` to `end`, or to where the file has no more.
    fn bytes(&self, start: u64, end: u64) -> Option<Vec<u8>> {
        let length = end
            .checked_sub(start)
            .filter(|length| *length <= MAX_BYTES)?;
        let mut out = Vec::new();
        while (out.len() as u64) < length {
            let step = (length as usize - out.len()).min(MAX_MAPPED_BYTE_READ);
            let from = start + out.len() as u64;
            let read = self.image.read_mapped_prefix(from, step).ok()?;
            out.extend_from_slice(&read.bytes);
            if read.bytes.len() < step {
                break;
            }
        }
        Some(out)
    }

    /// The bytes behind the text that ends at `behind`, up to the next thing
    /// or the end of its object. Another thing may begin before that: a text
    /// that is the end of this one.
    fn rest(&self, address: u64, behind: u64) -> Option<Vec<u8>> {
        let object = self.data.object_at(address);
        let end = object.map_or_else(|| self.next_thing(behind), |object| Some(object.end))?;
        self.bytes(behind, end)
    }

    /// The bytes at `address` as a text of units of `unit` bytes, without its
    /// end. `None` where it is none: the address is not one of such a unit,
    /// the text has no end, or something in it begins between two units.
    fn wide(&self, address: u64, unit: u64) -> Option<Vec<u8>> {
        if !address.is_multiple_of(unit) {
            return None;
        }
        let mut out = Vec::new();
        let mut from = address;
        loop {
            let read = self.bytes(from, from + WIDE_STEP)?;
            let units = read.chunks_exact(unit as usize);
            let end = units
                .clone()
                .position(|one| one.iter().all(|byte| *byte == 0));
            let length = end.unwrap_or(units.len()) * unit as usize;
            out.extend_from_slice(&read[..length]);
            if end.is_some() {
                break;
            }
            from += WIDE_STEP;
            if (read.len() as u64) < WIDE_STEP || out.len() as u64 > MAX_BYTES {
                return None;
            }
        }
        let end = address + out.len() as u64;
        let mut from = address + 1;
        while let Some(next) = self.next_thing(from).filter(|next| *next < end) {
            if !next.is_multiple_of(unit) {
                return None;
            }
            from = next + 1;
        }
        Some(out)
    }
}

/// Compare the texts at two addresses, old and new.
pub(super) fn compare(sides: [&Build<'_>; 2], at: [u64; 2]) -> Texts {
    let [Some(left), Some(right)] = [0, 1].map(|side| sides[side].data.text(at[side])) else {
        return Texts::Open;
    };
    if left != right {
        return Texts::Differ;
    }
    let objects = [0, 1].map(|side| sides[side].data.object_at(at[side]));
    if let [Some(old), Some(new)] = &objects {
        // What lies before the text is of the object too.
        let whole =
            [(0, old), (1, new)].map(|(side, object)| sides[side].bytes(object.start, object.end));
        let [Some(old_all), Some(new_all)] = whole else {
            return Texts::Open;
        };
        return if old_all != new_all {
            Texts::Differ
        } else if at[0] - old.start == at[1] - new.start {
            Texts::Same
        } else {
            Texts::Open
        };
    }
    let behind = at.map(|at| at + left.len() as u64 + 1);
    let rest = |side: usize| sides[side].rest(at[side], behind[side]);
    let (Some(mut old_rest), Some(mut new_rest)) = (rest(0), rest(1)) else {
        return Texts::Open;
    };
    // Zeros may be what fills up to the next thing.
    for rest in [&mut old_rest, &mut new_rest] {
        let length = rest
            .iter()
            .rposition(|byte| *byte != 0)
            .map_or(0, |at| at + 1);
        rest.truncate(length);
    }
    if old_rest != new_rest {
        return Texts::Open;
    }
    // The next thing may be the end of this text, if it is a wide one.
    for unit in [2, 4] {
        let wide = [0, 1].map(|side| sides[side].wide(at[side], unit));
        if let [Some(left), Some(right)] = wide
            && left != right
        {
            return Texts::Open;
        }
    }
    Texts::Same
}
