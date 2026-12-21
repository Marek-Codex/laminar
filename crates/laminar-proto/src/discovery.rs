//! Unified Laminar v1 + Spout2 discovery with Dual-broadcast deduplication.

use crate::laminar_v1::{clean_orphaned_laminar_senders, discover_laminar_streams};
use crate::spout2::{clean_orphaned_spout2_senders, discover_spout2_streams};
use crate::types::StreamInfo;
use std::collections::BTreeMap;

/// Discovers all active Laminar Native and Spout2 streams.
/// When a sender broadcasts in Dual mode (present in both registries), merges them into
/// one entry preferring `ProtocolKind::LaminarV1` with `also_spout2 = true`.
pub fn discover_streams() -> Vec<StreamInfo> {
    let mut map: BTreeMap<String, StreamInfo> = BTreeMap::new();

    for stream in discover_laminar_streams() {
        map.insert(stream.name.clone(), stream);
    }

    for sp in discover_spout2_streams() {
        if let Some(existing) = map.get_mut(&sp.name) {
            existing.also_spout2 = true;
        } else {
            map.insert(sp.name.clone(), sp);
        }
    }

    map.into_values().collect()
}

/// Cleans orphaned entries across both Laminar Native and Spout2 registries.
/// Returns `(laminar_cleaned, spout2_cleaned)`.
pub fn clean_all_orphans() -> (usize, usize) {
    (
        clean_orphaned_laminar_senders(),
        clean_orphaned_spout2_senders(),
    )
}
