//! # DragonFruit plugin SDK
//!
//! Builds the process side of a sideloaded DragonFruit plugin: the frame codec,
//! the handshake, the capability declarations the host checks, and the accessors
//! for the shared byte ring that bulk layer data crosses.
//!
//! Licensed **MIT OR Apache-2.0** on purpose. The host is AGPL-3.0, and a vendor
//! links this crate — not DragonFruit — so their binary stays their own. Nothing
//! here contains engine code, scene types or the host's encoder traits; see
//! `docs/dev/plugins-sideloaded.md` and ADR-0047 for why the boundary is a
//! process and not a `dlopen`.
//!
//! ```no_run
//! use dragonfruit_plugin_sdk::{serve, Capability, FormatDecl, NoCapabilities, PluginIdentity};
//!
//! struct MyPlugin;
//!
//! impl PluginIdentity for MyPlugin {
//!     fn plugin_id(&self) -> &str { "example.plugin" }
//!     fn version(&self) -> &str { "1.0.0" }
//!     fn capabilities(&self) -> Vec<Capability> { vec![Capability::SlicerEncoder] }
//!     fn formats(&self) -> Vec<FormatDecl> {
//!         vec![FormatDecl { ext: ".exf".to_string() }]
//!     }
//! }
//!
//! fn main() -> std::io::Result<()> {
//!     serve(std::io::stdin().lock(), std::io::stdout().lock(), &MyPlugin, &NoCapabilities, None)
//! }
//! ```

pub mod frame;
pub mod harness;
pub mod protocol;
pub mod ring;
pub mod runs;

/// Wire protocol this crate speaks. The host refuses a package built against a
/// version it does not know, so this and the host's copy must move together.
pub const PROTOCOL_VERSION: u32 = 2;

/// Environment variable the host sets to this plugin's own data directory.
pub const DATA_DIR_ENV: &str = "DF_PLUGIN_DATA";

/// The plugin's own data directory (`plugin-data/<id>` next to the installed
/// plugins), which survives updates of the plugin. `None` when the host did not
/// provide one: an older host, or the directory could not be created. A plugin
/// then keeps working without stored data.
pub fn data_dir() -> Option<std::path::PathBuf> {
    data_dir_from(std::env::var_os(DATA_DIR_ENV))
}

fn data_dir_from(value: Option<std::ffi::OsString>) -> Option<std::path::PathBuf> {
    value
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
}

pub use frame::{read_frame, write_frame, Frame, FrameError, FrameKind, MAX_FRAME_BYTES};
pub use harness::{
    serve, EncodeStart, Encoder, Importer, LayerRef, NoCapabilities, PluginCapabilities,
    PluginIdentity, PreviewTank,
};
pub use protocol::{
    Capability, FormatDecl, HostMessage, PluginMessage, PreviewTankEntry, Transport,
};
pub use ring::{
    claim_slot, init_ring, publish_slot, read_layout, release_slot, slot_state, slot_view,
    RingError, RingLayout, SlotKind, SlotState, SlotView, DEFAULT_SLOT_BYTES, DEFAULT_SLOT_COUNT,
};
pub use runs::{decode_runs, encode_runs, write_runs, Run, Runs, RUN_BYTES};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_is_only_an_absolute_path_the_host_set() {
        assert_eq!(data_dir_from(None), None);
        assert_eq!(data_dir_from(Some("".into())), None);
        assert_eq!(data_dir_from(Some("relative/dir".into())), None);
        let absolute = std::env::temp_dir()
            .join("plugin-data")
            .join("example.echo");
        assert_eq!(
            data_dir_from(Some(absolute.clone().into_os_string())),
            Some(absolute)
        );
    }
}
