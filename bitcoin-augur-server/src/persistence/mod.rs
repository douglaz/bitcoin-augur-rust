//! Persistence layer for storing mempool snapshots

mod snapshot_store;

pub(crate) use snapshot_store::compact;
pub use snapshot_store::{PersistenceError, SnapshotStore};
