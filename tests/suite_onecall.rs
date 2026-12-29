//! The commands and servers.
//! Several files of tests/ built as one program; see tests/suite_listed.rs.
#![allow(clippy::duplicate_mod)]

#[path = "annotations.rs"]
mod annotations;
#[path = "annotations_carry.rs"]
mod annotations_carry;
#[path = "cli.rs"]
mod cli;
#[path = "code_index.rs"]
mod code_index;
#[path = "libsig.rs"]
mod libsig;
#[path = "native_address_ownership.rs"]
mod native_address_ownership;
#[path = "native_text_quality.rs"]
mod native_text_quality;
#[path = "navigation.rs"]
mod navigation;
#[path = "onecall.rs"]
mod onecall;
#[path = "program_names.rs"]
mod program_names;
#[path = "prototypes.rs"]
mod prototypes;
#[path = "search.rs"]
mod search;
#[path = "source_text.rs"]
mod source_text;
#[path = "zword_header.rs"]
mod zword_header;
