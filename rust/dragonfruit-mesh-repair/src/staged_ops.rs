//! Hollow and punch on a staged triangle soup, shared by the desktop app (`src-tauri`
//! `mesh_hollow_staged` / `mesh_punch_staged`) and the headless CLI (`hollow`, `punch`).
//!
//! The app hands the native side a triangle soup (little-endian `f32`, nine values per
//! triangle, see [`crate::io::staged`]) and gets a soup back. These functions are that
//! round trip, written once: parse the soup, run the pass, write the soup. The passes
//! themselves (`hollow_voxel`, `HollowSession::run`, `punch_cylinders`) are not touched
//! here, so the CLI computes exactly what the app computes for the same soup and options.
//!
//! The app parses its options leniently (serde ignores fields it does not know). A
//! headless caller gets [`parse_hollow_options_strict`] / [`parse_punch_options_strict`]
//! instead, which refuse an unknown field rather than silently drop it.

use serde::Serialize;
use serde_json::Value;

use crate::core::mesh::IndexedMesh;
use crate::hollowing::{
    hollow_voxel, punch_cylinders, DrainHoleSpec, HolePunchOptions, HolePunchOutcome,
    HolePunchSpec, HollowOptions, HollowOutcome, HollowSession,
};
use crate::io::staged::load_positions_le;
use crate::MeshRepairError;

/// A mesh as the soup bytes the app reads back (`f32` LE, nine per triangle).
pub fn soup_bytes(mesh: &IndexedMesh) -> Vec<u8> {
    let soup = mesh.to_triangle_soup();
    bytemuck::cast_slice::<f32, u8>(&soup).to_vec()
}

/// The one-shot hollow the app runs on a staged soup (`mesh_hollow_staged`, used when a
/// model is prepared for slicing and as Apply's fallback without a session).
pub fn hollow_staged(soup: &[u8], options: &HollowOptions) -> Result<HollowOutcome, MeshRepairError> {
    let mesh = load_positions_le(soup)?;
    Ok(hollow_voxel(mesh, options))
}

/// The hollow the panel's Apply runs (`mesh_hollow_session_apply`): a session opened on the
/// soup, its voxel grid built for the options' resolution and rotation, then run. The app
/// caches the session between previews; a fresh session gives the same grid.
pub fn hollow_session_apply(
    soup: &[u8],
    options: &HollowOptions,
) -> Result<HollowOutcome, MeshRepairError> {
    let mesh = load_positions_le(soup)?;
    let session = HollowSession::with_rotation(mesh, options.voxel_resolution, options.rotation_quat);
    Ok(session.run(options))
}

/// The hole punch the app runs on a staged soup (`mesh_punch_staged`).
pub fn punch_staged(
    soup: &[u8],
    options: &HolePunchOptions,
) -> Result<HolePunchOutcome, MeshRepairError> {
    let mesh = load_positions_le(soup)?;
    Ok(punch_cylinders(mesh, options))
}

/// Fields a headless caller may name that the hollow pass does not know yet. Each is
/// refused with its own message instead of the generic "unknown field". Once
/// `HollowOptions` gains the field, it is a known key and is accepted without a change
/// here (the known keys are read from `HollowOptions` itself).
pub const RESERVED_HOLLOW_FIELDS: &[(&str, &str)] = &[(
    "hive",
    "Feld 'hive' (Hive unter breiten Decken): gibt es in diesem Werkzeug nicht. Hive rechnen \
     die App (Aushöhlen, Modus Cavity) und das eigene AGPL-Programm raycraft-hive \
     (rust/dragonfruit-hive-infill); ohne Fenster über modell_aushoehlen mit hive=true.",
)];

