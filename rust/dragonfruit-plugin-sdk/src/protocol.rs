//! Control messages. These are the only shapes either side may send today.
//!
//! Wire shape is JSON with a `type` tag, camelCase fields:
//!
//! ```json
//! {"type":"hello","proto":2,"transport":"shm","appVersion":"0.4.0"}
//! {"type":"ready","pluginId":"printbio.multimaterial","version":"0.1.0-p0",
//!  "capabilities":["slicerEncoder"],"formats":[{"ext":".pbm"}]}
//! {"type":"shutdown"}
//! {"type":"error","code":"unsupported-protocol","message":"…"}
//! ```
//!
//! `hello` and `ready` may carry an optional `features` string list; it is left
//! out when empty, and names a side does not know are ignored:
//! `{"type":"hello","proto":2,"transport":"shm","appVersion":"0.4.0","features":["x"]}`.
//!
//! Protocol 3 adds jobs and the read contract (`job`, `jobCancel`,
//! `sceneReadResult`, `meshReadResult`, `readError` from the host; `sceneRead`,
//! `meshRead`, `jobDone`, `jobCancelled` from the plugin); see [`crate::read`].
//! A protocol-2 session never carries any of them.

use serde::{Deserialize, Serialize};

use crate::ring::SlotKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Capability {
    SlicerEncoder,
    NetworkOperations,
    FileType,
    /// Read contract v1, scene (protocol 3, `hostApi` ≥ 1).
    SceneRead,
    /// Read contract v1, meshes (protocol 3, `hostApi` ≥ 2, needs `sceneRead`).
    MeshRead,
}

