//! The plugin-side control loop.
//!
//! `serve` owns the handshake so a plugin's `main` is one line: read `hello`,
//! answer `ready` with the identity the host pinned, then answer capability
//! messages until `shutdown`. A protocol version the host does not know is
//! answered with an `error` frame and a clean exit, never a guess.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::frame::{write_json, FrameError, FrameKind};
use crate::link::{BlockingSource, FrameSource, HostLink, Incoming, Leftovers, ThreadedSource};
use crate::protocol::{Capability, FormatDecl, HostMessage, PluginMessage, Transport};
use crate::read::{codes, normalize_job_done_with, JobOutcome, JobRequest, JobSummary};
use crate::ring::{read_layout, release_slot, slot_view, RingLayout, SlotKind};
use crate::{MIN_PROTOCOL_VERSION, PROTOCOL_VERSION};

/// What a plugin declares about itself. The host checks every field against the
/// manifest it imported, so a plugin cannot advertise a capability the package
/// did not declare.
pub trait PluginIdentity {
    fn plugin_id(&self) -> &str;
    fn version(&self) -> &str;
    fn capabilities(&self) -> Vec<Capability>;
    fn formats(&self) -> Vec<FormatDecl>;
}

/// What one encode session is told about itself. The destination path is not
/// here: it arrives with `finish`, because a streaming encoder only learns it
/// once every layer has been consumed.
pub struct EncodeStart<'a> {
    /// Extension the host is encoding for, leading dot: `.apf`.
    pub format: &'a str,
    /// Total layers the host will send, for progress and preallocation.
    pub layers: u32,
    /// The slice job: resolution, layer height, exposures, printer profile.
    pub job: &'a serde_json::Value,
}

/// One rasterised layer, borrowed from the ring.
pub struct LayerRef<'a> {
    pub index: u32,
    /// Which tank the layer prints from; `0` is Tank 1.
    pub tank: u32,
    pub kind: SlotKind,
    pub width: u32,
    pub height: u32,
    pub bytes: &'a [u8],
}

/// A container writer. One instance per encode session; the host streams layers
/// in index order and the session ends when the declared count arrives.
pub trait Encoder {
    fn begin(&mut self, start: EncodeStart<'_>) -> Result<(), String>;
    fn layer(&mut self, layer: LayerRef<'_>) -> Result<(), String>;
    /// Writes the container to `output` and returns the number of bytes written.
    fn finish(&mut self, output: &Path) -> Result<u64, String>;
    /// The host cancelled the job. Close whatever this session opened; the process
    /// stays alive for the next one. The default does nothing.
    fn cancel(&mut self) {}
}

/// A file the host cannot parse. `import` reads `input` and writes the scene
/// container to `output`; the container format is specified in
/// `docs/dev/plugins-sdk/file-types.md`.
pub trait Importer {
    fn import(&mut self, input: &Path, output: &Path) -> Result<(), String>;
}

/// One tank's layer preview PNG returned by [`PluginCapabilities::preview_tanks`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewTank {
    pub tank: u32,
    pub png: Vec<u8>,
}

/// What a plugin can answer after the handshake. Capabilities are opt-in per
/// method, so a plugin that only encodes does not have to know the network
/// vocabulary, and vice versa.
pub trait PluginCapabilities {
    /// One network operation, request in and `(status, body)` out. Synchronous on
    /// purpose: the host sends one request at a time, so a handler owns the
    /// session for its duration.
    fn network(&self, request: serde_json::Value) -> (u16, serde_json::Value) {
        (
            404,
            serde_json::json!({ "error": format!("this plugin does not serve network operations: {request}") }),
        )
    }

    /// An encoder instance for one session, or `None` when the plugin does not
    /// encode.
    fn encoder(&self) -> Option<Box<dyn Encoder>> {
        None
    }

    /// An importer for a file this package declares, or `None` when it opens no
    /// files.
    fn importer(&self) -> Option<Box<dyn Importer>> {
        None
    }

    /// Decodes one layer's preview PNG from an encoded file. Not every format can:
    /// the default says so, and the host shows the preview it can get.
    fn preview(&self, _archive: &Path, _layer: u32) -> Result<Vec<u8>, String> {
        Err("this plugin does not provide layer previews".to_string())
    }

    /// Decodes one layer's per-tank preview PNGs from a multi-tank file.
    /// Returning `Ok(None)` falls back to `preview` as Tank 1 (`tank: 0`);
    /// returning `Ok(Some(vec![]))` represents an empty layer with no exposed pixels.
    fn preview_tanks(
        &self,
        _archive: &Path,
        _layer: u32,
    ) -> Result<Option<Vec<PreviewTank>>, String> {
        Ok(None)
    }

    /// One job (protocol 3), e.g. `kind: "analyze"`. Read the scene and meshes
    /// through `link`, report progress, check `link.is_cancelled()` between
    /// steps. The SDK sends `jobDone` (corrected into the contract's limits if
    /// needed) or, after a host cancel, `jobCancelled`.
    ///
    /// The default refuses cleanly: `failed` with `analysis-failed`.
    fn job(&self, _job: &JobRequest, _link: &mut HostLink<'_>) -> JobOutcome {
        JobOutcome::Done {
            scene_revision: None,
            summary: JobSummary::failed(
                codes::ANALYSIS_FAILED,
                "No analysis available",
                "This plugin does not run analysis jobs.",
            ),
        }
    }
}

/// For a plugin that has nothing to answer yet.
pub struct NoCapabilities;

impl PluginCapabilities for NoCapabilities {}

struct EncodeState {
    id: u64,
    encoder: Box<dyn Encoder>,
    /// Present over the ring transport; `None` in pipe mode, where each layer is a
    /// bulk frame rather than a slot.
    layout: Option<RingLayout>,
    expected: u32,
    received: u32,
}

/// Runs the control channel.
///
/// `ring` is the host's mapping, already opened by the caller (the SDK stays free
/// of mapping dependencies). It is required the moment the plugin claims a
/// format, and `None` is fine for a network-only plugin.
///
/// Returns when the host says `shutdown` or closes the channel; an `Err` means
/// the exchange was malformed.
///
/// With a blocking `input` a job sees a cancel only while it waits for an
/// answer; [`serve_stdio`] (or [`serve_threaded`]) reads on a thread so
/// `HostLink::is_cancelled` sees it at any time. Prefer `serve_stdio` for jobs.
pub fn serve<R: Read, W: Write, C: PluginCapabilities>(
    input: R,
    output: W,
    identity: &dyn PluginIdentity,
    capabilities: &C,
    ring: Option<&mut [u8]>,
) -> io::Result<()> {
    let mut source = BlockingSource::new(input);
    serve_source(&mut source, false, output, identity, capabilities, ring)
}

/// [`serve`] with `input` read on its own thread, so a running job notices
/// `jobCancel` at once and reads time out after the contract's deadlines.
pub fn serve_threaded<R: Read + Send + 'static, W: Write, C: PluginCapabilities>(
    input: R,
    output: W,
    identity: &dyn PluginIdentity,
    capabilities: &C,
    ring: Option<&mut [u8]>,
) -> io::Result<()> {
    let mut source = ThreadedSource::spawn(input);
    serve_source(&mut source, true, output, identity, capabilities, ring)
}

