//! Job sessions against the SDK's real `read_plugin` and a fake scene source.

use super::*;
use crate::plugin_scene_bridge::{SceneBridge, Snapshot, SourceError};
use crate::plugin_test_support::{install_reference_plugin, temp_dir};
use std::sync::atomic::AtomicUsize;

const PLUGIN: &str = "example.raycraft-read";

fn sdk_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("rust").join("dragonfruit-plugin-sdk")
}

fn read_data(name: &str) -> Value {
    let path = sdk_dir().join("examples").join("read_data").join(name);
    serde_json::from_slice(&std::fs::read(&path).expect("fixture")).expect("fixture json")
}

/// The fixture scene as the renderer would send it: without the fields the
/// host fills in.
fn fixture_scene() -> Value {
    let mut scene = read_data("scene_read_response.json");
    let object = scene.as_object_mut().expect("object");
    for key in ["type", "id", "contract", "contractVersion", "appVersion", "hostSessionId", "sceneRevision"] {
        object.remove(key);
    }
    scene
}

fn read_manifest(proto: u32) -> package::Manifest {
    let mut manifest = crate::plugin_test_support::manifest(PLUGIN, vec![package::Capability::SceneRead]);
    manifest.entry.proto = proto;
    manifest.host_api = Some(1);
    manifest
}

/// `base/plugins-sideloaded` with `read_plugin` installed; data goes to `base/plugin-data`.
fn installed(label: &str, manifest: &package::Manifest) -> (PathBuf, PathBuf) {
    let base = temp_dir(label);
    let root = base.join("plugins-sideloaded");
    install_reference_plugin(&root, "read_plugin", manifest);
    (base, root)
}

struct Fake {
    scene: Value,
    fingerprints: Mutex<Vec<&'static str>>,
    delay: Duration,
    silent: bool,
    calls: AtomicUsize,
}

impl Fake {
    fn new() -> Self {
        Self {
            scene: fixture_scene(),
            fingerprints: Mutex::new(vec!["fp-a"]),
            delay: Duration::ZERO,
            silent: false,
            calls: AtomicUsize::new(0),
        }
    }
}

impl SceneSource for Fake {
    fn mesh(&self, _: &str, model: &str, fp: &str, _: Duration) -> Result<Snapshot, SourceError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let (soup, rev) = if model == "large" {
            (vec![0; 174762 * 36], 7)
        } else {
            let (n, name) = match model {
                "m-0001-box" => (1, "box_closed"),
                "m-0002-openbox" => (2, "box_open"),
                "m-0003-mirrored" => (3, "box_mirrored"),
                _ => return Err(SourceError::new(codes::UNKNOWN_MODEL, "unknown model", false)),
            };
            let h = read_data(&format!("mesh_read_response_{n}.json"));
            let mut bulk = Vec::new();
            for i in 0..h["chunkCount"].as_u64().unwrap() {
                bulk.extend(std::fs::read(sdk_dir().join("examples/read_data")
                    .join(format!("{name}.chunk{i}.bin"))).unwrap());
            }
            let mut soup = Vec::new();
            for index in bulk[h["indices"]["byteOffset"].as_u64().unwrap() as usize..].chunks_exact(4) {
                let offset = u32::from_le_bytes(index.try_into().unwrap()) as usize * 12;
                soup.extend_from_slice(&bulk[offset..offset+12]);
            }
            (soup, h["geometryRevision"].as_u64().unwrap())
        };
        let store = crate::mesh_store::global();
        let id = store.begin_upload(crate::mesh_store::Owner::Frontend("mesh-test".into()), soup.len());
        store.append_upload(&id, &soup).unwrap();
        let handle = store.finish_upload(&id).unwrap();
        Ok(Snapshot {
            fingerprint: fp.into(),
            scene: Some(json!({"meshId":handle.mesh_id,"geometryRevision":rev,"triangleCount":soup.len()/36})),
        })
    }

    fn snapshot(&self, _job: &str, want: Want, timeout: Duration) -> Result<Snapshot, SourceError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.silent {
            std::thread::sleep(timeout);
            return Err(SourceError::new(codes::INTERNAL, "no answer", true));
        }
        std::thread::sleep(self.delay);
        let mut list = self.fingerprints.lock().unwrap();
        let fingerprint = if list.len() > 1 { list.remove(0) } else { list[0] };
        Ok(Snapshot {
            fingerprint: fingerprint.to_string(),
            scene: (want == Want::Scene).then(|| self.scene.clone()),
        })
    }
}

fn quick_limits() -> Limits {
    Limits {
        handshake: Duration::from_secs(10),
        job: Duration::from_secs(60),
        scene_read: Duration::from_secs(5),
        write: Duration::from_secs(5),
        cancel_grace: Duration::from_secs(2),
        before_job: Duration::from_millis(200),
    }
}

thread_local! {
    /// The next run's [`JobSpec`]; `None` = the v1 `analyze` job.
    static SPEC: std::cell::RefCell<Option<JobSpec>> = const { std::cell::RefCell::new(None) };
}

struct Run {
    result: JobResult,
    gone: bool,
    progress: Vec<(u32, u32)>,
    elapsed: Duration,
}

