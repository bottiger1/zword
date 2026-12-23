//! What an image's exception tables say of a stretch of code, in a form
//! both the Itanium (ELF) and the MSVC x64 tables are read into: where an
//! exception that leaves an instruction goes. The addresses are the
//! image's; [`crate::bindiff`] turns them into content that does not depend
//! on where the code was linked.

/// One fact of a [`State`], in the order the runtime looks at them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// What a handler is: a catch, a filter, an exception specification,
    /// with its qualifiers.
    Handler(u8, u32),
    /// The type it takes, as the image's type information spells it.
    Type(String),
    /// Anything that depends on the code around it: a selector, a frame
    /// offset, how far the stack is unwound first.
    Number(u64),
    /// Code that then runs.
    Code(u64),
}

/// Where an exception goes from one place of the code. Empty: the frame
/// has no handler and nothing to clean up, and unwinding goes on.
pub(crate) type State = Vec<Step>;

/// The states of the code of one or more unwind rows.
#[derive(Debug, Default)]
pub(crate) struct HandledCode {
    pub states: Vec<State>,
    /// (start, end, index into `states`), by address and apart. Code no
    /// region covers has the empty state.
    pub regions: Vec<(u64, u64, usize)>,
    /// Which state holds for a call: the one at the address it returns to
    /// (the MSVC runtime), not at its own bytes.
    pub by_return_address: bool,
    /// Every instruction's state counts, not only a call's: a hardware
    /// exception is handled too.
    pub asynchronous: bool,
    /// What holds for the whole function.
    pub always: State,
}

/// The empty state, of code that has a table which says nothing of it: the
/// C++ runtime calls `std::terminate`.
pub(crate) const TERMINATES: Step = Step::Handler(b'T', 0);
/// Catches everything.
pub(crate) const CATCH_ALL: u8 = b'A';
pub(crate) const CATCH: u8 = b'C';
pub(crate) const SPECIFICATION: u8 = b'S';
/// A structured exception handler that takes every exception, and one whose
/// filter function decides.
pub(crate) const EXECUTE_HANDLER: u8 = b'E';
pub(crate) const FILTER: u8 = b'F';
