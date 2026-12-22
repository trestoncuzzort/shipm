//! shipm: differential checking of the functions a pull request changes.

pub mod build;
pub mod cbmc;
pub mod cfuncs;
pub mod changed;
pub mod check;
pub mod comment;
pub mod ctypes;
pub mod diffparse;
pub mod eval;
pub mod git;
pub mod github;
pub mod harness;
pub mod mcp;
pub mod model;
pub mod origin;
pub mod parsed;
pub mod receipt;
pub mod rename;
pub mod replay;
pub mod report;
pub mod sandbox;
pub mod stubs;
pub mod text;
pub mod tools;
pub mod verdict;
