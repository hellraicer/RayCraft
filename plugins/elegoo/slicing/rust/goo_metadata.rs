use crate::types::SliceJobV3;
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

use super::goo_types::{
    GooBuildModel, GooTimingModel, GooV5RleMode, GooV5Settings, DEFAULT_BINARY_THRESHOLD,
    DEFAULT_MACHINE_NAME, DEFAULT_MACHINE_TYPE, DEFAULT_PROFILE_NAME, GOO_FILE_VERSION,
    GOO_FILE_VERSION_V30, GOO_V30_TILT_MOTION_VALUE, GOO_V30_TWOSTAGE_RETRACT2_MM,
};

const DEFAULT_MACHINE_Z_MM: f32 = 220.0;

// Identity strings the Jupiter 2 printer validates at load (spec §16);
// anything else fails file verification on the printer.
const GOO_V5_DEFAULT_SLICER_NAME: &str = "ELEGOO SatelLite";
const GOO_V5_DEFAULT_PRINTER_NAME: &str = "ELEGOO Jupiter 2";
const GOO_V5_DEFAULT_PROFILE_NAME: &str = "Normal";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GooFormatVersion {
    V12,
    /// Same container as V12 (identical header layout, layer definitions and RLE),
    /// tagged "V3.0" as CHITUBOX/UVtools write it, plus CHITUBOX's identity and
    /// tilting conventions. See `apply_goo_v30_profile`.
    V30,
    V51,
}

pub(super) fn parse_goo_format_version_hint(value: Option<&str>) -> Option<GooFormatVersion> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }

    let normalized: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();

    match normalized.as_str() {
        "12" | "v12" | "goov12" => Some(GooFormatVersion::V12),
        "3" | "v3" | "30" | "v30" | "goov3" | "goov30" => Some(GooFormatVersion::V30),
        "5" | "v5" | "51" | "v51" | "goov5" | "goov51" => Some(GooFormatVersion::V51),
        _ => None,
    }
}

pub(super) fn parse_goo_format_version_hint_from_job(job: &SliceJobV3) -> Option<GooFormatVersion> {
    parse_goo_format_version_hint(job.format_version.as_deref())
}

pub(super) fn parse_goo_v5_settings_from_metadata(metadata_json: &str) -> GooV5Settings {
    let meta = parse_json(metadata_json);
    let goo_str = |field: &str| -> Option<String> {
        meta.as_ref()
            .and_then(|m| str_field(m, "goo", field))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    let rle_mode = goo_str("v5RleMode")
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
        .map(|s| match s {
            "binary" => GooV5RleMode::Binary,
            _ => GooV5RleMode::Vuf,
        })
        .unwrap_or(GooV5RleMode::Vuf);

    let pixel_bit_width = meta
        .as_ref()
        .and_then(|m| m.get("goo"))
        .and_then(|o| o.get("v5PixelBitWidth"))
        .and_then(Value::as_u64)
        .map(|v| v.clamp(1, 8) as u8)
        .unwrap_or(match rle_mode {
            // UVtools/the transcoder declare max_level=255 for VUF-encoded
            // content; real binary-path captures carry the templated 3.
            GooV5RleMode::Vuf => 8,
            GooV5RleMode::Binary => 3,
        });

    let profile_name = goo_str("profileName")
        .unwrap_or_else(|| GOO_V5_DEFAULT_PROFILE_NAME.to_string());

    GooV5Settings {
        rle_mode,
        pixel_bit_width,
        slicer_name: goo_str("slicerName")
            .unwrap_or_else(|| GOO_V5_DEFAULT_SLICER_NAME.to_string()),
        printer_name: goo_str("printerName")
            .unwrap_or_else(|| GOO_V5_DEFAULT_PRINTER_NAME.to_string()),
        printer_type: goo_str("printerType")
            .unwrap_or_else(|| GOO_V5_DEFAULT_PRINTER_NAME.to_string()),
        profile_name,
    }
}

pub(super) fn parse_goo_v5_settings_from_job(job: &SliceJobV3) -> GooV5Settings {
    parse_goo_v5_settings_from_metadata(&job.metadata_json)
}

fn parse_json(metadata_json: &str) -> Option<Value> {
    serde_json::from_str::<Value>(metadata_json).ok()
}

fn str_field<'a>(meta: &'a Value, obj: &str, field: &str) -> Option<&'a str> {
    meta.get(obj).and_then(|o| o.get(field)).and_then(Value::as_str)
}

pub(super) fn parse_threshold_from_metadata(metadata_json: &str) -> u8 {
    let Some(meta) = parse_json(metadata_json) else {
        return DEFAULT_BINARY_THRESHOLD;
    };

    let direct = meta
        .get("goo")
        .and_then(|v| v.get("binaryThreshold"))
        .and_then(Value::as_u64);

    let nested = meta
        .get("export")
        .and_then(|v| v.get("goo"))
        .and_then(|v| v.get("binaryThreshold"))
        .and_then(Value::as_u64);

    let material = meta
        .get("material")
        .and_then(|v| v.get("binaryThreshold"))
        .and_then(Value::as_u64);

    direct
        .or(nested)
        .or(material)
        .map(|v| v.min(255) as u8)
        .unwrap_or(DEFAULT_BINARY_THRESHOLD)
}

