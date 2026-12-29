//! RayCraft test host for protocol 3 / read contract v1.
//!
//! Starts ANY plugin executable (with or without this SDK), plays the example
//! scene and meshes to it, can trigger the fault cases of the beta.10 test
//! table and prints plain results plus an exit code (0 passed, 1 failed,
//! 2 could not run). It speaks raw JSON frames, so it checks the wire, not the
//! SDK's types. By default it offers only what beta.10 can (`sceneRead`);
//! `--mesh-read` also serves meshes (RayCraft: beta.12).
//!
//! ```text
//! test_host --plugin <exe> [--mesh-read] [--fault <name>] [--suite [--suite-confirm]]
//!           [--data <dir>] [--expect <expected_values.json>] [--scope all|plates:a,b|models:a,b|<other>]
//!           [--include-hidden] [--proto 2|3|4] [--transport pipe|shm]
//!           [--expect-outcome <outcome>] [--job-timeout-s N] [--handshake-timeout-s N]
//!           [--ui-delay-ms N] [--work <dir>] [--mesh-transform] [--print-settings] [-- <plugin args>]
//! ```
//! Actions contract v2: `--actions <actions.json>` (the manifest field) also
//! offers `actions2`; `--action <id> [--options <json>] [--locale de|en]`
//! runs one action instead of `analyze`, `--choices <action>:<option>` one
//! choices job. With `--suite` every visible action (default options) and every
//! `plugin.list` option run after the faults. A required `plugin.list` option
//! without default takes the first entry its choices job lists; an empty list
//! skips the action (with the reason), as do actions with `confirm` unless
//! `--suite-confirm` is given. Blocks are checked like RayCraft checks them.
//!
//! Wire = RayCraft: the mesh header comes from the SDK's `mesh_read_header`
//! (the function RayCraft sends with), so it has no `transform`; positions are
//! model space and the scene model's `transform` places them. `--mesh-transform`
//! adds the optional field (the suite runs `none` once with it). Choices params
//! come from `choices_params`, action params from `action_params`.
//! `--print-settings` attaches `printSettings` to an action that accepts it;
//! the suite runs such actions once without and once with it.
//!
//! Plugin data: every run gets its own empty `DF_PLUGIN_DATA`
//! (`<work>/testhost-plugin-data`, emptied before the run). The test host
//! refuses a `--work` inside a RayCraft data folder and never empties a folder
//! it did not create (marker `.raycraft-testhost`), so real plugin data is never used.
//!
//! Faults: none, permission-off, no-scene, ui-timeout, contract-v2, scene-changed,
//! cancel, cancel-after-read, proto4, proto2.
//! Outcomes: done, cancelled, refused-protocol, ready-ok, crash, timeout, violation.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use dragonfruit_plugin_sdk::frame::{read_frame, write_frame, Frame, FrameKind};
use dragonfruit_plugin_sdk::actions::{self, check_block, BlockBudget, BlockContext, BlockVerdict, Menu};
use dragonfruit_plugin_sdk::read::{check_job_done_with, limits, mesh_read_header, MeshReadRequest};
use dragonfruit_plugin_sdk::sha256::sha256_hex;
use serde_json::{json, Value};

const FAULTS: [&str; 10] = [
    "none", "permission-off", "no-scene", "ui-timeout", "contract-v2", "scene-changed", "cancel",
    "cancel-after-read", "proto4", "proto2",
];
const JOB_ID: u64 = 7;
/// Marks a work dir as the test host's own; only such dirs are emptied.
const WORK_MARKER: &str = ".raycraft-testhost";
/// `DF_PLUGIN_DATA` of a run, inside its work dir.
const DATA_SUBDIR: &str = "testhost-plugin-data";

/// A fresh, empty plugin data dir for one run, inside the test host's own work dir.
fn fresh_data_dir(work: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(work).map_err(|e| format!("Arbeitsordner '{}': {e}", work.display()))?;
    let work = work.canonicalize().map_err(|e| format!("Arbeitsordner '{}': {e}", work.display()))?;
    for dir in work.ancestors() {
        let named = dir.file_name().is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("io.github.hellraicer.raycraft"));
        if named || dir.join("plugins-sideloaded").is_dir() {
            return Err(format!("--work '{}' liegt in einem RayCraft-Datenordner; der Test-Host nimmt nie echte Plugin-Daten", work.display()));
        }
    }
    let marker = work.join(WORK_MARKER);
    if !marker.exists() {
        // Earlier test hosts left only `plugin-data`; anything else is not ours.
        let foreign = std::fs::read_dir(&work)
            .map_err(|e| format!("Arbeitsordner '{}': {e}", work.display()))?
            .flatten()
            .any(|entry| entry.file_name() != "plugin-data");
        if foreign {
            return Err(format!("--work '{}' ist nicht leer und kein Test-Host-Ordner (ohne {WORK_MARKER}); bitte einen neuen Ordner angeben", work.display()));
        }
        std::fs::write(&marker, "RayCraft test host work dir: emptied before each run.\n").map_err(|e| format!("Markierung: {e}"))?;
    }
    let data = work.join(DATA_SUBDIR);
    if data.exists() {
        std::fs::remove_dir_all(&data).map_err(|e| format!("Datenordner '{}' leeren: {e}", data.display()))?;
    }
    std::fs::create_dir_all(&data).map_err(|e| format!("Datenordner '{}': {e}", data.display()))?;
    Ok(data)
}

/// What one run of the suite came to.
#[derive(Clone, PartialEq)]
enum Verdict {
    Passed,
    Failed,
    Skipped(String),
}

#[derive(Clone)]
struct Opts {
    plugin: PathBuf,
    plugin_args: Vec<String>,
    data: PathBuf,
    mesh: bool,
    proto: u32,
    transport: String,
    fault: String,
    expect_values: Option<PathBuf>,
    expect_outcome: Option<String>,
    params: Value,
    job_timeout: Duration,
    handshake_timeout: Duration,
    ui_delay: Duration,
    work: PathBuf,
    /// Checked menu of `--actions`; offers `actions2` when present.
    menu: Option<Menu>,
    /// `analyze`, `action` or `choices`.
    kind: String,
    action: Option<String>,
    options: Value,
    choice_option: Option<String>,
    locale: String,
    /// `--suite-confirm`: the suite also runs actions that ask first (`confirm`).
    suite_confirm: bool,
    /// `--mesh-transform`: also put the scene model's `transform` into the mesh
    /// header. Optional in the contract; RayCraft does not send it.
    mesh_transform: bool,
    /// `--print-settings`: attach `printSettings` (scene printer and resin) to
    /// an action that accepts it, as RayCraft does when the user ticks it.
    print_settings: bool,
}

