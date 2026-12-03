//! PowerToDo's core without Tauri: the model and its rules (`domain`), errors (`error`), the
//! xlsx store (`store`) and the platform-free part of the sync (`sync`). The desktop and iOS app
//! (`src-tauri`) and the Duet MCP server (`powertodo-mcp`, spec 2026-12-03) both use it.

pub mod domain;
pub mod error;
pub mod store;
pub mod sync;
