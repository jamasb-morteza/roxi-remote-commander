#[cfg(target_os = "linux")]
mod workspace;
#[cfg(target_os = "linux")]
pub use workspace::*;

#[cfg(target_os = "windows")]
pub(crate) mod workspace_windows;
#[cfg(target_os = "windows")]
pub(crate) use workspace_windows as directory;
#[cfg(target_os = "windows")]
pub(crate) use workspace_windows as staging;
#[cfg(target_os = "windows")]
pub(crate) use workspace_windows::valid_path as valid_directory_path;
#[cfg(target_os = "windows")]
pub use workspace_windows::{
    DirectoryEntry, DirectoryListing, DirectoryReceipt, EditReceipt, EntryKind, FileInfo, FilePage, GitBrief,
    MAX_DIRECTORY_ENTRIES, MAX_LIST_DEPTH, MAX_RECURSIVE_DIRECTORY_ENTRIES, MultiFileEntry, MultiFileReadResult,
    RepoBrief, SearchHit, SearchOptions, SearchResult, Workspace,
};

mod code_outline;
pub use code_outline::{CodeOutline, SymbolEntry, SymbolRead};

mod mutation;
#[cfg(target_os = "linux")]
pub(crate) use mutation::MutationReceipt;
pub use mutation::{BatchEditReceipt, BatchEditSpec, Mutation, diagnose_batch_conflict};

#[cfg(target_os = "linux")]
pub(crate) mod staging;

#[cfg(target_os = "linux")]
mod directory;
#[cfg(target_os = "linux")]
pub(crate) use directory::valid_path as valid_directory_path;
#[cfg(target_os = "linux")]
pub use directory::{
    DirectoryEntry, DirectoryListing, DirectoryReceipt, EntryKind, MAX_DIRECTORY_ENTRIES, MAX_LIST_DEPTH,
    MAX_RECURSIVE_DIRECTORY_ENTRIES,
};