impl Opts {
    fn sceneless(&self) -> bool {
        self.kind == actions::JOB_KIND_CHOICES || (self.kind == actions::JOB_KIND_ACTION && self.params["scope"]["kind"] == "none")
    }
    fn label(&self) -> String {
        match self.kind.as_str() {
            "action" => format!("action {}", self.action.as_deref().unwrap_or("?")),
            "choices" => format!("choices {}:{}", self.action.as_deref().unwrap_or("?"), self.choice_option.as_deref().unwrap_or("?")),
            _ => self.fault.clone(),
        }
    }
}

/// Builds `params` for an action or choices job, refusing like RayCraft does.
fn action_job(opts: &mut Opts) -> Result<(), String> {
    let Some(menu) = &opts.menu else { return Err("--action/--choices brauchen --actions".into()) };
    let id = opts.action.clone().unwrap_or_default();
    let action = menu.action(&id).ok_or_else(|| format!("Aktion '{id}' ist nicht im Menue (oder ausgeblendet)"))?;
    // Scope: none for sceneless actions, else --scope (default all) when the action allows it.
    let wanted = opts.params["scope"]["kind"].as_str().unwrap_or("all").to_string();
    let scope = if action.sceneless() {
        json!({"kind":"none"})
    } else if action.scopes.contains(&wanted) {
        opts.params["scope"].clone()
    } else {
        return Err(format!("Aktion '{id}' erlaubt Umfang '{wanted}' nicht ({:?})", action.scopes));
    };
    if opts.kind == actions::JOB_KIND_CHOICES {
        let option = opts.choice_option.clone().unwrap_or_default();
        let decl = action.options.iter().find(|o| o["id"] == option.as_str() && o["source"] == "plugin.list")
            .ok_or_else(|| format!("Option '{option}' ist keine plugin.list-Auswahl"))?;
        opts.params = actions::choices_params(&id, &option, &decl["listId"], &opts.locale);
        return Ok(());
    }
    let options = actions::check_options(action, &opts.options).map_err(|problems| format!("Start abgelehnt (invalid-options): {}", problems.join("; ")))?;
    opts.params = actions::action_params(&id, options, scope, false, Some(42), "testhost-session", &opts.locale, Vec::new());
    Ok(())
}

fn usage(message: &str) -> ! {
    eprintln!("FEHLER: {message}\nAufruf: test_host --plugin <exe> [--mesh-read] [--fault <{}>] [--suite [--suite-confirm]] [--mesh-transform] [--print-settings] [--expect <datei>] [-- <Plugin-Argumente>]", FAULTS.join("|"));
    std::process::exit(2)
}

fn parse() -> (Opts, bool) {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let split = all.iter().position(|a| a == "--").unwrap_or(all.len());
    let (args, rest) = all.split_at(split);
    let plugin_args = rest.iter().skip(1).cloned().collect();
    let value = |name: &str| args.iter().position(|a| a == name).map(|i| args.get(i + 1).cloned().unwrap_or_else(|| usage(&format!("{name} braucht einen Wert"))));
    let flag = |name: &str| args.iter().any(|a| a == name);
    let secs = |name: &str, default: u64| Duration::from_secs(value(name).map(|v| v.parse().unwrap_or_else(|_| usage(name))).unwrap_or(default));
    let plugin = PathBuf::from(value("--plugin").unwrap_or_else(|| usage("--plugin fehlt")));
    let fault = value("--fault").unwrap_or_else(|| "none".into());
    if !FAULTS.contains(&fault.as_str()) {
        usage(&format!("unbekannter Fall '{fault}'"));
    }
    let scope = match value("--scope").as_deref() {
        None | Some("all") => json!({"kind":"all"}),
        Some(text) => match text.split_once(':') {
            Some(("plates", ids)) => json!({"kind":"plates","plateIds":ids.split(',').collect::<Vec<_>>()}),
            Some(("models", ids)) => json!({"kind":"models","modelIds":ids.split(',').collect::<Vec<_>>()}),
            _ => json!({"kind": text}),
        },
    };
    let opts = Opts {
        plugin,
        plugin_args,
        data: value("--data").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/read_data")),
        mesh: flag("--mesh-read"),
        proto: value("--proto").map(|v| v.parse().unwrap_or_else(|_| usage("--proto"))).unwrap_or(3),
        transport: value("--transport").unwrap_or_else(|| "pipe".into()),
        fault,
        expect_values: value("--expect").map(PathBuf::from),
        expect_outcome: value("--expect-outcome"),
        params: json!({"scope": scope, "includeHidden": flag("--include-hidden")}),
        job_timeout: secs("--job-timeout-s", limits::JOB_TIMEOUT.as_secs()),
        handshake_timeout: secs("--handshake-timeout-s", 10),
        ui_delay: Duration::from_millis(value("--ui-delay-ms").map(|v| v.parse().unwrap_or_else(|_| usage("--ui-delay-ms"))).unwrap_or(15_000)),
        work: value("--work").map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap().join("testhost-work")),
        menu: value("--actions").map(|path| {
            let text = std::fs::read_to_string(&path).unwrap_or_else(|_| usage(&format!("{path} nicht lesbar")));
            let field: Value = serde_json::from_str(&text).unwrap_or_else(|_| usage("--actions ist kein JSON"));
            let caps: &[&str] = if flag("--mesh-read") { &["sceneRead", "meshRead"] } else { &["sceneRead"] };
            actions::parse_menu(&field, caps, &[actions::FEATURE_ACTIONS])
                .unwrap_or_else(|problems| usage(&format!("actions-manifest-invalid: {}", problems.join("; "))))
        }),
        kind: "analyze".into(),
        action: value("--action"),
        options: value("--options").map(|text| serde_json::from_str(&text).unwrap_or_else(|_| usage("--options ist kein JSON"))).unwrap_or(json!({})),
        choice_option: None,
        locale: value("--locale").unwrap_or_else(|| "en".into()),
        suite_confirm: flag("--suite-confirm"),
        mesh_transform: flag("--mesh-transform"),
        print_settings: flag("--print-settings"),
    };
    let mut opts = opts;
    if let Some(pair) = value("--choices") {
        let (action, option) = pair.split_once(':').unwrap_or_else(|| usage("--choices <aktion>:<option>"));
        opts.kind = actions::JOB_KIND_CHOICES.into();
        opts.action = Some(action.into());
        opts.choice_option = Some(option.into());
    } else if opts.action.is_some() {
        opts.kind = actions::JOB_KIND_ACTION.into();
    }
    if opts.kind != "analyze" {
        if let Err(error) = action_job(&mut opts) {
            usage(&error);
        }
    }
    (opts, flag("--suite"))
}