impl Capability {
    /// Capabilities that only exist from protocol 3 on. A protocol-2 session
    /// never names them, so its `ready` keeps the old wire shape.
    pub fn needs_protocol_3(self) -> bool {
        matches!(self, Self::SceneRead | Self::MeshRead)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Transport {
    /// Bulk bytes cross the shared ring; the pipe carries control only.
    Shm,
    /// Bulk bytes cross the pipe as `Bulk` frames.
    Pipe,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatDecl {
    /// Extension the encoder claims, leading dot: `.pbm`.
    pub ext: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HostMessage {
    #[serde(rename_all = "camelCase")]
    Hello {
        proto: u32,
        transport: Transport,
        app_version: String,
        /// Optional protocol additions the host understands. Absent (and not
        /// sent) when empty, so an older plugin sees the protocol-2 wire shape;
        /// names a side does not know are ignored.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        features: Vec<String>,
    },
    Shutdown,
    /// One network operation. `id` is the host's correlation id; the answer is a
    /// `networkResult` carrying the same id.
    #[serde(rename_all = "camelCase")]
    Network {
        id: u64,
        request: serde_json::Value,
    },
    /// Starts an encode session. `layers` is the total the host will send; the
    /// session ends when the host sends `encodeEnd`, not when a count is reached.
    #[serde(rename_all = "camelCase")]
    EncodeBegin {
        id: u64,
        format: String,
        layers: u32,
        job: serde_json::Value,
    },
    /// One rasterised layer, published into ring slot `slot`.
    #[serde(rename_all = "camelCase")]
    EncodeLayer {
        id: u64,
        index: u32,
        /// Which tank the layer prints from; absent on protocol-1 hosts, which
        /// only ever sent Tank 1.
        #[serde(default)]
        tank: u32,
        slot: u32,
        kind: SlotKind,
        bytes: u64,
    },
    /// Finalises a session: the plugin writes its container to `output`.
    #[serde(rename_all = "camelCase")]
    EncodeEnd {
        id: u64,
        output: String,
    },
    #[serde(rename_all = "camelCase")]
    EncodeCancel {
        id: u64,
    },
    /// Asks for one layer's preview from an encoded file. The answer is a
    /// `previewPng` header followed by a bulk frame holding the PNG.
    #[serde(rename_all = "camelCase")]
    Preview {
        id: u64,
        path: String,
        layer: u32,
    },
    /// Asks for one layer's per-tank preview PNGs from a multi-tank file.
    /// The answer is a `previewTankPngs` header followed by one bulk frame per
    /// declared tank entry.
    #[serde(rename_all = "camelCase")]
    PreviewTanks {
        id: u64,
        path: String,
        layer: u32,
    },
    /// Open a file the manifest declares. `output` is a path the host created;
    /// write the scene container there.
    #[serde(rename_all = "camelCase")]
    Import {
        id: u64,
        input: String,
        output: String,
    },
    /// Protocol 3: starts a job. Reads are only allowed until `jobDone`.
    #[serde(rename_all = "camelCase")]
    Job {
        id: u64,
        job_id: String,
        kind: String,
        #[serde(default)]
        params: serde_json::Value,
    },
    /// Protocol 3: answer with `jobCancelled` within 2 s.
    #[serde(rename_all = "camelCase")]
    JobCancel { id: u64 },
    SceneReadResult(Box<crate::read::SceneReadResult>),
    /// Followed by `chunkCount` bulk frames in order.
    MeshReadResult(Box<crate::read::MeshReadResult>),
    ReadError(crate::read::ReadError),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewTankEntry {
    pub tank: u32,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PluginMessage {
    #[serde(rename_all = "camelCase")]
    Ready {
        plugin_id: String,
        version: String,
        capabilities: Vec<Capability>,
        formats: Vec<FormatDecl>,
        /// Optional protocol additions the plugin understands; same rules as
        /// `hello.features`. The host only sends an optional message to a plugin
        /// that names it here.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        features: Vec<String>,
    },
    #[serde(rename_all = "camelCase")]
    NetworkResult {
        id: u64,
        status: u16,
        body: serde_json::Value,
    },
    /// A slot is consumed and the host may reuse it.
    #[serde(rename_all = "camelCase")]
    SlotFree { slot: u32 },
    #[serde(rename_all = "camelCase")]
    Progress { id: u64, done: u32, total: u32 },
    #[serde(rename_all = "camelCase")]
    EncodeDone { id: u64, path: String, bytes: u64 },
    #[serde(rename_all = "camelCase")]
    EncodeCancelled { id: u64 },
    #[serde(rename_all = "camelCase")]
    ImportDone { id: u64, path: String },
    #[serde(rename_all = "camelCase")]
    PreviewPng { id: u64, bytes: u64 },
    #[serde(rename_all = "camelCase")]
    PreviewTankPngs {
        id: u64,
        tanks: Vec<PreviewTankEntry>,
    },
    #[serde(rename_all = "camelCase")]
    Error { code: String, message: String },
    /// Protocol 3, only inside a job.
    SceneRead(crate::read::SceneReadRequest),
    /// Protocol 3, only inside a job.
    MeshRead(crate::read::MeshReadRequest),
    /// Protocol 3: the end of a job, exactly once (unless cancelled).
    #[serde(rename_all = "camelCase")]
    JobDone {
        id: u64,
        scene_revision: Option<u64>,
        summary: crate::read::JobSummary,
    },
    #[serde(rename_all = "camelCase")]
    JobCancelled { id: u64 },
    /// Actions contract v2, only inside a job and only to a host that offered
    /// `actions2`: one typed result block, before `jobDone`.
    #[serde(rename_all = "camelCase")]
    ResultBlock { id: u64, block: serde_json::Value },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_uses_the_wire_casing() {
        let hello = HostMessage::Hello {
            proto: 1,
            transport: Transport::Shm,
            app_version: "0.4.0".to_string(),
            features: Vec::new(),
        };
        let json = serde_json::to_string(&hello).expect("serialize");
        assert_eq!(
            json,
            r#"{"type":"hello","proto":1,"transport":"shm","appVersion":"0.4.0"}"#
        );
        assert_eq!(serde_json::from_str::<HostMessage>(&json).unwrap(), hello);
    }

    #[test]
    fn network_messages_use_the_wire_casing() {
        let request = HostMessage::Network {
            id: 11,
            request: serde_json::json!({"operation":"printer/status"}),
        };
        assert_eq!(
            serde_json::to_string(&request).expect("serialize"),
            r#"{"type":"network","id":11,"request":{"operation":"printer/status"}}"#
        );

        let result = PluginMessage::NetworkResult {
            id: 11,
            status: 200,
            body: serde_json::json!({"state":"printing"}),
        };
        assert_eq!(
            serde_json::to_string(&result).expect("serialize"),
            r#"{"type":"networkResult","id":11,"status":200,"body":{"state":"printing"}}"#
        );
    }

    #[test]
    fn encode_messages_use_the_wire_casing() {
        let begin = HostMessage::EncodeBegin {
            id: 7,
            format: ".apf".to_string(),
            layers: 1200,
            job: serde_json::json!({ "widthPx": 4096 }),
        };
        assert_eq!(
            serde_json::to_string(&begin).expect("serialize"),
            r#"{"type":"encodeBegin","id":7,"format":".apf","layers":1200,"job":{"widthPx":4096}}"#
        );

        let end = HostMessage::EncodeEnd {
            id: 7,
            output: "job.apf".to_string(),
        };
        assert_eq!(
            serde_json::to_string(&end).expect("serialize"),
            r#"{"type":"encodeEnd","id":7,"output":"job.apf"}"#
        );

        let layer = HostMessage::EncodeLayer {
            id: 7,
            index: 0,
            tank: 0,
            slot: 3,
            kind: SlotKind::Png,
            bytes: 1024,
        };
        assert_eq!(
            serde_json::to_string(&layer).expect("serialize"),
            r#"{"type":"encodeLayer","id":7,"index":0,"tank":0,"slot":3,"kind":"png","bytes":1024}"#
        );

        let done = PluginMessage::EncodeDone {
            id: 7,
            path: "job.apf".to_string(),
            bytes: 4096,
        };
        assert_eq!(
            serde_json::to_string(&done).expect("serialize"),
            r#"{"type":"encodeDone","id":7,"path":"job.apf","bytes":4096}"#
        );
    }

    #[test]
    fn ready_uses_the_wire_casing() {
        let ready = PluginMessage::Ready {
            plugin_id: "printbio.multimaterial".to_string(),
            version: "0.1.0-p0".to_string(),
            capabilities: vec![Capability::SlicerEncoder],
            formats: vec![FormatDecl {
                ext: ".pbm".to_string(),
            }],
            features: Vec::new(),
        };
        let json = serde_json::to_string(&ready).expect("serialize");
        assert_eq!(
            json,
            r#"{"type":"ready","pluginId":"printbio.multimaterial","version":"0.1.0-p0","capabilities":["slicerEncoder"],"formats":[{"ext":".pbm"}]}"#
        );
    }

    #[test]
    fn hello_and_ready_carry_features_only_when_present() {
        let hello = HostMessage::Hello {
            proto: 2,
            transport: Transport::Pipe,
            app_version: "0.4.0-beta.9".to_string(),
            features: vec!["sceneRead".to_string()],
        };
        let json = serde_json::to_string(&hello).expect("serialize");
        assert_eq!(
            json,
            r#"{"type":"hello","proto":2,"transport":"pipe","appVersion":"0.4.0-beta.9","features":["sceneRead"]}"#
        );
        assert_eq!(serde_json::from_str::<HostMessage>(&json).unwrap(), hello);

        // A protocol-2 hello without the field still parses, with no features.
        let old: HostMessage = serde_json::from_str(
            r#"{"type":"hello","proto":2,"transport":"shm","appVersion":"0.4.0"}"#,
        )
        .expect("old hello");
        assert!(matches!(old, HostMessage::Hello { ref features, .. } if features.is_empty()));

        let ready: PluginMessage = serde_json::from_str(
            r#"{"type":"ready","pluginId":"a.b","version":"1","capabilities":[],"formats":[],"features":["fromTheFuture","x"]}"#,
        )
        .expect("ready with unknown features");
        let PluginMessage::Ready { features, .. } = ready else {
            panic!("ready");
        };
        assert_eq!(features, vec!["fromTheFuture".to_string(), "x".to_string()]);
    }

    #[test]
    fn read_contract_messages_use_the_wire_casing() {
        use crate::read::*;
        let job: HostMessage = serde_json::from_str(
            r#"{"type":"job","id":7,"jobId":"j-1","kind":"analyze","params":{"scope":{"kind":"all"}},"later":1}"#,
        )
        .expect("job with an unknown field");
        assert!(matches!(job, HostMessage::Job { id: 7, ref kind, .. } if kind == "analyze"));
        let job: HostMessage =
            serde_json::from_str(r#"{"type":"job","id":8,"jobId":"j-2","kind":"analyze"}"#).expect("job without params");
        assert!(matches!(job, HostMessage::Job { ref params, .. } if params.is_null()));
        assert_eq!(
            serde_json::from_str::<HostMessage>(r#"{"type":"jobCancel","id":7}"#).unwrap(),
            HostMessage::JobCancel { id: 7 }
        );
        assert_eq!(
            serde_json::to_string(&PluginMessage::SceneRead(SceneReadRequest::new(1))).unwrap(),
            r#"{"type":"sceneRead","id":1,"contract":"raycraft.sceneRead","contractVersion":1}"#
        );
        assert_eq!(
            serde_json::to_string(&PluginMessage::MeshRead(MeshReadRequest::new(2, "m-1", 42, Some(128)))).unwrap(),
            r#"{"type":"meshRead","id":2,"contract":"raycraft.meshRead","contractVersion":1,"modelId":"m-1","sceneRevision":42,"space":"model","maxChunkBytes":128}"#
        );
        let mut summary = JobSummary::failed(codes::NO_SCENE, "t", "m");
        summary.warnings.push(JobWarning::new("w", "x", None));
        assert_eq!(
            serde_json::to_string(&PluginMessage::JobDone { id: 7, scene_revision: None, summary }).unwrap(),
            r#"{"type":"jobDone","id":7,"sceneRevision":null,"summary":{"status":"failed","code":"no-scene","title":"t","message":"m","modelsTotal":null,"modelsProcessed":0,"warnings":[{"code":"w","message":"x","modelId":null}],"resultId":null}}"#
        );
        assert_eq!(
            serde_json::to_string(&PluginMessage::JobCancelled { id: 7 }).unwrap(),
            r#"{"type":"jobCancelled","id":7}"#
        );
        let error: HostMessage = serde_json::from_str(
            r#"{"type":"readError","id":101,"contract":"raycraft.meshRead","contractVersion":1,"code":"stale-revision","message":"m","retryable":true,"currentSceneRevision":43}"#,
        )
        .unwrap();
        assert!(matches!(error, HostMessage::ReadError(ref e) if e.current_scene_revision == Some(43)));
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/read_data");
        let scene: HostMessage =
            serde_json::from_slice(&std::fs::read(dir.join("scene_read_response.json")).unwrap()).unwrap();
        assert!(matches!(scene, HostMessage::SceneReadResult(ref s) if s.scene_revision == 42 && s.models.len() == 4));
        let mesh: HostMessage =
            serde_json::from_slice(&std::fs::read(dir.join("mesh_read_response_2.json")).unwrap()).unwrap();
        assert!(matches!(mesh, HostMessage::MeshReadResult(ref m) if m.chunk_count == 2));
    }

    #[test]
    fn protocol_3_capabilities_use_the_wire_casing() {
        assert_eq!(serde_json::to_string(&Capability::SceneRead).unwrap(), r#""sceneRead""#);
        assert_eq!(serde_json::to_string(&Capability::MeshRead).unwrap(), r#""meshRead""#);
        assert!(Capability::MeshRead.needs_protocol_3());
        assert!(!Capability::FileType.needs_protocol_3());
    }

    #[test]
    fn preview_tanks_messages_use_the_wire_casing() {
        let req = HostMessage::PreviewTanks {
            id: 9,
            path: "job.zip".to_string(),
            layer: 12,
        };
        assert_eq!(
            serde_json::to_string(&req).expect("serialize"),
            r#"{"type":"previewTanks","id":9,"path":"job.zip","layer":12}"#
        );

        let resp = PluginMessage::PreviewTankPngs {
            id: 9,
            tanks: vec![
                PreviewTankEntry {
                    tank: 0,
                    bytes: 128,
                },
                PreviewTankEntry {
                    tank: 1,
                    bytes: 256,
                },
            ],
        };
        assert_eq!(
            serde_json::to_string(&resp).expect("serialize"),
            r#"{"type":"previewTankPngs","id":9,"tanks":[{"tank":0,"bytes":128},{"tank":1,"bytes":256}]}"#
        );
    }
}
