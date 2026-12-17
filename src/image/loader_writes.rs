//! The bytes of an image the loader writes besides its relocations, which
//! a read of the file's bytes does not see: a constant read from the image
//! is what the loaded image holds only outside them (`literals`).

use std::ops::Range;

use anyhow::{Context, Result, anyhow};
use object::pe;

use super::{BoundedObjectRead, Image};

/// Thunks read of one import or delay-load table.
const MAX_THUNKS: usize = 1 << 16;
/// Import and delay-load descriptors read.
const MAX_DESCRIPTORS: usize = 1 << 12;

/// Pointer fields of `IMAGE_LOAD_CONFIG_DIRECTORY64` that name a slot the
/// loader writes: `SecurityCookie` (88), `GuardCFCheckFunctionPointer`
/// (112), `GuardCFDispatchFunctionPointer` (120),
/// `GuardRFFailureRoutineFunctionPointer` (216),
/// `GuardRFVerifyStackPointerFunctionPointer` (232),
/// `GuardXFGCheckFunctionPointer` (280), `GuardXFGDispatchFunctionPointer`
/// (288), `GuardXFGTableDispatchFunctionPointer` (296),
/// `CastGuardOsDeterminedFailureMode` (304) and
/// `GuardMemcpyFunctionPointer` (312).
const LOADER_SLOTS: [usize; 10] = [88, 112, 120, 216, 232, 280, 288, 296, 304, 312];
/// `DynamicValueRelocTable` (192), `CHPEMetadataPointer` (200) and
/// `DynamicValueRelocTableOffset` (224): with any of them the loader may
/// rewrite bytes anywhere.
const ANYWHERE: [(usize, usize); 3] = [(192, 8), (200, 8), (224, 4)];

impl Image {
    /// The address ranges the loader writes, sorted, other than the words
    /// its relocations name (`crate::data_refs`): a PE image's data
    /// directories, import and delay-load address tables, the TLS index
    /// and the slots its load configuration names; an ELF image's
    /// `PT_GNU_RELRO`; and every writable segment or section. `None` when
    /// they are not known in full: the loader may then write anything.
    pub(crate) fn loader_writes(&self) -> Option<Vec<Range<u64>>> {
        let mut ranges: Vec<Range<u64>> = self
            .info
            .segments
            .iter()
            .filter(|segment| segment.writable)
            .map(|segment| segment.address..segment.address.saturating_add(segment.memory_size))
            .collect();
        match self.info.format.as_str() {
            "pe" => ranges.extend(self.pe_loader_writes().ok()??),
            "elf" => ranges.extend(self.elf_relro_range()),
            "macho" => {}
            _ => return None,
        }
        ranges.retain(|range| range.start < range.end);
        ranges.sort_unstable_by_key(|range| (range.start, range.end));
        Some(ranges)
    }