// ------------------------------------------------------------ data ----

struct Data {
    scene: Value,
    meshes: HashMap<String, (Value, Vec<u8>)>,
}

fn load(dir: &Path) -> Result<Data, String> {
    let read = |name: &str| -> Result<Value, String> {
        let text = std::fs::read_to_string(dir.join(name)).map_err(|e| format!("{name}: {e}"))?;
        serde_json::from_str(&text).map_err(|e| format!("{name}: {e}"))
    };
    let scene = read("scene_read_response.json")?;
    let mut meshes = HashMap::new();
    for index in 1.. {
        let name = format!("mesh_read_response_{index}.json");
        if !dir.join(&name).exists() {
            break;
        }
        let header = read(&name)?;
        let mut bulk = Vec::new();
        for chunk in header["chunks"].as_array().ok_or(format!("{name}: chunks"))? {
            let file = chunk["bulkFile"].as_str().ok_or(format!("{name}: bulkFile"))?;
            bulk.extend(std::fs::read(dir.join(file)).map_err(|e| format!("{file}: {e}"))?);
        }
        if header["bulkSha256"].as_str() != Some(sha256_hex(&bulk).as_str()) {
            return Err(format!("{name}: bulkSha256 passt nicht zu den Chunk-Dateien"));
        }
        meshes.insert(header["modelId"].as_str().unwrap_or("").to_string(), (header, bulk));
    }
    Ok(Data { scene, meshes })
}

// --------------------------------------------------------- process ----

enum Event {
    Frame(Frame),
    Closed,
    Broken(String),
}

struct Plugin {
    child: Child,
    events: Receiver<Event>,
    writer: Option<Sender<Vec<u8>>>,
}

impl Plugin {
    fn start(opts: &Opts, data_dir: &Path) -> Result<Self, String> {
        let mut child = Command::new(&opts.plugin)
            .args(&opts.plugin_args)
            .env("DF_PLUGIN_DATA", data_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Plugin startet nicht: {e}"))?;
        let mut stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let stdin: ChildStdin = child.stdin.take().unwrap();
        let (event_tx, events) = mpsc::channel();
        std::thread::spawn(move || loop {
            let event = match read_frame(&mut stdout) {
                Ok(Some(frame)) => Event::Frame(frame),
                Ok(None) => Event::Closed,
                Err(error) => Event::Broken(error.to_string()),
            };
            let last = !matches!(event, Event::Frame(_));
            if event_tx.send(event).is_err() || last {
                break;
            }
        });
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stderr).lines().map_while(Result::ok) {
                println!("      [plugin stderr] {line}");
            }
        });
        let (writer, frames) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut stdin = stdin;
            for bytes in frames {
                if stdin.write_all(&bytes).and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        Ok(Self { child, events, writer: Some(writer) })
    }

    fn send(&self, kind: FrameKind, payload: &[u8]) {
        let mut bytes = Vec::new();
        write_frame(&mut bytes, kind, payload).expect("frame");
        if let Some(writer) = &self.writer {
            let _ = writer.send(bytes);
        }
    }

    fn send_json(&self, value: &Value) {
        self.send(FrameKind::Json, &serde_json::to_vec(value).unwrap());
    }

    fn next(&self, timeout: Duration) -> Option<Event> {
        match self.events.recv_timeout(timeout) {
            Ok(event) => Some(event),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Event::Closed),
        }
    }

    /// shutdown, close stdin, wait 2 s, else kill. Returns the report line.
    fn finish(mut self) -> (bool, String) {
        self.send_json(&json!({"type":"shutdown"}));
        self.writer = None;
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if let Ok(Some(status)) = self.child.try_wait() {
                return (true, format!("Prozess beendet ({status}), kein Restprozess"));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        match self.child.wait() {
            Ok(_) => (true, "Prozess reagierte nicht auf shutdown; beendet (getoetet), kein Restprozess".into()),
            Err(e) => (false, format!("Prozess laesst sich nicht beenden: {e}")),
        }
    }
}

// ------------------------------------------------------------- run ----

struct Report {
    outcome: String,
    checks: Vec<(bool, String)>,
}

impl Report {
    fn check(&mut self, ok: bool, text: impl Into<String>) {
        let text = text.into();
        println!("  [{}] {text}", if ok { "ok" } else { "FEHLER" });
        self.checks.push((ok, text));
    }
    fn violation(&mut self, text: impl Into<String>) {
        self.check(false, format!("Vertragsbruch: {}", text.into()));
        if !matches!(self.outcome.as_str(), "crash" | "timeout") {
            self.outcome = "violation".into();
        }
    }
}

fn read_error(id: &Value, contract: &str, code: &str, message: &str, retryable: bool, extra: Value) -> Value {
    let mut error = json!({"type":"readError","id":id,"contract":contract,"contractVersion":1,
        "code":code,"message":message,"retryable":retryable});
    if let Value::Object(map) = extra {
        error.as_object_mut().unwrap().extend(map);
    }
    error
}

struct Session<'a> {
    opts: &'a Opts,
    data: &'a Data,
    plugin: &'a Plugin,
    report: Report,
    revision: u64,
    pending: Vec<Event>,
    cancel_sent: Option<Instant>,
    mesh_reads: u32,
    scene_reads: u32,
    progress_seen: bool,
    blocks: BlockBudget,
    shown: Vec<String>,
    /// Values of the valid `choices` block of a choices job.
    choice_values: Vec<String>,
}

