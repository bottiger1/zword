//! The binary differ, the tables and the discovery of functions.
//! Several files of tests/ built as one program; see tests/suite_listed.rs.
#![allow(clippy::duplicate_mod)]

#[path = "bindiff.rs"]
mod bindiff;
#[path = "bindiff_data.rs"]
mod bindiff_data;
#[path = "bindiff_releases.rs"]
mod bindiff_releases;
#[path = "code_order.rs"]
mod code_order;
#[path = "data_tables.rs"]
mod data_tables;
#[path = "discovery_limits.rs"]
mod discovery_limits;
#[path = "discovery_partial_causes.rs"]
mod discovery_partial_causes;
#[path = "discovery_sources.rs"]
mod discovery_sources;
#[path = "fileset_strings.rs"]
mod fileset_strings;
#[path = "function_graphs.rs"]
mod function_graphs;
#[path = "shared_code.rs"]
mod shared_code;
