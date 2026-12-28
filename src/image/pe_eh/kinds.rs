//! PE x64 exception owners by handler kind.
//!
//! The index keeps one small row per owner and one identification per
//! distinct handler. The handler-defined data of an owner (its C scope
//! table, FH3 FuncInfo or FH4 FuncInfo4) is decoded when that owner is
//! asked for, and handed back by value, so a whole-image sweep holds no
//! decoded tables.
//!
//! Compared with the earlier readers this one
//!
//! * identifies a handler by name (import thunk or import slot), by this
//!   image's own export with a scan of its code, or by the checks in
//!   [`super::handler_kind`], and keeps the text that says which;
//! * reads handler routines, unwind rows, unwind information and handler
//!   data only from mappings that are not writable and that no loader write
//!   reaches;
//! * takes an owner's extent from its own `.pdata` row and accepts unwind
//!   format versions 1 and 2, whose handler word has the same position;
//! * reports `__finally` callbacks and FH4 object destructors as records;
//! * does not narrow a wrapper's rows by its cookie record's phase bits:
//!   the wrapper may call its delegate in either phase;
//! * gives every row whose unwind information it cannot read a state of its
//!   own, and answers for an address inside an owner, or in a chained
//!   fragment of one, from the owner's data.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use object::{Object, ReadRef, pe, read::ReadCache};

use super::{
    CHAIN_INFO, EXCEPTION_HANDLER, MAX_OWNER_TARGETS, MAX_RUNTIME_ROWS, MAX_SCOPE_ROWS,
    ScopeEvidence, ScopeKind, ScopeTable, ScopeTarget, UNWIND_HANDLER, c_scope_dispatcher, content,
    dword, fh3, fh3_handler,
    fh4::{self, RethrowOrigin},
    fh4_catch, fh4_handler, gs_check,
    handler_flow::{Target, cpp_rethrow_slot},
    handler_kind::{self, CookieRecord, Lookup},
    parse_scope_rows, prove_handler, rel32_target,
};
use crate::{
    funclets::{Funclets, Part},
    handled_code::HandledCode,
    image::{
        BoundedObjectRead, Image, ImageInput, Segment, mapped_file_offset, pe_loader_write_ranges,
        ranges_overlap, verify_pe_x64_owner_layout,
    },
    pe_metadata::{PeExport, PeImportIndex, PeImportTable, PeString},
};

const MAX_EXPORT_ROWS: usize = 16 * 1024;
const MAX_MODULE_NAME: u64 = 64;
const MAX_CHAIN: usize = 32;

struct Proof {
    kind: ScopeKind,
    cookie: CookieRecord,
    /// What the identification rests on: see `handler_kind::Identified`.
    provenance: String,
    slot: Option<u64>,
    witnesses: Vec<ScopeEvidence>,
}

enum OwnerState {
    /// The row declares a language handler: index into
    /// `KindIndex::handlers`.
    Handler(u32),
    /// The row chains to the owner that starts at `Owner::of`, which
    /// declares a language handler.
    Fragment,
    /// The row's unwind information could not be read as expected, so
    /// whether it declares a handler is not known.
    Error(&'static str),
}

struct Owner {
    start: u32,
    end: u32,
    /// The unwind information that declares the handler: the row's own, or
    /// for a fragment the end of its chain. For an error, the row's own.
    unwind: u32,
    /// The next unwind record's RVA: this owner's data ends before it.
    data_end: u32,
    handler_word: u32,
    /// Ordinal of the owner's row in the exception directory.
    row: u32,
    /// Start RVA of the owner whose handler covers this row: its own start,
    /// or for a fragment the start of the row its chain ends at.
    of: u32,
    flags: u8,
    state: OwnerState,
}

/// What the exception directory says about the code at an address.
#[derive(Debug)]
pub(crate) enum OwnerEvidence {
    /// No unwind row that declares a language handler covers the address.
    Absent,
    /// A handler covers the address and adds no record to the function. The
    /// text says what the handler is and why it adds nothing.
    Note(String),
    /// The owner's decoded handler data, and what its handler is.
    Table {
        table: ScopeTable,
        provenance: String,
    },
}

pub(crate) struct KindIndex {
    base: u64,
    directory: Range<u64>,
    runtime_offset: u64,
    runtime_is_read_only: bool,
    /// Sorted by start RVA.
    owners: Vec<Owner>,
    handlers: Vec<(u64, Result<Proof, String>)>,
    /// Merged RVA ranges the loader writes. `None` if they are unreadable,
    /// in which case nothing counts as immutable.
    writes: Option<Vec<(u32, u32)>>,
    /// Whether unwind records are also read from read-only code
    /// ([`Reader::unwind_data`]).
    unwind_in_code: bool,
}

struct Reader<'a> {
    file: &'a ReadCache<ImageInput>,
    segments: &'a [Segment],
    base: u64,
    directory: Range<u64>,
    writes: Option<&'a [(u32, u32)]>,
    unwind_in_code: bool,
}

impl<'a> Reader<'a> {
    fn offset(&self, rva: u64, length: u64, code: bool) -> Option<u64> {
        mapped_file_offset(self.segments, self.base.checked_add(rva)?, length, code)
    }

    fn within(&self, rva: u64, size: u64, accept: impl Fn(&Segment) -> bool) -> bool {
        let Some(address) = self.base.checked_add(rva) else {
            return false;
        };
        self.segments.iter().any(|segment| {
            accept(segment)
                && address.checked_sub(segment.address).is_some_and(|delta| {
                    delta
                        .checked_add(size)
                        .is_some_and(|end| end <= segment.memory_size.min(segment.file_size))
                })
        })
    }

    fn code(&self, rva: u64, length: u64) -> Option<(u64, &'a [u8])> {
        let offset = self.offset(rva, length, true)?;
        Some((offset, self.file.read_bytes_at(offset, length).ok()?))
    }

    /// Readable, non-executable, file-backed bytes.
    fn mapped_data(&self, rva: u64, size: u64) -> Option<(u64, &'a [u8])> {
        if !self.within(rva, size, |segment| segment.readable && !segment.executable) {
            return None;
        }
        let offset = self.offset(rva, size, false)?;
        Some((offset, self.file.read_bytes_at(offset, size).ok()?))
    }

    /// Read-only data outside the exception directory.
    fn original_data(&self, rva: u64, size: u64) -> Option<(u64, &'a [u8])> {
        let end = rva.checked_add(size)?;
        if ranges_overlap(
            rva..end,
            self.directory.start,
            self.directory.end - self.directory.start,
        ) {
            return None;
        }
        let address = rva.checked_add(self.base)?;
        let segment = self.segments.iter().find(|segment| {
            address >= segment.address
                && address - segment.address < segment.memory_size.min(segment.file_size)
        })?;
        if !segment.readable || segment.writable || segment.executable {
            return None;
        }
        self.mapped_data(rva, size)
    }

    /// Bytes of an unwind record: read-only data outside the exception
    /// directory, as `original_data`, and, when the index reads unwind
    /// records in code (as the analysis does), bytes of a read-only
    /// executable section. Images
    /// without `.rdata` (boot applications such as bootmgfw.efi) merge their
    /// unwind records into `.text`; a section that is not writable holds the
    /// file's bytes at run time as `.rdata` does, and callers still ask
    /// `immutable` for the loader's writes (base relocations, import
    /// binding). A writable section, executable or not, is always refused.
    fn unwind_data(&self, rva: u64, size: u64) -> Option<(u64, &'a [u8])> {
        if let Some(found) = self.original_data(rva, size) {
            return Some(found);
        }
        if !self.unwind_in_code {
            return None;
        }
        let end = rva.checked_add(size)?;
        if ranges_overlap(
            rva..end,
            self.directory.start,
            self.directory.end - self.directory.start,
        ) || !self.within(rva, size, |segment| {
            segment.readable && segment.executable && !segment.writable
        }) {
            return None;
        }
        self.code(rva, size)
    }

    /// No loader write touches the range.
    fn immutable(&self, rva: u64, length: u64) -> bool {
        let (Some(end), Some(writes)) = (rva.checked_add(length), self.writes) else {
            return false;
        };
        let next = writes.partition_point(|range| u64::from(range.1) <= rva);
        writes
            .get(next)
            .is_none_or(|write| u64::from(write.0) >= end)
    }

    fn original_code(&self, rva: u64, size: u64) -> Option<(u64, &'a [u8])> {
        (self.within(rva, size, |segment| {
            segment.readable && segment.executable && !segment.writable
        }) && self.immutable(rva, size))
        .then(|| self.code(rva, size))
        .flatten()
    }

    fn original_file_data(&self, offset: u64, size: u64) -> Option<ScopeEvidence> {
        let address = self.segments.iter().find_map(|segment| {
            let delta = offset.checked_sub(segment.file_offset)?;
            (delta.checked_add(size)? <= segment.file_size.min(segment.memory_size))
                .then(|| segment.address.checked_add(delta))
                .flatten()
        })?;
        let rva = address.checked_sub(self.base)?;
        let (file_offset, bytes) = self.original_data(rva, size)?;
        // The import directory is reserved in `writes`. Its original bytes
        // identify loader bindings, independently of their runtime contents.
        (file_offset == offset).then(|| ScopeEvidence {
            address,
            file_offset,
            bytes: bytes.to_vec(),
        })
    }

    fn writable(&self, rva: u64, size: u64) -> bool {
        let Some(address) = self.base.checked_add(rva) else {
            return false;
        };
        self.segments.iter().any(|segment| {
            segment.readable
                && segment.writable
                && !segment.executable
                && address
                    .checked_sub(segment.address)
                    .and_then(|offset| offset.checked_add(size))
                    .is_some_and(|end| end <= segment.memory_size)
        })
    }
}

