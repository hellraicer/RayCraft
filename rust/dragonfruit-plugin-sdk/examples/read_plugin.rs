//! Example read plugin for protocol 3 / read contract v1.
//!
//! Reads the scene, optionally the meshes, reports progress, checks values and
//! writes its result to `DF_PLUGIN_DATA/results/<resultId>.json`.
//!
//! ```text
//! cargo build --example read_plugin
//! cargo run --example test_host -- --plugin target/debug/examples/read_plugin.exe
//! ```
//!
//! Arguments (for tests; RayCraft starts plugins without any):
//! `--with-mesh` declare `meshRead` too (needs a `hostApi: 2` package),
//! `--slow-ms N` wait N ms per model (cancel test), `--max-chunk N` ask for
//! chunks of at most N bytes,
//! `--misbehave crash|hang|no-stdin|second-request|ask-unsolicited|double-done`.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::time::Duration;

use dragonfruit_plugin_sdk::frame::{read_frame, write_frame, FrameKind};
use dragonfruit_plugin_sdk::read::{codes, JobScope, FEATURE_MESH_READ, JOB_KIND_ANALYZE};
use dragonfruit_plugin_sdk::{
    data_dir, serve_stdio, Capability, FormatDecl, HostLink, JobOutcome, JobRequest, JobSummary,
    JobWarning, MeshData, PluginCapabilities, PluginIdentity, ReadFailure, SceneModel,
    SceneReadResult,
};
use serde_json::{json, Value};

struct ReadPlugin {
    with_mesh: bool,
    slow: Duration,
    max_chunk: Option<u64>,
    misbehave: String,
}

impl PluginIdentity for ReadPlugin {
    fn plugin_id(&self) -> &str {
        "example.raycraft-read"
    }
    fn version(&self) -> &str {
        "0.1.0"
    }
    fn capabilities(&self) -> Vec<Capability> {
        let mut capabilities = vec![Capability::SceneRead];
        if self.with_mesh {
            capabilities.push(Capability::MeshRead);
        }
        capabilities
    }
    fn formats(&self) -> Vec<FormatDecl> {
        Vec::new()
    }
}

fn failed(scene_revision: Option<u64>, code: &str, title: &str, message: &str) -> JobOutcome {
    JobOutcome::Done {
        scene_revision,
        summary: JobSummary::failed(code, title, message),
    }
}

fn raw_frame(value: Value) {
    let mut out = std::io::stdout();
    let _ = write_frame(&mut out, FrameKind::Json, &serde_json::to_vec(&value).unwrap());
    let _ = out.flush();
}

