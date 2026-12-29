//! Type information in the texts.
//! Several files of tests/ built as one program; see tests/suite_listed.rs.
#![allow(clippy::duplicate_mod)]

#[path = "called_types.rs"]
mod called_types;
#[path = "classes.rs"]
mod classes;
#[path = "declared_arguments.rs"]
mod declared_arguments;
#[path = "global_offsets.rs"]
mod global_offsets;
#[path = "int_members.rs"]
mod int_members;
#[path = "interop_types.rs"]
mod interop_types;
#[path = "member_arguments.rs"]
mod member_arguments;
#[path = "member_calls.rs"]
mod member_calls;
#[path = "reference_types.rs"]
mod reference_types;
#[path = "signed_types.rs"]
mod signed_types;
#[path = "typed_frames.rs"]
mod typed_frames;
#[path = "typed_imported_interaction.rs"]
mod typed_imported_interaction;
#[path = "typed_objects.rs"]
mod typed_objects;
#[path = "typed_places.rs"]
mod typed_places;
#[path = "typed_registers.rs"]
mod typed_registers;
#[path = "typed_said.rs"]
mod typed_said;
#[path = "typed_shapes.rs"]
mod typed_shapes;
#[path = "types.rs"]
mod types;
#[path = "volatile_names.rs"]
mod volatile_names;
#[path = "vtable_names.rs"]
mod vtable_names;
#[path = "vtables.rs"]
mod vtables;
