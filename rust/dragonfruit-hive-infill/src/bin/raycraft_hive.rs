// SPDX-License-Identifier: AGPL-3.0-only
// Own code (R8-2, 2026-12-25): RayCraft's hollow with hive without a window, for MCP and the API.
// Same path as the app: staged_ops hollow (staged or session) + hive_after_hollow. See NOTICE.md.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use dragonfruit_hive_infill::{hive_after_hollow, HiveRequest, HiveStageReport, HiveStatus};
use dragonfruit_mesh_repair::{io, staged_ops, HollowOptions};
use serde_json::{json, Value};

const USAGE: &str = "raycraft-hive hollow --input <stl|obj|3mf|bin> --options <json-datei|-> \
[--way staged|session] [--output <stl>] [--output-soup <bin>] [--pre-punch <stl>]";

struct Failure {
    code: &'static str,
    message: String,
}

fn fail(code: &'static str, message: impl Into<String>) -> Failure {
    Failure { code, message: message.into() }
}

struct Args {
    input: PathBuf,
    options: String,
    session: bool,
    output: Option<PathBuf>,
    output_soup: Option<PathBuf>,
    pre_punch: Option<PathBuf>,
}

fn parse_args() -> Result<Args, Failure> {
    let mut it = std::env::args().skip(1);
    if it.next().as_deref() != Some("hollow") {
        return Err(fail("usage", USAGE));
    }
    let (mut input, mut options, mut way) = (None, None, "staged".to_string());
    let (mut output, mut output_soup, mut pre_punch) = (None, None, None);
    while let Some(flag) = it.next() {
        let value = it.next().ok_or_else(|| fail("usage", format!("{flag}: Wert fehlt. {USAGE}")))?;
        match flag.as_str() {
            "--input" => input = Some(PathBuf::from(value)),
            "--options" => options = Some(value),
            "--way" => way = value,
            "--output" => output = Some(PathBuf::from(value)),
            "--output-soup" => output_soup = Some(PathBuf::from(value)),
            "--pre-punch" => pre_punch = Some(PathBuf::from(value)),
            other => return Err(fail("usage", format!("unbekannter Schalter {other}. {USAGE}"))),
        }
    }
    let session = match way.as_str() {
        "staged" => false,
        "session" => true,
        other => return Err(fail("usage", format!("--way {other}: erlaubt sind staged und session"))),
    };
    let options_path = options.ok_or_else(|| fail("usage", format!("--options fehlt. {USAGE}")))?;
    let options = if options_path == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| fail("options_unreadable", e.to_string()))?;
        s
    } else {
        std::fs::read_to_string(&options_path).map_err(|e| fail("options_unreadable", format!("{options_path}: {e}")))?
    };
    Ok(Args {
        input: input.ok_or_else(|| fail("usage", format!("--input fehlt. {USAGE}")))?,
        options,
        session,
        output,
        output_soup,
        pre_punch,
    })
}

/// The app's hollow options JSON: `HollowOptions` (checked strictly, as the CLI does) plus the
/// optional `hive` member (`cellMm`, `wallMm`, `punches` as `mesh_punch_staged` takes them).
fn parse_options(json: &str) -> Result<(HollowOptions, Option<HiveRequest>), Failure> {
    let mut value: Value = serde_json::from_str(json).map_err(|e| fail("invalid_options", format!("kein gültiges JSON: {e}")))?;
    let hive = value.as_object_mut().and_then(|o| o.remove("hive"));
    let options = staged_ops::parse_hollow_options_strict(&value.to_string()).map_err(|e| fail("invalid_options", e))?;
    let hive = match hive {
        None | Some(Value::Null) => None,
        Some(Value::Object(mut h)) => {
            if let Some(key) = h.keys().find(|k| !matches!(k.as_str(), "cellMm" | "wallMm" | "punches" | "diagnostics")) {
                return Err(fail("invalid_options", format!("hive: unbekanntes Feld '{key}'")));
            }
            if let Some(p) = h.get("punches").filter(|p| !p.is_null()) {
                staged_ops::parse_punch_options_strict(&p.to_string()).map_err(|e| fail("invalid_options", format!("hive.punches: {e}")))?;
            } else {
                h.remove("punches");
            }
            Some(serde_json::from_value::<HiveRequest>(Value::Object(h)).map_err(|e| fail("invalid_options", format!("hive: {e}")))?)
        }
        Some(_) => return Err(fail("invalid_options", "hive: ein JSON-Objekt wird erwartet")),
    };
    Ok((options, hive))
}