impl Session<'_> {
    fn next(&mut self, timeout: Duration) -> Option<Event> {
        if !self.pending.is_empty() {
            return Some(self.pending.remove(0));
        }
        self.plugin.next(timeout)
    }

    /// Waits `time` before answering and flags a second request opened meanwhile.
    fn hold(&mut self, time: Duration) {
        let until = Instant::now() + time;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match self.plugin.next(left) {
                Some(Event::Frame(frame)) => {
                    let kind = serde_json::from_slice::<Value>(&frame.payload).ok().and_then(|v| v["type"].as_str().map(str::to_string)).unwrap_or_default();
                    if kind == "sceneRead" || kind == "meshRead" {
                        self.report.violation(format!("zweite offene Anfrage ({kind}), waehrend eine Antwort aussteht"));
                    }
                    self.pending.push(Event::Frame(frame));
                }
                Some(event) => {
                    self.pending.push(event);
                    break;
                }
                None => break,
            }
        }
    }

    fn answer_scene(&mut self, request: &Value, raw_len: usize) {
        self.scene_reads += 1;
        let id = &request["id"];
        println!("  <- sceneRead id {id}");
        self.hold(Duration::from_millis(100));
        let fault = self.opts.fault.as_str();
        let contract = "raycraft.sceneRead";
        let answer = if self.opts.sceneless() {
            // Scope none / choices: no scene data, whatever the plugin asks.
            read_error(id, contract, "not-permitted", "this job needs no scene", false, json!({}))
        } else if raw_len > limits::MAX_REQUEST_BYTES {
            read_error(id, contract, "invalid-request", "request above 64 KiB", false, json!({}))
        } else if request["contract"] != contract {
            read_error(id, contract, "invalid-request", "contract must be raycraft.sceneRead", false, json!({}))
        } else if request["contractVersion"] != 1 {
            read_error(id, contract, "unsupported-contract-version", "host serves 1..1", false, json!({"supportedVersions":[1]}))
        } else {
            match fault {
                "permission-off" => read_error(id, contract, "not-permitted", "sceneRead is switched off for this plugin", false, json!({})),
                "no-scene" => read_error(id, contract, "no-scene", "no scene is open", true, json!({})),
                "contract-v2" => read_error(id, contract, "unsupported-contract-version", "host serves 2..2", false, json!({"supportedVersions":[2]})),
                "ui-timeout" => {
                    println!("      (Test-Host: Oberflaeche antwortet nicht, warte {} ms)", self.opts.ui_delay.as_millis());
                    self.hold(self.opts.ui_delay);
                    read_error(id, contract, "internal", "the user interface did not answer in time", true, json!({}))
                }
                "cancel" => {
                    println!("  -> jobCancel {JOB_ID} (Antwort auf sceneRead bleibt aus)");
                    self.plugin.send_json(&json!({"type":"jobCancel","id":JOB_ID}));
                    self.cancel_sent = Some(Instant::now());
                    return;
                }
                _ => {
                    let mut scene = self.data.scene.clone();
                    scene["id"] = id.clone();
                    scene["sceneRevision"] = self.revision.into();
                    scene["hostSessionId"] = format!("hs-testhost-{}", std::process::id()).into();
                    scene
                }
            }
        };
        println!("  -> {} (rev {})", answer["type"].as_str().unwrap_or("?"), self.revision);
        if answer["type"] == "readError" {
            println!("      code {}", answer["code"]);
        }
        self.plugin.send_json(&answer);
        if fault == "scene-changed" && self.scene_reads == 1 && answer["type"] == "sceneReadResult" {
            self.revision += 1;
            println!("      (Test-Host: Szene geaendert, jetzt rev {})", self.revision);
        }
    }

    fn answer_mesh(&mut self, request: &Value, raw_len: usize) {
        self.mesh_reads += 1;
        let id = &request["id"];
        let model = request["modelId"].as_str().unwrap_or("");
        println!("  <- meshRead id {id} modelId {model} rev {}", request["sceneRevision"]);
        self.hold(Duration::from_millis(100));
        let contract = "raycraft.meshRead";
        let max = request.get("maxChunkBytes").and_then(Value::as_u64);
        let error = if !self.opts.mesh {
            self.report.check(false, "meshRead ohne Angebot in hello.features (beta.10 kann es nicht)");
            Some(read_error(id, contract, "not-permitted", "meshRead is not offered by this host", false, json!({})))
        } else if raw_len > limits::MAX_REQUEST_BYTES || request["contract"] != contract {
            Some(read_error(id, contract, "invalid-request", "malformed meshRead", false, json!({})))
        } else if request["contractVersion"] != 1 {
            Some(read_error(id, contract, "unsupported-contract-version", "host serves 1..1", false, json!({"supportedVersions":[1]})))
        } else if self.opts.fault == "permission-off" {
            Some(read_error(id, contract, "not-permitted", "meshRead is switched off", false, json!({})))
        } else if request.get("space").is_some_and(|space| space != "model") {
            Some(read_error(id, contract, "invalid-request", "space 'world' is not served in v1; ask for 'model'", false, json!({})))
        } else if max.is_some_and(|max| !(limits::MIN_CHUNK_BYTES..=limits::MAX_CHUNK_BYTES).contains(&max)) {
            Some(read_error(id, contract, "invalid-request", "maxChunkBytes must be 64..67108863", false, json!({})))
        } else if !self.data.meshes.contains_key(model) {
            Some(read_error(id, contract, "unknown-model", &format!("model '{model}' is not in the scene"), false, json!({})))
        } else if request["sceneRevision"].as_u64() != Some(self.revision) {
            Some(read_error(id, contract, "stale-revision", "scene changed", true, json!({"currentSceneRevision": self.revision})))
        } else {
            None
        };
        if let Some(error) = error {
            println!("  -> readError {}", error["code"]);
            self.plugin.send_json(&error);
            return;
        }
        let (template, bulk) = &self.data.meshes[model];
        let size = max.unwrap_or(limits::MAX_CHUNK_BYTES).min(limits::MAX_CHUNK_BYTES) as usize;
        let parts: Vec<&[u8]> = bulk.chunks(size).collect();
        // The header RayCraft builds (SDK `mesh_read_header`), so the wire is the same.
        let request = MeshReadRequest::new(id.as_u64().unwrap_or(0), model, self.revision, Some(size as u64));
        let number = |value: &Value| value.as_u64().unwrap_or(0);
        let mut header = match mesh_read_header(
            &request,
            number(&template["geometryRevision"]),
            number(&template["triangleCount"]),
            number(&template["positions"]["byteLength"]),
            size as u64,
        ) {
            Ok(header) => header,
            Err((code, message)) => {
                println!("  -> readError {code}");
                self.plugin.send_json(&read_error(id, contract, code, message, false, json!({})));
                return;
            }
        };
        header["id"] = id.clone();
        for (index, part) in parts.iter().enumerate() {
            header["chunks"][index]["sha256"] = sha256_hex(part).into();
        }
        header["bulkSha256"] = sha256_hex(bulk).into();
        if self.opts.mesh_transform {
            let placed = self.data.scene["models"].as_array().and_then(|models| models.iter().find(|m| m["modelId"] == model));
            header["transform"] = placed.map(|m| m["transform"].clone()).unwrap_or(Value::Null);
            println!("      (Test-Host: mit transform im Netzkopf, --mesh-transform)");
        }
        println!("  -> meshReadResult {model}: {} Bytes in {} Chunks", bulk.len(), parts.len());
        self.plugin.send_json(&header);
        for part in parts {
            self.plugin.send(FrameKind::Bulk, part);
        }
    }

    fn check_done(&mut self, done: &Value) {
        let summary = &done["summary"];
        let status = summary["status"].as_str().unwrap_or("?");
        let code = summary["code"].as_str();
        let revision = done["sceneRevision"].as_u64();
        let warnings: Vec<&str> = summary["warnings"].as_array().map(|list| list.iter().filter_map(|w| w["code"].as_str()).collect()).unwrap_or_default();
        println!("      status {status}, code {}, sceneRevision {}, Modelle {}/{}, Warnungen {:?}",
            code.unwrap_or("null"), done["sceneRevision"], summary["modelsProcessed"], summary["modelsTotal"], warnings);
        println!("      Titel: {}", summary["title"].as_str().unwrap_or(""));
        if revision.is_some() && revision != Some(self.revision) {
            println!("      RayCraft zeigt: \"veraltet\" (Ergebnis rev {}, Szene jetzt rev {})", done["sceneRevision"], self.revision);
        }
        let want_code = match self.opts.fault.as_str() {
            "permission-off" => Some("not-permitted"),
            "no-scene" => Some("no-scene"),
            "ui-timeout" => Some("internal"),
            "contract-v2" => Some("unsupported-contract-version"),
            _ => None,
        };
        if let Some(want) = want_code {
            self.report.check(status == "failed" && code == Some(want), format!("Fehlercode unveraendert weitergegeben: erwartet failed/{want}"));
            self.report.check(revision.is_none(), "sceneRevision null, weil die Szene nie gelesen wurde");
            return;
        }
        if self.opts.fault == "scene-changed" {
            if self.opts.mesh && self.mesh_reads > 0 {
                self.report.check(revision == Some(self.revision), "nach stale-revision neu gelesen: Ergebnis auf aktueller Revision");
            } else {
                self.report.check(revision == Some(self.revision - 1), "sceneRevision nennt die gelesene Revision (Host meldet veraltet)");
            }
        }
        if self.opts.kind != "analyze" {
            println!("      Bloecke angezeigt: {:?}", self.shown);
            return;
        }
        if !self.opts.mesh && status != "failed" {
            self.report.check(status == "partial" && warnings.contains(&"geometry-unavailable"),
                "ohne Netze: partial mit Warnung geometry-unavailable (Vertrag 20)");
        }
        if self.opts.mesh && self.opts.fault == "none" && self.opts.params["scope"]["kind"] == "all" {
            self.report.check(status == "ok", "mit Netzen: status ok");
        }
    }

    fn check_values(&mut self, done: &Value) {
        let Some(path) = self.opts.expect_values.clone() else { return };
        let Some(result_id) = done["summary"]["resultId"].as_str() else {
            self.report.check(false, "Werte: kein resultId im jobDone");
            return;
        };
        let file = self.opts.work.join(DATA_SUBDIR).join("results").join(format!("{result_id}.json"));
        let (Ok(result), Ok(expected)) = (std::fs::read_to_string(&file), std::fs::read_to_string(&path)) else {
            self.report.check(false, format!("Werte: {} oder {} nicht lesbar", file.display(), path.display()));
            return;
        };
        let result: Value = serde_json::from_str(&result).unwrap_or_default();
        let expected: Value = serde_json::from_str(&expected).unwrap_or_default();
        let tolerance = expected["tolerance"].as_f64().unwrap_or(1e-4);
        let (mut compared, mut wrong) = (0, Vec::new());
        for (model, values) in result["models"].as_object().into_iter().flatten() {
            let Some(want) = expected["models"].get(model) else {
                wrong.push(format!("{model}: nicht in den erwarteten Werten"));
                continue;
            };
            compare(&format!("{model}"), values, want, tolerance, &mut compared, &mut wrong);
        }
        for line in wrong.iter().take(10) {
            println!("      Abweichung: {line}");
        }
        self.report.check(compared > 0 && wrong.is_empty(), format!("Werte: {compared} verglichen (Toleranz {tolerance}), {} Abweichungen", wrong.len()));
    }
}