/// Timing for the format version the metadata itself names (`printer.formatVersion`).
#[cfg(test)]
pub(super) fn parse_timing_model_from_metadata(metadata_json: &str) -> GooTimingModel {
    let v30 = metadata_requests_v30(metadata_json);
    parse_timing_model_from_metadata_versioned(metadata_json, v30)
}

/// The GOO settings mode the job's metadata names (`goo`, then `export.goo`, then
/// `printer`; `settingsMode` before the older `mode`), trimmed and lower case.
fn settings_mode_from_meta(meta: &Value) -> Option<String> {
    let goo = meta.get("goo").and_then(Value::as_object);
    let export_goo = meta
        .get("export")
        .and_then(|v| v.get("goo"))
        .and_then(Value::as_object);
    let printer = meta.get("printer").and_then(Value::as_object);
    [goo, export_goo, printer]
        .into_iter()
        .flatten()
        .find_map(|m| {
            m.get("settingsMode")
                .and_then(Value::as_str)
                .or_else(|| m.get("mode").and_then(Value::as_str))
        })
        .map(|v| v.trim().to_ascii_lowercase())
}

/// Whether the job's metadata selects the tilting-vat settings mode.
pub(super) fn metadata_is_tilting_mode(metadata_json: &str) -> bool {
    parse_json(metadata_json)
        .and_then(|meta| settings_mode_from_meta(&meta))
        .as_deref()
        == Some("tilting")
}

/// `v30`: apply the CHITUBOX "V3.0" conventions (see `GooFormatVersion::V30`).
/// With `v30 == false` the result is the V1.2 behaviour. Two-stage retract
/// heights are derived for V1.2 and V3.0 (see `derive_twostage_retract`).
pub(super) fn parse_timing_model_from_metadata_versioned(
    metadata_json: &str,
    v30: bool,
) -> GooTimingModel {
    parse_timing_model_with_options(metadata_json, v30, None)
}