/// The usual `main` of a plugin: [`serve_threaded`] on stdin/stdout.
pub fn serve_stdio<C: PluginCapabilities>(
    identity: &dyn PluginIdentity,
    capabilities: &C,
    ring: Option<&mut [u8]>,
) -> io::Result<()> {
    serve_threaded(
        io::stdin(),
        io::stdout().lock(),
        identity,
        capabilities,
        ring,
    )
}

fn next_frame(source: &mut dyn FrameSource) -> Result<Option<crate::frame::Frame>, FrameError> {
    match source.next(None) {
        Incoming::Frame(frame) => Ok(Some(frame)),
        Incoming::Closed | Incoming::TimedOut => Ok(None),
        Incoming::Failed(error) => Err(FrameError::Io(error)),
    }
}

fn serve_source<W: Write, C: PluginCapabilities>(
    source: &mut dyn FrameSource,
    threaded: bool,
    mut output: W,
    identity: &dyn PluginIdentity,
    capabilities: &C,
    mut ring: Option<&mut [u8]>,
) -> io::Result<()> {
    let hello = match next_frame(source) {
        Ok(Some(frame)) => frame,
        Ok(None) => return Ok(()),
        Err(error) => return Err(io::Error::other(error.to_string())),
    };
    if hello.kind != FrameKind::Json {
        return fail(
            &mut output,
            "malformed-handshake",
            "expected a JSON hello frame",
        );
    }

    let message: HostMessage = match serde_json::from_slice(&hello.payload) {
        Ok(message) => message,
        Err(error) => {
            return fail(
                &mut output,
                "malformed-handshake",
                &format!("hello is not a control message: {error}"),
            );
        }
    };

    let (proto, transport, host_features) = match message {
        HostMessage::Hello {
            proto,
            transport,
            features,
            ..
        } => (proto, transport, features),
        HostMessage::Shutdown => return Ok(()),
        _ => {
            return fail(
                &mut output,
                "unexpected-frame",
                "a request arrived before the handshake completed",
            );
        }
    };
    // The host offers the package's own protocol, so any version in the range
    // is fine; the session then keeps that version's wire shape.
    if !(MIN_PROTOCOL_VERSION..=PROTOCOL_VERSION).contains(&proto) {
        return fail(
            &mut output,
            "unsupported-protocol",
            &format!(
                "this plugin speaks protocol {MIN_PROTOCOL_VERSION} to {PROTOCOL_VERSION}, the host offered {proto}"
            ),
        );
    }
    // A protocol-2 session has no features and no protocol-3 capabilities.
    let host_features = if proto >= 3 { host_features } else { Vec::new() };
    let mut declared = identity.capabilities();
    if proto < 3 {
        declared.retain(|capability| !capability.needs_protocol_3());
    }

    let ready = PluginMessage::Ready {
        plugin_id: identity.plugin_id().to_string(),
        version: identity.version().to_string(),
        capabilities: declared,
        formats: identity.formats(),
        features: Vec::new(),
    };
    write_json(&mut output, &ready).map_err(to_io)?;

    let mut session: Option<EncodeState> = None;
    let mut leftovers = Leftovers::default();
    let mut next_request: u64 = 1;

    loop {
        let frame = match next_frame(source) {
            Ok(Some(frame)) => frame,
            Ok(None) | Err(FrameError::Closed) => return Ok(()),
            Err(error) => return Err(io::Error::other(error.to_string())),
        };
        // A late answer to a read the plugin gave up on (cancel, timeout).
        if leftovers.absorb(&frame) {
            continue;
        }
        if frame.kind != FrameKind::Json {
            return fail(
                &mut output,
                "unexpected-frame",
                "bulk frames are not part of the control protocol",
            );
        }

        let message: HostMessage = match serde_json::from_slice(&frame.payload) {
            Ok(message) => message,
            Err(error) => {
                return fail(
                    &mut output,
                    "malformed-message",
                    &format!("not a control message: {error}"),
                );
            }
        };

        match message {
            HostMessage::Shutdown => return Ok(()),
            HostMessage::Hello { .. } => {
                return fail(
                    &mut output,
                    "unexpected-frame",
                    "the handshake was already answered",
                );
            }
            HostMessage::Network { id, request } => {
                let (status, body) = capabilities.network(request);
                let result = PluginMessage::NetworkResult { id, status, body };
                write_json(&mut output, &result).map_err(to_io)?;
            }
            HostMessage::EncodeBegin {
                id,
                format,
                layers,
                job,
            } => {
                if session.is_some() {
                    return fail(
                        &mut output,
                        "encode-in-progress",
                        "one encode session at a time",
                    );
                }
                let layout = if transport == Transport::Pipe {
                    None
                } else {
                    let Some(ring_bytes) = ring.as_deref_mut() else {
                        return fail(
                            &mut output,
                            "ring-required",
                            "this host offered no ring for layer data",
                        );
                    };
                    match read_layout(ring_bytes) {
                        Ok(layout) => Some(layout),
                        Err(error) => return fail(&mut output, "ring-invalid", &error.to_string()),
                    }
                };
                let Some(mut encoder) = capabilities.encoder() else {
                    return fail(
                        &mut output,
                        "encoder-unsupported",
                        "the plugin offers no encoder",
                    );
                };
                if let Err(message) = encoder.begin(EncodeStart {
                    format: &format,
                    layers,
                    job: &job,
                }) {
                    return fail(&mut output, "encode-failed", &message);
                }

                session = Some(EncodeState {
                    id,
                    encoder,
                    layout,
                    expected: layers,
                    received: 0,
                });
            }
            HostMessage::Preview { id, path, layer } => {
                match capabilities.preview(Path::new(&path), layer) {
                    Ok(png) => {
                        write_json(
                            &mut output,
                            &PluginMessage::PreviewPng {
                                id,
                                bytes: png.len() as u64,
                            },
                        )
                        .map_err(to_io)?;
                        crate::frame::write_frame(&mut output, FrameKind::Bulk, &png)
                            .map_err(to_io)?;
                    }
                    Err(message) => return fail(&mut output, "preview-unsupported", &message),
                }
            }
            HostMessage::PreviewTanks { id, path, layer } => {
                let archive = Path::new(&path);
                let tanks = match capabilities.preview_tanks(archive, layer) {
                    Ok(Some(tanks)) => tanks,
                    Ok(None) => match capabilities.preview(archive, layer) {
                        Ok(png) => vec![PreviewTank { tank: 0, png }],
                        Err(message) => return fail(&mut output, "preview-unsupported", &message),
                    },
                    Err(message) => return fail(&mut output, "preview-unsupported", &message),
                };
                let entries = tanks
                    .iter()
                    .map(|item| crate::protocol::PreviewTankEntry {
                        tank: item.tank,
                        bytes: item.png.len() as u64,
                    })
                    .collect();
                write_json(
                    &mut output,
                    &PluginMessage::PreviewTankPngs { id, tanks: entries },
                )
                .map_err(to_io)?;
                for item in tanks {
                    crate::frame::write_frame(&mut output, FrameKind::Bulk, &item.png)
                        .map_err(to_io)?;
                }
            }
            HostMessage::EncodeEnd { id, output: target } => {
                let Some(mut state) = session.take() else {
                    return fail(
                        &mut output,
                        "unexpected-frame",
                        "no encode session to finish",
                    );
                };
                if state.id != id {
                    return fail(
                        &mut output,
                        "unexpected-frame",
                        "end id does not match the session",
                    );
                }
                match state.encoder.finish(Path::new(&target)) {
                    Ok(bytes) => {
                        write_json(
                            &mut output,
                            &PluginMessage::EncodeDone {
                                id,
                                path: target,
                                bytes,
                            },
                        )
                        .map_err(to_io)?;
                    }
                    Err(message) => return fail(&mut output, "encode-failed", &message),
                }
            }
            HostMessage::EncodeLayer {
                id,
                index,
                tank,
                slot,
                kind,
                bytes,
            } => {
                let Some(state) = session.as_mut() else {
                    return fail(
                        &mut output,
                        "unexpected-frame",
                        "a layer arrived with no encode session",
                    );
                };
                if state.id != id {
                    return fail(
                        &mut output,
                        "unexpected-frame",
                        "layer id does not match the session",
                    );
                }

                if transport == Transport::Pipe {
                    // The bytes are the next frame, not a slot: the host writes the
                    // announcement and then one bulk frame with the layer payload.
                    let Some(bulk) = next_frame(source).map_err(to_io)? else {
                        return fail(
                            &mut output,
                            "layer-missing",
                            "the layer announcement had no payload frame",
                        );
                    };
                    if bulk.kind != FrameKind::Bulk {
                        return fail(
                            &mut output,
                            "layer-malformed",
                            "the layer payload must be a bulk frame",
                        );
                    }
                    if bulk.payload.len() as u64 != bytes {
                        return fail(
                            &mut output,
                            "layer-malformed",
                            "the bulk frame does not match its announcement",
                        );
                    }
                    if let Err(message) = state.encoder.layer(LayerRef {
                        index,
                        tank,
                        kind,
                        width: 0,
                        height: 0,
                        bytes: &bulk.payload,
                    }) {
                        return fail(&mut output, "encode-failed", &message);
                    }
                    state.received += 1;
                    write_json(
                        &mut output,
                        &PluginMessage::Progress {
                            id: state.id,
                            done: state.received,
                            total: state.expected,
                        },
                    )
                    .map_err(to_io)?;
                    continue;
                }

                let Some(ring_bytes) = ring.as_deref_mut() else {
                    return fail(
                        &mut output,
                        "ring-required",
                        "this host offered no ring for layer data",
                    );
                };

                {
                    let layout = state.layout.as_ref().expect("ring layout in shm mode");
                    let view = match slot_view(ring_bytes, layout, slot) {
                        Ok(Some(view)) => view,
                        Ok(None) => {
                            return fail(
                                &mut output,
                                "slot-empty",
                                "the published slot holds nothing",
                            );
                        }
                        Err(error) => return fail(&mut output, "ring-invalid", &error.to_string()),
                    };
                    if view.layer_index != index
                        || view.kind != kind
                        || view.payload.len() as u64 != bytes
                    {
                        return fail(
                            &mut output,
                            "slot-mismatch",
                            "the slot does not match its announcement",
                        );
                    }
                    if let Err(message) = state.encoder.layer(LayerRef {
                        index: view.layer_index,
                        tank: view.tank,
                        kind: view.kind,
                        width: view.width,
                        height: view.height,
                        bytes: view.payload,
                    }) {
                        return fail(&mut output, "encode-failed", &message);
                    }
                }

                if let Err(error) = release_slot(
                    ring_bytes,
                    state.layout.as_ref().expect("ring layout"),
                    slot,
                ) {
                    return fail(&mut output, "ring-invalid", &error.to_string());
                }
                write_json(&mut output, &PluginMessage::SlotFree { slot }).map_err(to_io)?;

                state.received += 1;
                write_json(
                    &mut output,
                    &PluginMessage::Progress {
                        id: state.id,
                        done: state.received,
                        total: state.expected,
                    },
                )
                .map_err(to_io)?;
            }
            HostMessage::Import {
                id,
                input,
                output: target,
            } => {
                let Some(mut importer) = capabilities.importer() else {
                    return fail(
                        &mut output,
                        "import-unsupported",
                        "the plugin offers no importer",
                    );
                };
                let input_path = PathBuf::from(&input);
                let target_path = PathBuf::from(&target);
                match importer.import(&input_path, &target_path) {
                    Ok(()) => {
                        write_json(&mut output, &PluginMessage::ImportDone { id, path: target })
                            .map_err(to_io)?;
                    }
                    Err(message) => return fail(&mut output, "import-failed", &message),
                }
            }
            HostMessage::EncodeCancel { id } => {
                if let Some(mut state) = session.take().filter(|state| state.id == id) {
                    state.encoder.cancel();
                }
                write_json(&mut output, &PluginMessage::EncodeCancelled { id }).map_err(to_io)?;
            }
            HostMessage::Job {
                id,
                job_id,
                kind,
                params,
            } => {
                if proto < 3 {
                    return fail(
                        &mut output,
                        "unexpected-frame",
                        "jobs need protocol 3; this session speaks protocol 2",
                    );
                }
                if session.is_some() {
                    return fail(
                        &mut output,
                        "unexpected-frame",
                        "a job arrived during an encode session",
                    );
                }
                let request = JobRequest::new(id, &job_id, &kind, params);
                let mut link = HostLink::new(
                    &mut *source,
                    &mut output,
                    &mut leftovers,
                    id,
                    &host_features,
                    threaded,
                    next_request,
                );
                let sceneless = request.sceneless() && host_features.iter().any(|f| f == crate::actions::FEATURE_ACTIONS);
                let outcome = capabilities.job(&request, &mut link);
                let (cancelled, closed, broken) = (link.cancelled, link.closed, link.broken.take());
                next_request = link.next_request_id();
                drop(link);
                if let Some((code, message)) = broken {
                    return fail(&mut output, &code, &message);
                }
                if closed {
                    return Ok(());
                }
                let message = match (cancelled, outcome) {
                    (true, _) => PluginMessage::JobCancelled { id },
                    (false, JobOutcome::Done { mut scene_revision, mut summary }) => {
                        for fix in normalize_job_done_with(&mut scene_revision, &mut summary, sceneless) {
                            eprintln!("jobDone corrected by the SDK: {fix}");
                        }
                        PluginMessage::JobDone { id, scene_revision, summary }
                    }
                    (false, _) => PluginMessage::JobDone {
                        id,
                        scene_revision: None,
                        summary: JobSummary::failed(
                            codes::ANALYSIS_FAILED,
                            "Analysis stopped",
                            "The plugin stopped the job although RayCraft did not cancel it.",
                        ),
                    },
                };
                write_json(&mut output, &message).map_err(to_io)?;
            }
            // A cancel for a job that already sent `jobDone` crossed it: ignore,
            // the host has its one final message.
            HostMessage::JobCancel { .. } => {}
            HostMessage::SceneReadResult(_)
            | HostMessage::MeshReadResult(_)
            | HostMessage::ReadError(_) => {
                return fail(
                    &mut output,
                    "unexpected-frame",
                    "a read answer arrived with no request open",
                );
            }
        }
    }
}

