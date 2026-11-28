//! Shared model types: CLI argument definitions, tool parameter structs, the
//! check of tool arguments against their schema and the single-repository
//! scope check.

pub mod arguments;
pub mod cli_args;
pub mod params;
pub mod repo_scope;

pub use params::{CallersParams, ExploreParams, FilesParams, SearchParams};