fn merged_writes(file: &ReadCache<ImageInput>) -> Option<Vec<(u32, u32)>> {
    let bounded = BoundedObjectRead::new(file, None);
    let parsed = object::read::pe::PeFile64::parse(&bounded).ok()?;
    // The exception directory's RVA rows are read-only. Relocations and
    // other loader writes that target it still count.
    let mut writes = pe_loader_write_ranges(&parsed, &bounded, false).ok()?;
    if bounded.budget_refused.get() {
        return None;
    }
    writes.sort_unstable_by_key(|range| range.start);
    let mut merged: Vec<(u32, u32)> = Vec::new();
    for range in writes {
        let start = u32::try_from(range.start).ok()?;
        let end = u32::try_from(range.end).ok()?;
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    merged.shrink_to_fit();
    Some(merged)
}

/// The module name the export directory records, when it is a runtime
/// module, and its exports that carry the name of a runtime handler, of the
/// unwinder or of a routine a cookie-failure report calls.
fn handler_exports(
    image: &Image,
    reader: &Reader<'_>,
    directory: Option<(u64, u64)>,
    exports: Option<Vec<PeExport>>,
) -> (Option<PeString>, BTreeMap<u64, PeExport>) {
    let none = (None, BTreeMap::new());
    let (Some((rva, size)), Some(exports)) = (directory, exports) else {
        return none;
    };
    if rva == 0 || size < 40 {
        return none;
    }
    let Some((_, header)) = reader.mapped_data(rva, 40) else {
        return none;
    };
    let name_rva = dword(header, 12);
    let mut text = Vec::new();
    let mut file_offset = 0;
    for index in 0..MAX_MODULE_NAME {
        let Some((offset, byte)) = reader.mapped_data(name_rva + index, 1) else {
            return none;
        };
        if index == 0 {
            file_offset = offset;
        }
        if byte[0] == 0 {
            break;
        }
        text.push(byte[0]);
    }
    let Ok(text) = String::from_utf8(text) else {
        return none;
    };
    if !handler_kind::is_runtime_module(&text) {
        return none;
    }
    let base = reader.base;
    let named = exports
        .into_iter()
        .filter(|export| {
            export.name.as_ref().is_some_and(|name| {
                handler_kind::kind_of_name(&name.text).is_some()
                    || handler_kind::is_unwinder_name(&name.text)
                    || handler_kind::is_report_name(&name.text)
            }) && base
                .checked_add(u64::from(export.target_rva))
                .is_some_and(|address| image.is_executable_address(address))
        })
        .map(|export| (u64::from(export.target_rva), export))
        .collect();
    (Some(PeString { text, file_offset }), named)
}

pub(super) fn build(image: &Image, unwind_in_code: bool) -> Result<KindIndex, &'static str> {
    // Populate these caches before locking the backing file. File clones can
    // share a seek position with other readers of the same Image.
    let imports = image.pe_import_index();
    let _ = image.pe_x64_unwind_owner_extent(0);
    let exports = image
        .pe_discovery_exports(MAX_EXPORT_ROWS)
        .ok()
        .filter(|(_, page)| page.status == "complete")
        .map(|(_, page)| page.records);
    let guard = image
        .file
        .lock()
        .map_err(|_| "PE exception metadata file lock failed")?;
    let file = guard
        .try_clone()
        .map_err(|_| "PE exception metadata file failed to open")?;
    let file = ReadCache::new(file);
    let file_len = file
        .len()
        .map_err(|_| "PE exception metadata file length unavailable")?;
    let pe = object::read::pe::PeFile64::parse(&file)
        .map_err(|_| "invalid PE headers for exception scopes")?;
    let endian = object::LittleEndian;
    let base = pe.relative_address_base();
    let empty = |directory: Range<u64>| KindIndex {
        base,
        directory,
        runtime_offset: 0,
        runtime_is_read_only: false,
        owners: Vec::new(),
        handlers: Vec::new(),
        writes: None,
        unwind_in_code,
    };
    let Some(directory) = pe.data_directory(pe::IMAGE_DIRECTORY_ENTRY_EXCEPTION) else {
        return Ok(empty(0..0));
    };
    let directory_rva = u64::from(directory.virtual_address.get(endian));
    let length = u64::from(directory.size.get(endian));
    if directory_rva == 0 && length == 0 {
        return Ok(empty(0..0));
    }
    if directory_rva == 0
        || !directory_rva.is_multiple_of(4)
        || length == 0
        || !length.is_multiple_of(12)
        || length / 12 > MAX_RUNTIME_ROWS as u64
    {
        return Err("invalid or oversized PE exception directory");
    }
    verify_pe_x64_owner_layout(&pe, file_len)
        .map_err(|_| "PE exception scope mappings are not unique original bytes")?;
    let segments = &image.info.segments;
    // Without the loader's write ranges no byte of the image can be shown to
    // stay as the file has it, and every read below asks for that.
    let writes = Some(merged_writes(&file).ok_or(
        "the loader's writes to the image cannot be read, so no exception metadata counts as immutable",
    )?);
    let reader = Reader {
        file: &file,
        segments,
        base,
        directory: directory_rva..directory_rva + length,
        writes: writes.as_deref(),
        unwind_in_code,
    };
    let runtime_offset = reader
        .offset(directory_rva, length, false)
        .ok_or("PE exception directory lacks original file bytes")?;
    let runtime = file
        .read_bytes_at(runtime_offset, length)
        .map_err(|_| "PE exception directory bytes unavailable")?;

    let mut previous_start = 0;
    let mut previous_end = 0;
    let mut unwind_rvas = Vec::new();
    // Every row, for the extent of a handler routine.
    let mut rows = BTreeMap::new();
    let mut declared = BTreeMap::new();
    for row in runtime.chunks_exact(12) {
        let (start, end, unwind) = (dword(row, 0), dword(row, 4), dword(row, 8));
        if start <= previous_start || start < previous_end || start >= end {
            return Err("overlapping, unsorted, or empty PE exception owners");
        }
        previous_start = start;
        previous_end = end;
        declared.insert(
            base.checked_add(start)
                .ok_or("PE exception owner address overflow")?,
            base.checked_add(end)
                .ok_or("PE exception owner address overflow")?,
        );
        rows.insert(start, end);
        if unwind != 0 && unwind.is_multiple_of(4) {
            unwind_rvas.push(unwind);
        }
    }
    unwind_rvas.sort_unstable();
    unwind_rvas.dedup();
    let runtime_is_read_only = reader.within(directory_rva, length, |segment| {
        segment.readable && !segment.executable && !segment.writable
    });
    if runtime_is_read_only && reader.immutable(directory_rva, length) {
        let _ = image
            .function_evidence
            .pe_x64_declared_unwind_ranges
            .set(declared);
    }

    let export_directory = pe
        .data_directory(pe::IMAGE_DIRECTORY_ENTRY_EXPORT)
        .map(|directory| {
            (
                u64::from(directory.virtual_address.get(endian)),
                u64::from(directory.size.get(endian)),
            )
        });
    let (module, exports) = handler_exports(image, &reader, export_directory, exports);
    // An image without an import directory names no handler by import.
    let no_imports = crate::pe_metadata::PeImportIndex::new();
    let imports = match imports {
        Ok(Some(imports)) => Some(imports),
        Ok(None) => Some(&no_imports),
        Err(_) => None,
    };

    // A handler routine is read only from code that is not writable and
    // that no relocation or other loader write reaches.
    let read_code = |rva, length| reader.original_code(rva, length);
    let read_data = |rva, length| reader.mapped_data(rva, length);
    // Original bytes at a file offset, with their mapped address (zero when
    // no segment maps them).
    let read_file = |offset: u64, length: u64| {
        let bytes = file.read_bytes_at(offset, length).ok()?;
        let address = segments
            .iter()
            .find_map(|segment| {
                let delta = offset.checked_sub(segment.file_offset)?;
                (delta.checked_add(length)? <= segment.file_size.min(segment.memory_size))
                    .then(|| segment.address.checked_add(delta))
                    .flatten()
            })
            .unwrap_or(0);
        Some((address, bytes))
    };
    let unwind_end = |rva: u64| rows.get(&rva).copied();
    let writable = |rva, size| reader.writable(rva, size);
    let verified_size = |rva: u64| {
        let address = base.checked_add(rva)?;
        image
            .pe_x64_unwind_owner_extent(address)
            .map(|range| range.end - range.start)
    };
    let identify = |rva: u64,
                    by_data: &BTreeMap<u64, (ScopeKind, String)>|
     -> Result<Proof, String> {
        let unidentified = |detail: &str| {
            format!(
                "language handler at 0x{:x} is not identified ({detail}); expected an import or export named __C_specific_handler, __CxxFrameHandler3 or __CxxFrameHandler4, or a stack-cookie check",
                base.wrapping_add(rva)
            )
        };
        let Some(imports) = imports else {
            return Err(unidentified("the import table is unreadable"));
        };
        let lookup = Lookup {
            base,
            read_code: &read_code,
            read_data: &read_data,
            read_file: &read_file,
            unwind_end: &unwind_end,
            writable: &writable,
            imports,
            exports: &exports,
            module: module.as_ref(),
            by_data,
        };
        let reason = match handler_kind::identify(rva, &lookup) {
            Ok(found) => {
                return Ok(Proof {
                    kind: found.kind,
                    cookie: found.cookie,
                    slot: found.name.as_ref().and_then(|name| name.slot_address),
                    provenance: found.provenance,
                    witnesses: found.witnesses,
                });
            }
            Err(reason) => reason,
        };
        // The earlier readers' template proofs, on the same immutable code.
        const TEMPLATE: &str = "identified by its code: its bytes equal a statically linked runtime body the earlier reader audited";
        // The exact statically linked runtime bodies the earlier readers
        // audited stay accepted.
        if let Some(proof) = prove_handler(
            rva,
            base,
            read_code,
            imports,
            verified_size,
            |rva| reader.offset(rva, 8, false),
            true,
        ) {
            return Ok(Proof {
                kind: proof.kind,
                cookie: if proof.gs_after_scope {
                    CookieRecord::AfterScopeTable
                } else {
                    CookieRecord::None
                },
                provenance: TEMPLATE.to_owned(),
                slot: proof.slot,
                witnesses: proof.witnesses,
            });
        }
        if let Some(witnesses) = gs_check::prove_no_continuation(
            rva,
            base,
            read_code,
            verified_size,
            read_data,
            Some(imports),
            segments,
        ) {
            return Ok(Proof {
                kind: ScopeKind::GsCheck,
                cookie: CookieRecord::AtData,
                provenance: TEMPLATE.to_owned(),
                slot: None,
                witnesses,
            });
        }
        if let Some(witnesses) = c_scope_dispatcher::prove_c_scope_handler(
            rva,
            base,
            read_code,
            verified_size,
            |slot_rva| {
                let slot = base.checked_add(slot_rva)?;
                let import = imports.get(&slot)?;
                let (file_offset, bytes) = reader.mapped_data(slot_rva, 8)?;
                (import.table == PeImportTable::Ordinary
                    && import.slot_address == slot
                    && import.iat_file_offset == file_offset
                    && import.library.text.eq_ignore_ascii_case("kernel32.dll")
                    && import
                        .name
                        .as_ref()
                        .is_some_and(|name| name.text == "RtlUnwindEx"))
                .then(|| ScopeEvidence {
                    address: slot,
                    file_offset,
                    bytes: bytes.to_vec(),
                })
            },
        ) {
            return Ok(Proof {
                kind: ScopeKind::C,
                cookie: CookieRecord::None,
                provenance: TEMPLATE.to_owned(),
                slot: None,
                witnesses,
            });
        }
        if let Some(local) = fh4_handler::prove(
            rva,
            base,
            read_code,
            verified_size,
            read_data,
            Some(imports),
            segments,
        ) && local.language_data_offset == 0
            && local.witnesses.iter().all(|witness| {
                let resolved_import = witness.bytes.len() == 8
                    && imports.get(&witness.address).is_some_and(|import| {
                        import.table == PeImportTable::Ordinary
                            && import.slot_address == witness.address
                            && import.iat_file_offset == witness.file_offset
                    });
                resolved_import
                    || witness
                        .address
                        .checked_sub(base)
                        .is_some_and(|rva| reader.immutable(rva, witness.bytes.len() as u64))
            })
        {
            return Ok(Proof {
                kind: ScopeKind::Fh4,
                cookie: if local.gs_after_funcinfo {
                    CookieRecord::AfterWord
                } else {
                    CookieRecord::None
                },
                provenance: TEMPLATE.to_owned(),
                slot: None,
                witnesses: local.witnesses,
            });
        }
        if let Some(local) = fh3_handler::prove(
            rva,
            base,
            read_code,
            verified_size,
            read_data,
            Some(imports),
            segments,
        ) && local.witnesses.iter().all(|witness| {
            let resolved_import = witness.bytes.len() == 8
                && imports.get(&witness.address).is_some_and(|import| {
                    import.table == PeImportTable::Ordinary
                        && import.slot_address == witness.address
                        && import.iat_file_offset == witness.file_offset
                });
            resolved_import
                || witness
                    .address
                    .checked_sub(base)
                    .is_some_and(|rva| reader.immutable(rva, witness.bytes.len() as u64))
        }) {
            return Ok(Proof {
                kind: ScopeKind::Fh3,
                cookie: if local.gs_after_funcinfo {
                    CookieRecord::AfterWord
                } else {
                    CookieRecord::None
                },
                provenance: TEMPLATE.to_owned(),
                slot: None,
                witnesses: local.witnesses,
            });
        }
        if !image.pe_x64_unwind_owners_read() {
            // The audited bodies are matched against verified rows only.
            return Err(unidentified(&format!(
                "{reason}; the exception directory's rows are not read within the owner evidence limits, so no statically linked runtime body is matched"
            )));
        }
        Err(unidentified(&reason))
    };

    let data_end_of = |unwind: u64| {
        unwind_rvas
            .get(unwind_rvas.partition_point(|&rva| rva <= unwind))
            .copied()
            .unwrap_or(u64::from(u32::MAX))
    };
    // The unwind information a row's handler flags are read from: its own,
    // or the end of its chain. Returns that record's RVA, its flags, its
    // unwind code count and the start of the row it belongs to.
    let declaring = |start: u64, unwind: u64| -> Result<(u64, u8, u8, u64), &'static str> {
        let (mut start, mut unwind) = (start, unwind);
        for _ in 0..MAX_CHAIN {
            if unwind == 0 || !unwind.is_multiple_of(4) {
                return Err("PE x64 unwind information RVA is zero or unaligned");
            }
            let (_, header) = reader
                .unwind_data(unwind, 4)
                .filter(|_| reader.immutable(unwind, 4))
                .ok_or("PE x64 unwind information is not immutable read-only data")?;
            let (version, flags) = (header[0] & 7, header[0] >> 3);
            if !matches!(version, 1 | 2) {
                return Err("unsupported PE x64 unwind information version");
            }
            if flags & CHAIN_INFO == 0 {
                return Ok((unwind, flags, header[2], start));
            }
            let parent = unwind + (4 + 2 * u64::from(header[2])).next_multiple_of(4);
            let (_, row) = reader
                .unwind_data(parent, 12)
                .filter(|_| reader.immutable(parent, 12))
                .ok_or("PE x64 chained unwind information is not immutable read-only data")?;
            (start, unwind) = (dword(row, 0), dword(row, 8));
        }
        Err("PE x64 unwind information chain is too long")
    };

    let no_data = BTreeMap::new();
    let mut handler_slots: BTreeMap<u64, u32> = BTreeMap::new();
    let mut handlers = Vec::new();
    let mut owners = Vec::new();
    for (ordinal, row) in runtime.chunks_exact(12).enumerate() {
        let (start, end, own_unwind) = (dword(row, 0), dword(row, 4), dword(row, 8));
        let error = |reason: &'static str| Owner {
            start: start as u32,
            end: end as u32,
            unwind: own_unwind as u32,
            data_end: 0,
            handler_word: 0,
            row: ordinal as u32,
            of: start as u32,
            flags: 0,
            state: OwnerState::Error(reason),
        };
        let (unwind, flags, codes, of) = match declaring(start, own_unwind) {
            Ok(found) => found,
            Err(reason) => {
                owners.push(error(reason));
                continue;
            }
        };
        if flags == 0 {
            continue;
        }
        let Ok(of) = u32::try_from(of) else {
            owners.push(error("PE x64 chained unwind information names no row"));
            continue;
        };
        let data_end = data_end_of(unwind);
        let handler_word = unwind + (4 + 2 * u64::from(codes)).next_multiple_of(4);
        let state = if unwind != own_unwind {
            OwnerState::Fragment
        } else if base.checked_add(start).is_none_or(|address| {
            mapped_file_offset(segments, address, end - start, true).is_none()
        }) {
            OwnerState::Error("PE x64 exception owner is not file-backed executable code")
        } else {
            let word = handler_word
                .checked_add(4)
                .filter(|end| *end <= data_end)
                .and_then(|_| reader.unwind_data(handler_word, 4))
                .filter(|_| reader.immutable(handler_word, 4));
            match word {
                None => OwnerState::Error(
                    "PE language handler word is not immutable read-only data inside its unwind record",
                ),
                Some((_, word)) => {
                    let rva = dword(word, 0);
                    let slot = *handler_slots.entry(rva).or_insert_with(|| {
                        handlers.push((rva, identify(rva, &no_data)));
                        handlers.len() as u32 - 1
                    });
                    OwnerState::Handler(slot)
                }
            }
        };
        owners.push(Owner {
            start: start as u32,
            end: end as u32,
            unwind: unwind as u32,
            data_end: data_end as u32,
            handler_word: handler_word as u32,
            row: ordinal as u32,
            of,
            flags,
            state,
        });
    }
    owners.shrink_to_fit();
    handlers.shrink_to_fit();
    let mut index = KindIndex {
        base,
        directory: directory_rva..directory_rva + length,
        runtime_offset,
        runtime_is_read_only,
        owners,
        handlers,
        writes: writes.clone(),
        unwind_in_code,
    };
    // A routine identified by its owners' data must at least be what the
    // file has at its address: its whole unwind row is original code.
    let original_routine = |rva: u64| {
        rows.get(&rva).is_some_and(|&end| {
            end.checked_sub(rva)
                .is_some_and(|length| length > 0 && reader.original_code(rva, length).is_some())
        })
    };
    identify_by_owner_data(&reader, &mut index, original_routine, identify);
    Ok(index)
}