fn fail<W: Write>(output: &mut W, code: &str, message: &str) -> io::Result<()> {
    let error = PluginMessage::Error {
        code: code.to_string(),
        message: message.to_string(),
    };
    write_json(output, &error).map_err(to_io)?;
    Err(io::Error::other(format!("{code}: {message}")))
}

fn to_io(error: FrameError) -> io::Error {
    io::Error::other(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{read_frame, write_json};
    use crate::protocol::Transport;
    use crate::ring::{init_ring, publish_slot, RingLayout};

    struct TestPlugin;

    impl PluginIdentity for TestPlugin {
        fn plugin_id(&self) -> &str {
            "printbio.multimaterial"
        }
        fn version(&self) -> &str {
            "0.1.0-p0"
        }
        fn capabilities(&self) -> Vec<Capability> {
            vec![Capability::SlicerEncoder, Capability::NetworkOperations]
        }
        fn formats(&self) -> Vec<FormatDecl> {
            vec![FormatDecl {
                ext: ".pbm".to_string(),
            }]
        }
    }

    struct EchoNetwork;

    impl PluginCapabilities for EchoNetwork {
        fn network(&self, request: serde_json::Value) -> (u16, serde_json::Value) {
            let operation = request
                .get("operation")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if operation == "printer/status" {
                (200, serde_json::json!({ "state": "printing" }))
            } else {
                (
                    404,
                    serde_json::json!({ "error": format!("unknown operation: {operation}") }),
                )
            }
        }
    }

    #[derive(Default)]
    struct RecordingEncoder {
        layers: Vec<(u32, Vec<u8>)>,
        last_output: Option<PathBuf>,
    }

    impl Encoder for RecordingEncoder {
        fn begin(&mut self, _start: EncodeStart<'_>) -> Result<(), String> {
            Ok(())
        }
        fn layer(&mut self, layer: LayerRef<'_>) -> Result<(), String> {
            self.layers.push((layer.index, layer.bytes.to_vec()));
            Ok(())
        }
        fn finish(&mut self, output: &Path) -> Result<u64, String> {
            self.last_output = Some(output.to_path_buf());
            Ok(self
                .layers
                .iter()
                .map(|(_, bytes)| bytes.len() as u64)
                .sum())
        }
    }

    struct EncodePlugin;

    impl PluginCapabilities for EncodePlugin {
        fn encoder(&self) -> Option<Box<dyn Encoder>> {
            Some(Box::new(RecordingEncoder::default()))
        }
    }

    fn hello(proto: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        write_json(
            &mut bytes,
            &HostMessage::Hello {
                proto,
                transport: Transport::Shm,
                app_version: "0.4.0".to_string(),
                features: Vec::new(),
            },
        )
        .expect("hello");
        bytes
    }

    fn sent_messages(bytes: &[u8]) -> Vec<PluginMessage> {
        let mut cursor = std::io::Cursor::new(bytes.to_vec());
        let mut out = Vec::new();
        while let Some(frame) = read_frame(&mut cursor).expect("frame") {
            out.push(serde_json::from_slice(&frame.payload).expect("message"));
        }
        out
    }

    #[derive(Default, Clone)]
    struct Seen {
        layers: std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
        tanks: std::sync::Arc<std::sync::Mutex<Vec<u32>>>,
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    struct CaptureEncoder(Seen);

    impl Encoder for CaptureEncoder {
        fn begin(&mut self, _start: EncodeStart<'_>) -> Result<(), String> {
            Ok(())
        }
        fn layer(&mut self, layer: LayerRef<'_>) -> Result<(), String> {
            self.0
                .layers
                .lock()
                .expect("layers")
                .push(layer.bytes.to_vec());
            self.0.tanks.lock().expect("tanks").push(layer.tank);
            Ok(())
        }
        fn finish(&mut self, _output: &Path) -> Result<u64, String> {
            Ok(1)
        }
        fn cancel(&mut self) {
            self.0
                .cancelled
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    struct PipePlugin(Seen);

    impl PluginCapabilities for PipePlugin {
        fn encoder(&self) -> Option<Box<dyn Encoder>> {
            Some(Box::new(CaptureEncoder(self.0.clone())))
        }
    }

    fn frame_message(bytes: &mut Vec<u8>, message: &HostMessage) {
        let payload = serde_json::to_vec(message).expect("json");
        crate::frame::write_frame(bytes, FrameKind::Json, &payload).expect("write");
    }

    fn hello_pipe() -> Vec<u8> {
        let mut input = Vec::new();
        frame_message(
            &mut input,
            &HostMessage::Hello {
                proto: PROTOCOL_VERSION,
                transport: Transport::Pipe,
                app_version: "0.4.0".to_string(),
                features: Vec::new(),
            },
        );
        input
    }

    #[test]
    fn a_pipe_layer_arrives_as_a_bulk_frame() {
        let seen = Seen::default();
        let mut input = hello_pipe();
        frame_message(
            &mut input,
            &HostMessage::EncodeBegin {
                id: 7,
                format: ".exf".to_string(),
                layers: 1,
                job: serde_json::json!({}),
            },
        );
        frame_message(
            &mut input,
            &HostMessage::EncodeLayer {
                id: 7,
                index: 0,
                tank: 2,
                slot: 0,
                kind: SlotKind::Rle,
                bytes: 4,
            },
        );
        crate::frame::write_frame(&mut input, FrameKind::Bulk, &[1, 2, 3, 4]).expect("bulk");
        frame_message(
            &mut input,
            &HostMessage::EncodeEnd {
                id: 7,
                output: "out.exf".to_string(),
            },
        );

        let mut output = Vec::new();
        serve(
            std::io::Cursor::new(input),
            &mut output,
            &TestPlugin,
            &PipePlugin(seen.clone()),
            None,
        )
        .expect("serve");

        assert_eq!(
            seen.layers.lock().expect("layers").as_slice(),
            &[vec![1u8, 2, 3, 4]]
        );
        assert_eq!(
            seen.tanks.lock().expect("tanks").as_slice(),
            &[2],
            "the layer's tank reaches the encoder",
        );
        let messages = sent_messages(&output);
        assert!(messages.iter().any(|message| matches!(
            message,
            PluginMessage::Progress {
                done: 1,
                total: 1,
                ..
            }
        )));
        assert!(matches!(
            messages.last(),
            Some(PluginMessage::EncodeDone { path, .. }) if path == "out.exf"
        ));
    }

    #[test]
    fn cancelling_calls_the_encoder_hook_and_answers() {
        let seen = Seen::default();
        let mut input = hello_pipe();
        frame_message(
            &mut input,
            &HostMessage::EncodeBegin {
                id: 9,
                format: ".exf".to_string(),
                layers: 3,
                job: serde_json::json!({}),
            },
        );
        frame_message(&mut input, &HostMessage::EncodeCancel { id: 9 });
        frame_message(&mut input, &HostMessage::Shutdown);

        let mut output = Vec::new();
        serve(
            std::io::Cursor::new(input),
            &mut output,
            &TestPlugin,
            &PipePlugin(seen.clone()),
            None,
        )
        .expect("serve");

        assert!(seen.cancelled.load(std::sync::atomic::Ordering::SeqCst));
        let messages = sent_messages(&output);
        assert!(messages
            .iter()
            .any(|message| matches!(message, PluginMessage::EncodeCancelled { id: 9 })));
    }

    #[test]
    fn answers_a_handshake_with_its_identity() {
        let mut input = std::io::Cursor::new(hello(PROTOCOL_VERSION));
        let mut output = Vec::new();
        serve(&mut input, &mut output, &TestPlugin, &NoCapabilities, None).expect("serve");
        let messages = sent_messages(&output);
        assert_eq!(messages.len(), 1);
        match &messages[0] {
            PluginMessage::Ready {
                plugin_id,
                version,
                capabilities,
                formats,
                ..
            } => {
                assert_eq!(plugin_id, "printbio.multimaterial");
                assert_eq!(version, "0.1.0-p0");
                assert_eq!(capabilities.len(), 2);
                assert_eq!(formats[0].ext, ".pbm");
            }
            other => panic!("expected ready, got {other:?}"),
        }
    }

    #[test]
    fn refuses_a_protocol_it_does_not_speak() {
        let mut input = std::io::Cursor::new(hello(99));
        let mut output = Vec::new();
        assert!(serve(&mut input, &mut output, &TestPlugin, &NoCapabilities, None).is_err());
        match &sent_messages(&output)[0] {
            PluginMessage::Error { code, .. } => assert_eq!(code, "unsupported-protocol"),
            other => panic!("expected error, got {other:?}"),
        }
    }

    #[test]
    fn a_closed_channel_ends_quietly() {
        let mut input = std::io::Cursor::new(Vec::new());
        let mut output = Vec::new();
        serve(&mut input, &mut output, &TestPlugin, &NoCapabilities, None).expect("serve");
        assert!(output.is_empty());
    }

    #[test]
    fn shutdown_ends_the_session_after_ready() {
        let mut bytes = hello(PROTOCOL_VERSION);
        write_json(&mut bytes, &HostMessage::Shutdown).expect("shutdown");
        let mut input = std::io::Cursor::new(bytes);
        let mut output = Vec::new();
        serve(&mut input, &mut output, &TestPlugin, &NoCapabilities, None).expect("serve");
        let messages = sent_messages(&output);
        assert_eq!(messages.len(), 1, "only ready should be sent");
    }

    #[test]
    fn a_second_hello_is_a_protocol_error() {
        let mut bytes = hello(PROTOCOL_VERSION);
        bytes.extend_from_slice(&hello(PROTOCOL_VERSION));
        let mut input = std::io::Cursor::new(bytes);
        let mut output = Vec::new();
        assert!(serve(&mut input, &mut output, &TestPlugin, &NoCapabilities, None).is_err());
        let messages = sent_messages(&output);
        assert!(matches!(messages[0], PluginMessage::Ready { .. }));
        match &messages[1] {
            PluginMessage::Error { code, .. } => assert_eq!(code, "unexpected-frame"),
            other => panic!("expected error, got {other:?}"),
        }
    }

    #[test]
    fn a_network_request_is_answered_with_its_correlation_id() {
        let mut bytes = hello(PROTOCOL_VERSION);
        write_json(
            &mut bytes,
            &HostMessage::Network {
                id: 11,
                request: serde_json::json!({ "operation": "printer/status" }),
            },
        )
        .expect("network");
        write_json(
            &mut bytes,
            &HostMessage::Network {
                id: 12,
                request: serde_json::json!({ "operation": "nope" }),
            },
        )
        .expect("second network");
        write_json(&mut bytes, &HostMessage::Shutdown).expect("shutdown");

        let mut input = std::io::Cursor::new(bytes);
        let mut output = Vec::new();
        serve(&mut input, &mut output, &TestPlugin, &EchoNetwork, None).expect("serve");

        let messages = sent_messages(&output);
        assert_eq!(messages.len(), 3, "ready plus two results");
        match &messages[1] {
            PluginMessage::NetworkResult { id, status, body } => {
                assert_eq!(*id, 11);
                assert_eq!(*status, 200);
                assert_eq!(body["state"], "printing");
            }
            other => panic!("expected a network result, got {other:?}"),
        }
        match &messages[2] {
            PluginMessage::NetworkResult { id, status, .. } => {
                assert_eq!(*id, 12);
                assert_eq!(*status, 404);
            }
            other => panic!("expected a network result, got {other:?}"),
        }
    }

    const LAYOUT: RingLayout = RingLayout::new(2, 4096);
    const RING_BYTES: usize = LAYOUT.bytes_needed();

    #[repr(align(4096))]
    struct Aligned([u8; RING_BYTES]);

    #[test]
    fn an_encode_session_reads_layers_out_of_the_ring() {
        let mut buffer = Box::new(Aligned([0u8; RING_BYTES]));
        init_ring(&mut buffer.0, LAYOUT).expect("init ring");

        let layers: [&[u8]; 2] = [b"first-layer", b"second-layer"];
        let mut bytes = hello(PROTOCOL_VERSION);
        write_json(
            &mut bytes,
            &HostMessage::EncodeBegin {
                id: 7,
                format: ".pbm".to_string(),
                layers: layers.len() as u32,
                job: serde_json::json!({ "widthPx": 4096 }),
            },
        )
        .expect("begin");

        for (index, payload) in layers.iter().enumerate() {
            let slot = index as u32;
            publish_slot(
                &mut buffer.0,
                &LAYOUT,
                slot,
                SlotKind::Png,
                index as u32,
                0,
                payload,
                4096,
                2560,
            )
            .expect("publish");
            write_json(
                &mut bytes,
                &HostMessage::EncodeLayer {
                    id: 7,
                    index: index as u32,
                    tank: 0,
                    slot,
                    kind: SlotKind::Png,
                    bytes: payload.len() as u64,
                },
            )
            .expect("layer");
        }
        write_json(
            &mut bytes,
            &HostMessage::EncodeEnd {
                id: 7,
                output: "out.pbm".to_string(),
            },
        )
        .expect("end");
        write_json(&mut bytes, &HostMessage::Shutdown).expect("shutdown");

        let mut input = std::io::Cursor::new(bytes);
        let mut output = Vec::new();
        serve(
            &mut input,
            &mut output,
            &TestPlugin,
            &EncodePlugin,
            Some(&mut buffer.0[..]),
        )
        .expect("serve");

        let messages = sent_messages(&output);
        assert!(matches!(messages[0], PluginMessage::Ready { .. }));
        let freed: Vec<u32> = messages
            .iter()
            .filter_map(|message| match message {
                PluginMessage::SlotFree { slot } => Some(*slot),
                _ => None,
            })
            .collect();
        assert_eq!(freed, vec![0, 1], "every slot is handed back");

        let progress: Vec<(u32, u32)> = messages
            .iter()
            .filter_map(|message| match message {
                PluginMessage::Progress { done, total, .. } => Some((*done, *total)),
                _ => None,
            })
            .collect();
        assert_eq!(progress, vec![(1, 2), (2, 2)]);

        match messages.last().expect("done") {
            PluginMessage::EncodeDone { id, path, bytes } => {
                assert_eq!(*id, 7);
                assert_eq!(path, "out.pbm");
                assert_eq!(*bytes, 23, "11 + 12 bytes of layer payload");
            }
            other => panic!("expected encode done, got {other:?}"),
        }
        assert_eq!(
            crate::ring::slot_state(&buffer.0, &LAYOUT, 0).expect("state"),
            crate::ring::SlotState::Free
        );
    }

    struct MultiPreviewPlugin;

    impl PluginCapabilities for MultiPreviewPlugin {
        fn preview_tanks(
            &self,
            _archive: &Path,
            layer: u32,
        ) -> Result<Option<Vec<PreviewTank>>, String> {
            if layer == 2 {
                return Ok(Some(Vec::new()));
            }
            Ok(Some(vec![
                PreviewTank {
                    tank: 0,
                    png: vec![0x89, b'P', b'N', b'G', layer as u8, 0],
                },
                PreviewTank {
                    tank: 2,
                    png: vec![0x89, b'P', b'N', b'G', layer as u8, 2],
                },
            ]))
        }
    }

    struct SinglePreviewPlugin;

    impl PluginCapabilities for SinglePreviewPlugin {
        fn preview(&self, _archive: &Path, layer: u32) -> Result<Vec<u8>, String> {
            Ok(vec![0x89, b'P', b'N', b'G', layer as u8])
        }
    }

    #[test]
    fn preview_tanks_streams_declared_tanks_empty_layers_and_single_fallback() {
        let mut bytes = hello(2);
        write_json(
            &mut bytes,
            &HostMessage::PreviewTanks {
                id: 1,
                path: "a.zip".to_string(),
                layer: 5,
            },
        )
        .expect("req1");
        write_json(
            &mut bytes,
            &HostMessage::PreviewTanks {
                id: 2,
                path: "a.zip".to_string(),
                layer: 2,
            },
        )
        .expect("req2");
        write_json(&mut bytes, &HostMessage::Shutdown).expect("shutdown");

        let mut input = std::io::Cursor::new(bytes);
        let mut output = Vec::new();
        serve(
            &mut input,
            &mut output,
            &TestPlugin,
            &MultiPreviewPlugin,
            None,
        )
        .expect("serve");

        let mut cursor = std::io::Cursor::new(output);
        let ready = read_frame(&mut cursor).unwrap().unwrap();
        assert!(matches!(
            serde_json::from_slice::<PluginMessage>(&ready.payload).unwrap(),
            PluginMessage::Ready { .. }
        ));

        let hdr1 = read_frame(&mut cursor).unwrap().unwrap();
        assert_eq!(hdr1.kind, FrameKind::Json);
        assert_eq!(
            serde_json::from_slice::<PluginMessage>(&hdr1.payload).unwrap(),
            PluginMessage::PreviewTankPngs {
                id: 1,
                tanks: vec![
                    crate::protocol::PreviewTankEntry { tank: 0, bytes: 6 },
                    crate::protocol::PreviewTankEntry { tank: 2, bytes: 6 },
                ],
            }
        );
        let b0 = read_frame(&mut cursor).unwrap().unwrap();
        let b1 = read_frame(&mut cursor).unwrap().unwrap();
        assert_eq!(b0.kind, FrameKind::Bulk);
        assert_eq!(b0.payload, vec![0x89, b'P', b'N', b'G', 5, 0]);
        assert_eq!(b1.kind, FrameKind::Bulk);
        assert_eq!(b1.payload, vec![0x89, b'P', b'N', b'G', 5, 2]);

        let hdr2 = read_frame(&mut cursor).unwrap().unwrap();
        assert_eq!(
            serde_json::from_slice::<PluginMessage>(&hdr2.payload).unwrap(),
            PluginMessage::PreviewTankPngs {
                id: 2,
                tanks: Vec::new()
            }
        );
        assert!(read_frame(&mut cursor).unwrap().is_none());

        let mut fallback_in = hello(2);
        write_json(
            &mut fallback_in,
            &HostMessage::PreviewTanks {
                id: 3,
                path: "b.apf".to_string(),
                layer: 7,
            },
        )
        .expect("req3");
        write_json(&mut fallback_in, &HostMessage::Shutdown).expect("shutdown");
        let mut fallback_out = Vec::new();
        serve(
            &mut std::io::Cursor::new(fallback_in),
            &mut fallback_out,
            &TestPlugin,
            &SinglePreviewPlugin,
            None,
        )
        .expect("serve fallback");
        let mut fc = std::io::Cursor::new(fallback_out);
        let _ready = read_frame(&mut fc).unwrap().unwrap();
        let fhdr = read_frame(&mut fc).unwrap().unwrap();
        assert_eq!(
            serde_json::from_slice::<PluginMessage>(&fhdr.payload).unwrap(),
            PluginMessage::PreviewTankPngs {
                id: 3,
                tanks: vec![crate::protocol::PreviewTankEntry { tank: 0, bytes: 5 }],
            }
        );
        let fbulk = read_frame(&mut fc).unwrap().unwrap();
        assert_eq!(fbulk.payload, vec![0x89, b'P', b'N', b'G', 7]);
    }

    // ------------------------------------------------ protocol 3, jobs ----

    use crate::read::{codes, JobStatus};
    use crate::{HostLink, JobOutcome, JobRequest, JobSummary, ReadFailure};

    fn data(name: &str) -> Vec<u8> {
        std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/read_data").join(name))
            .expect("example data")
    }

    fn json(bytes: &mut Vec<u8>, value: serde_json::Value) {
        crate::frame::write_frame(bytes, FrameKind::Json, &serde_json::to_vec(&value).unwrap()).unwrap();
    }

    fn hello3(features: &[&str]) -> Vec<u8> {
        let mut bytes = Vec::new();
        json(
            &mut bytes,
            serde_json::json!({"type":"hello","proto":3,"transport":"pipe","appVersion":"0.4.0-beta.10","features":features}),
        );
        bytes
    }

    fn job_frame(bytes: &mut Vec<u8>, id: u64) {
        json(bytes, serde_json::json!({"type":"job","id":id,"jobId":"job-1","kind":"analyze","params":{}}));
    }

    fn scene_answer(bytes: &mut Vec<u8>, id: u64) {
        let mut value: serde_json::Value = serde_json::from_slice(&data("scene_read_response.json")).unwrap();
        value["id"] = id.into();
        json(bytes, value);
    }

    fn mesh_answer(bytes: &mut Vec<u8>, id: u64, corrupt: bool) {
        let mut value: serde_json::Value = serde_json::from_slice(&data("mesh_read_response_2.json")).unwrap();
        value["id"] = id.into();
        let files: Vec<String> = value["chunks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|chunk| chunk["bulkFile"].as_str().unwrap().to_string())
            .collect();
        json(bytes, value);
        for (index, file) in files.iter().enumerate() {
            let mut chunk = data(file);
            if corrupt && index == 1 {
                chunk[0] ^= 1;
            }
            crate::frame::write_frame(bytes, FrameKind::Bulk, &chunk).unwrap();
        }
    }

    struct ReadPlugin;
    impl PluginIdentity for ReadPlugin {
        fn plugin_id(&self) -> &str {
            "example.read"
        }
        fn version(&self) -> &str {
            "1.0.0"
        }
        fn capabilities(&self) -> Vec<Capability> {
            vec![Capability::SlicerEncoder, Capability::SceneRead, Capability::MeshRead]
        }
        fn formats(&self) -> Vec<FormatDecl> {
            Vec::new()
        }
    }

    struct JobPlugin(fn(&JobRequest, &mut HostLink<'_>) -> JobOutcome);
    impl PluginCapabilities for JobPlugin {
        fn job(&self, job: &JobRequest, link: &mut HostLink<'_>) -> JobOutcome {
            (self.0)(job, link)
        }
    }

    fn failed(failure: &ReadFailure) -> JobOutcome {
        JobOutcome::Done {
            scene_revision: None,
            summary: JobSummary::failed(failure.code(), "read failed", &failure.to_string()),
        }
    }

    fn scene_then_mesh(_job: &JobRequest, link: &mut HostLink<'_>) -> JobOutcome {
        let scene = match link.scene_read() {
            Ok(scene) => scene,
            Err(ReadFailure::Cancelled) => return JobOutcome::Cancelled,
            Err(failure) => return failed(&failure),
        };
        link.progress(1, 2).unwrap();
        let mesh = match link.mesh_read("m-0002-openbox", scene.scene_revision, Some(128)) {
            Ok(mesh) => mesh,
            Err(failure) => {
                let mut summary = JobSummary::partial("scene only", &failure.to_string());
                summary.warnings.push(crate::JobWarning::new(failure.code(), "mesh", None));
                summary.models_total = Some(1);
                return JobOutcome::Done { scene_revision: Some(scene.scene_revision), summary };
            }
        };
        assert_eq!(mesh.triangle_count(), 11);
        assert_eq!(mesh.position(6), [10.0, 10.0, 10.0]);
        let mut summary = JobSummary::ok("checked", "1 model");
        summary.models_total = Some(1);
        summary.models_processed = 1;
        JobOutcome::Done { scene_revision: Some(scene.scene_revision), summary }
    }

    fn run(input: Vec<u8>, plugin: &JobPlugin) -> (io::Result<()>, Vec<PluginMessage>) {
        let mut output = Vec::new();
        let result = serve(std::io::Cursor::new(input), &mut output, &ReadPlugin, plugin, None);
        (result, sent_messages(&output))
    }

    fn job_done(messages: &[PluginMessage]) -> (Option<u64>, JobSummary) {
        let done: Vec<_> = messages
            .iter()
            .filter_map(|message| match message {
                PluginMessage::JobDone { scene_revision, summary, .. } => Some((*scene_revision, summary.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(done.len(), 1, "exactly one jobDone: {messages:?}");
        done[0].clone()
    }

    #[test]
    fn protocol_2_and_3_are_answered_4_and_1_refused() {
        for (proto, accepted) in [(1u32, false), (2, true), (3, true), (4, false)] {
            let mut output = Vec::new();
            let result = serve(std::io::Cursor::new(hello(proto)), &mut output, &TestPlugin, &NoCapabilities, None);
            assert_eq!(result.is_ok(), accepted, "proto {proto}");
            let first = sent_messages(&output).remove(0);
            match (accepted, first) {
                (true, PluginMessage::Ready { .. }) => {}
                (false, PluginMessage::Error { code, .. }) => assert_eq!(code, "unsupported-protocol"),
                other => panic!("proto {proto}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_protocol_2_ready_keeps_the_old_bytes_and_hides_read_capabilities() {
        let mut bytes = Vec::new();
        json(
            &mut bytes,
            serde_json::json!({"type":"hello","proto":2,"transport":"pipe","appVersion":"0.4.0-beta.9","features":["sceneRead"]}),
        );
        let mut output = Vec::new();
        serve(std::io::Cursor::new(bytes), &mut output, &ReadPlugin, &NoCapabilities, None).unwrap();
        let frame = read_frame(&mut std::io::Cursor::new(output)).unwrap().unwrap();
        assert_eq!(
            String::from_utf8(frame.payload).unwrap(),
            r#"{"type":"ready","pluginId":"example.read","version":"1.0.0","capabilities":["slicerEncoder"],"formats":[]}"#
        );
    }

    #[test]
    fn a_job_in_a_protocol_2_session_is_a_protocol_error() {
        let mut bytes = hello(2);
        job_frame(&mut bytes, 7);
        let (result, messages) = run(bytes, &JobPlugin(scene_then_mesh));
        assert!(result.is_err());
        assert!(matches!(&messages[1], PluginMessage::Error { code, .. } if code == "unexpected-frame"));
    }

    #[test]
    fn a_plugin_without_jobs_refuses_cleanly() {
        let mut bytes = hello3(&["sceneRead"]);
        job_frame(&mut bytes, 7);
        write_json(&mut bytes, &HostMessage::Shutdown).unwrap();
        let mut output = Vec::new();
        serve(std::io::Cursor::new(bytes), &mut output, &ReadPlugin, &NoCapabilities, None).unwrap();
        let messages = sent_messages(&output);
        let (revision, summary) = job_done(&messages);
        assert_eq!(revision, None);
        assert_eq!(summary.status, JobStatus::Failed);
        assert_eq!(summary.code.as_deref(), Some(codes::ANALYSIS_FAILED));
    }

    #[test]
    fn a_job_reads_the_scene_and_a_chunked_mesh() {
        let mut bytes = hello3(&["sceneRead", "meshRead"]);
        job_frame(&mut bytes, 7);
        scene_answer(&mut bytes, 1);
        mesh_answer(&mut bytes, 2, false);
        write_json(&mut bytes, &HostMessage::Shutdown).unwrap();
        let (result, messages) = run(bytes, &JobPlugin(scene_then_mesh));
        result.expect("serve");
        assert!(matches!(&messages[1], PluginMessage::SceneRead(request) if request.id == 1));
        assert!(matches!(&messages[2], PluginMessage::Progress { id: 7, done: 1, total: 2 }));
        assert!(matches!(&messages[3], PluginMessage::MeshRead(request) if request.id == 2 && request.max_chunk_bytes == Some(128)));
        let (revision, summary) = job_done(&messages);
        assert_eq!(revision, Some(42));
        assert_eq!(summary.status, JobStatus::Ok);
    }

    #[test]
    fn a_corrupt_chunk_is_reported_and_the_session_stays_usable() {
        let mut bytes = hello3(&["sceneRead", "meshRead"]);
        job_frame(&mut bytes, 7);
        scene_answer(&mut bytes, 1);
        mesh_answer(&mut bytes, 2, true);
        job_frame(&mut bytes, 8);
        scene_answer(&mut bytes, 3);
        mesh_answer(&mut bytes, 4, false);
        write_json(&mut bytes, &HostMessage::Shutdown).unwrap();
        let (result, messages) = run(bytes, &JobPlugin(scene_then_mesh));
        result.expect("serve");
        let done: Vec<_> = messages
            .iter()
            .filter_map(|message| match message {
                PluginMessage::JobDone { id, summary, .. } => Some((*id, summary.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(done[0].0, 7);
        assert_eq!(done[0].1.status, JobStatus::Partial);
        assert!(done[0].1.message.contains("sha256"), "{:?}", done[0].1);
        assert_eq!(done[1].1.status, JobStatus::Ok);
    }

    #[test]
    fn a_read_the_host_did_not_offer_is_not_sent() {
        let mut bytes = hello3(&["sceneRead"]);
        job_frame(&mut bytes, 7);
        scene_answer(&mut bytes, 1);
        write_json(&mut bytes, &HostMessage::Shutdown).unwrap();
        let (result, messages) = run(bytes, &JobPlugin(scene_then_mesh));
        result.expect("serve");
        assert!(!messages.iter().any(|message| matches!(message, PluginMessage::MeshRead(_))));
        let (_, summary) = job_done(&messages);
        assert_eq!(summary.warnings[0].code, codes::NOT_PERMITTED);
    }

    #[test]
    fn a_read_error_code_reaches_job_done_unchanged() {
        let mut bytes = hello3(&["sceneRead"]);
        job_frame(&mut bytes, 7);
        json(
            &mut bytes,
            serde_json::json!({"type":"readError","id":1,"contract":"raycraft.sceneRead","contractVersion":1,"code":"no-scene","message":"none","retryable":true}),
        );
        write_json(&mut bytes, &HostMessage::Shutdown).unwrap();
        let (_, messages) = run(bytes, &JobPlugin(scene_then_mesh));
        let (revision, summary) = job_done(&messages);
        assert_eq!((revision, summary.code.as_deref()), (None, Some("no-scene")));
    }

    #[test]
    fn a_cancel_during_a_read_answers_job_cancelled_and_drops_the_late_answer() {
        let mut bytes = hello3(&["sceneRead", "meshRead"]);
        job_frame(&mut bytes, 7);
        json(&mut bytes, serde_json::json!({"type":"jobCancel","id":7}));
        scene_answer(&mut bytes, 1);
        write_json(&mut bytes, &HostMessage::Shutdown).unwrap();
        let (result, messages) = run(bytes, &JobPlugin(scene_then_mesh));
        result.expect("late answer is dropped, not an error");
        assert!(matches!(messages.last(), Some(PluginMessage::JobCancelled { id: 7 })));
        assert!(!messages.iter().any(|message| matches!(message, PluginMessage::JobDone { .. })));
    }

    #[test]
    fn a_threaded_session_sees_a_cancel_between_reads() {
        fn spin(_job: &JobRequest, link: &mut HostLink<'_>) -> JobOutcome {
            let start = std::time::Instant::now();
            while !link.is_cancelled() {
                assert!(start.elapsed() < std::time::Duration::from_secs(5), "cancel not seen");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            JobOutcome::Cancelled
        }
        let mut bytes = hello3(&["sceneRead"]);
        job_frame(&mut bytes, 9);
        json(&mut bytes, serde_json::json!({"type":"jobCancel","id":9}));
        write_json(&mut bytes, &HostMessage::Shutdown).unwrap();
        let mut output = Vec::new();
        serve_threaded(std::io::Cursor::new(bytes), &mut output, &ReadPlugin, &JobPlugin(spin), None).unwrap();
        assert!(matches!(sent_messages(&output).last(), Some(PluginMessage::JobCancelled { id: 9 })));
    }

    #[test]
    fn giving_up_without_a_cancel_and_a_careless_summary_become_failed() {
        fn gives_up(_job: &JobRequest, _link: &mut HostLink<'_>) -> JobOutcome {
            JobOutcome::Cancelled
        }
        fn careless(_job: &JobRequest, _link: &mut HostLink<'_>) -> JobOutcome {
            JobOutcome::Done { scene_revision: None, summary: JobSummary::ok("", "") }
        }
        for plugin in [JobPlugin(gives_up), JobPlugin(careless)] {
            let mut bytes = hello3(&["sceneRead"]);
            job_frame(&mut bytes, 7);
            write_json(&mut bytes, &HostMessage::Shutdown).unwrap();
            let (_, messages) = run(bytes, &plugin);
            let (revision, summary) = job_done(&messages);
            assert_eq!(revision, None);
            assert_eq!(summary.status, JobStatus::Failed);
            assert_eq!(summary.code.as_deref(), Some(codes::ANALYSIS_FAILED));
        }
    }

    #[test]
    fn an_answer_for_another_request_breaks_the_session() {
        let mut bytes = hello3(&["sceneRead"]);
        job_frame(&mut bytes, 7);
        scene_answer(&mut bytes, 99);
        let (result, messages) = run(bytes, &JobPlugin(scene_then_mesh));
        assert!(result.is_err());
        assert!(matches!(messages.last(), Some(PluginMessage::Error { code, .. }) if code == "unexpected-frame"));
        assert!(!messages.iter().any(|message| matches!(message, PluginMessage::JobDone { .. })));
    }

    #[test]
    fn a_read_answer_outside_a_job_is_a_protocol_error() {
        let mut bytes = hello3(&["sceneRead"]);
        scene_answer(&mut bytes, 1);
        let (result, _) = run(bytes, &JobPlugin(scene_then_mesh));
        assert!(result.is_err());
    }
}
