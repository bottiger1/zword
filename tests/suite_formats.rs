//! File formats, metadata and parsers.
//! Several files of tests/ built as one program; see tests/suite_listed.rs.
#![allow(clippy::duplicate_mod)]

#[path = "apfs_platform.rs"]
mod apfs_platform;
#[path = "dyld_cache_support.rs"]
mod dyld_cache_support;
#[path = "firmware.rs"]
mod firmware;
#[path = "itanium_demangle.rs"]
mod itanium_demangle;
#[path = "kernelcache.rs"]
mod kernelcache;
#[path = "macho_fixups.rs"]
mod macho_fixups;
#[path = "macho_fixups_real.rs"]
mod macho_fixups_real;
#[path = "objc_message_sends.rs"]
mod objc_message_sends;
#[path = "objc_metadata.rs"]
mod objc_metadata;
#[path = "ota_payloads.rs"]
mod ota_payloads;
#[path = "parser_inputs.rs"]
mod parser_inputs;
#[path = "parser_limits.rs"]
mod parser_limits;
#[path = "relocatable_objects.rs"]
mod relocatable_objects;
#[path = "robustness_sweep.rs"]
mod robustness_sweep;
#[path = "rtkit_firmware.rs"]
mod rtkit_firmware;
#[path = "sectionless_elf.rs"]
mod sectionless_elf;
#[path = "swift_demangle.rs"]
mod swift_demangle;
#[path = "swift_metadata.rs"]
mod swift_metadata;
