//! Types and debug info (batch 10, track 2).
//!
//! Types are saved annotations of their own kinds (`type.struct`,
//! `type.union`, `type.enum`, `type.typedef`, `type.function_signature`,
//! `type.variable`, `type.global`, `type.debug_file`, `type.config`), so they
//! share the annotation set's durability, history, export and import. They
//! are stated by a user or an agent (C declarations, applied signatures) or
//! read from a debug file the caller named (DWARF, PDB); zword infers none
//! of them. See `benchmarks/results/types-batch10/NOTES.md`.
//!
//! - [`model`]: the neutral type model shared by every producer.
//! - [`c`], [`layout`], [`builtin`]: the C declaration language, ABI layout
//!   and the built-in library.
//! - [`dwarf`], [`pdb`]: the debug-info readers.
//! - [`store`]: the JSON form of the model in annotation entries.
//! - [`debug`]: loading a debug file for a binary (identity check, import).
//! - [`symbols`]: finding and matching a PE's PDB on local disk before a
//!   decompile (symbol path, input directory; nothing is downloaded).
//! - [`present`]: read-time application to `decompile`.
//! - [`tools`], [`cli`]: the tools shared by the CLI and the MCP server.

pub mod builtin;
pub mod c;
pub mod cli;
pub mod debug;
mod decides;
mod decorated;
pub mod dwarf;
pub mod flow;
mod frame_slots;
mod frame_writers;
mod kept_words;
pub mod layout;
mod linear;
pub mod model;
pub(crate) mod operand;
pub mod pdb;
mod places;
pub mod present;
mod ranges;
pub(crate) mod register_locals;
pub(crate) mod signs;
pub mod stated;
pub mod store;
pub mod symbols;
pub mod tools;
mod value;

pub(crate) use decorated::returns_vector;
