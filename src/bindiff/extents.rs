//! What two objects hold over the whole extent a symbol gives one of them,
//! read from the images themselves.
//!
//! A place row ends where its own image says the object ends, and an image
//! without a symbol table does not say: its row runs to the next place. So
//! where one build alone has a symbol table (see [`super::matcher::one_sided`])
//! the rows of one table differ, and what differs may be the extent alone.

use std::cell::OnceCell;

use crate::image::Image;

use super::features::{Layout, MAX_RELATIVE_RELOCATIONS, ReadOnly, mapped_bytes};

/// The largest object compared.
const MAX_OBJECT_BYTES: u64 = 1 << 20;

/// The data objects of one image.
pub(crate) struct Objects<'i> {
    image: &'i Image,
    /// Start and end of each object a symbol gives a size.
    sized: Vec<(u64, u64)>,
    read_only: ReadOnly,
    sections: Vec<(u64, u64)>,
    /// Every field the loader patches, by address (see
    /// [`Image::elf_patched_fields`]); `None` where they are not all known.
    patched: Option<Vec<(u64, Option<u64>)>>,
    layout: Layout,
    /// What the sections a running program may write hold in the file.
    written: OnceCell<Vec<Vec<u8>>>,
}

/// An object's content: its bytes, and by offset the addresses among them.
struct Held {
    bytes: Vec<u8>,
    pointers: Vec<(usize, u64)>,
}

impl<'i> Objects<'i> {
    pub fn new(image: &'i Image) -> Self {
        Self {
            image,
            sized: image.data_objects(MAX_RELATIVE_RELOCATIONS, false),
            read_only: ReadOnly::new(image),
            sections: image.section_ranges(),
            patched: image.elf_patched_fields(MAX_RELATIVE_RELOCATIONS),
            layout: Layout::new(image),
            written: OnceCell::new(),
        }
    }

    /// Whether `bytes` are found just once in what a running program may
    /// write.
    fn once(&self, bytes: &[u8]) -> bool {
        let written = self.written.get_or_init(|| {
            self.sections
                .iter()
                .filter(|section| self.read_only.end_of(section.0).is_none())
                .map(|section| mapped_bytes(self.image, section.0, section.1))
                .collect()
        });
        let mut found = written
            .iter()
            .flat_map(|section| section.windows(bytes.len()))
            .filter(|window| *window == bytes);
        found.next().is_some() && found.next().is_none()
    }

    /// The size a symbol gives the object at `address`, the largest where
    /// several do.
    fn size_of(&self, address: u64) -> Option<u64> {
        let at = self.sized.partition_point(|object| object.0 < address);
        self.sized[at..]
            .iter()
            .take_while(|object| object.0 == address)
            .map(|object| object.1 - address)
            .max()
    }

    /// Start and end of the smallest object around `address`.
    fn around(&self, address: u64) -> Option<(u64, u64)> {
        let to = self.sized.partition_point(|object| object.0 <= address);
        // Objects overlap little: the last few that start before it.
        self.sized[..to]
            .iter()
            .rev()
            .take(16)
            .find(|object| address < object.1)
            .copied()
    }

    /// The `size` bytes the file holds at `address`, where they lie in one
    /// section, which a running program may write or not as `read_only` says,
    /// and every address among them is known to be one.
    fn held(&self, address: u64, size: u64, read_only: bool) -> Option<Held> {
        let end = address.checked_add(size)?;
        let within = |range: &(u64, u64)| range.0 <= address && end <= range.1;
        let kept = self.read_only.end_of(address).is_some_and(|to| end <= to);
        if kept != read_only || !self.sections.iter().any(within) {
            return None;
        }
        let bytes = mapped_bytes(self.image, address, end);
        if bytes.len() as u64 != size {
            return None;
        }
        let patched = self.patched.as_ref()?;
        let from = patched.partition_point(|field| field.0.saturating_add(8) <= address);
        let mut pointers = Vec::new();
        for (field, target) in patched[from..].iter().take_while(|field| field.0 < end) {
            if *field < address || field.saturating_add(8) > end {
                return None;
            }
            pointers.push(((field - address) as usize, (*target)?));
        }
        // An image linked at its address holds its pointers as they are.
        for (at, word) in bytes.windows(8).enumerate() {
            let field = address + at as u64;
            let value = u64::from_le_bytes(word.try_into().ok()?);
            if field.is_multiple_of(8) && self.layout.address_in_field(value, Some(field)) {
                pointers.push((at, value));
            }
        }
        pointers.sort_unstable();
        pointers
            .windows(2)
            .all(|pair| pair[0].0 + 8 <= pair[1].0)
            .then_some(Held { bytes, pointers })
    }
}