/// `v51_layer_height_mm`: `None` = V1.2/V3.0 two-stage rule (retract total =
/// lift total, RayCraft 27.12.2026). `Some(layer height)` = GOO V5.1 rule
/// (retract total = lift total minus layer height, CHITUBOX Jupiter 2 file,
/// 28.12.2026).
fn parse_timing_model_with_options(
    metadata_json: &str,
    v30: bool,
    v51_layer_height_mm: Option<f32>,
) -> GooTimingModel {
    let Some(meta) = parse_json(metadata_json) else {
        return GooTimingModel {
            normal_exposure_sec: 0.0,
            bottom_exposure_sec: 0.0,
            light_off_delay_sec: 0.0,
            bottom_light_off_delay_sec: 0.0,
            bottom_layer_count: 0,
            lift_distance_mm: 0.0,
            lift_distance2_mm: 0.0,
            lift_speed_mm_min: 0.0,
            lift_speed2_mm_min: 0.0,
            retract_distance_mm: 6.0,
            retract_distance2_mm: 0.0,
            retract_speed_mm_min: 0.0,
            retract_speed2_mm_min: 0.0,
            bottom_lift_distance_mm: 0.0,
            bottom_lift_distance2_mm: 0.0,
            bottom_lift_speed_mm_min: 0.0,
            bottom_lift_speed2_mm_min: 0.0,
            bottom_retract_distance_mm: 6.0,
            bottom_retract_distance2_mm: 0.0,
            bottom_retract_speed_mm_min: 90.0,
            bottom_retract_speed2_mm_min: 0.0,
            wait_time_before_cure_sec: 0.0,
            wait_time_after_cure_sec: 0.0,
            wait_time_after_lift_sec: 0.0,
            bottom_wait_time_before_cure_sec: 0.0,
            bottom_wait_time_after_cure_sec: 0.0,
            bottom_wait_time_after_lift_sec: 0.0,
            transition_layer_count: 0,
            light_pwm: 255,
            bottom_light_pwm: 255,
            delay_mode: 0,
        };
    };

    let material = meta.get("material").and_then(Value::as_object);
    let goo = meta.get("goo").and_then(Value::as_object);
    let export_goo = meta
        .get("export")
        .and_then(|v| v.get("goo"))
        .and_then(Value::as_object);

    let settings_mode = settings_mode_from_meta(&meta);
    let is_simple_mode = matches!(settings_mode.as_deref(), Some("simple"));
    let is_tilting_mode = matches!(settings_mode.as_deref(), Some("tilting"));
    // "twostage" (and any unknown mode) keeps every parsed field active.

    let read_f32_opt = |key: &str| -> Option<f32> {
        goo.and_then(|m| m.get(key))
            .and_then(Value::as_f64)
            .or_else(|| export_goo.and_then(|m| m.get(key)).and_then(Value::as_f64))
            .or_else(|| material.and_then(|m| m.get(key)).and_then(Value::as_f64))
            .map(|v| v as f32)
    };
    let read_f32 = |key: &str| read_f32_opt(key).unwrap_or(0.0);
    let read_u32 = |key: &str| {
        goo.and_then(|m| m.get(key))
            .and_then(Value::as_u64)
            .or_else(|| export_goo.and_then(|m| m.get(key)).and_then(Value::as_u64))
            .or_else(|| material.and_then(|m| m.get(key)).and_then(Value::as_u64))
            .unwrap_or(0) as u32
    };
    // The app files the transition count under `goo.transitionLayerCount` for GOO
    // printers (materialSettings/settings_simple.json). A job built from a CTB
    // profile carries it under `ctb` / `export.ctb` instead; fall back to those
    // only when no GOO/material value exists, so a GOO job never loses it.
    let ctb_node = meta.get("ctb").and_then(Value::as_object);
    let export_ctb = meta
        .get("export")
        .and_then(|v| v.get("ctb"))
        .and_then(Value::as_object);
    let transition_layer_count = goo
        .and_then(|m| m.get("transitionLayerCount"))
        .and_then(Value::as_u64)
        .or_else(|| export_goo.and_then(|m| m.get("transitionLayerCount")).and_then(Value::as_u64))
        .or_else(|| material.and_then(|m| m.get("transitionLayerCount")).and_then(Value::as_u64))
        .or_else(|| ctb_node.and_then(|m| m.get("transitionLayerCount")).and_then(Value::as_u64))
        .or_else(|| export_ctb.and_then(|m| m.get("transitionLayerCount")).and_then(Value::as_u64))
        .unwrap_or(0)
        .min(u16::MAX as u64) as u16;

    let light_pwm_pct = read_f32_opt("projectorPwmPercent").unwrap_or(100.0);
    let bottom_light_pwm_pct = read_f32_opt("bottomProjectorPwmPercent")
        .or_else(|| read_f32_opt("bottomLayerProjectorPwmPercent"))
        .unwrap_or(light_pwm_pct);
    let pwm_byte = |pct: f32| ((pct.clamp(0.0, 100.0) / 100.0) * 255.0).round() as u16;

    let mut timing = GooTimingModel {
        normal_exposure_sec: read_f32("normalExposureSec"),
        bottom_exposure_sec: read_f32("bottomExposureSec"),
        light_off_delay_sec: read_f32("lightOffDelaySec"),
        bottom_light_off_delay_sec: read_f32("bottomLightOffDelaySec"),
        bottom_layer_count: read_u32("bottomLayerCount"),
        lift_distance_mm: read_f32("liftDistanceMm"),
        lift_distance2_mm: read_f32("liftDistance2Mm"),
        lift_speed_mm_min: read_f32("liftSpeedMmMin"),
        lift_speed2_mm_min: read_f32("liftSpeed2MmMin"),
        retract_distance_mm: read_f32("retractDistanceMm"),
        retract_distance2_mm: read_f32("retractDistance2Mm"),
        retract_speed_mm_min: read_f32("retractSpeedMmMin"),
        retract_speed2_mm_min: read_f32("retractSpeed2MmMin"),
        bottom_lift_distance_mm: read_f32("bottomLiftDistanceMm"),
        bottom_lift_distance2_mm: read_f32("bottomLiftDistance2Mm"),
        bottom_lift_speed_mm_min: read_f32("bottomLiftSpeedMmMin"),
        bottom_lift_speed2_mm_min: read_f32("bottomLiftSpeed2MmMin"),
        bottom_retract_distance_mm: read_f32("bottomRetractDistanceMm"),
        bottom_retract_distance2_mm: read_f32("bottomRetractDistance2Mm"),
        bottom_retract_speed_mm_min: read_f32("bottomRetractSpeedMmMin"),
        bottom_retract_speed2_mm_min: read_f32("bottomRetractSpeed2MmMin"),
        wait_time_before_cure_sec: read_f32("waitTimeBeforeCureSec"),
        wait_time_after_cure_sec: read_f32("waitTimeAfterCureSec"),
        wait_time_after_lift_sec: read_f32("waitTimeAfterLiftSec"),
        bottom_wait_time_before_cure_sec: read_f32("bottomWaitTimeBeforeCureSec"),
        bottom_wait_time_after_cure_sec: read_f32("bottomWaitTimeAfterCureSec"),
        bottom_wait_time_after_lift_sec: read_f32("bottomWaitTimeAfterLiftSec"),
        transition_layer_count,
        light_pwm: pwm_byte(light_pwm_pct),
        bottom_light_pwm: pwm_byte(bottom_light_pwm_pct),
        delay_mode: 1,
    };

    let sanitize_non_negative = |value: f32| {
        if !value.is_finite() || value <= 0.0 {
            0.0
        } else {
            value
        }
    };

    timing.normal_exposure_sec = sanitize_non_negative(timing.normal_exposure_sec);
    timing.bottom_exposure_sec = sanitize_non_negative(timing.bottom_exposure_sec);
    timing.light_off_delay_sec = sanitize_non_negative(timing.light_off_delay_sec);
    timing.bottom_light_off_delay_sec = sanitize_non_negative(timing.bottom_light_off_delay_sec);
    timing.lift_distance_mm = sanitize_non_negative(timing.lift_distance_mm);
    timing.lift_distance2_mm = sanitize_non_negative(timing.lift_distance2_mm);
    timing.lift_speed_mm_min = sanitize_non_negative(timing.lift_speed_mm_min);
    timing.lift_speed2_mm_min = sanitize_non_negative(timing.lift_speed2_mm_min);
    timing.retract_distance_mm = sanitize_non_negative(timing.retract_distance_mm);
    timing.retract_distance2_mm = sanitize_non_negative(timing.retract_distance2_mm);
    timing.retract_speed_mm_min = sanitize_non_negative(timing.retract_speed_mm_min);
    timing.retract_speed2_mm_min = sanitize_non_negative(timing.retract_speed2_mm_min);
    timing.bottom_lift_distance_mm = sanitize_non_negative(timing.bottom_lift_distance_mm);
    timing.bottom_lift_distance2_mm = sanitize_non_negative(timing.bottom_lift_distance2_mm);
    timing.bottom_lift_speed_mm_min = sanitize_non_negative(timing.bottom_lift_speed_mm_min);
    timing.bottom_lift_speed2_mm_min = sanitize_non_negative(timing.bottom_lift_speed2_mm_min);
    timing.bottom_retract_distance_mm = sanitize_non_negative(timing.bottom_retract_distance_mm);
    timing.bottom_retract_distance2_mm = sanitize_non_negative(timing.bottom_retract_distance2_mm);
    timing.bottom_retract_speed_mm_min = sanitize_non_negative(timing.bottom_retract_speed_mm_min);
    timing.bottom_retract_speed2_mm_min =
        sanitize_non_negative(timing.bottom_retract_speed2_mm_min);
    timing.wait_time_before_cure_sec = sanitize_non_negative(timing.wait_time_before_cure_sec);
    timing.wait_time_after_cure_sec = sanitize_non_negative(timing.wait_time_after_cure_sec);
    timing.wait_time_after_lift_sec = sanitize_non_negative(timing.wait_time_after_lift_sec);
    timing.bottom_wait_time_before_cure_sec =
        sanitize_non_negative(timing.bottom_wait_time_before_cure_sec);
    timing.bottom_wait_time_after_cure_sec =
        sanitize_non_negative(timing.bottom_wait_time_after_cure_sec);
    timing.bottom_wait_time_after_lift_sec =
        sanitize_non_negative(timing.bottom_wait_time_after_lift_sec);

    if timing.light_pwm == 0 {
        timing.light_pwm = 255;
    }
    if timing.bottom_light_pwm == 0 {
        timing.bottom_light_pwm = 255;
    }

    if timing.retract_distance_mm <= 0.0 {
        timing.retract_distance_mm = timing.lift_distance_mm;
    }
    if timing.bottom_lift_distance_mm <= 0.0 {
        timing.bottom_lift_distance_mm = timing.lift_distance_mm;
    }
    if timing.bottom_lift_speed_mm_min <= 0.0 {
        timing.bottom_lift_speed_mm_min = timing.lift_speed_mm_min;
    }
    if timing.bottom_retract_distance_mm <= 0.0 {
        timing.bottom_retract_distance_mm = timing.bottom_lift_distance_mm;
    }
    if timing.bottom_retract_speed_mm_min <= 0.0 {
        timing.bottom_retract_speed_mm_min = timing.retract_speed_mm_min;
    }

    if let (Some(layer_height), false, false) = (v51_layer_height_mm, is_simple_mode, is_tilting_mode) {
        // GOO V5.1 two-stage (Jupiter 2). CHITUBOX writes, in the header and in
        // every layer, bottom and normal: retract total = lift total minus the
        // layer height (lift 4.5+4.5 = 9.0, retract 4.45+4.5 = 8.95 at 0.05 mm).
        // Retract 2 comes from the form (default 1.5), capped to the retract
        // total and 0 without a second retract speed; retract 1 takes the rest.
        // An explicitly set retract 1 wins as in V1.2/V3.0. Guards: never
        // negative, never more retract than lift, no travel at speed 0 when the
        // heights are derived.
        let layer_height = if layer_height.is_finite() && layer_height > 0.0 { layer_height } else { 0.0 };
        let positive = |key: &str| read_f32_opt(key).filter(|v| v.is_finite() && *v > 0.0);
        let derive = |r1_key: &str, r2_key: &str, lift_total: f32, speed1: f32, speed2: f32, r1: &mut f32, r2: &mut f32| {
            let lift_total = lift_total.max(0.0);
            let retract_total = (lift_total - layer_height).max(0.0);
            let explicit_r1 = positive(r1_key);
            let explicit_r2 = read_f32_opt(r2_key).filter(|v| v.is_finite());
            if let (Some(v), None) = (explicit_r1, explicit_r2) {
                // Only the first height given: keep it, no second stage added.
                *r1 = v.min(lift_total);
                *r2 = 0.0;
                return;
            }
            *r2 = if speed2 > 0.0 {
                explicit_r2.unwrap_or(GOO_V30_TWOSTAGE_RETRACT2_MM).clamp(0.0, retract_total)
            } else {
                0.0
            };
            match explicit_r1 {
                Some(v) => {
                    *r1 = v.min(lift_total);
                    *r2 = r2.min((lift_total - *r1).max(0.0));
                }
                None => {
                    *r1 = (retract_total - *r2).max(0.0);
                    if speed1 <= 0.0 && speed2 > 0.0 {
                        // No first retract speed: the whole retract at speed 2.
                        *r2 = retract_total;
                        *r1 = 0.0;
                    }
                }
            }
        };
        let lift_total = timing.lift_distance_mm + timing.lift_distance2_mm;
        let bottom_lift_total = timing.bottom_lift_distance_mm + timing.bottom_lift_distance2_mm;
        derive(
            "retractDistanceMm",
            "retractDistance2Mm",
            lift_total,
            timing.retract_speed_mm_min,
            timing.retract_speed2_mm_min,
            &mut timing.retract_distance_mm,
            &mut timing.retract_distance2_mm,
        );
        derive(
            "bottomRetractDistanceMm",
            "bottomRetractDistance2Mm",
            bottom_lift_total,
            timing.bottom_retract_speed_mm_min,
            timing.bottom_retract_speed2_mm_min,
            &mut timing.bottom_retract_distance_mm,
            &mut timing.bottom_retract_distance2_mm,
        );
    } else if v51_layer_height_mm.is_none() && !is_simple_mode && !is_tilting_mode {
        // Two-stage (V1.2 and V3.0): CHITUBOX (Saturn 3 Ultra, Saturn 4, Mars 5)
        // retracts the whole lift, the last part (1.5 mm, Mars 5: 2 mm) at the
        // second retract speed. When the job carries no retract heights, derive
        // them so that retract total = lift total; explicitly set heights win
        // (bottom and normal resolved separately). An explicit second height is
        // capped to the lift total and dropped without a second retract speed.
        let positive = |key: &str| read_f32_opt(key).filter(|v| v.is_finite() && *v > 0.0);
        let derive = |r1_key: &str, r2_key: &str, lift_total: f32, speed2: f32, r1: &mut f32, r2: &mut f32| {
            let explicit_r1 = positive(r1_key);
            let explicit_r2 = read_f32_opt(r2_key).is_some();
            if explicit_r1.is_some() && !explicit_r2 {
                return; // only the first height given: keep it, no second stage added
            }
            if !explicit_r2 {
                *r2 = if speed2 > 0.0 && lift_total > GOO_V30_TWOSTAGE_RETRACT2_MM {
                    GOO_V30_TWOSTAGE_RETRACT2_MM
                } else {
                    0.0
                };
            } else if speed2 <= 0.0 {
                *r2 = 0.0;
            } else {
                *r2 = r2.min(lift_total.max(0.0));
            }
            if explicit_r1.is_none() {
                let rest = lift_total - *r2;
                if rest > 0.0 {
                    *r1 = rest;
                }
            }
        };
        let lift_total = timing.lift_distance_mm + timing.lift_distance2_mm;
        let bottom_lift_total = timing.bottom_lift_distance_mm + timing.bottom_lift_distance2_mm;
        derive(
            "retractDistanceMm",
            "retractDistance2Mm",
            lift_total,
            timing.retract_speed2_mm_min,
            &mut timing.retract_distance_mm,
            &mut timing.retract_distance2_mm,
        );
        derive(
            "bottomRetractDistanceMm",
            "bottomRetractDistance2Mm",
            bottom_lift_total,
            timing.bottom_retract_speed2_mm_min,
            &mut timing.bottom_retract_distance_mm,
            &mut timing.bottom_retract_distance2_mm,
        );
    }

    if is_simple_mode {
        timing.lift_distance2_mm = 0.0;
        timing.lift_speed2_mm_min = 0.0;
        timing.retract_distance2_mm = 0.0;
        timing.retract_speed2_mm_min = 0.0;
        timing.bottom_lift_distance2_mm = 0.0;
        timing.bottom_lift_speed2_mm_min = 0.0;
        timing.bottom_retract_distance2_mm = 0.0;
        timing.bottom_retract_speed2_mm_min = 0.0;

        // Simple mode has no bottom-specific wait overrides.
        timing.bottom_wait_time_before_cure_sec = timing.wait_time_before_cure_sec;
        timing.bottom_wait_time_after_cure_sec = timing.wait_time_after_cure_sec;
        timing.bottom_wait_time_after_lift_sec = timing.wait_time_after_lift_sec;
    }

    if is_tilting_mode && v30 {
        // CHITUBOX (V3.0 reference file, Saturn 4 Ultra 16K, tilting) writes 0.05
        // into every first-stage lift/retract height and speed, bottom and normal,
        // and 0 into every second-stage field. The printer drives the tilt vat on
        // its own; these values are what its firmware is known to get from CHITUBOX.
        let v = GOO_V30_TILT_MOTION_VALUE;
        timing.lift_distance_mm = v;
        timing.lift_speed_mm_min = v;
        timing.retract_distance_mm = v;
        timing.retract_speed_mm_min = v;
        timing.bottom_lift_distance_mm = v;
        timing.bottom_lift_speed_mm_min = v;
        timing.bottom_retract_distance_mm = v;
        timing.bottom_retract_speed_mm_min = v;
        timing.lift_distance2_mm = 0.0;
        timing.lift_speed2_mm_min = 0.0;
        timing.retract_distance2_mm = 0.0;
        timing.retract_speed2_mm_min = 0.0;
        timing.bottom_lift_distance2_mm = 0.0;
        timing.bottom_lift_speed2_mm_min = 0.0;
        timing.bottom_retract_distance2_mm = 0.0;
        timing.bottom_retract_speed2_mm_min = 0.0;
    } else if is_tilting_mode {
        timing.lift_speed_mm_min = 60.0;
        timing.bottom_lift_speed_mm_min = 60.0;
        timing.retract_speed_mm_min = 150.0;
        timing.bottom_retract_speed_mm_min = 150.0;
        timing.lift_distance_mm = read_f32("layerHeightMm");
        timing.bottom_lift_distance_mm = read_f32("layerHeightMm");
        timing.bottom_retract_distance_mm = read_f32("layerHeightMm");
        timing.retract_distance_mm = read_f32("layerHeightMm");
    }

    if v30 {
        // CHITUBOX writes the same wait times for bottom and normal layers when the
        // profile has no separate bottom value; take the normal wait in that case
        // instead of writing 0.
        if read_f32_opt("bottomWaitTimeBeforeCureSec").is_none() {
            timing.bottom_wait_time_before_cure_sec = timing.wait_time_before_cure_sec;
        }
        if read_f32_opt("bottomWaitTimeAfterCureSec").is_none() {
            timing.bottom_wait_time_after_cure_sec = timing.wait_time_after_cure_sec;
        }
        if read_f32_opt("bottomWaitTimeAfterLiftSec").is_none() {
            timing.bottom_wait_time_after_lift_sec = timing.wait_time_after_lift_sec;
        }
    }

    // GOO DelayMode: 0 = light-off delay, 1 = per-stage wait times.
    timing.delay_mode = if timing.wait_time_before_cure_sec > 0.0
        || timing.wait_time_after_cure_sec > 0.0
        || timing.wait_time_after_lift_sec > 0.0
        || timing.bottom_wait_time_before_cure_sec > 0.0
        || timing.bottom_wait_time_after_cure_sec > 0.0
        || timing.bottom_wait_time_after_lift_sec > 0.0
    {
        1
    } else {
        0
    };

    timing
}

