//! The decompiled text of values, calls and control flow.
//! Several files of tests/ built as one program; see tests/suite_listed.rs.
#![allow(clippy::duplicate_mod)]

#[path = "atomic_kept.rs"]
mod atomic_kept;
#[path = "atomic_tails.rs"]
mod atomic_tails;
#[path = "bool_results.rs"]
mod bool_results;
#[path = "bool_truth.rs"]
mod bool_truth;
#[path = "call_ends.rs"]
mod call_ends;
#[path = "caught_faults.rs"]
mod caught_faults;
#[path = "float_kept.rs"]
mod float_kept;
#[path = "float_results.rs"]
mod float_results;
#[path = "frame_stores.rs"]
mod frame_stores;
#[path = "fresh_shapes.rs"]
mod fresh_shapes;
#[path = "funclets.rs"]
mod funclets;
#[path = "kept_number.rs"]
mod kept_number;
#[path = "kept_over_calls.rs"]
mod kept_over_calls;
#[path = "last_call.rs"]
mod last_call;
#[path = "left_over.rs"]
mod left_over;
#[path = "leftover_arguments.rs"]
mod leftover_arguments;
#[path = "numbers_and_reads.rs"]
mod numbers_and_reads;
#[path = "open_places.rs"]
mod open_places;
#[path = "own_ends.rs"]
mod own_ends;
#[path = "parked_values.rs"]
mod parked_values;
#[path = "passed_arguments.rs"]
mod passed_arguments;
#[path = "possible_arguments.rs"]
mod possible_arguments;
#[path = "received_numbers.rs"]
mod received_numbers;
#[path = "region_copy_cycle.rs"]
mod region_copy_cycle;
#[path = "result_kept.rs"]
mod result_kept;
#[path = "returns_twice.rs"]
mod returns_twice;
#[path = "scalar_floats.rs"]
mod scalar_floats;
#[path = "shown_arguments.rs"]
mod shown_arguments;
#[path = "shown_values.rs"]
mod shown_values;
#[path = "table_as_text.rs"]
mod table_as_text;
#[path = "taken_arguments.rs"]
mod taken_arguments;
#[path = "value_names.rs"]
mod value_names;