    fn pe_loader_writes(&self) -> Result<Option<Vec<Range<u64>>>> {
        let file = self
            .file
            .lock()
            .map_err(|_| anyhow!("image file lock poisoned"))?;
        let cache = object::read::ReadCache::new(file.try_clone()?);
        let bounded = BoundedObjectRead::new(&cache, None);
        let object::File::Pe64(image) = object::File::parse(&bounded)? else {
            return Ok(None);
        };
        let endian = object::LittleEndian;
        let base = image.nt_headers().optional_header.image_base.get(endian);
        let at = |rva: u32| base.wrapping_add(u64::from(rva));
        let mut ranges = Vec::new();
        // Every data directory but the certificates, which a file offset
        // locates and are not loaded.
        for (index, directory) in image.data_directories().iter().enumerate() {
            let (rva, size) = directory.address_range();
            if index != pe::IMAGE_DIRECTORY_ENTRY_SECURITY && rva != 0 && size != 0 {
                ranges.push(at(rva)..at(rva).saturating_add(u64::from(size)));
            }
        }
        // The address tables of the imports, wherever the directory of
        // address tables (or its absence) leaves them.
        if let Some(table) = image.import_table()? {
            let mut descriptors = table.descriptors()?;
            let mut read = 0;
            while let Some(descriptor) = descriptors.next()? {
                read += 1;
                if read > MAX_DESCRIPTORS {
                    return Ok(None);
                }
                let first = descriptor.first_thunk.get(endian);
                let names = descriptor.original_first_thunk.get(endian);
                let listed = if names != 0 { names } else { first };
                let size = thunks(table.thunks(listed))?;
                ranges.push(at(first)..at(first).saturating_add(size));
            }
        }
        if let Some(table) = image.delay_load_import_table()? {
            let mut descriptors = table.descriptors()?;
            let mut read = 0;
            while let Some(descriptor) = descriptors.next()? {
                read += 1;
                if read > MAX_DESCRIPTORS {
                    return Ok(None);
                }
                // RVAs since Visual C++ 7; the older form gives addresses.
                if descriptor.attributes.get(endian) & 1 == 0 {
                    return Ok(None);
                }
                let handle = descriptor.module_handle_rva.get(endian);
                if handle != 0 {
                    ranges.push(at(handle)..at(handle).saturating_add(8));
                }
                let size = thunks(table.thunks(descriptor.import_name_table_rva.get(endian)))?;
                for rva in [
                    descriptor.import_address_table_rva.get(endian),
                    descriptor.bound_import_address_table_rva.get(endian),
                ] {
                    if rva != 0 {
                        ranges.push(at(rva)..at(rva).saturating_add(size));
                    }
                }
            }
        }
        let sections = image.section_table();
        let directory_bytes = |index: usize| -> Result<Option<&[u8]>> {
            let Some(directory) = image.data_directories().get(index) else {
                return Ok(None);
            };
            let (rva, size) = directory.address_range();
            if rva == 0 || size == 0 {
                return Ok(None);
            }
            sections
                .pe_data_at(&bounded, rva)
                .map(Some)
                .context("PE data directory outside section data")
        };
        // The TLS index slot.
        if let Some(tls) = directory_bytes(pe::IMAGE_DIRECTORY_ENTRY_TLS)? {
            let index = u64::from_le_bytes(
                tls.get(16..24)
                    .context("short PE TLS directory")?
                    .try_into()?,
            );
            if index != 0 {
                ranges.push(index..index.saturating_add(4));
            }
        }
        if let Some(config) = directory_bytes(pe::IMAGE_DIRECTORY_ENTRY_LOAD_CONFIG)? {
            let declared = u32::from_le_bytes(
                config
                    .get(..4)
                    .context("short PE load configuration")?
                    .try_into()?,
            ) as usize;
            let field = |offset: usize, width: usize| -> Option<u64> {
                if offset + width > declared.min(config.len()) {
                    return None;
                }
                let mut value = [0_u8; 8];
                value[..width].copy_from_slice(&config[offset..offset + width]);
                Some(u64::from_le_bytes(value))
            };
            if ANYWHERE
                .iter()
                .any(|&(offset, width)| field(offset, width).is_some_and(|value| value != 0))
            {
                return Ok(None);
            }
            for offset in LOADER_SLOTS {
                if let Some(slot) = field(offset, 8).filter(|&slot| slot != 0) {
                    ranges.push(slot..slot.saturating_add(8));
                }
            }
        }
        Ok(Some(ranges))
    }
}

/// The bytes of the address table a list of import thunks describes, the
/// terminating zero thunk included.
fn thunks(list: object::Result<object::read::pe::ImportThunkList<'_>>) -> Result<u64> {
    let mut list = list?;
    let mut count = 0_u64;
    while list.next::<pe::ImageNtHeaders64>()?.is_some() {
        count += 1;
        if count as usize > MAX_THUNKS {
            return Err(anyhow!("import address table past the read bound"));
        }
    }
    Ok((count + 1) * 8)
}