/// Build model for the format version the metadata itself names.
#[cfg(test)]
pub(super) fn parse_build_model_from_metadata(metadata_json: &str) -> GooBuildModel {
    let v30 = metadata_requests_v30(metadata_json);
    parse_build_model_from_metadata_versioned(metadata_json, v30)
}

/// True when `printer.formatVersion` in the metadata names GOO V3.0.
fn metadata_requests_v30(metadata_json: &str) -> bool {
    parse_json(metadata_json)
        .as_ref()
        .and_then(|meta| str_field(meta, "printer", "formatVersion"))
        .and_then(|v| parse_goo_format_version_hint(Some(v)))
        == Some(GooFormatVersion::V30)
}

/// CHITUBOX identity for a printer: "ELEGOO " + the profile name without a
/// variant suffix ("Saturn 4 Ultra 16K · GOO" -> "ELEGOO Saturn 4 Ultra 16K").
fn v30_machine_name(printer_name: &str) -> String {
    let base = printer_name.split(" · ").next().unwrap_or(printer_name).trim();
    if base.to_ascii_lowercase().starts_with("elegoo ") {
        base.to_string()
    } else {
        format!("ELEGOO {base}")
    }
}

/// Header mirror flags (GOO offsets 18/19). They only describe the file; the
/// pixel orientation is decided by the rasterizer from `job.mirror_x/y`
/// (geometry.rs) and is never derived from these flags. Lookup:
/// `goo.headerMirrorX/Y`, then the older `goo.mirrorX/Y`, else for V3.0 the
/// fixed CHITUBOX value 1/0 (all six CHITUBOX reference files write MirrorX 1 /
/// MirrorY 0 whatever their pixel orientation, so the profile's pixel flags
/// `printer.mirrorX/Y` are NOT used here), else 0/0.
pub(super) fn resolve_goo_header_mirror_flags(meta: &Value, v30: bool) -> (bool, bool) {
    let goo = meta.get("goo");
    let flag = |primary: &str, legacy: &str, v30_default: bool| {
        goo.and_then(|o| o.get(primary))
            .and_then(Value::as_bool)
            .or_else(|| goo.and_then(|o| o.get(legacy)).and_then(Value::as_bool))
            .unwrap_or(v30 && v30_default)
    };
    (
        flag("headerMirrorX", "mirrorX", GOO_V30_HEADER_MIRROR.0),
        flag("headerMirrorY", "mirrorY", GOO_V30_HEADER_MIRROR.1),
    )
}