fn compare(path: &str, got: &Value, want: &Value, tolerance: f64, compared: &mut usize, wrong: &mut Vec<String>) {
    match (got, want) {
        (Value::Object(got), Value::Object(want)) => {
            for (key, value) in got {
                if let Some(expected) = want.get(key) {
                    compare(&format!("{path}.{key}"), value, expected, tolerance, compared, wrong);
                }
            }
        }
        (Value::Array(got), Value::Array(want)) if got.len() == want.len() => {
            for (index, (a, b)) in got.iter().zip(want).enumerate() {
                compare(&format!("{path}[{index}]"), a, b, tolerance, compared, wrong);
            }
        }
        (Value::Number(a), Value::Number(b)) => {
            *compared += 1;
            let (a, b) = (a.as_f64().unwrap_or(f64::NAN), b.as_f64().unwrap_or(f64::NAN));
            if (a - b).abs() > tolerance {
                wrong.push(format!("{path}: {a} statt {b}"));
            }
        }
        (a, b) => {
            *compared += 1;
            if a != b {
                wrong.push(format!("{path}: {a} statt {b}"));
            }
        }
    }
}

fn expected_outcome(opts: &Opts) -> Vec<String> {
    if let Some(outcome) = &opts.expect_outcome {
        return vec![outcome.clone()];
    }
    match opts.fault.as_str() {
        "cancel" => vec!["cancelled"],
        "cancel-after-read" => vec!["cancelled", "done"],
        "proto4" => vec!["refused-protocol"],
        "proto2" => vec!["ready-ok"],
        _ => vec!["done"],
    }
    .into_iter()
    .map(str::to_string)
    .collect()
}

