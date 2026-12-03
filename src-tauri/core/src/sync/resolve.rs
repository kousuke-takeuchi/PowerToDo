//! Why a NAS host name could not be turned into a tailnet address. Produced by the tailnet node
//! (the app's sidecar or in-process node, or the server's own resolver) and read by
//! [`super::webdav::resolve_nas_url`].

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ResolveError {
    #[error("not in the tailnet")]
    NotInTailnet,
    #[error("Tailscale is not running")]
    NotRunning,
    #[error("timed out")]
    Timeout,
    #[error("{0}")]
    Failed(String),
}