/// Header mirror flags CHITUBOX writes into every V3.0 file (MirrorX 1, MirrorY 0).
pub(super) const GOO_V30_HEADER_MIRROR: (bool, bool) = (true, false);

pub(super) fn parse_build_model_from_metadata_versioned(
    metadata_json: &str,
    v30: bool,
) -> GooBuildModel {
    let Some(meta) = parse_json(metadata_json) else {
        let mut build = default_build_model();
        if v30 {
            build.file_version = *GOO_FILE_VERSION_V30;
            build.per_layer_settings = false;
            build.pause_z_follows_position = true;
            (build.mirror_x, build.mirror_y) = GOO_V30_HEADER_MIRROR;
        }
        return build;
    };

    let goo_machine_name = str_field(&meta, "goo", "MachineName");
    let printer_name = str_field(&meta, "printer", "name");
    let machine_name = if v30 {
        goo_machine_name
            .map(str::to_string)
            .or_else(|| printer_name.map(v30_machine_name))
            .unwrap_or_else(|| DEFAULT_MACHINE_NAME.to_string())
    } else {
        goo_machine_name
            .or(printer_name)
            .unwrap_or(DEFAULT_MACHINE_NAME)
            .to_string()
    };

    // CHITUBOX writes the machine name into MachineType as well.
    let machine_type = str_field(&meta, "goo", "MachineType")
        .map(str::to_string)
        .unwrap_or_else(|| {
            if v30 {
                machine_name.clone()
            } else {
                DEFAULT_MACHINE_TYPE.to_string()
            }
        });

    let profile_name = str_field(&meta, "goo", "ProfileName")
        .or_else(|| str_field(&meta, "material", "name"))
        .unwrap_or(DEFAULT_PROFILE_NAME)
        .to_string();

    let anti_aliasing_level = meta
        .get("goo")
        .and_then(|o| o.get("antiAliasingLevel"))
        .and_then(Value::as_u64)
        .map(|v| v as u16)
        .unwrap_or(8);

    let grey_level = meta
        .get("goo")
        .and_then(|o| o.get("greyLevel"))
        .and_then(Value::as_u64)
        .map(|v| v as u16)
        .unwrap_or(1);

    let blur_level = meta
        .get("goo")
        .and_then(|o| o.get("blurLevel"))
        .and_then(Value::as_u64)
        .map(|v| v as u16)
        .unwrap_or(0);

    let (mirror_x, mirror_y) = resolve_goo_header_mirror_flags(&meta, v30);

    let machine_z_mm = meta
        .get("printer")
        .and_then(|o| o.get("buildVolumeMm"))
        .and_then(|o| o.get("height"))
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .unwrap_or(DEFAULT_MACHINE_Z_MM);

    let created_datetime = now_datetime_string();

    GooBuildModel {
        machine_name,
        machine_type,
        profile_name,
        anti_aliasing_level,
        grey_level,
        blur_level,
        mirror_x,
        mirror_y,
        created_datetime,
        machine_z_mm,
        file_version: if v30 { *GOO_FILE_VERSION_V30 } else { *GOO_FILE_VERSION },
        // V3.0 as written by CHITUBOX carries global settings only (0); the legacy
        // DragonFruit header keeps 1. Per-layer values are written either way.
        per_layer_settings: !v30,
        pause_z_follows_position: v30,
    }
}