/// One job; `.1` = the values of a valid `choices` block (choices jobs only).
fn run_once(opts: &Opts, data: &Data) -> (bool, Vec<String>) {
    let proto = match opts.fault.as_str() {
        "proto4" => 4,
        "proto2" => 2,
        _ => opts.proto,
    };
    let mut features: Vec<&str> = Vec::new();
    if proto >= 3 && !opts.sceneless() {
        features.push("sceneRead");
        if opts.mesh {
            features.push("meshRead");
        }
    }
    if proto >= 3 && opts.menu.is_some() {
        features.push(actions::FEATURE_ACTIONS);
    }
    println!("\n=== Fall '{}' | proto {proto} | Angebot: {} | Plugin: {}", opts.label(),
        if features.is_empty() { "-".to_string() } else { features.join(", ") }, opts.plugin.display());
    // Emptied by `fresh_data_dir` before the run (or the run group); never a real plugin's folder.
    let data_dir = opts.work.join(DATA_SUBDIR);
    if !data_dir.is_dir() || !opts.work.join(WORK_MARKER).exists() {
        println!("  [FEHLER] kein eigener Datenordner '{}'", data_dir.display());
        return (false, Vec::new());
    }
    println!("  Plugin-Daten (leer): {}", data_dir.display());
    let plugin = match Plugin::start(opts, &data_dir.canonicalize().unwrap_or(data_dir.clone())) {
        Ok(plugin) => plugin,
        Err(error) => {
            println!("  [FEHLER] {error}");
            return (false, Vec::new());
        }
    };
    let mut session = Session {
        opts, data, plugin: &plugin,
        report: Report { outcome: "pending".into(), checks: Vec::new() },
        revision: 42, pending: Vec::new(), cancel_sent: None, mesh_reads: 0, scene_reads: 0, progress_seen: false,
        blocks: BlockBudget::default(), shown: Vec::new(), choice_values: Vec::new(),
    };
    let mut hello = json!({"type":"hello","proto":proto,"transport":opts.transport,"appVersion":"0.4.0-beta.10+testhost"});
    if proto >= 3 {
        hello["features"] = json!(features);
    }
    println!("  -> {hello}");
    plugin.send_json(&hello);
    run_session(&mut session, proto);
    let choice_values = std::mem::take(&mut session.choice_values);
    let mut report = session.report;
    let (ok, line) = plugin.finish();
    report.check(ok, line);
    let want = expected_outcome(opts);
    let outcome_ok = want.contains(&report.outcome);
    let checks_ok = report.checks.iter().all(|(ok, _)| *ok);
    // A run that is expected to fail (crash, hang, violation) passes when the
    // host saw exactly that failure; its error lines are the evidence.
    let passed = if matches!(report.outcome.as_str(), "violation" | "crash" | "timeout") {
        outcome_ok && ok
    } else {
        outcome_ok && checks_ok
    };
    println!("ERGEBNIS: {} (Ergebnis {}, erwartet {})", if passed { "BESTANDEN" } else { "NICHT BESTANDEN" }, report.outcome, want.join(" oder "));
    (passed, choice_values)
}