/// Whether decoded handler data names code the handler runs or resumes:
/// a callback, a catch funclet or a continuation.
fn names_code(table: &ScopeTable) -> bool {
    !table.targets.is_empty()
        || !table.terminations.is_empty()
        || table
            .fh3
            .as_ref()
            .is_some_and(|fh3| !fh3.unwind_actions.is_empty() || !fh3.catch_functions.is_empty())
        || table.fh4.as_ref().is_some_and(|fh4| {
            !fh4.unwind_actions.is_empty()
                || !fh4.catch_functions.is_empty()
                || !fh4.catch_continuations.is_empty()
        })
}

/// The runtime handler that reads a kind's data, and that data, for the
/// text.
fn reader_of(kind: ScopeKind) -> (&'static str, &'static str) {
    match kind {
        ScopeKind::Fh3 => ("__CxxFrameHandler3", "an FH3 FuncInfo"),
        ScopeKind::Fh4 => ("__CxxFrameHandler4", "an FH4 FuncInfo4"),
        _ => ("__C_specific_handler", "a C scope table"),
    }
}

/// Identify the handlers that no name or code check identifies by the
/// handler data of the owners that name them.
///
/// A statically linked runtime handler has no import or export name, and
/// its code does more than a check can follow (it reads per-thread state,
/// unwinds and calls back). Its owners' data is what the compiler emitted
/// for it: when the data of every owner that names a routine decodes as
/// exactly one kind's (an FH3 FuncInfo with its magic number, an FH4
/// FuncInfo4 or a C scope table, each checked against its owner as for a
/// named handler; FH3 data, which carries a magic number, decides over FH4
/// data), and some of it names code the handler runs, the routine is taken
/// to be that kind's runtime handler. The routine must have an unwind row
/// whose bytes are the file's.
/// That it reads the data as the runtime does is an assumption, and the text
/// says so. A cookie wrapper whose delegate is such a routine is then
/// identified by its code as before, with its cookie record; a wrapper that
/// its code does not identify is taken by its owners' data like any other
/// routine.
fn identify_by_owner_data(
    reader: &Reader<'_>,
    index: &mut KindIndex,
    original_routine: impl Fn(u64) -> bool,
    identify: impl Fn(u64, &BTreeMap<u64, (ScopeKind, String)>) -> Result<Proof, String>,
) {
    let mut owners_of = BTreeMap::<u32, Vec<usize>>::new();
    for (at, owner) in index.owners.iter().enumerate() {
        if let OwnerState::Handler(slot) = owner.state
            && index.handlers[slot as usize].1.is_err()
        {
            owners_of.entry(slot).or_default().push(at);
        }
    }
    let mut by_data = BTreeMap::new();
    // Whether some owner's data decodes as the kind but in part.
    let malformed = |table: &ScopeTable| {
        table
            .fh3
            .as_ref()
            .is_some_and(|fh3| !fh3.partial.is_empty())
            || table.fh4.as_ref().is_some_and(|fh4| fh4.malformed())
    };
    for (slot, owners) in &owners_of {
        let rva = index.handlers[*slot as usize].0;
        if !original_routine(rva) {
            continue;
        }
        let fits: Vec<ScopeKind> = [ScopeKind::Fh3, ScopeKind::Fh4, ScopeKind::C]
            .into_iter()
            .filter(|&kind| {
                let trial = Proof {
                    kind,
                    cookie: CookieRecord::None,
                    provenance: String::new(),
                    slot: None,
                    witnesses: Vec::new(),
                };
                // Every owner's data decodes, and some owner's data names
                // code the handler runs: an empty table is no evidence.
                let mut named = false;
                owners.iter().all(|&at| {
                    decode_with(reader, index, &index.owners[at], rva, &trial, None).is_ok_and(
                        |table| {
                            named |= names_code(&table);
                            true
                        },
                    )
                }) && named
            })
            .collect();
        // An FH3 FuncInfo starts with a magic number. An FH4 FuncInfo4 has
        // none, and the bytes of an FH3 FuncInfo can decode as one too, so
        // FH3 data in every owner decides.
        let kind = match fits[..] {
            [kind] => Some(kind),
            [ScopeKind::Fh3, ..] => Some(ScopeKind::Fh3),
            _ => None,
        };
        if let Some(kind) = kind {
            let (name, data) = reader_of(kind);
            let trial = Proof {
                kind,
                cookie: CookieRecord::None,
                provenance: String::new(),
                slot: None,
                witnesses: Vec::new(),
            };
            let doubtful = owners.iter().any(|&at| {
                decode_with(reader, index, &index.owners[at], rva, &trial, None)
                    .map_or(true, |table| malformed(&table))
            });
            by_data.insert(
                rva,
                (
                    kind,
                    format!(
                        "{}: the handler data of the {} owners that name it decodes as {data}{alone}{part}, so it is taken to be {name} or a routine that reads the data as it does (assumed; its code is not checked)",
                        crate::analysis::HANDLER_BY_OWNER_DATA,
                        owners.len(),
                        alone = if kind == ScopeKind::Fh3 {
                            " with its magic number"
                        } else {
                            " and as no other kind's"
                        },
                        part = if doubtful {
                            crate::analysis::HANDLER_DATA_MALFORMED
                        } else {
                            ""
                        },
                    ),
                ),
            );
        }
    }
    if by_data.is_empty() {
        return;
    }
    let delegates: BTreeMap<u64, (ScopeKind, String)> = by_data
        .iter()
        .map(|(rva, (kind, evidence))| {
            (
                *rva,
                (
                    *kind,
                    format!("the routine at 0x{:x}, {evidence}", index.base + rva),
                ),
            )
        })
        .collect();
    for slot in owners_of.keys() {
        let (rva, found) = &mut index.handlers[*slot as usize];
        // Its own code first, with every other routine its owners' data
        // identifies as a possible delegate: a cookie wrapper is then
        // identified with its record.
        let mut others = delegates.clone();
        others.remove(rva);
        let by_code = identify(*rva, &others);
        *found = match (by_code, by_data.remove(rva)) {
            (Ok(proof), _) => Ok(proof),
            (Err(_), Some((kind, provenance))) => Ok(Proof {
                kind,
                cookie: CookieRecord::None,
                provenance,
                slot: None,
                witnesses: Vec::new(),
            }),
            (Err(reason), None) => Err(reason),
        };
    }
}

