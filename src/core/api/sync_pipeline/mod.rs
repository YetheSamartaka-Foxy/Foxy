mod backup;
mod hashing;
mod pipeline;
mod queue_fallback;
mod remote_recovery;
mod shared_conflicts;
pub(crate) mod summary;
mod verification;
mod verification_repair;

#[cfg(test)]
pub(crate) use pipeline::recheck_reapplied_addons;
pub use pipeline::spawn_repository_sync;