fn run_with(
    root: &Path,
    manifest: &package::Manifest,
    args: &[&str],
    source: Arc<dyn SceneSource>,
    permitted: bool,
    limits: Limits,
    cancel: Arc<AtomicBool>,
    cancel_after_progress: bool,
) -> Run {
    let progress = Arc::new(Mutex::new(Vec::new()));
    let seen = progress.clone();
    let cancel_on = cancel.clone();
    let ctx = JobContext {
        source,
        revisions: Arc::new(Revisions::new()),
        mesh_permitted: Box::new(move || permitted),
        permitted: Box::new(move || permitted),
        cancel,
        on_progress: Box::new(move |done, total| {
            seen.lock().unwrap().push((done, total));
            if cancel_after_progress && done >= 1 {
                cancel_on.store(true, Ordering::SeqCst);
            }
        }),
        limits,
    };
    runtime::TEST_ARGS.with(|slot| *slot.borrow_mut() = args.iter().map(|arg| arg.to_string()).collect());
    let started = Instant::now();
    let spec = SPEC.with(|slot| slot.borrow_mut().take()).unwrap_or_else(JobSpec::analyze);
    let (result, gone) = run_job_inner(root, PLUGIN, manifest, &new_job_id(), &ctx, &spec);
    runtime::TEST_ARGS.with(|slot| slot.borrow_mut().clear());
    let progress = progress.lock().unwrap().clone();
    Run {
        result,
        gone,
        progress,
        elapsed: started.elapsed(),
    }
}

fn run(root: &Path, manifest: &package::Manifest, args: &[&str], source: Arc<dyn SceneSource>, permitted: bool) -> Run {
    run_with(root, manifest, args, source, permitted, quick_limits(), Arc::new(AtomicBool::new(false)), false)
}

fn failure(run: &Run) -> (FailureKind, String) {
    let failure = run.result.failure.clone().unwrap_or_else(|| panic!("expected a failure, got {:?}", run.result));
    (failure.kind, failure.message)
}