fn run_session(s: &mut Session<'_>, proto: u32) {
    // Handshake.
    let ready = match s.next(s.opts.handshake_timeout) {
        None => {
            s.report.outcome = "timeout".into();
            s.report.check(false, format!("keine Antwort auf hello in {} s (liest stdin nicht oder haengt)", s.opts.handshake_timeout.as_secs()));
            return;
        }
        Some(Event::Closed) | Some(Event::Broken(_)) => {
            s.report.outcome = "crash".into();
            s.report.check(false, "Plugin endete vor ready (Absturz?)");
            return;
        }
        Some(Event::Frame(frame)) => serde_json::from_slice::<Value>(&frame.payload).unwrap_or_default(),
    };
    match ready["type"].as_str() {
        Some("error") => {
            let code = ready["code"].as_str().unwrap_or("");
            s.report.outcome = if code == "unsupported-protocol" { "refused-protocol" } else { "violation" }.into();
            s.report.check(code == "unsupported-protocol", format!("Plugin lehnt hello ab: {code} ({})", ready["message"].as_str().unwrap_or("")));
            return;
        }
        Some("ready") => {}
        _ => {
            s.report.violation(format!("erste Nachricht ist kein ready: {ready}"));
            return;
        }
    }
    let caps: Vec<&str> = ready["capabilities"].as_array().map(|list| list.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    s.report.check(ready["pluginId"].is_string() && ready["version"].is_string() && ready["formats"].is_array(),
        format!("ready: {} {}, Faehigkeiten {:?}", ready["pluginId"], ready["version"], caps));
    if proto < 3 {
        let read_caps: Vec<_> = caps.iter().filter(|c| matches!(**c, "sceneRead" | "meshRead")).collect();
        if !read_caps.is_empty() {
            s.report.violation(format!("proto-2-Sitzung nennt {read_caps:?}"));
        }
        // A protocol-2 plugin must not ask anything.
        match s.next(Duration::from_millis(800)) {
            Some(Event::Frame(frame)) => s.report.violation(format!("unaufgefordert gesendet: {}", String::from_utf8_lossy(&frame.payload))),
            Some(_) => {
                s.report.outcome = "crash".into();
                s.report.check(false, "Plugin endete nach ready");
                return;
            }
            None => {}
        }
        if s.report.outcome != "violation" {
            s.report.outcome = "ready-ok".into();
        }
        return;
    }
    if !caps.contains(&"sceneRead") {
        s.report.check(false, "ready nennt sceneRead nicht: RayCraft startet keinen Auftrag");
    }
    if caps.contains(&"meshRead") && !s.opts.mesh {
        s.report.check(false, "ready nennt meshRead: braucht hostApi 2, das beta.10 nicht annimmt (Test mit --mesh-read)");
    }
    // Nothing may be asked before the job.
    if let Some(event) = s.next(Duration::from_millis(300)) {
        if let Event::Frame(frame) = &event {
            s.report.violation(format!("Anfrage ausserhalb eines Auftrags: {}", String::from_utf8_lossy(&frame.payload)));
            return;
        }
        s.pending.push(event);
    }
    let mut params = s.opts.params.clone();
    let accepts = s.opts.menu.as_ref().zip(s.opts.action.as_deref()).and_then(|(menu, id)| menu.action(id)).is_some_and(|a| a.accepts.iter().any(|k| k == "printSettings"));
    if s.opts.print_settings && s.opts.kind == actions::JOB_KIND_ACTION && accepts {
        params["attachments"] = json!([actions::print_settings_attachment(&s.data.scene)]);
        println!("  (Test-Host: Anlage printSettings aus Drucker und Harz der Szene, --print-settings)");
    }
    let job = json!({"type":"job","id":JOB_ID,"jobId":format!("testhost-{}-{}", std::process::id(), s.opts.fault),"kind":s.opts.kind,"params":params});
    println!("  -> {job}");
    s.plugin.send_json(&job);
    let deadline = Instant::now() + s.opts.job_timeout;
    let mut done: Option<Value> = None;
    loop {
        let mut left = deadline.saturating_duration_since(Instant::now());
        if let Some(sent) = s.cancel_sent {
            left = left.min((sent + limits::CANCEL_GRACE).saturating_duration_since(Instant::now()));
        }
        if done.is_some() {
            left = left.min(Duration::from_millis(300));
        }
        let event = match s.next(left) {
            Some(event) => event,
            None if done.is_some() => break,
            None if s.cancel_sent.is_some() => {
                s.report.outcome = "timeout".into();
                s.report.check(false, "kein jobCancelled innerhalb 2 s nach jobCancel (RayCraft beendet den Prozess)");
                return;
            }
            None => {
                s.report.outcome = "timeout".into();
                s.report.check(false, format!("kein jobDone innerhalb {} s (Haenger?)", s.opts.job_timeout.as_secs()));
                return;
            }
        };
        let frame = match event {
            Event::Frame(frame) => frame,
            Event::Closed | Event::Broken(_) => {
                if done.is_some() {
                    break;
                }
                if let Event::Broken(reason) = &event {
                    println!("      Leitung: {reason}");
                }
                s.report.outcome = "crash".into();
                s.report.check(false, "Plugin endete waehrend des Auftrags (Absturz)");
                return;
            }
        };
        if frame.kind == FrameKind::Bulk {
            s.report.violation("Bulk-Frame vom Plugin");
            continue;
        }
        let raw_len = frame.payload.len();
        let message: Value = match serde_json::from_slice(&frame.payload) {
            Ok(message) => message,
            Err(error) => {
                s.report.violation(format!("kein JSON: {error}"));
                return;
            }
        };
        match message["type"].as_str().unwrap_or("") {
            "progress" => {
                let ok = message["id"] == JOB_ID && message["done"].as_u64() <= message["total"].as_u64();
                if !ok {
                    s.report.violation(format!("progress falsch: {message}"));
                }
                println!("  <- progress {}/{}", message["done"], message["total"]);
                if s.opts.fault == "cancel-after-read" && s.scene_reads > 0 && s.cancel_sent.is_none() && !s.progress_seen {
                    s.progress_seen = true;
                    println!("  -> jobCancel {JOB_ID}");
                    s.plugin.send_json(&json!({"type":"jobCancel","id":JOB_ID}));
                    s.cancel_sent = Some(Instant::now());
                }
            }
            "sceneRead" if done.is_none() => s.answer_scene(&message, raw_len),
            "meshRead" if done.is_none() => s.answer_mesh(&message, raw_len),
            "sceneRead" | "meshRead" => s.report.violation("Anfrage nach jobDone"),
            "resultBlock" if done.is_some() => s.report.violation("resultBlock nach jobDone"),
            "resultBlock" if s.opts.menu.is_none() => s.report.violation("resultBlock ohne Angebot actions2"),
            "resultBlock" => {
                if let Err(code) = s.blocks.admit(raw_len) {
                    s.report.violation(format!("resultBlock: {code} ({raw_len} Bytes, {} Bloecke)", s.blocks.blocks));
                    continue;
                }
                let block = &message["block"];
                let id = block["id"].as_str().unwrap_or("");
                if message["id"] != JOB_ID || !s.blocks.claim_id(id) {
                    s.report.violation(format!("resultBlock mit falscher Auftrags-id oder doppelter Block-id '{id}'"));
                    continue;
                }
                let ctx = BlockContext {
                    model_ids: Some(s.data.scene["models"].as_array().into_iter().flatten().filter_map(|m| m["modelId"].as_str().map(str::to_string)).collect()),
                    choices_job: s.opts.kind == actions::JOB_KIND_CHOICES,
                };
                match check_block(block, &ctx) {
                    BlockVerdict::Valid(kind) => {
                        println!("  <- resultBlock {kind} '{id}' ({raw_len} Bytes)");
                        s.shown.push(format!("{kind}:{id}"));
                        if kind == "choices" {
                            s.choice_values = block["items"].as_array().into_iter().flatten()
                                .filter_map(|item| item["value"].as_str().map(str::to_string)).collect();
                        }
                    }
                    BlockVerdict::Hidden(kind) => println!("  <- resultBlock {kind} '{id}': ausgeblendet (unbekannt oder spaeterer Schritt)"),
                    BlockVerdict::Invalid(problems) => s.report.check(false, format!("resultBlock '{id}' ungueltig (invalid-block): {}", problems.join("; "))),
                }
            }
            "jobDone" => {
                println!("  <- jobDone");
                if done.is_some() {
                    s.report.violation("zweites jobDone");
                    continue;
                }
                if message["id"] != JOB_ID {
                    s.report.violation(format!("jobDone mit id {} statt {JOB_ID}", message["id"]));
                }
                let problems = check_job_done_with(&message, raw_len, s.opts.sceneless());
                for problem in &problems {
                    s.report.violation(format!("jobDone: {problem}"));
                }
                if problems.is_empty() {
                    s.report.check(true, "jobDone erfuellt den Vertrag (Pflichtfelder, Grenzen, status/code)");
                }
                if s.report.outcome != "violation" {
                    s.report.outcome = "done".into();
                }
                s.check_done(&message);
                s.check_values(&message);
                done = Some(message);
            }
            "jobCancelled" => {
                let Some(sent) = s.cancel_sent else {
                    s.report.violation("jobCancelled ohne jobCancel");
                    continue;
                };
                let took = sent.elapsed();
                println!("  <- jobCancelled nach {} ms", took.as_millis());
                s.report.check(message["id"] == JOB_ID && took <= limits::CANCEL_GRACE, "Abbruch innerhalb 2 s bestaetigt");
                if s.report.outcome != "violation" {
                    s.report.outcome = "cancelled".into();
                }
                return;
            }
            "error" => {
                s.report.outcome = "violation".into();
                s.report.check(false, format!("Plugin meldet Protokollfehler: {} {}", message["code"], message["message"]));
                return;
            }
            other => s.report.violation(format!("unbekannte Nachricht '{other}'")),
        }
    }
}

fn main() {
    let (opts, suite) = parse();
    let data = load(&opts.data).unwrap_or_else(|error| usage(&format!("Beispieldaten: {error}")));
    println!("RayCraft-Test-Host, Lesevertrag v1 (proto 3), Daten: {}", opts.data.display());
    let faults: Vec<String> = if suite { FAULTS.iter().map(|f| f.to_string()).collect() } else { vec![opts.fault.clone()] };
    let mut results: Vec<(String, Verdict)> = Vec::new();
    let fresh = |work: &Path| fresh_data_dir(work).unwrap_or_else(|error| usage(&error));
    if opts.kind != "analyze" && !suite {
        fresh(&opts.work);
        let (ok, _) = run_once(&opts, &data);
        println!("\nGESAMT: {} von 1 bestanden", ok as u8);
        std::process::exit(if ok { 0 } else { 1 });
    }
    for fault in faults {
        let mut run = opts.clone();
        run.fault = fault.clone();
        if suite {
            run.expect_outcome = None;
            if fault != "none" {
                run.expect_values = None;
            }
        }
        run.work = if suite { opts.work.join(&fault) } else { opts.work.clone() };
        fresh(&run.work);
        let (ok, _) = run_once(&run, &data);
        results.push((fault, if ok { Verdict::Passed } else { Verdict::Failed }));
    }
    // `transform` in the mesh header is optional: one extra run with it, in
    // case a later host sends it (RayCraft does not).
    if suite && opts.mesh && opts.kind == "analyze" && !opts.mesh_transform {
        let mut run = opts.clone();
        run.fault = "none".into();
        run.expect_outcome = None;
        run.mesh_transform = true;
        run.work = opts.work.join("none-transform");
        fresh(&run.work);
        println!("
=== Zusatzlauf: Netzkopf MIT transform (optional, RayCraft sendet es nicht)");
        let (ok, _) = run_once(&run, &data);
        results.push(("none +transform".into(), if ok { Verdict::Passed } else { Verdict::Failed }));
    }
    // Actions contract v2: every visible action, every plugin.list option.
    if suite {
        if let Some(menu) = &opts.menu {
            for action in menu.actions.iter().filter(|a| a.locked.is_none()) {
                let label = format!("action {}", action.id);
                if action.confirm.is_some() && !opts.suite_confirm {
                    println!("\n=== {label}: uebersprungen (fragt nach, `confirm`; nur mit --suite-confirm)");
                    results.push((label, Verdict::Skipped("fragt nach (confirm), ohne --suite-confirm".into())));
                    continue;
                }
                // One work dir per action: its choices jobs and the action share the (fresh, empty) data.
                let work = opts.work.join(format!("action-{}", action.id));
                fresh(&work);
                let mut options = serde_json::Map::new();
                let mut skip: Option<String> = None;
                for option in action.options.iter().filter(|o| o["source"] == "plugin.list") {
                    let option_id = option["id"].as_str().unwrap_or("").to_string();
                    let mut run = opts.clone();
                    run.fault = "none".into();
                    run.expect_values = None;
                    run.expect_outcome = None;
                    run.action = Some(action.id.clone());
                    run.kind = actions::JOB_KIND_CHOICES.into();
                    run.choice_option = Some(option_id.clone());
                    run.work = work.clone();
                    if let Err(error) = action_job(&mut run) {
                        println!("\n=== {} : {error}", run.label());
                        results.push((run.label(), Verdict::Failed));
                        skip.get_or_insert_with(|| format!("Liste '{option_id}' nicht abrufbar"));
                        continue;
                    }
                    let (ok, values) = run_once(&run, &data);
                    results.push((run.label(), if ok { Verdict::Passed } else { Verdict::Failed }));
                    let required = option.get("required").and_then(Value::as_bool).unwrap_or(true);
                    let has_default = option.get("default").is_some_and(|d| !d.is_null());
                    if required && !has_default {
                        match values.first() {
                            Some(first) if ok => {
                                println!("  Vorgabe fuer '{option_id}': erster Eintrag '{first}'");
                                options.insert(option_id.clone(), json!({"source": "plugin.list", "id": first}));
                            }
                            _ if ok => { skip.get_or_insert_with(|| format!("Pflichtliste '{option_id}' ist leer")); }
                            _ => { skip.get_or_insert_with(|| format!("Pflichtliste '{option_id}' fehlgeschlagen")); }
                        }
                    }
                }
                if let Some(reason) = skip {
                    println!("\n=== {label}: uebersprungen ({reason})");
                    results.push((label, Verdict::Skipped(reason)));
                    continue;
                }
                let mut run = opts.clone();
                run.fault = "none".into();
                run.expect_values = None;
                run.expect_outcome = None;
                run.action = Some(action.id.clone());
                run.options = Value::Object(options);
                run.kind = actions::JOB_KIND_ACTION.into();
                run.choice_option = None;
                run.work = work;
                if let Err(error) = action_job(&mut run) {
                    println!("\n=== {} : {error}", run.label());
                    results.push((run.label(), Verdict::Failed));
                    continue;
                }
                let (ok, _) = run_once(&run, &data);
                results.push((run.label(), if ok { Verdict::Passed } else { Verdict::Failed }));
                // An attachment is the user's choice: also run once with it.
                if action.accepts.iter().any(|kind| kind == "printSettings") && !opts.print_settings {
                    let mut with = run.clone();
                    with.print_settings = true;
                    fresh(&with.work);
                    println!("
=== {} mit Anlage printSettings", with.label());
                    let (ok, _) = run_once(&with, &data);
                    results.push((format!("{} +printSettings", with.label()), if ok { Verdict::Passed } else { Verdict::Failed }));
                }
            }
        }
    }
    let failed = results.iter().filter(|(_, v)| *v == Verdict::Failed).count();
    let skipped = results.iter().filter(|(_, v)| matches!(v, Verdict::Skipped(_))).count();
    if results.len() > 1 {
        println!("\nUEBERSICHT");
        for (name, verdict) in &results {
            let text = match verdict {
                Verdict::Passed => "bestanden".to_string(),
                Verdict::Failed => "NICHT BESTANDEN".to_string(),
                Verdict::Skipped(reason) => format!("uebersprungen: {reason}"),
            };
            println!("  {:<34} {}", name, text);
        }
    }
    println!("\nGESAMT: {} von {} bestanden, {} uebersprungen", results.len() - failed - skipped, results.len() - skipped, skipped);
    std::process::exit(if failed == 0 { 0 } else { 1 });
}
