//! Tells clients that listen that something changed.

use std::sync::LazyLock;

use tokio::sync::broadcast;

/// What changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Change {
    Tools,
    Prompts,
    Resources,
    /// The resource at this address has new content.
    Resource(String),
}

static CHANGES: LazyLock<broadcast::Sender<Change>> = LazyLock::new(|| broadcast::channel(256).0);

pub(crate) fn listen() -> broadcast::Receiver<Change> {
    CHANGES.subscribe()
}

fn tell(change: Change) {
    // Nobody listening is the usual case, and no reason to complain.
    let _ = CHANGES.send(change);
}

/// Tells clients that the tools they are offered changed, such as when a condition of
/// [`Tool::when`](crate::Tool::when) turned. Clients that listen ask for the list again.
pub fn tools_changed() {
    tell(Change::Tools);
}

/// Tells clients that the prompts they are offered changed.
pub fn prompts_changed() {
    tell(Change::Prompts);
}

/// Tells clients that the list of resources changed.
pub fn resources_changed() {
    tell(Change::Resources);
}

/// Tells clients that watch a resource that its content changed, so that they read it again.
///
/// ```
/// mcp::resource_updated("shop://settings");
/// ```
pub fn resource_updated(uri: &str) {
    tell(Change::Resource(uri.to_owned()));
}