#[test]
fn reads_the_scene_through_a_real_plugin_and_matches_the_expected_values() {
    let manifest = read_manifest(3);
    let (base, root) = installed("job-ok", &manifest);
    let fake = Arc::new(Fake::new());
    let run = run(&root, &manifest, &[], fake.clone(), true);

    assert_eq!(run.result.outcome, Outcome::Done, "{:?}", run.result);
    assert!(run.gone, "no process left");
    let summary = run.result.summary.clone().expect("summary");
    assert_eq!(summary.status, "partial", "beta.10 has no meshes");
    assert_eq!(summary.code, None);
    assert!(summary.code_known);
    assert!(summary.warnings.iter().any(|w| w.code == codes::GEOMETRY_UNAVAILABLE), "{summary:?}");
    assert_eq!(run.result.scene_revision, Some(1));
    assert_eq!(run.result.stale, Some(false));
    assert_eq!(fake.calls.load(Ordering::SeqCst), 2, "scene, then the fingerprint at the end");
    assert!(!run.progress.is_empty());

    // The plugin's own result: the in-scope models (scope all, no hidden ones)
    // with the values of expected_values.json.
    let result_id = summary.result_id.expect("result id");
    let written: Value = serde_json::from_slice(
        &std::fs::read(base.join("plugin-data").join(PLUGIN).join("results").join(format!("{result_id}.json")))
            .expect("result file"),
    )
    .expect("result json");
    assert_eq!(written["hostSessionId"], json!(bridge::host_session_id()));
    let expected = read_data("expected_values.json");
    let expected_models = expected["models"].as_object().expect("models");
    let written_models = written["models"].as_object().expect("written models");
    let visible: Vec<&String> = expected_models
        .iter()
        .filter(|(_, model)| model["visible"] == json!(true))
        .map(|(id, _)| id)
        .collect();
    assert_eq!(written_models.keys().collect::<Vec<_>>(), visible, "hidden models are left out");
    assert_eq!(summary.models_total, Some(visible.len() as u64));
    for id in visible {
        assert_eq!(written_models[id]["triangleCount"], expected_models[id]["triangleCount"], "{id}");
        assert_eq!(written_models[id]["visible"], json!(true), "{id}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn permission_off_never_asks_the_ui() {
    let manifest = read_manifest(3);
    let (base, root) = installed("job-off", &manifest);
    let fake = Arc::new(Fake::new());
    let run = run(&root, &manifest, &[], fake.clone(), false);
    assert_eq!(run.result.outcome, Outcome::Done, "{:?}", run.result);
    let summary = run.result.summary.clone().expect("summary");
    assert_eq!((summary.status.as_str(), summary.code.as_deref()), ("failed", Some(codes::NOT_PERMITTED)));
    assert_eq!(run.result.scene_revision, None);
    assert_eq!(run.result.stale, None, "revision null is not checked");
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    assert!(run.gone);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_crash_a_hang_and_a_plugin_that_reads_nothing_end_without_a_process() {
    let manifest = read_manifest(3);
    let (base, root) = installed("job-faults", &manifest);

    let crash = run(&root, &manifest, &["--misbehave", "crash"], Arc::new(Fake::new()), true);
    assert_eq!(failure(&crash).0, FailureKind::Crash, "{:?}", crash.result);
    assert!(crash.gone);

    let mut limits = quick_limits();
    limits.job = Duration::from_secs(3);
    let hang = run_with(&root, &manifest, &["--misbehave", "hang"], Arc::new(Fake::new()), true, limits, Arc::new(AtomicBool::new(false)), false);
    assert_eq!(failure(&hang).0, FailureKind::Timeout, "{:?}", hang.result);
    assert!(hang.gone && hang.elapsed < Duration::from_secs(10), "{:?}", hang.elapsed);

    let mut limits = quick_limits();
    limits.handshake = Duration::from_secs(2);
    let deaf = run_with(&root, &manifest, &["--misbehave", "no-stdin"], Arc::new(Fake::new()), true, limits, Arc::new(AtomicBool::new(false)), false);
    assert_eq!(failure(&deaf).0, FailureKind::Timeout, "{:?}", deaf.result);
    assert!(deaf.gone && deaf.elapsed < Duration::from_secs(8));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_write_to_a_plugin_that_does_not_read_has_a_deadline() {
    let manifest = read_manifest(3);
    let (base, root) = installed("job-deaf-write", &manifest);
    runtime::TEST_ARGS.with(|slot| *slot.borrow_mut() = vec!["--misbehave".into(), "no-stdin".into()]);
    let mut process = Process::spawn(&root, PLUGIN, &manifest).expect("spawn");
    runtime::TEST_ARGS.with(|slot| slot.borrow_mut().clear());
    let started = Instant::now();
    let error = process
        .writer
        .send_json(vec![b' '; 16 * 1024 * 1024], Duration::from_secs(1))
        .expect_err("pipe full");
    assert_eq!(error.0, FailureKind::NotReading, "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
    let (_, gone) = process.close(false);
    assert!(gone);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn protocol_faults_are_named() {
    let manifest = read_manifest(3);
    let (base, root) = installed("job-protocol", &manifest);

    // The fake answers slowly, so the second request is in while the first is open.
    let mut slow = Fake::new();
    slow.delay = Duration::from_millis(400);
    let second = run(&root, &manifest, &["--misbehave", "second-request"], Arc::new(slow), true);
    let (kind, message) = failure(&second);
    assert_eq!(kind, FailureKind::Protocol);
    assert!(message.contains("only one open request"), "{message}");
    assert!(second.gone);

    let early = run(&root, &manifest, &["--misbehave", "ask-unsolicited"], Arc::new(Fake::new()), true);
    let (kind, message) = failure(&early);
    assert_eq!(kind, FailureKind::Protocol);
    assert!(message.contains("before the job"), "{message}");
    assert!(early.gone);

    let double = run(&root, &manifest, &["--misbehave", "double-done"], Arc::new(Fake::new()), true);
    let (kind, message) = failure(&double);
    assert_eq!(kind, FailureKind::Protocol);
    assert!(message.contains("second jobDone"), "{message}");
    assert!(double.gone);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_wrong_contract_version_and_a_mesh_request_get_read_errors() {
    let reply: Value = serde_json::from_slice(
        &contract_mismatch(7, sdk::read::SCENE_READ_CONTRACT, 2, sdk::read::SCENE_READ_CONTRACT).expect("mismatch"),
    )
    .expect("json");
    assert_eq!(reply["type"], "readError");
    assert_eq!(reply["id"], 7);
    assert_eq!(reply["code"], codes::UNSUPPORTED_CONTRACT_VERSION);
    assert_eq!(reply["supportedVersions"], json!([1]));
    assert!(contract_mismatch(7, "raycraft.other", 1, sdk::read::SCENE_READ_CONTRACT).is_some());
    assert!(contract_mismatch(7, sdk::read::SCENE_READ_CONTRACT, 1, sdk::read::SCENE_READ_CONTRACT).is_none());

    let mesh: Value = serde_json::from_slice(&read_error_json(9, sdk::read::MESH_READ_CONTRACT,
        codes::NOT_PERMITTED, "Reading model meshes is turned off.", false)).unwrap();
    assert_eq!((mesh["type"].as_str(), mesh["id"].as_u64(), mesh["code"].as_str()), (Some("readError"), Some(9), Some(codes::NOT_PERMITTED)));
}

#[test]
fn protocols_outside_jobs_are_refused_before_a_process_starts() {
    let root = temp_dir("job-refused");
    for (proto, needle) in [(4, "protocol 4"), (2, "no jobs"), (1, "protocol 1")] {
        let run = run(&root, &read_manifest(proto), &[], Arc::new(Fake::new()), true);
        let (kind, message) = failure(&run);
        assert_eq!(kind, FailureKind::Refused, "proto {proto}");
        assert!(message.contains(needle), "{message}");
    }
    let mut needs_meshes = read_manifest(3);
    needs_meshes.capabilities.push(package::Capability::MeshRead);
    needs_meshes.host_api = Some(3);
    let (kind, message) = failure(&run(&root, &needs_meshes, &[], Arc::new(Fake::new()), true));
    assert_eq!(kind, FailureKind::Refused);
    assert!(message.contains("hostApi 3"), "{message}");
    let mut no_read = read_manifest(3);
    no_read.capabilities = vec![package::Capability::NetworkOperations];
    assert_eq!(failure(&run(&root, &no_read, &[], Arc::new(Fake::new()), true)).0, FailureKind::Refused);
    let _ = std::fs::remove_dir_all(&root);
}

/// A plugin that asks outside a job, in an import session: a protocol error
/// at once, no hang, for protocol 2 and 3 alike.
#[test]
fn a_request_in_an_import_session_is_a_protocol_error() {
    for proto in [2, 3] {
        let mut manifest = read_manifest(proto);
        manifest.capabilities = vec![package::Capability::FileType];
        if proto == 3 {
            manifest.capabilities.push(package::Capability::SceneRead);
        }
        let (base, root) = installed(&format!("import-asks-{proto}"), &manifest);
        runtime::TEST_ARGS.with(|slot| *slot.borrow_mut() = vec!["--misbehave".into(), "ask-unsolicited".into()]);
        let started = Instant::now();
        let error = runtime::import_with_plugin(&root, PLUGIN, &manifest, "a.echo", b"x").expect_err("refused");
        runtime::TEST_ARGS.with(|slot| slot.borrow_mut().clear());
        assert!(error.contains("unexpected import message"), "proto {proto}: {error}");
        assert!(started.elapsed() < Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&base);
    }
}

/// The renderer side through the real bridge: nobody answers, so the plugin
/// gets `internal` and reports a failed job.
#[test]
fn a_silent_ui_gives_internal_and_the_job_still_ends() {
    struct Silent(Arc<SceneBridge>);
    impl SceneSource for Silent {
        fn snapshot(&self, job: &str, want: Want, timeout: Duration) -> Result<Snapshot, SourceError> {
            self.0.ask(job, want, timeout, &|_| Ok(()))
        }
    }
    let manifest = read_manifest(3);
    let (base, root) = installed("job-silent-ui", &manifest);
    let bridge = Arc::new(SceneBridge::new());
    let mut limits = quick_limits();
    limits.scene_read = Duration::from_secs(1);
    let run = run_with(&root, &manifest, &[], Arc::new(Silent(bridge.clone())), true, limits, Arc::new(AtomicBool::new(false)), false);
    assert_eq!(run.result.outcome, Outcome::Done, "{:?}", run.result);
    let summary = run.result.summary.clone().expect("summary");
    assert_eq!((summary.status.as_str(), summary.code.as_deref()), ("failed", Some(codes::INTERNAL)));
    assert_eq!(run.result.stale, None);
    assert_eq!(bridge.pending_count(), 0);
    assert!(run.gone && run.elapsed < Duration::from_secs(8));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn cancel_is_confirmed_or_ends_the_process_after_the_grace() {
    let manifest = read_manifest(3);
    let (base, root) = installed("job-cancel", &manifest);

    let clean = run_with(&root, &manifest, &["--slow-ms", "400"], Arc::new(Fake::new()), true, quick_limits(), Arc::new(AtomicBool::new(false)), true);
    assert_eq!(clean.result.outcome, Outcome::Cancelled, "{:?}", clean.result);
    assert!(clean.gone);

    let cancel = Arc::new(AtomicBool::new(false));
    let trigger = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        trigger.store(true, Ordering::SeqCst);
    });
    let stuck = run_with(&root, &manifest, &["--misbehave", "hang"], Arc::new(Fake::new()), true, quick_limits(), cancel, false);
    assert_eq!(stuck.result.outcome, Outcome::Cancelled, "{:?}", stuck.result);
    assert!(stuck.gone);
    assert!(stuck.elapsed < Duration::from_secs(8), "{:?}", stuck.elapsed);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_changed_scene_marks_the_result_stale() {
    let manifest = read_manifest(3);
    let (base, root) = installed("job-stale", &manifest);
    let fake = Fake::new();
    *fake.fingerprints.lock().unwrap() = vec!["fp-a", "fp-b"];
    let run = run(&root, &manifest, &[], Arc::new(fake), true);
    assert_eq!(run.result.outcome, Outcome::Done, "{:?}", run.result);
    assert_eq!(run.result.stale, Some(true));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn only_one_job_runs_at_a_time() {
    {
        let mut active = ACTIVE.lock().unwrap();
        assert!(active.is_none());
        *active = Some(ActiveJob {
            job_id: "j-1".into(),
            plugin_id: PLUGIN.into(),
            cancel: Arc::new(AtomicBool::new(false)),
        });
    }
    assert!(!plugin_job_cancel("j-other".into()));
    assert_eq!(plugin_job_active().map(|job| job.job_id), Some("j-1".to_string()));
    assert!(plugin_job_cancel("j-1".into()));
    *ACTIVE.lock().unwrap() = None;
}

#[test]
fn the_job_params_and_the_wire_shapes_stay_fixed() {
    assert_eq!(job_params(), json!({"scope":{"kind":"all"},"includeHidden":false}));
    let hello = serde_json::to_string(&runtime::hello_with_features(&read_manifest(3), vec!["sceneRead".into()])).unwrap();
    assert_eq!(
        hello,
        format!(r#"{{"type":"hello","proto":3,"transport":"shm","appVersion":"{}","features":["sceneRead"]}}"#, env!("CARGO_PKG_VERSION"))
    );
    let result = JobResult::new("j", PLUGIN).failed(FailureKind::NotReading, "x");
    let value = serde_json::to_value(&result).unwrap();
    assert_eq!(value["outcome"], "failed");
    assert_eq!(value["failure"]["kind"], "notReading");
    assert_eq!(value["stale"], Value::Null);
    assert!(new_job_id().starts_with(bridge::host_session_id()));
}

/// A child `cmd` that, after a second, starts a long `ping` (the grandchild)
/// writing into the child's stdout. The pipe reaches end-of-file only once both
/// are gone, so the read below tells whether the grandchild survived.
#[cfg(windows)]
fn spawn_child_with_grandchild(pings: u32) -> (std::process::Child, std::process::ChildStdout) {
    let mut child = std::process::Command::new("cmd")
        .args(["/c", &format!("ping -n 2 127.0.0.1 >nul & ping -n {pings} 127.0.0.1")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("cmd starts");
    let stdout = child.stdout.take().unwrap();
    (child, stdout)
}

/// Reads until the grandchild has written, then hands back a channel that
/// reports end-of-file.
#[cfg(windows)]
fn watch_pipe(mut stdout: std::process::ChildStdout) -> std::sync::mpsc::Receiver<()> {
    use std::io::Read as _;
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (eof_tx, eof_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 256];
        let mut started = false;
        loop {
            match stdout.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(_) if !started => {
                    started = true;
                    let _ = started_tx.send(());
                }
                Ok(_) => {}
            }
        }
        let _ = eof_tx.send(());
    });
    started_rx.recv_timeout(Duration::from_secs(10)).expect("the grandchild writes");
    eof_rx
}

#[cfg(windows)]
#[test]
fn closing_raycraft_during_a_job_leaves_no_grandchild() {
    // RayCraft ending mid-job = the job handle closes without kill().
    let (mut child, stdout) = spawn_child_with_grandchild(30);
    let tree = super::tree::ProcessTree::adopt(&child).expect("job object");
    let eof = watch_pipe(stdout);
    let closed = Instant::now();
    drop(tree);
    let gone = eof.recv_timeout(Duration::from_secs(10)).is_ok();
    let _ = child.kill();
    let _ = child.wait();
    assert!(gone, "child and grandchild must end when the job handle closes");
    assert!(closed.elapsed() < Duration::from_secs(10));
    assert!(child.try_wait().unwrap().is_some(), "the child is gone");
}

#[cfg(windows)]
#[test]
fn after_a_clean_end_a_started_program_may_stay() {
    // `release` keeps the S2 rule: after jobDone only the plugin itself ends.
    let (mut child, stdout) = spawn_child_with_grandchild(4);
    let tree = super::tree::ProcessTree::adopt(&child).expect("job object");
    let eof = watch_pipe(stdout);
    tree.release();
    drop(tree);
    assert!(
        eof.recv_timeout(Duration::from_millis(1200)).is_err(),
        "the grandchild keeps running after release"
    );
    // It ends on its own a few seconds later; wait so no process is left.
    assert!(eof.recv_timeout(Duration::from_secs(15)).is_ok());
    let _ = child.wait();
}

#[test]
fn sdk_mesh_read_64() {
    let mut m = read_manifest(3);
    m.host_api = Some(2);
    m.capabilities.push(package::Capability::MeshRead);
    let (base,root) = installed("mesh64",&m);
    let job = run(&root,&m,&["--with-mesh","--max-chunk","64"],Arc::new(Fake::new()),true);
    assert!(job.gone);
    assert_eq!(job.result.outcome, Outcome::Done, "{:?}",job.result);
    let summary = job.result.summary.unwrap();
    assert_eq!(summary.status,"ok","{summary:?}");
    let id = summary.result_id.unwrap();
    let result:Value = serde_json::from_slice(&std::fs::read(base.join("plugin-data").join(PLUGIN)
        .join("results").join(format!("{id}.json"))).unwrap()).unwrap();
    let expected = read_data("expected_values.json");
    for id in ["m-0001-box","m-0002-openbox","m-0003-mirrored"] {
        let got = &result["models"][id];
        let want = &expected["models"][id];
        for field in ["vertexCount","triangleCount"] { assert_eq!(got[field],want[field]); }
        let near = |a:&Value,b:&Value| assert!((a.as_f64().unwrap()-b.as_f64().unwrap()).abs()<1e-4);
        near(&got["signedVolumeWorldMm3"], &want["signedVolumeWorldMm3"]);
        for axis in 0..3 {
            for edge in ["min","max"] {
                near(&got["bboxWorldMm"][edge][axis],&want["bboxWorldMm"][edge][axis]);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn oversized_header_does_not_send_bulk_and_the_job_can_retry() {
    let mut m = read_manifest(3);
    m.host_api = Some(2);
    m.capabilities.push(package::Capability::MeshRead);
    let (base,root) = installed("mesh-retry",&m);
    runtime::TEST_ARGS.with(|a| *a.borrow_mut() = vec!["--misbehave".into(),"no-stdin".into()]);
    let mut process = Process::spawn(&root,PLUGIN,&m).unwrap();
    runtime::TEST_ARGS.with(|a| a.borrow_mut().clear());
    let (tx,rx) = mpsc::channel();
    let (ack,acks) = mpsc::channel();
    process.writer = Writer{frames:Some(tx),acks};

    let fake = Arc::new(Fake::new());
    let ctx = JobContext {
        source: fake.clone(), revisions: Arc::new(Revisions::new()),
        permitted: Box::new(||true), mesh_permitted: Box::new(||true),
        cancel: Arc::new(AtomicBool::new(false)),on_progress:Box::new(|_,_|{}),limits:quick_limits(),
    };
    let spec = JobSpec::analyze();
    let mut session = Session {
        ctx:&ctx, spec:&spec, blocks:Default::default(), counts:Default::default(), scene_models:Default::default(), job_id:"retry", seq:1, cancel_sent:None, mesh_offered:false,
        served:HashMap::from([(1,"fp".to_string())]),
        models:HashMap::from([(1,HashMap::from([("large".to_string(),(7,174762))]))]),
        job_deadline:Instant::now()+Duration::from_secs(30),
    };
    let mut r = sdk::read::MeshReadRequest::new(1,"large",1,Some(64));
    let reject = |session:&mut Session,process:&mut Process,r:&sdk::read::MeshReadRequest,code:&str| {
        ack.send(Ok(())).unwrap();
        session.mesh_read(process,r,200).unwrap();
        let (kind,payload) = rx.try_recv().unwrap();
        assert_eq!(kind,sdk::FrameKind::Json);
        let err: Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(err["code"],code);
        assert_eq!(err["retryable"],false);
        assert!(err.get("limitBytes").is_none());
        assert!(rx.try_recv().is_err());
        assert_eq!(fake.calls.load(Ordering::SeqCst),0);
    };
    reject(&mut session,&mut process,&r,codes::NOT_PERMITTED);
    session.mesh_offered = true;
    r.space = Some("world".into());
    reject(&mut session, &mut process, &r, codes::INVALID_REQUEST);
    r.space = None;
    for size in [0, 63, 67_108_864] {
        r.max_chunk_bytes = Some(size);
        reject(&mut session, &mut process, &r, codes::INVALID_REQUEST);
    }
    r.max_chunk_bytes = Some(64);
    r.scene_revision = 99;
    reject(&mut session, &mut process, &r, codes::INVALID_REQUEST);
    r.scene_revision = 1;
    r.model_id = "missing".into();
    reject(&mut session, &mut process, &r, codes::UNKNOWN_MODEL);
    r.model_id = "large".into();
    reject(&mut session,&mut process,&r,codes::INVALID_REQUEST);
    r.id=2;
    r.max_chunk_bytes=Some(1048576);
    // One header plus three bulk frames.
    for _ in 0..4 { ack.send(Ok(())).unwrap(); }
    session.mesh_read(&mut process,&r,200).unwrap();
    let (_,payload) = rx.try_recv().unwrap();
    let h:sdk::read::MeshReadResult=serde_json::from_slice(&payload).unwrap();
    sdk::read::check_mesh_header(&h).unwrap();
    assert_eq!(h.bulk_bytes,2097156);
    for c in h.chunks {
        let (kind,bytes) = rx.try_recv().unwrap();
        assert_eq!(kind,sdk::FrameKind::Bulk);
        assert_eq!(bytes.len() as u64,c.byte_length);
    }
    assert!(rx.try_recv().is_err());

    // A real acknowledgement boundary after the first bulk frame. Interrupt
    // the transfer before the second chunk can leave the host.
    for cancel in [true, false] {
        let (frames, received) = mpsc::channel();
        let (confirm, acks) = mpsc::channel();
        process.writer = Writer { frames: Some(frames), acks };
        let trigger = ctx.cancel.clone();
        let reader = std::thread::spawn(move || {
            assert_eq!(received.recv().unwrap().0, sdk::FrameKind::Json);
            confirm.send(Ok(())).unwrap();
            assert_eq!(received.recv().unwrap().0, sdk::FrameKind::Bulk);
            if cancel {
                trigger.store(true, Ordering::SeqCst);
                confirm.send(Ok(())).unwrap();
            } else {
                confirm.send(Err("closed pipe".into())).unwrap();
            }
            received
        });
        r.id += 1;
        let result = session.mesh_read(&mut process, &r, 200);
        let rest = reader.join().unwrap();
        assert!(rest.try_recv().is_err());
        if cancel {
            result.unwrap();
            ctx.cancel.store(false, Ordering::SeqCst);
        } else {
            assert_eq!(result.unwrap_err().0, FailureKind::Crash);
        }
    }
    assert!(process.close(false).1);
    let _ = std::fs::remove_dir_all(&base);
}

// ------------------------------------------------- actions contract v2 ----

fn actions_field() -> Value {
    serde_json::from_slice(&std::fs::read(sdk_dir().join("examples").join("read_plugin_actions.json")).unwrap()).unwrap()
}

fn actions_manifest() -> package::Manifest {
    let mut manifest = read_manifest(3);
    manifest.actions = Some(actions_field());
    manifest
}

/// Runs `spec` and returns the run plus the blocks the UI would receive.
fn run_spec(root: &Path, manifest: &package::Manifest, args: &[&str], fake: Arc<Fake>, permitted: bool, mut spec: JobSpec) -> (Run, Vec<BlockEvent>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    spec.on_block = Box::new(move |event| sink.lock().unwrap().push(event));
    SPEC.with(|slot| *slot.borrow_mut() = Some(spec));
    let run = run(root, manifest, args, fake, permitted);
    let blocks = seen.lock().unwrap().clone();
    (run, blocks)
}

fn start(action: &str, options: Value) -> ActionStart {
    serde_json::from_value(json!({ "actionId": action, "options": options, "locale": "de" })).unwrap()
}

#[test]
fn an_action_job_offers_actions2_and_forwards_each_checked_block() {
    let manifest = actions_manifest();
    let (base, root) = installed("act-ok", &manifest);
    let fake = Arc::new(Fake::new());
    let spec = action_spec(&manifest, &start("demo.overview", json!({"limit": true, "limit-count": 5}))).unwrap();
    assert_eq!(spec.params["options"], json!({"detail": "normal", "limit": true, "limit-count": 5, "resin": null}));
    assert_eq!(spec.timeout, Some(Duration::from_secs(120)));
    let (run, blocks) = run_spec(&root, &manifest, &[], fake.clone(), true, spec);
    assert_eq!(run.result.outcome, Outcome::Done, "{:?}", run.result);
    assert!(run.gone);
    let summary = run.result.summary.clone().unwrap();
    assert_eq!(summary.status, "ok");
    assert!(summary.title.contains("Modelle"), "locale de: {}", summary.title);
    assert_eq!(run.result.blocks, Some(BlockCounts { shown: 5, hidden: 0, invalid: 0 }));
    let kinds: Vec<&str> = blocks.iter().map(|b| b.block["type"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["metrics", "findings", "table", "series", "text"]);
    assert_eq!(blocks.iter().map(|b| b.index).collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
    assert_eq!(run.result.stale, Some(false));
    let wire = serde_json::to_value(&run.result).unwrap();
    assert_eq!(wire["blocks"], json!({"shown": 5, "hidden": 0, "invalid": 0}));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn v1_jobs_keep_their_shape_also_for_a_v2_plugin() {
    // A v2 plugin started the v1 way (no actions2): the old analyze answer.
    let manifest = actions_manifest();
    let (base, root) = installed("act-v1", &manifest);
    let run = run(&root, &manifest, &[], Arc::new(Fake::new()), true);
    let summary = run.result.summary.clone().expect("summary");
    assert_eq!(summary.status, "partial");
    assert!(summary.warnings.iter().any(|w| w.code == codes::GEOMETRY_UNAVAILABLE));
    let wire = serde_json::to_value(&run.result).unwrap();
    assert!(wire.get("blocks").is_none(), "no v2 field in a v1 result");
    assert!(wire.get("failure").is_none());
    let _ = std::fs::remove_dir_all(&base);
    // A v1 manifest has no menu.
    assert_eq!(actions_view(&read_manifest(3)).state, "none");
    assert!(action_spec(&read_manifest(3), &start("demo.overview", json!({}))).is_err());
}

#[test]
fn scope_none_needs_no_read_permission_and_gets_no_scene() {
    let manifest = actions_manifest();
    let (base, root) = installed("act-none", &manifest);
    for args in [&[][..], &["--misbehave", "read-in-none"][..]] {
        let fake = Arc::new(Fake::new());
        let mut start = start("demo.notes", json!({"note": "erste\nZeile"}));
        start.attachments = json!([{ "kind": "printSettings", "printer": { "name": "P" }, "resin": {} }]);
        let spec = action_spec(&manifest, &start).unwrap();
        assert!(spec.sceneless);
        assert_eq!(spec.params["scope"], json!({"kind": "none"}));
        let (run, blocks) = run_spec(&root, &manifest, args, fake.clone(), false, spec);
        assert_eq!(run.result.outcome, Outcome::Done, "{args:?} {:?}", run.result);
        let summary = run.result.summary.clone().unwrap();
        assert_eq!((summary.status.as_str(), summary.code.as_deref()), ("ok", None), "permission off is no obstacle");
        assert_eq!(run.result.scene_revision, None);
        assert_eq!(run.result.stale, None);
        assert_eq!(fake.calls.load(Ordering::SeqCst), 0, "{args:?}: the scene source is never asked");
        assert_eq!(blocks.len(), 1);
    }
    let notes = std::fs::read_to_string(base.join("plugin-data").join(PLUGIN).join("notes.jsonl")).unwrap();
    assert_eq!(notes.lines().count(), 2);
    assert!(notes.contains("\"printer\":\"P\""), "the attachment arrived: {notes}");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_choices_job_answers_one_list() {
    let manifest = actions_manifest();
    let (base, root) = installed("act-choices", &manifest);
    let spec = choices_spec(&manifest, "demo.history", "rating", Some("en")).unwrap();
    assert_eq!(spec.timeout, Some(Duration::from_secs(15)));
    let fake = Arc::new(Fake::new());
    let (run, blocks) = run_spec(&root, &manifest, &[], fake.clone(), true, spec);
    assert_eq!(run.result.outcome, Outcome::Done, "{:?}", run.result);
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].block["type"], "choices");
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    assert!(choices_spec(&manifest, "demo.history", "nope", None).is_err());
    assert!(choices_spec(&manifest, "demo.overview", "detail", None).is_err(), "only plugin.list options");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn bad_and_unknown_blocks_are_counted_limits_end_the_job() {
    let manifest = actions_manifest();
    let (base, root) = installed("act-limits", &manifest);
    let spec = || action_spec(&manifest, &start("demo.overview", json!({}))).unwrap();
    let (run, blocks) = run_spec(&root, &manifest, &["--misbehave", "bad-block"], Arc::new(Fake::new()), true, spec());
    assert_eq!(run.result.outcome, Outcome::Done);
    assert_eq!(run.result.blocks, Some(BlockCounts { shown: 5, hidden: 0, invalid: 1 }));
    assert_eq!(blocks.len(), 5);
    let (run, _) = run_spec(&root, &manifest, &["--misbehave", "unknown-block"], Arc::new(Fake::new()), true, spec());
    assert_eq!(run.result.blocks, Some(BlockCounts { shown: 5, hidden: 1, invalid: 0 }));
    for (fault, code) in [("huge-block", "result-too-large"), ("many-blocks", "too-many-blocks")] {
        let (run, _) = run_spec(&root, &manifest, &["--misbehave", fault], Arc::new(Fake::new()), true, spec());
        assert_eq!(run.result.outcome, Outcome::Failed, "{fault}");
        let failure = run.result.failure.clone().unwrap();
        assert_eq!(failure.code.as_deref(), Some(code), "{fault}: {}", failure.message);
        assert!(run.gone);
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn starts_are_refused_before_a_process_for_bad_input() {
    let manifest = actions_manifest();
    let refused = |start: ActionStart| action_spec(&manifest, &start).err().unwrap_or_else(|| panic!("accepted"));
    assert!(refused(start("demo.overview", json!({"detail": "slow"}))).starts_with("invalid-options"));
    assert!(refused(start("demo.overview", json!({"limit": true, "limit-count": 0}))).starts_with("invalid-options"));
    assert!(refused(start("demo.nothing", json!({}))).starts_with("unknown-action"));
    let mut with_attachment = start("demo.overview", json!({}));
    with_attachment.attachments = json!([{ "kind": "printSettings", "printer": {}, "resin": {} }]);
    assert!(refused(with_attachment).starts_with("invalid-attachment"), "overview does not accept it");
    let mut bad_scope = start("demo.overview", json!({}));
    bad_scope.scope = Some(json!({"kind": "none"}));
    assert!(refused(bad_scope).starts_with("invalid-request"));
    let mut models = start("demo.overview", json!({}));
    models.scope = Some(json!({"kind": "models", "modelIds": ["m-0001-box"]}));
    assert_eq!(action_spec(&manifest, &models).unwrap().params["scope"], json!({"kind":"models","modelIds":["m-0001-box"]}));

    let mut broken = read_manifest(3);
    broken.actions = Some(json!({"contractVersion": 2, "groups": "nope"}));
    let view = actions_view(&broken);
    assert_eq!(view.state, "invalid");
    assert!(view.menu.is_none() && !view.problems.is_empty());
    assert!(action_spec(&broken, &start("demo.overview", json!({}))).unwrap_err().starts_with("actions-manifest-invalid"));
    assert!(job_block(&broken).is_none(), "a broken menu never blocks the v1 job");
}

#[test]
fn an_action_deadline_is_shorter_than_the_job_limit() {
    let manifest = actions_manifest();
    let (base, root) = installed("act-timeout", &manifest);
    let mut spec = JobSpec::analyze();
    spec.timeout = Some(Duration::from_secs(2));
    let (run, _) = run_spec(&root, &manifest, &["--misbehave", "hang"], Arc::new(Fake::new()), true, spec);
    let (kind, message) = failure(&run);
    assert_eq!(kind, FailureKind::Timeout);
    assert!(message.contains("2 s"), "{message}");
    assert!(run.elapsed < Duration::from_secs(20), "{:?}", run.elapsed);
    assert!(run.gone);
    let _ = std::fs::remove_dir_all(&base);
}

/// F10: cost of checking and serialising a full job of blocks (8 MiB in
/// 1 MiB blocks). Run with `--ignored --nocapture`; prints the times.
#[test]
#[ignore]
fn measure_block_forwarding() {
    let line = |key: usize| json!({"key": format!("l{key}"), "label": {"en": "L", "de": "L"}, "unit": "mm",
        "values": (0..20_000).map(|i| i as f64 * 0.012_345_6).collect::<Vec<_>>()});
    let block = json!({"type": "series", "id": "s", "x": {"kind": "index", "label": {"en": "i", "de": "i"}},
        "lines": (0..3).map(line).collect::<Vec<_>>()});
    let bytes = serde_json::to_vec(&block).unwrap().len();
    let started = Instant::now();
    let mut total = 0;
    for _ in 0..8 {
        assert!(matches!(sdk::actions::check_block(&block, &Default::default()), sdk::actions::BlockVerdict::Valid(_)));
        total += serde_json::to_string(&BlockEvent { job_id: "j".into(), index: 0, block: block.clone() }).unwrap().len();
    }
    let per_block = started.elapsed() / 8;
    let started = Instant::now();
    let all: Vec<Value> = (0..8).map(|_| block.clone()).collect();
    let one = serde_json::to_string(&all).unwrap().len();
    println!("F10: block {bytes} B, 8 blocks {total} B: check+serialise {per_block:?} per block; one event of {one} B: {:?}", started.elapsed());
}