fn limit(count: usize, what: &'static str) -> Result<(), String> {
    if count > MAX_OWNER_TARGETS {
        return Err(what.to_owned());
    }
    Ok(())
}

/// The exception evidence for the code at `entry`, decoded from the
/// original file.
///
/// `entry` is usually the start of an owner. When it lies inside an owner,
/// or in a chained fragment of one, the owner's handler covers that code
/// too: the answer is a note when the owner's data names no continuation,
/// and otherwise an error that names the owner, because a continuation is
/// decoded only into the function that starts at the owner's entry.
pub(super) fn owner_table(
    image: &Image,
    index: &KindIndex,
    entry: u64,
    prove_rethrows: bool,
) -> Result<OwnerEvidence, String> {
    let Some(rva) = entry
        .checked_sub(index.base)
        .and_then(|rva| u32::try_from(rva).ok())
    else {
        return Ok(OwnerEvidence::Absent);
    };
    let at = index.owners.partition_point(|owner| owner.start <= rva);
    let Some(covering) = at
        .checked_sub(1)
        .map(|at| &index.owners[at])
        .filter(|owner| rva < owner.end)
    else {
        return Ok(OwnerEvidence::Absent);
    };
    let base = index.base;
    if let OwnerState::Error(reason) = covering.state {
        return Err(format!(
            "{reason}: the unwind row 0x{:x}..0x{:x} with unwind information at 0x{:x}, so the language handler of this code, if it has one, is not read",
            base + u64::from(covering.start),
            base + u64::from(covering.end),
            base.wrapping_add(u64::from(covering.unwind)),
        ));
    }
    let whole = rva == covering.start && matches!(covering.state, OwnerState::Handler(_));
    let owner = if matches!(covering.state, OwnerState::Fragment) {
        index
            .owners
            .binary_search_by_key(&covering.of, |owner| owner.start)
            .ok()
            .map(|at| &index.owners[at])
            .filter(|owner| matches!(owner.state, OwnerState::Handler(_)))
            .ok_or_else(|| {
                format!(
                    "the chained unwind row 0x{:x}..0x{:x} names the function at 0x{:x}, whose language handler is not read",
                    base + u64::from(covering.start),
                    base + u64::from(covering.end),
                    base.wrapping_add(u64::from(covering.of)),
                )
            })?
    } else {
        covering
    };
    let decoded = decode_owner(image, index, owner, prove_rethrows);
    if whole {
        return decoded;
    }
    // The owner's handler also covers this code. What it adds to a function
    // is decoded at the owner's entry only.
    let function = base + u64::from(owner.start);
    let part = if matches!(covering.state, OwnerState::Fragment) {
        format!("a chained fragment of the function at 0x{function:x}")
    } else {
        format!("inside the exception owner that starts at 0x{function:x}")
    };
    match decoded {
        Err(reason) => Err(format!("this code is {part}: {reason}")),
        Ok(OwnerEvidence::Absent) => Ok(OwnerEvidence::Absent),
        Ok(OwnerEvidence::Note(note)) => {
            Ok(OwnerEvidence::Note(format!("{note}; this code is {part}")))
        }
        Ok(OwnerEvidence::Table { table, provenance }) => {
            let continuation = table
                .targets
                .first()
                .map(|row| row.target)
                .or_else(|| {
                    table
                        .fh4
                        .as_ref()
                        .and_then(|fh4| fh4.catch_continuations.first().map(|row| row.target))
                })
                .or_else(|| {
                    table
                        .fh3
                        .as_ref()
                        .and_then(|fh3| fh3.catch_continuations.first().map(|row| row.target))
                });
            let undecoded = table
                .fh4
                .as_ref()
                .is_some_and(|fh4| !fh4.partial.is_empty())
                || table.fh3.as_ref().is_some_and(|fh3| {
                    !fh3.continuations_decoded && !fh3.catch_functions.is_empty()
                });
            if let Some(continuation) = continuation {
                Err(format!(
                    "this code is {part}, whose handler data names the continuation 0x{continuation:x}; continuations are decoded at that function's entry and not here"
                ))
            } else if undecoded {
                Err(format!(
                    "this code is {part}, whose handler data has catch continuations that are not decoded"
                ))
            } else {
                Ok(OwnerEvidence::Note(format!(
                    "{provenance}; this code is {part}, whose handler data names no continuation"
                )))
            }
        }
    }
}

/// Code the language handler data of an exception-directory row names and
/// the runtime calls.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HandlerCallback {
    pub address: u64,
    /// The entry of the (first) function whose handler data names it.
    pub owner: u64,
    /// Every record that names it makes it a funclet, code the compiler
    /// made for one function's exception handling. `false` for a destructor
    /// an FH4 record names with its object: an ordinary function.
    pub funclet: bool,
    /// The part of the owner it is, as the record that names it says.
    pub part: Part,
}