/// The app's message for a hive status (English), for `hint_en`.
fn hint_en(report: &HiveStageReport) -> String {
    let text = match report.status {
        HiveStatus::Applied => "Hive applied.",
        HiveStatus::NotNeeded => "No hive needed: no unsupported ceiling is wider than one hive cell.",
        HiveStatus::BlockedOpenFace => "Computed without hive: Hive is not available with an open face.",
        HiveStatus::BlockedMode => "Computed without hive: Hive is only available in the Cavity mode.",
        HiveStatus::Failed => "Computed without hive: the hive lattice could not be built.",
        HiveStatus::FilledTooMuch => {
            return format!(
                "Computed without hive: the holes reach too few hive cells, so {} % of the cavity would have been filled with resin. Move the holes or add more.",
                filled_percent(report)
            )
        }
        HiveStatus::PunchRefused => "The holes could not be punched into the hive body. Nothing was changed.",
    };
    text.to_string()
}

/// The app's message for a hive status (German, as the panel shows it).
fn hint(report: &HiveStageReport) -> String {
    let text = match report.status {
        HiveStatus::Applied => "Hive angewendet.",
        HiveStatus::NotNeeded => "Kein Hive nötig: Keine freitragende Decke ist breiter als eine Hive-Zelle.",
        HiveStatus::BlockedOpenFace => "Ohne Hive gerechnet: Hive ist mit offener Fläche nicht verfügbar.",
        HiveStatus::BlockedMode => "Ohne Hive gerechnet: Hive gibt es nur im Modus „Cavity“.",
        HiveStatus::Failed => "Ohne Hive gerechnet: Das Hive-Gitter ließ sich nicht erzeugen.",
        HiveStatus::FilledTooMuch => {
            return format!(
                "Ohne Hive gerechnet: Die Löcher erreichen zu wenige Waben, {} % des Hohlraums wären mit Harz gefüllt worden. Löcher verlegen oder weitere setzen.",
                filled_percent(report)
            )
        }
        HiveStatus::PunchRefused => "Die Löcher ließen sich nicht in den Hive-Körper stanzen. Es wurde nichts geändert.",
    };
    text.to_string()
}

/// Share of the cavity the hive would have filled, in whole percent, never below 0 (rounding).
fn filled_percent(report: &HiveStageReport) -> i64 {
    let share = if report.filled_share.is_finite() { report.filled_share.max(0.0) } else { 0.0 };
    (share * 100.0).round() as i64
}

fn run() -> Result<Value, Failure> {
    let t = Instant::now();
    let args = parse_args()?;
    let (options, hive) = parse_options(&args.options)?;
    let soup = staged_ops::soup_from_mesh_file(&args.input).map_err(|e| fail("input_unreadable", format!("{}: {e}", args.input.display())))?;
    let outcome = if args.session {
        staged_ops::hollow_session_apply(&soup, &options)
    } else {
        staged_ops::hollow_staged(&soup, &options)
    }
    .map_err(|e| fail("input_unreadable", e.to_string()))?;
    let source = match hive {
        Some(_) => Some(io::staged::load_positions_le(&soup).map_err(|e| fail("input_unreadable", e.to_string()))?),
        None => None,
    };
    let after = match source.as_ref() {
        Some(source) => hive_after_hollow(outcome, source, &options, hive.as_ref()),
        None => hive_after_hollow(outcome, &Default::default(), &options, None),
    };
    // R8-6: a refused punch is an error, not a result without holes.
    if let Some(r) = after.report.as_ref().filter(|r| r.status == HiveStatus::PunchRefused) {
        return Err(fail("punch_refused", format!("{} / {}", hint(r), hint_en(r))));
    }
    let mesh = &after.outcome.mesh;
    let mut outputs = serde_json::Map::new();
    if let Some(p) = &args.output {
        io::stl::write_binary(mesh, p).map_err(|e| fail("output_failed", format!("{}: {e}", p.display())))?;
        outputs.insert("mesh".into(), json!(p));
    }
    if let Some(p) = &args.output_soup {
        std::fs::write(p, staged_ops::soup_bytes(mesh)).map_err(|e| fail("output_failed", format!("{}: {e}", p.display())))?;
        outputs.insert("soup".into(), json!(p));
    }
    if let (Some(p), Some(pre)) = (&args.pre_punch, after.pre_punch.as_ref()) {
        io::stl::write_binary(pre, p).map_err(|e| fail("output_failed", format!("{}: {e}", p.display())))?;
        outputs.insert("prePunch".into(), json!(p));
    }
    let hive_json = match &after.report {
        Some(r) => {
            let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
            v["hinweis"] = json!(hint(r));
            v["hint_en"] = json!(hint_en(r));
            v
        }
        None => Value::Null,
    };
    Ok(json!({
        "ok": true,
        "code": "ok",
        "way": if args.session { "session" } else { "staged" },
        "triangles": mesh.triangles.len(),
        "report": after.outcome.report,
        "hive": hive_json,
        "outputs": outputs,
        "ms": t.elapsed().as_millis() as u64,
    }))
}

fn main() -> ExitCode {
    match run() {
        Ok(v) => {
            println!("{v}");
            ExitCode::SUCCESS
        }
        Err(f) => {
            println!("{}", json!({"ok": false, "code": f.code, "message": f.message}));
            ExitCode::from(if f.code == "usage" { 64 } else { 2 })
        }
    }
}
