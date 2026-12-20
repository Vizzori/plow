//! The harness of plow's black-box integration suite.
//!
//! Each scenario gets a fresh world: a new Postgres database with its own migration and runtime
//! roles, a new in-memory host, a new fake sluice and a new fake plumb, and a `plow-core`
//! process started against them. The suite talks to the core only through openapi.yaml's
//! contract, and to the journal's database only to check what the requirements say about it.
//!
//! The step definitions live in [`steps`], outside the generated feature files, which loam
//! writes and nobody edits.

pub mod api;
pub mod core_process;
pub mod drive;
pub mod expected;
pub mod family;
pub mod postgres;
pub mod steps;
pub mod world;

pub use world::PlowWorld;