/// The callbacks the language handler data of every owner names, sorted by
/// address and without repeats: the cleanup
/// actions of a C++ unwind map, the catch funclets of its try map, and the
/// termination handlers of a C scope table. The runtime calls each, so each
/// is the entry of a function, whether or not a row of the exception
/// directory declares it: a funclet that allocates no stack has none. An
/// owner whose handler data does not decode names none.
pub(super) fn handler_callbacks(
    image: &Image,
    index: &KindIndex,
) -> Result<Vec<HandlerCallback>, &'static str> {
    let mut callbacks = Vec::new();
    each_table(image, index, |entry, table| {
        callbacks_of(entry, table, &mut callbacks);
    })?;
    callbacks.sort_unstable_by_key(|callback| (callback.address, callback.owner));
    callbacks.dedup_by(|next, first| {
        let same = next.address == first.address;
        first.funclet &= !same || next.funclet;
        same
    });
    Ok(callbacks)
}

/// The starts of the code the compiler made for the exception handling of
/// one function: the funclets of [`handler_callbacks`] and the filters of
/// the C scope tables, each with the functions whose handler data names it.
pub(super) fn funclets(image: &Image, index: &KindIndex) -> Result<Funclets, &'static str> {
    let mut callbacks = Vec::new();
    let mut filters = Vec::new();
    each_table(image, index, |entry, table| {
        callbacks_of(entry, table, &mut callbacks);
        if table.kind == ScopeKind::C {
            // The third word of a row is its filter, or 1 for none.
            filters.extend(
                table
                    .targets
                    .iter()
                    .filter(|target| target.bytes.len() == 16)
                    .map(|target| dword(&target.bytes, 8))
                    .filter(|&filter| filter > 1)
                    .map(|filter| (index.base + filter, entry)),
            );
        }
    })?;
    let mut found = Funclets::new();
    for (address, owner) in filters {
        let owners = found.entry(address).or_default();
        owners.insert((owner, Part::Filter));
    }
    let funclets: BTreeSet<u64> = callbacks
        .iter()
        .filter(|callback| callback.funclet)
        .map(|callback| callback.address)
        .collect();
    for callback in &callbacks {
        if funclets.contains(&callback.address) {
            let owners = found.entry(callback.address).or_default();
            owners.insert((callback.owner, callback.part));
        }
    }
    Ok(found)
}

/// The scope table of every owner whose handler data decodes, with the
/// owner's entry.
fn each_table(
    image: &Image,
    index: &KindIndex,
    mut take: impl FnMut(u64, &ScopeTable),
) -> Result<(), &'static str> {
    // One file handle and its cached blocks for every owner.
    let file = open_cached(image)?;
    for owner in &index.owners {
        if !matches!(owner.state, OwnerState::Handler(_)) {
            continue;
        }
        let Ok(OwnerEvidence::Table { table, .. }) =
            decode_owner_from(&file, image, index, owner, false)
        else {
            continue;
        };
        take(index.base + u64::from(owner.start), &table);
    }
    Ok(())
}

/// The callbacks `table`, the handler data of the function at `owner`,
/// names.
fn callbacks_of(owner: u64, table: &ScopeTable, callbacks: &mut Vec<HandlerCallback>) {
    let mut add = |address: u64, funclet: bool, part: Part| {
        callbacks.push(HandlerCallback {
            address,
            owner,
            funclet,
            part,
        });
    };
    if let Some(fh3) = &table.fh3 {
        for &target in &fh3.unwind_actions {
            add(target, true, Part::Cleanup);
        }
        for &target in &fh3.catch_functions {
            add(target, true, Part::Catch);
        }
    }
    if let Some(fh4) = &table.fh4 {
        for action in &fh4.unwind_actions {
            let part = match action.object_destructor {
                true => Part::Destructor,
                false => Part::Cleanup,
            };
            add(action.target, !action.object_destructor, part);
        }
        for &target in &fh4.catch_functions {
            add(target, true, Part::Catch);
        }
    }
    for row in &table.terminations {
        add(row.target, true, Part::Finally);
    }
}

/// The entry of the owner whose language handler covers `address`: the
/// owner the address lies in, or the one its chained fragment belongs to.
pub(super) fn covering_owner(index: &KindIndex, address: u64) -> Option<u64> {
    let rva = address
        .checked_sub(index.base)
        .and_then(|rva| u32::try_from(rva).ok())?;
    let at = index.owners.partition_point(|owner| owner.start <= rva);
    let covering = index.owners.get(at.checked_sub(1)?)?;
    (rva < covering.end && !matches!(covering.state, OwnerState::Error(_)))
        .then(|| index.base.wrapping_add(u64::from(covering.of)))
}

/// What the handler data of the owner whose handler covers each of
/// `addresses` says of its code (see [`content`]), `None` where no handler
/// that does anything covers it, and why where it cannot be read.
pub(super) fn handled_code(
    image: &Image,
    index: &KindIndex,
    addresses: &[u64],
    type_name: &dyn Fn(u64) -> Option<String>,
) -> Result<Vec<Result<Option<HandledCode>, String>>, &'static str> {
    let file = open_cached(image)?;
    let reader = Reader {
        file: &file,
        segments: &image.info.segments,
        base: index.base,
        directory: index.directory.clone(),
        writes: index.writes.as_deref(),
        unwind_in_code: index.unwind_in_code,
    };
    let one = |address: u64| -> Result<Option<HandledCode>, String> {
        let base = index.base;
        let covering = |rva: u32| {
            let at = index.owners.partition_point(|owner| owner.start <= rva);
            let owner = &index.owners[at.checked_sub(1)?];
            (rva < owner.end).then_some(owner)
        };
        let rva = address
            .checked_sub(base)
            .and_then(|rva| rva.try_into().ok());
        let Some(mut owner) = rva.and_then(covering) else {
            return Ok(None);
        };
        if matches!(owner.state, OwnerState::Fragment) {
            owner = covering(owner.of).ok_or("the chained unwind row names no function")?;
        }
        let proof = match owner.state {
            OwnerState::Handler(slot) => index.handlers[slot as usize]
                .1
                .as_ref()
                .map_err(String::clone)?,
            OwnerState::Error(reason) => return Err(reason.to_owned()),
            OwnerState::Fragment => return Err("a chained unwind row names another".to_owned()),
        };
        let data = u64::from(owner.handler_word) + 4;
        let data_end = u64::from(owner.data_end);
        let own = |rva: u64, size: u64| {
            (rva.checked_add(size)? <= data_end && reader.immutable(rva, size))
                .then(|| reader.unwind_data(rva, size))
                .flatten()
        };
        let table = |rva: u64, size: u64| {
            (reader.immutable(rva, size))
                .then(|| reader.original_data(rva, size))
                .flatten()
        };
        let info = || {
            own(data, 4)
                .map(|(_, bytes)| dword(bytes, 0))
                .ok_or("the handler data is not immutable read-only data")
        };
        let extent = (base + u64::from(owner.start), base + u64::from(owner.end));
        let read = match proof.kind {
            ScopeKind::ContinueSearch | ScopeKind::GsCheck => return Ok(None),
            ScopeKind::C => content::c_scopes(&own, base, data),
            ScopeKind::Fh3 => content::fh3(&table, type_name, base, info()?, extent.1),
            ScopeKind::Fh4 => content::fh4(&table, type_name, base, info()?, extent),
        };
        read.map(Some).map_err(str::to_owned)
    };
    Ok(addresses.iter().map(|address| one(*address)).collect())
}

/// Whether a row of the index covers `address`: one that declares a
/// handler, chains to one that does, or could not be read.
pub(super) fn covered(index: &KindIndex, address: u64) -> bool {
    let Some(rva) = address
        .checked_sub(index.base)
        .and_then(|rva| u32::try_from(rva).ok())
    else {
        return true;
    };
    let at = index.owners.partition_point(|owner| owner.start <= rva);
    at.checked_sub(1)
        .and_then(|at| index.owners.get(at))
        .is_some_and(|owner| rva < owner.end)
}

/// Immutable code and unwind evidence for one exact runtime-function entry.
fn handler_free_body<'a>(
    reader: &Reader<'a>,
    index: &KindIndex,
    start: u64,
    max_length: u64,
    witnesses: &mut Vec<ScopeEvidence>,
) -> Option<&'a [u8]> {
    let (row_offset, row) = exact_row(reader, index, start)?;
    let end = dword(row, 4);
    let unwind = dword(row, 8);
    let length = end.checked_sub(start)?;
    let row_rva = index.directory.start + row_offset;
    if !(1..=max_length).contains(&length)
        || unwind == 0
        || !unwind.is_multiple_of(4)
        || !reader.immutable(unwind, 4)
    {
        return None;
    }
    let (unwind_offset, header) = reader.unwind_data(unwind, 4)?;
    // Unwind versions 1 and 2 with no handler or CHAININFO flag.
    if !matches!(header[0], 1 | 2) {
        return None;
    }
    let (code_offset, body) = reader.original_code(start, length)?;
    for (rva, file_offset, bytes) in [
        (row_rva, index.runtime_offset + row_offset, row),
        (unwind, unwind_offset, header),
        (start, code_offset, body),
    ] {
        witnesses.push(ScopeEvidence {
            address: index.base.checked_add(rva)?,
            file_offset,
            bytes: bytes.to_vec(),
        });
    }
    Some(body)
}

/// Prove that an FH4 catch has a terminal rethrow and no local handler. The
/// exception can still propagate. The proof only excludes a normal return.
fn catch_rethrow(
    reader: &Reader<'_>,
    index: &KindIndex,
    imports: &PeImportIndex,
    address: u64,
) -> Option<(RethrowOrigin, Vec<ScopeEvidence>)> {
    let catch = address.checked_sub(index.base)?;
    let mut witnesses = Vec::new();
    let body = handler_free_body(
        reader,
        index,
        catch,
        fh4_catch::MAX_CATCH_BYTES,
        &mut witnesses,
    )?;
    let call = fh4_catch::terminal_rethrow_call(body, catch)?;
    let origin = throw_call(reader, index, imports, call, &mut witnesses)?;
    Some((origin, witnesses))
}

