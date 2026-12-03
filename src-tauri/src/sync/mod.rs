//! The app's sync module: everything from `powertodo_core::sync` (engine, merge, WebDAV, the
//! record of the last sync) plus the parts that need the OS or build-time secrets: Google Drive
//! and its OAuth, the keychain, and the Tailscale node (desktop sidecar, iOS in-process).

pub use powertodo_core::sync::*;

pub mod gdrive;
pub mod oauth;
pub mod secrets;
pub mod tailnet;
pub mod tailnet_inproc;
