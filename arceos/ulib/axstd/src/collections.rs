//! Collection types.
//!
//! Re-exports the collection types from `alloc`, and additionally provides
//! [`HashMap`], which is unavailable in `no_std` without an external crate.

pub use alloc::collections::*;

pub use crate::hash_map::HashMap;