/// Prove that `call` reaches `_CxxThrowException` through its import, or
/// a local CRT routine that raises a noncontinuable C++ exception through
/// `KERNEL32!RaiseException`: either way it does not return normally.
fn throw_call(
    reader: &Reader<'_>,
    index: &KindIndex,
    imports: &PeImportIndex,
    call: Target,
    witnesses: &mut Vec<ScopeEvidence>,
) -> Option<RethrowOrigin> {
    let (origin, slot) = match call {
        Target::Slot(slot) => (RethrowOrigin::Imported, slot),
        Target::Direct(target) => {
            if let Some(slot) = find_throw_slot(reader, target, witnesses) {
                (RethrowOrigin::Imported, slot)
            } else {
                let body = handler_free_body(reader, index, target, 256, witnesses)?;
                (RethrowOrigin::Static, cpp_rethrow_slot(body, target)?)
            }
        }
    };
    let slot_address = index.base.checked_add(slot)?;
    let import = imports.get(&slot_address)?;
    let (slot_offset, slot_bytes) = reader.mapped_data(slot, 8)?;
    let name = import.name.as_ref()?;
    let expected = match origin {
        RethrowOrigin::Imported => {
            handler_kind::is_runtime_module(&import.library.text)
                && !handler_kind::is_system_module(&import.library.text)
                && name.text == "_CxxThrowException"
        }
        RethrowOrigin::Static => {
            import.library.text.eq_ignore_ascii_case("kernel32.dll")
                && name.text == "RaiseException"
        }
    };
    if import.table != PeImportTable::Ordinary
        || import.slot_address != slot_address
        || import.iat_file_offset != slot_offset
        || !expected
    {
        return None;
    }
    witnesses.push(ScopeEvidence {
        address: slot_address,
        file_offset: slot_offset,
        bytes: slot_bytes.to_vec(),
    });
    witnesses.push(reader.original_file_data(import.descriptor_file_offset, 20)?);
    witnesses.push(reader.original_file_data(import.lookup_file_offset, 8)?);
    for text in [&import.library, name] {
        let original = reader.original_file_data(text.file_offset, text.text.len() as u64 + 1)?;
        if original.bytes.strip_suffix(&[0])? != text.text.as_bytes() {
            return None;
        }
        witnesses.push(original);
    }
    Some(origin)
}

/// The exception directory row that starts exactly at `start`: its offset
/// in the directory and its bytes, if no loader write reaches it.
fn exact_row<'a>(reader: &Reader<'a>, index: &KindIndex, start: u64) -> Option<(u64, &'a [u8])> {
    if !index.runtime_is_read_only {
        return None;
    }
    let mut low = 0;
    let mut high = (index.directory.end - index.directory.start) / 12;
    loop {
        if low == high {
            return None;
        }
        let ordinal = (low + high) / 2;
        let offset = ordinal * 12;
        let row = reader
            .file
            .read_bytes_at(index.runtime_offset + offset, 12)
            .ok()?;
        match dword(row, 0).cmp(&start) {
            std::cmp::Ordering::Less => low = ordinal + 1,
            std::cmp::Ordering::Greater => high = ordinal,
            std::cmp::Ordering::Equal => {
                return reader
                    .immutable(index.directory.start + offset, 12)
                    .then_some((offset, row));
            }
        }
    }
}

/// An FH3 catch funclet's original code: the extent of its own exception
/// directory row, whose unwind information (versions 1 and 2) is not a
/// chained fragment's. A catch funclet names its parent's handler, so the
/// handler flags may be set. The witnesses are the row and the unwind
/// header; the code bytes stand behind each continuation's record.
fn funclet_code<'a>(
    reader: &Reader<'a>,
    index: &KindIndex,
    start: u64,
) -> Option<fh3::FuncletCode<'a>> {
    let (row_offset, row) = exact_row(reader, index, start)?;
    let end = dword(row, 4);
    let unwind = dword(row, 8);
    let length = end.checked_sub(start)?;
    if !(1..=fh3::MAX_FUNCLET_BYTES).contains(&length)
        || unwind == 0
        || !unwind.is_multiple_of(4)
        || !reader.immutable(unwind, 4)
    {
        return None;
    }
    let (unwind_offset, header) = reader.unwind_data(unwind, 4)?;
    if !matches!(header[0] & 7, 1 | 2) || (header[0] >> 3) & CHAIN_INFO != 0 {
        return None;
    }
    let (file_offset, bytes) = reader.original_code(start, length)?;
    Some(fh3::FuncletCode {
        rva: start,
        file_offset,
        bytes,
        witnesses: vec![
            ScopeEvidence {
                address: index.base.checked_add(index.directory.start + row_offset)?,
                file_offset: index.runtime_offset + row_offset,
                bytes: row.to_vec(),
            },
            ScopeEvidence {
                address: index.base.checked_add(unwind)?,
                file_offset: unwind_offset,
                bytes: header.to_vec(),
            },
        ],
    })
}

/// The FuncInfo RVA the handler data of the owner containing `rva` names,
/// for the owner's handler data that starts with one.
fn family_info(reader: &Reader<'_>, index: &KindIndex, rva: u64) -> Option<u64> {
    let rva = u32::try_from(rva).ok()?;
    let position = index.owners.partition_point(|owner| owner.start <= rva);
    let owner = index.owners.get(position.checked_sub(1)?)?;
    if rva >= owner.end {
        return None;
    }
    let word = u64::from(owner.handler_word) + 4;
    if word + 4 > u64::from(owner.data_end) || !reader.immutable(word, 4) {
        return None;
    }
    reader
        .unwind_data(word, 4)
        .map(|(_, bytes)| dword(bytes, 0))
}

fn find_throw_slot(
    reader: &Reader<'_>,
    thunk: u64,
    witnesses: &mut Vec<ScopeEvidence>,
) -> Option<u64> {
    let (slot, file_offset, bytes) = [6, 7].into_iter().find_map(|length| {
        let (file_offset, bytes) = reader.original_code(thunk, length)?;
        let displacement = match bytes {
            [0xff, 0x25, _, _, _, _] => 2,
            [0x48, 0xff, 0x25, _, _, _, _] => 3,
            _ => return None,
        };
        Some((
            rel32_target(thunk, bytes, displacement)?,
            file_offset,
            bytes,
        ))
    })?;
    witnesses.push(ScopeEvidence {
        address: reader.base.checked_add(thunk)?,
        file_offset,
        bytes: bytes.to_vec(),
    });
    Some(slot)
}

/// Decode the handler data of an owner that declares a handler.
fn decode_owner(
    image: &Image,
    index: &KindIndex,
    owner: &Owner,
    prove_rethrows: bool,
) -> Result<OwnerEvidence, String> {
    decode_owner_from(&open_cached(image)?, image, index, owner, prove_rethrows)
}

fn open_cached(image: &Image) -> Result<ReadCache<ImageInput>, &'static str> {
    let guard = image
        .file
        .lock()
        .map_err(|_| "PE exception metadata file lock failed")?;
    let file = guard
        .try_clone()
        .map_err(|_| "PE exception metadata file failed to open")?;
    Ok(ReadCache::new(file))
}

/// [`decode_owner`] through an open file.
fn decode_owner_from(
    file: &ReadCache<ImageInput>,
    image: &Image,
    index: &KindIndex,
    owner: &Owner,
    prove_rethrows: bool,
) -> Result<OwnerEvidence, String> {
    let (language_rva, proof) = match owner.state {
        OwnerState::Error(error) => return Err(error.to_owned()),
        OwnerState::Fragment => return Ok(OwnerEvidence::Absent),
        OwnerState::Handler(slot) => {
            let (rva, proof) = &index.handlers[slot as usize];
            (*rva, proof.as_ref().map_err(String::clone)?)
        }
    };
    let provenance = format!("0x{:x} is {}", index.base + language_rva, proof.provenance);
    // An FH3 catch funclet that ends in a throw is proved through the
    // throw's import whether or not FH4 rethrows are.
    let imports = ((prove_rethrows && proof.kind == ScopeKind::Fh4)
        || proof.kind == ScopeKind::Fh3)
        .then(|| image.pe_import_index().ok().flatten())
        .flatten();

    let reader = Reader {
        file,
        segments: &image.info.segments,
        base: index.base,
        directory: index.directory.clone(),
        writes: index.writes.as_deref(),
        unwind_in_code: index.unwind_in_code,
    };
    match decode_with(&reader, index, owner, language_rva, proof, imports) {
        Ok(table) => Ok(OwnerEvidence::Table { table, provenance }),
        Err(Decoded::Note) => Ok(OwnerEvidence::Note(provenance)),
        Err(Decoded::Error(error)) => Err(error),
    }
}

/// What decoding an owner's handler data gives besides a table.
enum Decoded {
    /// The handler adds nothing to its owner: the function gets a note.
    Note,
    Error(String),
}

impl From<String> for Decoded {
    fn from(error: String) -> Self {
        Self::Error(error)
    }
}

impl From<&str> for Decoded {
    fn from(error: &str) -> Self {
        Self::Error(error.to_owned())
    }
}

