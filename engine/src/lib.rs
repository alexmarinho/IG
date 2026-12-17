//! Iterated Greedy for single-machine scheduling with rejection, tardiness
//! penalties and sequence-dependent family setups (the MaScLib order
//! acceptance and scheduling problem).
//!
//! * [`instance`] reads a MaScLib CSV into an [`Instance`].
//! * [`eval`] holds a solution ([`State`]) and prices changes to it
//!   incrementally; [`ops`] builds the moves and the two passes every method
//!   shares on top of it.
//! * [`solver`] is the Iterated Greedy search itself ([`Run`], [`solve`]).
//! * [`race`] runs six methods on one instance under the same budget of
//!   evaluations, for the pages that draw them side by side.
//! * `wasm` is the WebAssembly interface the pages call.
//!
//! Money is kept in tenths of a data unit throughout, as integers, so that
//! costs compare exactly; times are the data's own integers.

pub mod eval;
pub mod instance;
pub mod ops;
pub mod race;
pub mod rng;
pub mod solver;
#[cfg(test)]
mod testing;
#[cfg(target_arch = "wasm32")]
pub mod wasm;

pub use eval::State;
pub use instance::Instance;
pub use rng::Rng;
#[cfg(not(target_arch = "wasm32"))]
pub use solver::solve;
pub use solver::{Accept, Outcome, Params, Run};