fn default_build_model() -> GooBuildModel {
    GooBuildModel {
        machine_name: DEFAULT_MACHINE_NAME.to_string(),
        machine_type: DEFAULT_MACHINE_TYPE.to_string(),
        profile_name: DEFAULT_PROFILE_NAME.to_string(),
        anti_aliasing_level: 8,
        grey_level: 1,
        blur_level: 0,
        mirror_x: false,
        mirror_y: false,
        created_datetime: now_datetime_string(),
        machine_z_mm: DEFAULT_MACHINE_Z_MM,
        file_version: *GOO_FILE_VERSION,
        per_layer_settings: true,
        pause_z_follows_position: false,
    }
}

fn now_datetime_string() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    unix_secs_to_datetime_string(secs)
}

fn unix_secs_to_datetime_string(secs: u64) -> String {
    // Minimal ISO-like datetime without chrono. Accurate for years 2000-2099.
    let mut s = secs;
    let sec = s % 60;
    s /= 60;
    let min = s % 60;
    s /= 60;
    let hour = s % 24;
    s /= 24;
    // Days since 1970-01-01
    let days_since_epoch = s;
    let (year, month, day) = days_to_ymd(days_since_epoch as u32);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        year, month, day, hour, min, sec
    )
}

fn days_to_ymd(mut days: u32) -> (u32, u32, u32) {
    // Gregorian calendar computation.
    days += 719468;
    let era = days / 146097;
    let doe = days - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

/// V3.0 when the resolved job format version says so, otherwise when the
/// printer profile in the metadata does.
pub(super) fn job_requests_v30(job: &SliceJobV3) -> bool {
    match parse_goo_format_version_hint_from_job(job) {
        Some(v) => v == GooFormatVersion::V30,
        None => metadata_requests_v30(&job.metadata_json),
    }
}

pub(super) fn parse_goo_build_model_from_job(job: &SliceJobV3) -> GooBuildModel {
    let mut build = parse_build_model_from_metadata_versioned(&job.metadata_json, job_requests_v30(job));
    // RayCraft (R9-5, B2): without an explicit `goo.antiAliasingLevel` the header
    // follows the pixels (it said 8 even for binary layers). Header only.
    let explicit = parse_json(&job.metadata_json)
        .and_then(|m| m.get("goo").and_then(|g| g.get("antiAliasingLevel")).and_then(Value::as_u64))
        .is_some();
    if !explicit {
        build.anti_aliasing_level = header_aa_level_from_job(job);
    }
    build
}

/// Header anti-aliasing level that matches the layer pixels: 1 for binary
/// layers, the XY AA step count when the job has one, otherwise 8 (greyscale
/// from vertical/blur AA, as CHITUBOX writes it).
pub(super) fn header_aa_level_from_job(job: &SliceJobV3) -> u16 {
    if !job.produces_grayscale_output() {
        return 1;
    }
    match job.effective_xy_aa_steps() {
        steps if steps > 1 => u16::from(steps).clamp(2, 16),
        _ => 8,
    }
}

pub(super) fn parse_timing_model_from_job(job: &SliceJobV3) -> GooTimingModel {
    let v51 = parse_goo_format_version_hint_from_job(job) == Some(GooFormatVersion::V51);
    let v51_layer_height = v51.then_some(job.layer_height_mm);
    parse_timing_model_with_options(&job.metadata_json, job_requests_v30(job), v51_layer_height)
}

pub(super) fn parse_threshold_from_job(job: &SliceJobV3) -> u8 {
    parse_threshold_from_metadata(&job.metadata_json)
}

/// The version the classic header writes beside its hardcoded "RayCraft": the
/// app's, as the job reports it under `slicer.version`, unless `goo.softwareVersion`
/// overrides it. This file is compiled into the slicing engine, so
/// `crate::ENGINE_VERSION` here is the engine's version, not the app's; with neither
/// in the job, write none.
pub(super) fn parse_software_info_from_metadata(metadata_json: &str) -> String {
    let Some(meta) = parse_json(metadata_json) else {
        return String::new();
    };
    str_field(&meta, "goo", "softwareVersion")
        .or_else(|| str_field(&meta, "slicer", "version"))
        .unwrap_or_default()
        .to_string()
}

/// The version the V5.1 header writes beside its slicer name. That name is
/// SatelLite's by default (`GOO_V5_DEFAULT_SLICER_NAME`), which the Jupiter 2 needs
/// to accept the file, so the version belongs to the same borrowed identity and says
/// nothing about RayCraft. It stays what the printer is known to accept: the
/// engine's version, unless `goo.softwareVersion` overrides it.
pub(super) fn parse_v5_software_version_from_metadata(metadata_json: &str) -> String {
    parse_json(metadata_json)
        .as_ref()
        .and_then(|meta| str_field(meta, "goo", "softwareVersion"))
        .unwrap_or(crate::ENGINE_VERSION)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::{parse_software_info_from_metadata, parse_v5_software_version_from_metadata};

    #[test]
    fn the_header_carries_the_app_version_the_job_reports() {
        assert_eq!(
            parse_software_info_from_metadata(
                r#"{"slicer":{"name":"RayCraft","version":"0.1.15"}}"#
            ),
            "0.1.15"
        );
    }

    #[test]
    fn an_explicit_goo_software_version_still_wins() {
        assert_eq!(
            parse_software_info_from_metadata(
                r#"{"goo":{"softwareVersion":"9.9.9"},"slicer":{"version":"0.1.15"}}"#
            ),
            "9.9.9"
        );
    }

    #[test]
    fn a_job_that_does_not_say_which_app_writes_no_version() {
        // The engine's own version is what `ENGINE_VERSION` would give here, and it
        // is not the app's.
        assert_eq!(parse_software_info_from_metadata("{}"), "");
        assert_eq!(parse_software_info_from_metadata("not json"), "");
    }

    #[test]
    fn the_v5_header_keeps_the_version_the_jupiter_2_accepts() {
        // The app's version must not leak into SatelLite's borrowed identity.
        assert_eq!(
            parse_v5_software_version_from_metadata(r#"{"slicer":{"version":"0.1.15"}}"#),
            crate::ENGINE_VERSION
        );
        assert_eq!(
            parse_v5_software_version_from_metadata(r#"{"goo":{"softwareVersion":"9.9.9"}}"#),
            "9.9.9"
        );
    }
}