/// Decode the handler data of `owner` as the data of `proof`'s handler,
/// which starts at `language_rva`.
fn decode_with(
    reader: &Reader<'_>,
    index: &KindIndex,
    owner: &Owner,
    language_rva: u64,
    proof: &Proof,
    imports: Option<&PeImportIndex>,
) -> Result<ScopeTable, Decoded> {
    let file = reader.file;
    let base = index.base;
    let (start, end, unwind) = (
        u64::from(owner.start),
        u64::from(owner.end),
        u64::from(owner.unwind),
    );
    let data_end = u64::from(owner.data_end);
    // Handler data: read-only bytes of this owner's unwind record that no
    // loader write reaches.
    let read_xdata = |rva: u64, size: u64| {
        if rva.checked_add(size)? > data_end || !reader.immutable(rva, size) {
            return None;
        }
        reader.unwind_data(rva, size)
    };
    // Tables the handler data points to.
    let read_table = |rva: u64, size: u64| {
        reader
            .immutable(rva, size)
            .then(|| reader.original_data(rva, size))
            .flatten()
    };
    let runtime_rva = index.directory.start + u64::from(owner.row) * 12;
    let runtime_file_offset = index.runtime_offset + u64::from(owner.row) * 12;
    let runtime_bytes: [u8; 12] = file
        .read_bytes_at(runtime_file_offset, 12)
        .ok()
        .and_then(|row| row.try_into().ok())
        .ok_or("PE exception directory bytes unavailable")?;
    let flags = owner.flags;
    let table_rva = u64::from(owner.handler_word) + 4;
    let unreadable = |what: &str, rva: u64| {
        format!(
            "{what} at 0x{:x} is not immutable read-only data inside its unwind record",
            base + rva
        )
    };
    // The row and the unwind record up to the handler word decide which
    // handler runs and where its data is. A loader write to either would
    // change that after the file was read.
    if !index.runtime_is_read_only
        || !reader.immutable(runtime_rva, 12)
        || !reader.immutable(unwind, table_rva - unwind)
    {
        return Err(Decoded::Error(format!(
            "the unwind row at 0x{:x} or the unwind information at 0x{:x} is writable or is written by the loader",
            base + runtime_rva,
            base + unwind
        )));
    }
    let mut witnesses = proof.witnesses.clone();
    let mut targets = Vec::new();
    let mut terminations = Vec::new();
    let mut fh3_data = None;
    let mut fh4_data = None;
    let is_code = |rva: u64| reader.offset(rva, 1, true).is_some();
    // A wrapper's cookie record: flags in the low three bits, with a frame
    // displacement and alignment after it when bit 2 is set.
    let cookie_record = |rva: u64| -> Result<ScopeEvidence, String> {
        fh4_handler::verify_security_data(rva, base, |rva, size| read_xdata(rva, size))
            .map(|(_, evidence)| evidence)
            .ok_or_else(|| {
                format!(
                    "the stack-cookie record at 0x{:x} is malformed or is not immutable read-only data inside its unwind record",
                    base + rva
                )
            })
    };
    let scope_table_file_offset = match proof.kind {
        // The handler was decoded and returns ExceptionContinueSearch or
        // fast-fails on every path, reads no handler data and checks no
        // cookie. It adds nothing to its owner. The stored evidence kinds
        // have no name for it, so the function gets the note and no record.
        ScopeKind::ContinueSearch => return Err(Decoded::Note),
        ScopeKind::GsCheck => {
            let evidence = gs_check::verify_owner_data(table_rva, base, read_xdata)
                .ok_or_else(|| {
                    format!(
                        "the stack-cookie record at 0x{:x} is malformed or is not immutable read-only data inside its unwind record",
                        base + table_rva
                    )
                })?;
            let offset = evidence.file_offset;
            witnesses.push(evidence);
            offset
        }
        ScopeKind::C => {
            let (offset, count) = read_xdata(table_rva, 4)
                .ok_or_else(|| unreadable("the C scope table", table_rva))?;
            witnesses.push(ScopeEvidence {
                address: base + table_rva,
                file_offset: offset,
                bytes: count.to_vec(),
            });
            let count = dword(count, 0) as usize;
            if count > MAX_SCOPE_ROWS {
                return Err("PE C scope table exceeds its row limit".into());
            }
            let scope_size = 4 + count as u64 * 16;
            let (_, scope) = read_xdata(table_rva, scope_size)
                .ok_or_else(|| unreadable("the C scope table", table_rva))?;
            if proof.cookie == CookieRecord::AfterScopeTable {
                witnesses.push(cookie_record(table_rva + scope_size)?);
            }
            targets = parse_scope_rows(scope, base, start..end, flags, offset, is_code)?;
            for (row_index, row) in scope[4..].chunks_exact(16).enumerate() {
                if dword(row, 12) != 0 {
                    continue;
                }
                limit(
                    terminations.len() + targets.len() + 1,
                    "PE C exception owner exceeds its target row limit",
                )?;
                terminations.push(ScopeTarget {
                    protected_start: base + dword(row, 0),
                    protected_end: base + dword(row, 4),
                    target: base + dword(row, 8),
                    file_offset: offset + 4 + row_index as u64 * 16,
                    bytes: row.to_vec(),
                });
            }
            offset
        }
        ScopeKind::Fh3 => {
            // The FuncInfo pointer itself is the first witness of the parse.
            let (offset, _) = read_xdata(table_rva, 4)
                .ok_or_else(|| unreadable("the FuncInfo reference", table_rva))?;
            if flags & (EXCEPTION_HANDLER | UNWIND_HANDLER) == 0 {
                return Err("PE FH3 record lacks a handler flag".into());
            }
            if proof.cookie == CookieRecord::AfterWord {
                witnesses.push(cookie_record(table_rva + 4)?);
            }
            // The single catch-all shape whose continuation is proven.
            let narrow = (proof.cookie == CookieRecord::None && flags & EXCEPTION_HANDLER != 0)
                .then(|| {
                    fh3::parse_scope(
                        table_rva,
                        base,
                        start..end,
                        read_table,
                        |rva, size| reader.original_code(rva, size),
                        |rva| {
                            let position = index
                                .owners
                                .binary_search_by_key(&u32::try_from(rva).ok()?, |owner| {
                                    owner.start
                                })
                                .ok()?;
                            let row = u64::from(index.owners[position].row) * 12;
                            let offset = index.runtime_offset + row;
                            let bytes = file.read_bytes_at(offset, 12).ok()?;
                            Some((index.directory.start + row, offset, bytes.try_into().ok()?))
                        },
                    )
                    .ok()
                })
                .flatten();
            let mut parsed = fh3::parse_general(table_rva, base, read_table, is_code)?;
            if let Some((continuations, supporting)) = narrow {
                targets = continuations;
                witnesses.extend(supporting);
                parsed.continuations_decoded = true;
                parsed.witnesses.clear();
            } else {
                let info = read_xdata(table_rva, 4).map(|(_, word)| dword(word, 0));
                let budget =
                    MAX_OWNER_TARGETS.saturating_sub(witnesses.len() + parsed.witnesses.len());
                parsed.decode_continuations(
                    base,
                    start..end,
                    read_table,
                    |rva| funclet_code(reader, index, rva),
                    |call| {
                        let mut proof = Vec::new();
                        throw_call(reader, index, imports?, call, &mut proof)?;
                        Some(proof)
                    },
                    |rva| info.is_some_and(|info| family_info(reader, index, rva) == Some(info)),
                    budget,
                );
            }
            limit(
                witnesses.len() + parsed.witnesses.len(),
                "PE FH3 exception owner exceeds its witness row limit",
            )?;
            witnesses.append(&mut parsed.witnesses);
            fh3_data = Some(Box::new(parsed));
            offset
        }
        ScopeKind::Fh4 => {
            let (offset, pointer) = read_xdata(table_rva, 4)
                .ok_or_else(|| unreadable("the FuncInfo4 reference", table_rva))?;
            witnesses.push(ScopeEvidence {
                address: base + table_rva,
                file_offset: offset,
                bytes: pointer.to_vec(),
            });
            if flags & (EXCEPTION_HANDLER | UNWIND_HANDLER) == 0 {
                return Err("PE FH4 record lacks a handler flag".into());
            }
            if proof.cookie == CookieRecord::AfterWord {
                witnesses.push(cookie_record(table_rva + 4)?);
            }
            let mut parsed = fh4::parse_with(
                dword(pointer, 0),
                base,
                base + start..base + end,
                read_table,
                |rva, size| reader.original_code(rva, size),
                true,
            )?;
            if let Some(imports) = imports {
                parsed.prove_rethrows(
                    |catch| catch_rethrow(&reader, index, imports, catch),
                    MAX_OWNER_TARGETS.saturating_sub(witnesses.len()),
                );
            }
            limit(
                parsed.unwind_actions.len() + parsed.catch_continuations.len(),
                "PE FH4 exception owner exceeds its target row limit",
            )?;
            limit(
                witnesses.len() + parsed.witnesses.len(),
                "PE FH4 exception owner exceeds its witness row limit",
            )?;
            witnesses.append(&mut parsed.witnesses);
            fh4_data = Some(Box::new(parsed));
            offset
        }
    };
    let table = ScopeTable {
        kind: proof.kind,
        code_end: base + end,
        runtime_file_offset,
        runtime_bytes,
        scope_table_address: base + table_rva,
        scope_table_file_offset,
        language_handler: base + language_rva,
        handler_slot: proof.slot,
        targets,
        terminations,
        witnesses,
        fh4: fh4_data,
        fh3: fh3_data,
    };
    Ok(table)
}

/// Counts for measurement: (owners, per-handler `(rva, kind or reason, owners)`).
#[cfg(test)]
pub(crate) fn handler_census(index: &KindIndex) -> Vec<(u64, String, usize)> {
    let mut counts = vec![0_usize; index.handlers.len()];
    for owner in &index.owners {
        if let OwnerState::Handler(slot) = owner.state {
            counts[slot as usize] += 1;
        }
    }
    index
        .handlers
        .iter()
        .zip(counts)
        .map(|((rva, proof), owners)| {
            let what = match proof {
                Ok(proof) => format!(
                    "{}{}: {}",
                    proof.kind.as_str(),
                    match proof.cookie {
                        CookieRecord::None => "",
                        CookieRecord::AtData => " cookie@data",
                        CookieRecord::AfterWord => " cookie@data+4",
                        CookieRecord::AfterScopeTable => " cookie@after-scope-table",
                    },
                    proof.provenance
                ),
                Err(reason) => reason.clone(),
            };
            (index.base + rva, what, owners)
        })
        .collect()
}

#[cfg(test)]
mod measure {
    use std::io::Write as _;

    use super::*;

