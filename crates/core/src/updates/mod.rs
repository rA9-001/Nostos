//! Finding out about newer releases, and deciding whether a download is what was published.
//! Installing one is `nostos-system`'s job.

pub mod release_info;
pub mod release_integrity;
pub mod release_version;
pub mod update_client;
pub mod update_source;

pub use release_info::{ReleaseAsset, ReleaseInfo};
pub use release_version::Version;
pub use update_client::{HttpAnswer, Transport, UpdateClient, UpdateStatus, current_version};
