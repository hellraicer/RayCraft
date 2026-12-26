// SPDX-License-Identifier: AGPL-3.0-only
//! Hive lattice for the cavity of a hollowed model, ported from Encrust (AGPL-3.0-only).
//! Origin, authors and changes: NOTICE.md. Must not become a dependency of an MIT crate.

pub mod carve;
pub mod geometry;
pub mod hive;
pub mod pockets;
pub mod span;
pub mod stage;

pub use carve::{apply_hive, remove_sliver_shells, Clearance, HiveError, HiveOptions, HiveOutcome, HiveReport};
pub use hive::HiveSettings;
pub use pockets::{close_raster_pockets, keep_main_body, PocketReport};
pub use span::{measure_ceilings, Ceiling, CeilingReport};
pub use stage::{hive_after_hollow, hive_stage, HiveAfterHollow, HiveRequest, HiveStageOutcome, HiveStageReport, HiveStatus};