    /// Not a pass/fail fixture. Writes what this reader recovers from a real
    /// image, one JSON row per exception owner, for comparison with
    /// `benchmarks/results/handlers-batch9/scripts/eh_crosscheck.py`, and
    /// prints one line per distinct handler.
    #[test]
    #[ignore = "measures a real image: set ZWORD_EH_IMAGE and ZWORD_EH_OUT"]
    fn exception_evidence_of_a_real_image() {
        let variable = |name: &str| {
            std::env::var(name).unwrap_or_else(|_| panic!("set {name} to run this measurement"))
        };
        let image = Image::open(std::path::Path::new(&variable("ZWORD_EH_IMAGE"))).unwrap();
        let prove_rethrows = std::env::var("ZWORD_EH_PROVE_RETHROWS").as_deref() == Ok("1");
        let graph_entries: std::collections::BTreeSet<_> = std::env::var("ZWORD_EH_GRAPH_ENTRIES")
            .unwrap_or_default()
            .split(',')
            .filter(|address| !address.is_empty())
            .map(|address| u64::from_str_radix(address.trim_start_matches("0x"), 16).unwrap())
            .collect();
        // The analysis the graphs below use proves rethrows and also reads
        // unwind records in read-only code.
        let index = build(&image, prove_rethrows).unwrap();
        let mut census = handler_census(&index);
        census.sort_by_key(|row| std::cmp::Reverse(row.2));
        for (address, what, owners) in census {
            println!("{owners:8}  0x{address:x}  {what}");
        }
        // What the earlier reader (sweep profiles v61 to v91) says of the
        // same owners, per handler.
        let mut earlier = BTreeMap::<u64, BTreeMap<String, usize>>::new();
        for owner in &index.owners {
            let OwnerState::Handler(slot) = owner.state else {
                continue;
            };
            let entry = index.base + u64::from(owner.start);
            let verdict = match image.pe_x64_exception_scopes(entry, true, true) {
                Ok(Some(table)) => format!("accepted as {}", table.kind.as_str()),
                Ok(None) => "no record made (no continuation row)".to_owned(),
                Err(reason) => format!("refused: {reason}"),
            };
            *earlier
                .entry(index.base + index.handlers[slot as usize].0)
                .or_default()
                .entry(verdict)
                .or_default() += 1;
        }
        for (handler, verdicts) in earlier {
            for (verdict, owners) in verdicts {
                println!("earlier reader  0x{handler:x}  {owners:6}  {verdict}");
            }
        }
        let file = std::fs::File::create(variable("ZWORD_EH_OUT")).unwrap();
        let mut out = std::io::BufWriter::new(file);
        let sorted = |mut list: Vec<u64>| {
            list.sort_unstable();
            list.dedup();
            list
        };
        // Rows that declare no handler of their own: chained fragments of an
        // owner, and rows whose unwind information is not read. One line per
        // answer, with the first address that gets it.
        let mut others = BTreeMap::<String, (usize, u64)>::new();
        for owner in &index.owners {
            if matches!(owner.state, OwnerState::Handler(_)) {
                continue;
            }
            let entry = index.base + u64::from(owner.start);
            let answer = match owner_table(&image, &index, entry, prove_rethrows) {
                Ok(OwnerEvidence::Absent) => "absent".to_owned(),
                Ok(OwnerEvidence::Note(_)) => "fragment: note, no continuation".to_owned(),
                Ok(OwnerEvidence::Table { .. }) => "table".to_owned(),
                Err(reason) => {
                    // Addresses differ per row: keep the shape of the reason.
                    let mut shape = String::new();
                    let mut digits = false;
                    for part in reason.split("0x") {
                        if digits {
                            shape.push_str("0x..");
                            shape
                                .push_str(part.trim_start_matches(|c: char| c.is_ascii_hexdigit()));
                        } else {
                            shape.push_str(part);
                        }
                        digits = true;
                    }
                    format!("partial: {shape}")
                }
            };
            let seen = others.entry(answer).or_insert((0, entry));
            seen.0 += 1;
        }
        for (answer, (rows, first)) in others {
            println!("other rows  {rows:6}  first 0x{first:x}  {answer}");
        }
        for owner in &index.owners {
            if !matches!(owner.state, OwnerState::Handler(_)) {
                continue;
            }
            let entry = index.base + u64::from(owner.start);
            let mut row = match owner_table(&image, &index, entry, prove_rethrows) {
                Ok(OwnerEvidence::Absent) => unreachable!("an owner with a handler"),
                Ok(OwnerEvidence::Table { table, .. }) => {
                    let fh4 = table.fh4.as_ref();
                    let fh3 = table.fh3.as_ref();
                    let unwind = fh4
                        .iter()
                        .flat_map(|data| data.unwind_actions.iter().map(|row| row.target))
                        .chain(
                            fh3.iter()
                                .flat_map(|data| data.unwind_actions.iter().copied()),
                        )
                        .collect();
                    let catches = fh4
                        .iter()
                        .flat_map(|data| data.catch_functions.iter().copied())
                        .chain(
                            fh3.iter()
                                .flat_map(|data| data.catch_functions.iter().copied()),
                        )
                        .collect();
                    let continuations = fh4
                        .iter()
                        .flat_map(|data| data.catch_continuations.iter().map(|row| row.target))
                        .collect();
                    let targets = sorted(table.targets.iter().map(|row| row.target).collect());
                    let (except, narrow) = if table.kind == ScopeKind::C {
                        (targets, Vec::new())
                    } else {
                        (Vec::new(), targets)
                    };
                    let mut row = serde_json::json!({
                        "entry": entry,
                        "kind": table.kind.as_str(),
                        "handler": table.language_handler,
                        "except_targets": except,
                        "fh3_continuations": narrow,
                        "terminations":
                            sorted(table.terminations.iter().map(|row| row.target).collect()),
                        "unwind_actions": sorted(unwind),
                        "catch_funclets": sorted(catches),
                        "continuations": sorted(continuations),
                        "notes": fh4.map(|data| data.partial.clone()).unwrap_or_default(),
                        "error": null,
                    });
                    if let Some(fh4) = fh4.filter(|_| prove_rethrows) {
                        row["rethrow_catches"] = serde_json::json!(&fh4.rethrow_catches);
                        if !fh4.static_rethrow_catches.is_empty() {
                            row["static_rethrow_catches"] =
                                serde_json::json!(&fh4.static_rethrow_catches);
                        }
                    }
                    row
                }
                // A continue-search-only handler: decoded, no evidence record.
                Ok(OwnerEvidence::Note(_)) => serde_json::json!({
                    "entry": entry,
                    "kind": ScopeKind::ContinueSearch.as_str(),
                    "error": null,
                }),
                Err(error) => {
                    serde_json::json!({ "entry": entry, "kind": null, "error": error })
                }
            };
            if graph_entries.contains(&entry) {
                use crate::analysis::{AnalysisProfile, Limits, analyze_function_with_profile};
                use crate::decompile::{pipeline, profile};

                let graph = analyze_function_with_profile(
                    &image,
                    entry,
                    Limits {
                        max_instructions: 8192,
                        max_blocks: 2048,
                    },
                    AnalysisProfile::Current,
                    None,
                )
                .unwrap();
                let context =
                    pipeline::Context::for_profile(profile::for_graph(profile::current(), &graph));
                let output = pipeline::run(&graph, &context);
                row["analysis"] = serde_json::json!({
                    "graph_status": graph.status,
                    "graph_warnings": graph.warnings,
                    "instruction_count": graph.instruction_count,
                    "decompilation_status": output.decompilation.status,
                });
            }
            writeln!(out, "{row}").unwrap();
        }
    }
}

#[cfg(test)]
mod owner_data {
    use super::*;

    /// `tests/fixtures/pe_static_handlers/handlers.exe` (see `handlers.s`):
    /// three handlers that no import or export names and whose code stores
    /// through its arguments. The two whose owners agree are identified by
    /// that data, the FH3 one by its magic number; the one whose owners
    /// disagree is not.
    #[test]
    fn handlers_no_name_identifies_are_identified_by_their_owners_data() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/pe_static_handlers/handlers.exe");
        let image = Image::open(&path).unwrap();
        let index = build(&image, true).unwrap();
        let census: BTreeMap<u64, (String, usize)> = handler_census(&index)
            .into_iter()
            .map(|(address, what, owners)| (address, (what, owners)))
            .collect();
        let found = |address: u64| census[&address].clone();
        let assumed = "so it is taken to be";
        assert_eq!(census.len(), 3, "{census:?}");
        let (fh3, owners) = found(0x1_4000_1030);
        assert_eq!(owners, 2);
        assert_eq!(
            fh3,
            format!(
                "fh3_catch: identified by its owners' data: the handler data of the 2 owners that name it decodes as an FH3 FuncInfo with its magic number, {assumed} __CxxFrameHandler3 or a routine that reads the data as it does (assumed; its code is not checked)"
            )
        );
        let (c, owners) = found(0x1_4000_1040);
        assert_eq!(owners, 2);
        assert_eq!(
            c,
            format!(
                "c_scope: identified by its owners' data: the handler data of the 2 owners that name it decodes as a C scope table and as no other kind's, {assumed} __C_specific_handler or a routine that reads the data as it does (assumed; its code is not checked)"
            )
        );
        let (mixed, owners) = found(0x1_4000_1050);
        assert_eq!(owners, 2);
        assert!(
            mixed.starts_with(
                "language handler at 0x140001050 is not identified (the routine writes memory outside its own frame)"
            ),
            "{mixed}"
        );
        // An owner's evidence carries the text, as for a named handler.
        match owner_table(&image, &index, 0x1_4000_10a0, false) {
            Ok(OwnerEvidence::Table { table, provenance }) => {
                assert_eq!(table.kind, ScopeKind::Fh3);
                assert_eq!(table.fh3.as_ref().unwrap().unwind_actions, [0x1_4000_1070]);
                assert!(
                    provenance.starts_with("0x140001030 is identified by its owners' data: "),
                    "{provenance}"
                );
            }
            other => panic!("{other:?}"),
        }
    }
}