/// Models in the job's scope, and warnings for ids that are not there.
fn select<'s>(scene: &'s SceneReadResult, scope: &JobScope, warnings: &mut Vec<JobWarning>) -> Vec<&'s SceneModel> {
    match scope {
        JobScope::All { include_hidden } => scene
            .models
            .iter()
            .filter(|model| model.visible || *include_hidden)
            .collect(),
        JobScope::Plates { plate_ids, include_hidden } => {
            for id in plate_ids {
                if !scene.plates.iter().any(|plate| &plate.plate_id == id) {
                    warnings.push(JobWarning::new(codes::UNKNOWN_PLATE, &format!("Platte {id} fehlt"), None));
                }
            }
            scene
                .models
                .iter()
                .filter(|model| model.visible || *include_hidden)
                .filter(|model| model.plate_id.as_ref().is_some_and(|plate| plate_ids.contains(plate)))
                .collect()
        }
        JobScope::Models { model_ids } => model_ids
            .iter()
            .filter_map(|id| {
                let found = scene.models.iter().find(|model| &model.model_id == id);
                if found.is_none() {
                    warnings.push(JobWarning::new(codes::UNKNOWN_MODEL, &format!("Modell {id} fehlt"), Some(id)));
                }
                found
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Values from the mesh, in the names of `expected_values.json`.
fn mesh_values(scene: &SceneReadResult, model: &SceneModel, mesh: &MeshData) -> Value {
    let transform = &model.transform;
    let world: Vec<[f64; 3]> = (0..mesh.vertex_count())
        .map(|index| {
            let p = mesh.position(index);
            transform.apply([p[0] as f64, p[1] as f64, p[2] as f64])
        })
        .collect();
    let offset = scene
        .plates
        .iter()
        .find(|plate| Some(&plate.plate_id) == model.plate_id.as_ref());
    let (dx, dy) = offset.map_or((0.0, 0.0), |plate| (plate.offset_mm[0], plate.offset_mm[1]));
    let bbox = |points: &mut dyn Iterator<Item = [f64; 3]>| {
        let mut min = [f64::MAX; 3];
        let mut max = [f64::MIN; 3];
        for p in points {
            for axis in 0..3 {
                min[axis] = min[axis].min(p[axis]);
                max[axis] = max[axis].max(p[axis]);
            }
        }
        (min, max)
    };
    let (wmin, wmax) = bbox(&mut world.iter().copied());
    let (lmin, lmax) = bbox(&mut world.iter().map(|p| [p[0] - dx, p[1] - dy, p[2]]));
    let mut volume = 0.0;
    let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
    let mut parent: Vec<usize> = (0..mesh.vertex_count()).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    for index in 0..mesh.triangle_count() {
        let mut t = mesh.triangle(index);
        if transform.mirrored {
            t.swap(1, 2);
        }
        let [a, b, c] = t.map(|vertex| world[vertex as usize]);
        volume += a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
            + a[2] * (b[0] * c[1] - b[1] * c[0]);
        for k in 0..3 {
            let (u, v) = (t[k], t[(k + 1) % 3]);
            *edges.entry((u.min(v), u.max(v))).or_default() += 1;
            let (ru, rv) = (find(&mut parent, u as usize), find(&mut parent, v as usize));
            parent[ru] = rv;
        }
    }
    let boundary = edges.values().filter(|count| **count == 1).count();
    let non_manifold = edges.values().filter(|count| **count > 2).count();
    let mut roots: Vec<usize> = (0..mesh.vertex_count()).map(|v| find(&mut parent, v)).collect();
    roots.sort_unstable();
    roots.dedup();
    let inside = offset.is_some_and(|plate| {
        wmin[0] >= plate.bounds_mm.min[0] - 1e-6
            && wmax[0] <= plate.bounds_mm.max[0] + 1e-6
            && wmin[1] >= plate.bounds_mm.min[1] - 1e-6
            && wmax[1] <= plate.bounds_mm.max[1] + 1e-6
            && wmin[2] >= -1e-6
            && scene.printer.build_volume_mm.height.is_none_or(|height| wmax[2] <= height + 1e-6)
    });
    json!({
        "vertexCount": mesh.vertex_count(),
        "triangleCount": mesh.triangle_count(),
        "bboxWorldMm": {"min": wmin, "max": wmax},
        "bboxPlateLocalMm": {"min": lmin, "max": lmax},
        "signedVolumeWorldMm3": volume / 6.0,
        "boundaryEdges": boundary,
        "nonManifoldEdges": non_manifold,
        "connectedComponents": roots.len(),
        "isWatertight": boundary == 0 && non_manifold == 0,
        "insidePlate": inside,
    })
}

impl ReadPlugin {
    fn analyze(&self, job: &JobRequest, link: &mut HostLink<'_>) -> JobOutcome {
        if job.kind != JOB_KIND_ANALYZE {
            return failed(None, codes::ANALYSIS_FAILED, "Unbekannter Auftrag", &format!("Auftragsart '{}' wird nicht unterstuetzt.", job.kind));
        }
        let scope = job.scope();
        if let JobScope::Unsupported { kind } = &scope {
            return failed(None, codes::UNSUPPORTED_SCOPE, "Umfang nicht unterstuetzt", &format!("Umfang '{kind}' ist unbekannt."));
        }
        let _ = link.progress(0, 1);
        if self.misbehave == "second-request" {
            for id in [900, 901] {
                raw_frame(json!({"type":"sceneRead","id":id,"contract":"raycraft.sceneRead","contractVersion":1}));
            }
        }
        let mut scene = match link.scene_read() {
            Ok(scene) => scene,
            Err(ReadFailure::Cancelled) => return JobOutcome::Cancelled,
            Err(failure) => return failed(None, failure.code(), "Szene nicht gelesen", &failure.to_string()),
        };
        match self.misbehave.as_str() {
            "crash" => panic!("simulated crash after sceneRead"),
            "hang" => loop {
                std::thread::sleep(Duration::from_secs(3600));
            },
            _ => {}
        }
        let mut warnings = Vec::new();
        let selected: Vec<SceneModel> = select(&scene, &scope, &mut warnings).into_iter().cloned().collect();
        let total = selected.len() as u64;
        if selected.is_empty() {
            let mut summary = JobSummary::failed(codes::NO_MODELS, "Keine Modelle", "Im Auftrag bleibt kein Modell uebrig.");
            summary.models_total = Some(0);
            summary.warnings = warnings;
            return JobOutcome::Done { scene_revision: Some(scene.scene_revision), summary };
        }
        let use_mesh = self.with_mesh && link.host_offers(FEATURE_MESH_READ);
        let mut results = BTreeMap::new();
        let mut meshes: HashMap<String, (u64, MeshData)> = HashMap::new();
        let mut processed = 0u64;
        for (index, model) in selected.iter().enumerate() {
            if !self.slow.is_zero() {
                let until = std::time::Instant::now() + self.slow;
                while std::time::Instant::now() < until {
                    if link.is_cancelled() {
                        return JobOutcome::Cancelled;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            if link.is_cancelled() {
                return JobOutcome::Cancelled;
            }
            let id = model.model_id.as_str();
            let composed = model.transform.composed_matrix();
            let off = composed
                .iter()
                .zip(model.transform.model_to_world.iter())
                .any(|(a, b)| (a - b).abs() > 1e-6 * b.abs().max(1.0));
            if off {
                warnings.push(JobWarning::new("transform-mismatch", "modelToWorld passt nicht zu Lage, Drehung und Skalierung.", Some(id)));
            }
            if model.plate_id.as_ref().is_none_or(|plate| !scene.plates.iter().any(|p| &p.plate_id == plate)) {
                warnings.push(JobWarning::new(codes::UNKNOWN_PLATE, "Modell liegt auf keiner bekannten Platte.", Some(id)));
            }
            if model.geometry_reduced {
                warnings.push(JobWarning::new(codes::GEOMETRY_REDUCED, "RayCraft hat das Netz beim Laden verkleinert.", Some(id)));
            }
            if model.unbaked_modifiers {
                warnings.push(JobWarning::new(codes::UNBAKED_MODIFIERS, "Aushoehlen o. ae. fehlt im Netz.", Some(id)));
            }
            let mut values = json!({"triangleCount": model.triangle_count, "visible": model.visible});
            if let Some(count) = model.vertex_count {
                values["vertexCount"] = count.into();
            }
            if use_mesh {
                let mut attempt = 0;
                let mesh = loop {
                    let current = model_in(&scene, id).map(|m| m.geometry_revision);
                    if let Some((revision, mesh)) = meshes.get(id) {
                        if Some(*revision) == current {
                            break Some(mesh.clone());
                        }
                    }
                    match link.mesh_read(id, scene.scene_revision, self.max_chunk) {
                        Ok(mesh) => {
                            meshes.insert(id.to_string(), (mesh.result.geometry_revision, mesh.clone()));
                            break Some(mesh);
                        }
                        Err(ReadFailure::Host(error)) if error.code == codes::STALE_REVISION && attempt < 3 => {
                            attempt += 1;
                            scene = match link.scene_read() {
                                Ok(scene) => scene,
                                Err(ReadFailure::Cancelled) => return JobOutcome::Cancelled,
                                Err(failure) => return failed(None, failure.code(), "Szene nicht gelesen", &failure.to_string()),
                            };
                        }
                        Err(ReadFailure::Cancelled) => return JobOutcome::Cancelled,
                        Err(failure) => {
                            warnings.push(JobWarning::new(failure.code(), &failure.to_string(), Some(id)));
                            break None;
                        }
                    }
                };
                if let Some(mesh) = mesh {
                    let model_now = model_in(&scene, id).cloned().unwrap_or_else(|| model.clone());
                    values = mesh_values(&scene, &model_now, &mesh);
                    processed += 1;
                }
            } else {
                processed += 1;
            }
            results.insert(id.to_string(), values);
            let _ = link.progress(index as u32 + 1, total as u32);
        }
        if !use_mesh {
            warnings.insert(0, JobWarning::new(codes::GEOMETRY_UNAVAILABLE, "RayCraft liefert in dieser Version keine Netze; nur Szene geprueft.", None));
        }
        let status_ok = use_mesh && processed == total;
        let mut summary = if status_ok {
            JobSummary::ok(&format!("{processed} von {total} Modellen geprueft"), "Alle Modelle mit Netz geprueft.")
        } else {
            JobSummary::partial(
                &format!("{processed} von {total} Modellen geprueft"),
                if use_mesh { "Einige Netze fehlen." } else { "Nur Lage und Transformation geprueft, ohne Netze." },
            )
        };
        summary.models_total = Some(total);
        summary.models_processed = processed;
        summary.warnings = warnings;
        summary.result_id = write_result(job, &scene, &results);
        if self.misbehave == "double-done" {
            raw_frame(json!({"type":"jobDone","id":job.id,"sceneRevision":scene.scene_revision,"summary":&summary}));
        }
        JobOutcome::Done { scene_revision: Some(scene.scene_revision), summary }
    }
}

fn model_in<'s>(scene: &'s SceneReadResult, id: &str) -> Option<&'s SceneModel> {
    scene.models.iter().find(|model| model.model_id == id)
}

fn write_result(job: &JobRequest, scene: &SceneReadResult, models: &BTreeMap<String, Value>) -> Option<String> {
    let dir = data_dir()?.join("results");
    let id: String = job
        .job_id
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() || ch == '-' { ch } else { '_' })
        .take(100)
        .collect();
    std::fs::create_dir_all(&dir).ok()?;
    let body = json!({
        "jobId": job.job_id, "hostSessionId": scene.host_session_id,
        "sceneRevision": scene.scene_revision, "models": models,
    });
    std::fs::write(dir.join(format!("{id}.json")), serde_json::to_vec_pretty(&body).ok()?).ok()?;
    Some(id)
}

impl PluginCapabilities for ReadPlugin {
    fn job(&self, job: &JobRequest, link: &mut HostLink<'_>) -> JobOutcome {
        self.analyze(job, link)
    }
}

/// `--misbehave ask-unsolicited`: answers hello, then asks without a job.
fn ask_unsolicited() {
    let mut input = std::io::stdin();
    let Ok(Some(frame)) = read_frame(&mut input) else { return };
    let hello: Value = serde_json::from_slice(&frame.payload).unwrap_or_default();
    let _ = hello;
    raw_frame(json!({"type":"ready","pluginId":"example.raycraft-read","version":"0.1.0","capabilities":[],"formats":[]}));
    raw_frame(json!({"type":"sceneRead","id":1,"contract":"raycraft.sceneRead","contractVersion":1}));
    while let Ok(Some(_)) = read_frame(&mut input) {}
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let plugin = ReadPlugin {
        with_mesh: args.iter().any(|a| a == "--with-mesh"),
        slow: Duration::from_millis(value("--slow-ms").and_then(|v| v.parse().ok()).unwrap_or(0)),
        max_chunk: value("--max-chunk").and_then(|v| v.parse().ok()),
        misbehave: value("--misbehave").unwrap_or_default(),
    };
    match plugin.misbehave.as_str() {
        "no-stdin" => {
            std::thread::sleep(Duration::from_secs(600));
            return Ok(());
        }
        "ask-unsolicited" => {
            ask_unsolicited();
            return Ok(());
        }
        _ => {}
    }
    serve_stdio(&plugin, &plugin, None)
}