/// The objects of the two images of a diff.
pub(crate) struct Extents<'i> {
    pub old: Objects<'i>,
    pub new: Objects<'i>,
}

impl Extents<'_> {
    /// Whether both of two addresses lie in what no running program writes.
    pub fn read_only(&self, [old, new]: [u64; 2]) -> bool {
        self.old.read_only.end_of(old).is_some() && self.new.read_only.end_of(new).is_some()
    }

    /// Whether the objects at `old` and `new`, which a running program may
    /// write, start out as the same bytes, and nothing else either image
    /// holds there does: then neither is another object that merely holds
    /// the same.
    pub fn only(&self, old: u64, new: u64) -> bool {
        let size = self.old.size_of(old).or(self.new.size_of(new));
        let Some(size) = size.filter(|size| (1..=MAX_OBJECT_BYTES).contains(size)) else {
            return false;
        };
        match (
            self.old.held(old, size, false),
            self.new.held(new, size, false),
        ) {
            (Some(left), Some(right)) => {
                left.bytes == right.bytes
                    && self.old.once(&left.bytes)
                    && self.new.once(&right.bytes)
            }
            _ => false,
        }
    }

    /// Whether the objects at `old` and `new` hold the same over the whole
    /// extent the symbols of either image give: the same bytes, and at the
    /// same offsets addresses that `pointees` finds the same. Not where no
    /// symbol gives one, two give different ones, or either file does not
    /// hold it all in one section, `read_only` or not.
    pub fn same(
        &self,
        old: u64,
        new: u64,
        read_only: bool,
        pointees: &dyn Fn(u64, u64) -> bool,
    ) -> bool {
        let size = match (self.old.size_of(old), self.new.size_of(new)) {
            (Some(left), Some(right)) if left != right => return false,
            (left, right) => left.or(right),
        };
        size.is_some_and(|size| self.compared(old, new, size, read_only, pointees) == Some(true))
    }

    /// Whether the objects `old` and `new` lie in are seen to hold something
    /// else: as [`Extents::same`] compares them, but from the start of the
    /// object a symbol gives, and for read-only ones also where one cannot be
    /// compared. Not where no symbol gives one.
    pub fn differ(
        &self,
        old: u64,
        new: u64,
        read_only: bool,
        pointees: &dyn Fn(u64, u64) -> bool,
    ) -> bool {
        let extent =
            |around: Option<(u64, u64)>, at: u64| around.map(|(from, to)| (at - from, to - at));
        let (left, right) = (
            extent(self.old.around(old), old),
            extent(self.new.around(new), new),
        );
        let (before, after) = match (left, right) {
            (Some(left), Some(right)) if left != right => return true,
            (left, right) => match left.or(right) {
                Some(extent) => extent,
                None => return false,
            },
        };
        let (Some(old), Some(new)) = (old.checked_sub(before), new.checked_sub(before)) else {
            return true;
        };
        self.compared(old, new, before + after, read_only, pointees)
            .map_or(read_only, |same| !same)
    }

    /// Whether the `size` bytes at `old` and `new` are the same; `None`
    /// where they cannot be compared.
    fn compared(
        &self,
        old: u64,
        new: u64,
        size: u64,
        read_only: bool,
        pointees: &dyn Fn(u64, u64) -> bool,
    ) -> Option<bool> {
        if !(1..=MAX_OBJECT_BYTES).contains(&size) {
            return None;
        }
        let left = self.old.held(old, size, read_only)?;
        let right = self.new.held(new, size, read_only)?;
        let mut at = 0;
        let same_bytes = |from: usize, to: usize| left.bytes[from..to] == right.bytes[from..to];
        let same = left.pointers.len() == right.pointers.len()
            && left.pointers.iter().zip(&right.pointers).all(
                |((offset, one), (other_offset, other))| {
                    let same =
                        offset == other_offset && same_bytes(at, *offset) && pointees(*one, *other);
                    at = offset + 8;
                    same
                },
            )
            && same_bytes(at, left.bytes.len());
        Some(same)
    }
}