/// The camelCase keys a value of `T` serializes to: the fields serde accepts.
fn known_keys<T: Serialize>(sample: &T) -> Vec<String> {
    match serde_json::to_value(sample) {
        Ok(Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

fn check_keys(
    value: &Value,
    known: &[String],
    reserved: &[(&str, &str)],
    context: &str,
) -> Result<(), String> {
    let Value::Object(map) = value else {
        return Err(format!("{context}: ein JSON-Objekt wird erwartet"));
    };
    for key in map.keys() {
        if known.iter().any(|k| k == key) {
            continue;
        }
        if let Some((_, message)) = reserved.iter().find(|(name, _)| name == key) {
            return Err(format!("{context}: {message}"));
        }
        let mut allowed: Vec<&str> = known.iter().map(String::as_str).collect();
        allowed.sort_unstable();
        return Err(format!(
            "{context}: unbekanntes Feld '{key}'. Erlaubt sind: {}",
            allowed.join(", ")
        ));
    }
    Ok(())
}

fn sample_drain_hole() -> DrainHoleSpec {
    DrainHoleSpec {
        center_norm: [0.5; 3],
        radius_mm: 1.0,
        direction: Some([0.0, 0.0, 1.0]),
        length_mm: Some(1.0),
    }
}

fn sample_punch() -> HolePunchSpec {
    HolePunchSpec {
        center_norm: [0.5; 3],
        radius_mm: 1.0,
        radius_y_mm: Some(1.0),
        direction: Some([0.0, 0.0, 1.0]),
        length_mm: Some(1.0),
    }
}

fn parse_json(json: &str, context: &str) -> Result<Value, String> {
    if json.trim().is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    serde_json::from_str(json).map_err(|e| format!("{context}: kein gültiges JSON: {e}"))
}

/// Hollow options for a headless caller: the same JSON the app sends to
/// `mesh_hollow_staged` (camelCase `HollowOptions`), missing fields take the same
/// defaults, but an unknown field is an error.
pub fn parse_hollow_options_strict(json: &str) -> Result<HollowOptions, String> {
    const CONTEXT: &str = "Aushöhl-Optionen";
    let value = parse_json(json, CONTEXT)?;
    check_keys(&value, &known_keys(&HollowOptions::default()), RESERVED_HOLLOW_FIELDS, CONTEXT)?;
    if let Some(Value::Array(holes)) = value.get("drainHoles") {
        let known = known_keys(&sample_drain_hole());
        for (i, hole) in holes.iter().enumerate() {
            check_keys(hole, &known, &[], &format!("{CONTEXT}: drainHoles[{i}]"))?;
        }
    }
    serde_json::from_value(value).map_err(|e| format!("{CONTEXT}: {e}"))
}

/// Punch options for a headless caller: the JSON the app sends to `mesh_punch_staged`
/// (`{ "punches": [ { centerNorm, radiusMm, radiusYMm?, direction?, lengthMm? } ] }`),
/// with unknown fields refused.
pub fn parse_punch_options_strict(json: &str) -> Result<HolePunchOptions, String> {
    const CONTEXT: &str = "Stanz-Optionen";
    let value = parse_json(json, CONTEXT)?;
    check_keys(&value, &known_keys(&HolePunchOptions::default()), &[], CONTEXT)?;
    if let Some(Value::Array(punches)) = value.get("punches") {
        let known = known_keys(&sample_punch());
        for (i, punch) in punches.iter().enumerate() {
            check_keys(punch, &known, &[], &format!("{CONTEXT}: punches[{i}]"))?;
        }
    }
    serde_json::from_value(value).map_err(|e| format!("{CONTEXT}: {e}"))
}

/// The triangle soup of a binary STL in file order, without welding: what a soup of the
/// file's triangles looks like before any app-side processing. ASCII STL and other formats
/// go through the regular loader and come back as its soup.
pub fn soup_from_mesh_file(path: &std::path::Path) -> Result<Vec<u8>, MeshRepairError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "bin" || ext == "f32" {
        let bytes = std::fs::read(path)?;
        // Validates alignment and the nine-floats rule.
        load_positions_le(&bytes)?;
        return Ok(bytes);
    }
    if ext == "stl" {
        let bytes = std::fs::read(path)?;
        if bytes.len() >= 84 {
            let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
            if count > 0 && 84 + count * 50 == bytes.len() {
                let mut out = Vec::with_capacity(count * 36);
                for t in 0..count {
                    let at = 84 + t * 50 + 12;
                    out.extend_from_slice(&bytes[at..at + 36]);
                }
                return Ok(out);
            }
        }
    }
    let mesh = crate::io::load_mesh_from_path(path)?;
    Ok(soup_bytes(&mesh))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_hollow_options_accept_the_app_payload() {
        let json = r#"{"mode":"shell_open_face","voxelResolution":69,"shellThicknessMm":2,
            "blockedVoxelIndices":[],"infillMode":"lattice","infillCellMm":4.2426,
            "infillBeamRadiusMm":0.35,"openFace":"y_min","drainHoles":[],
            "previewCavityOnly":false,"smoothInternalSurfaces":true,"internalChamferPasses":2,
            "rotationQuat":[0,0,0,1]}"#;
        let options = parse_hollow_options_strict(json).expect("app payload");
        assert_eq!(options.voxel_resolution, 69);
    }

    #[test]
    fn strict_hollow_options_refuse_unknown_and_reserved_fields() {
        let err = parse_hollow_options_strict(r#"{"shellThickness":2}"#).unwrap_err();
        assert!(err.contains("unbekanntes Feld 'shellThickness'"), "{err}");
        let err = parse_hollow_options_strict(r#"{"hive":{"cellMm":12}}"#).unwrap_err();
        assert!(err.contains("raycraft-hive"), "{err}");
        let err =
            parse_hollow_options_strict(r#"{"drainHoles":[{"centerNorm":[0,0,0],"radiusMm":1,"x":1}]}"#)
                .unwrap_err();
        assert!(err.contains("drainHoles[0]"), "{err}");
        assert!(parse_hollow_options_strict("[]").is_err());
    }

    #[test]
    fn strict_punch_options_refuse_unknown_fields() {
        let ok = parse_punch_options_strict(
            r#"{"punches":[{"centerNorm":[0.5,0.5,0],"radiusMm":1,"direction":[0,0,1],"lengthMm":5}]}"#,
        )
        .expect("valid");
        assert_eq!(ok.punches.len(), 1);
        let err = parse_punch_options_strict(r#"{"punches":[{"centerNorm":[0,0,0],"radiusMm":1,"depthMm":3}]}"#)
            .unwrap_err();
        assert!(err.contains("'depthMm'"), "{err}");
    }

    #[test]
    fn staged_and_session_hollow_agree_on_a_cube() {
        let mut soup = Vec::<f32>::new();
        let p = |x: f32, y: f32, z: f32| [x * 20.0, y * 20.0, z * 20.0];
        let quads = [
            [p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)],
            [p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)],
            [p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)],
            [p(1., 1., 0.), p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.)],
            [p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)],
            [p(0., 1., 0.), p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.)],
        ];
        for [a, b, c, d] in quads {
            for v in [a, b, c, a, c, d] {
                soup.extend_from_slice(&v);
            }
        }
        let bytes = bytemuck::cast_slice::<f32, u8>(&soup).to_vec();
        let options = HollowOptions { voxel_resolution: 32, ..HollowOptions::default() };
        let staged = hollow_staged(&bytes, &options).expect("staged");
        let session = hollow_session_apply(&bytes, &options).expect("session");
        assert!(staged.report.removed_voxels > 0);
        assert_eq!(soup_bytes(&staged.mesh), soup_bytes(&session.mesh));
    }
}
