// Non-encrypted CTB V5 format handling
use crate::engine::SlicerV3Error;
use crate::types::SliceJobV3;

use super::ctb_layout::{
    page_number_and_offset, push_bytes_padded, push_f32, push_u16, push_u32, push_u8, push_u64,
};
use super::ctb_metadata::{
    decode_embedded_disclaimer_bytes, parse_ctb_build_model_from_job,
    parse_ctb_resin_model_from_job, parse_machine_software_version,
    parse_timing_model_from_metadata,
};
use super::ctb_preview::build_previews;
use super::ctb_preview::write_preview_record;
use super::ctb_types::{
    CtbBuildModel, CtbExtendedOffsets, CtbPreparedLayer, CtbPreviewOffsets, CtbResinModel,
    CtbResinPayload, CtbTimingModel, CTB_DISCLAIMER_SIZE, CTB_HEADER_SIZE, CTB_LAYER_DEF_EX_SIZE,
    CTB_LAYER_DEF_SIZE, CTB_MAGIC_V2_V3, CTB_MAGIC_V4_V5, CTB_PREVIEW_RECORD_SIZE,
    CTB_PRINT_PARAMETERS_SIZE, CTB_PRINT_PARAMETERS_V4_RESERVED_SIZE, CTB_PRINT_PARAMETERS_V4_SIZE,
    CTB_SLICER_INFO_FIXED_SIZE,
    CTB_ENCRYPTED_LAYER_DEF_SIZE, CTB_ENCRYPTED_SETTINGS_OFFSET, CTB_ENCRYPTED_SETTINGS_SIZE, CTB_MAGIC_V5_ENCRYPTED, CTB_ENCRYPTED_HEADER_SIZE
};
use sha2::{Digest, Sha256};
use super::ctb_crypto::{ctb_default_key_iv, ctb_encrypt_in_place_no_padding};

struct CtbVersionCaps {
    magic: u32,
    extended_layer_def: bool,
    print_params_v4: bool,
    /// V5+: write ResinParameters block and null-terminate all metadata strings.
    resin_params: bool,
    per_layer_settings_active_flag: u8,
}

fn ctb_version_caps(version: u32) -> CtbVersionCaps {
    match version.clamp(2, 5) {
        2 => CtbVersionCaps {
            magic: CTB_MAGIC_V2_V3,
            extended_layer_def: false,
            print_params_v4: false,
            resin_params: false,
            per_layer_settings_active_flag: 0x20,
        },
        3 => CtbVersionCaps {
            magic: CTB_MAGIC_V2_V3,
            extended_layer_def: true,
            print_params_v4: false,
            resin_params: false,
            per_layer_settings_active_flag: 0x30,
        },
        4 => CtbVersionCaps {
            magic: CTB_MAGIC_V4_V5,
            extended_layer_def: true,
            print_params_v4: true,
            resin_params: false,
            per_layer_settings_active_flag: 0x40,
        }, //TODO Uniformation Magic V4
        _ => CtbVersionCaps {
            magic: CTB_MAGIC_V4_V5,
            extended_layer_def: true,
            print_params_v4: true,
            resin_params: true,
            per_layer_settings_active_flag: 0x50,
        },
    }
}

fn write_ctb_header(
    out: &mut Vec<u8>,
    magic: u32,
    version: u32,
    job: &SliceJobV3,
    layer_count: u32,
    timing: CtbTimingModel,
    build: &CtbBuildModel,
    preview_offsets: CtbPreviewOffsets,
    print_parameters_offset: u32,
    layers_definition_offset: u32,
    print_time_sec: u32,
    slicer_offset: u32,
    slicer_size: u32,
) {
    push_u32(out, magic);
    push_u32(out, version);
    push_f32(out, job.build_width_mm);
    push_f32(out, job.build_depth_mm);
    push_f32(out, build.bed_size_z_mm.max(0.0));
    push_u32(out, build.created_date_unix);
    push_u32(out, build.modified_date_unix);
    push_f32(out, job.layer_height_mm * layer_count as f32);
    push_f32(out, job.layer_height_mm);
    push_f32(out, timing.normal_exposure_sec);
    push_f32(out, timing.bottom_exposure_sec);
    push_f32(out, timing.light_off_delay_sec);
    push_u32(out, timing.bottom_layer_count);
    push_u32(out, job.source_width_px);
    push_u32(out, job.source_height_px);
    push_u32(out, preview_offsets.large_record_offset); //
    push_u32(out, layers_definition_offset); //
    push_u32(out, layer_count);
    push_u32(out, preview_offsets.small_record_offset);
    push_u32(out, print_time_sec);
    push_u32(out, build.projector_type);
    push_u32(out, print_parameters_offset); //
    push_u32(out, CTB_PRINT_PARAMETERS_SIZE); //
    push_u32(out, 1); //
    push_u16(out, timing.projector_duty_cycle_pwm);
    push_u16(out, timing.bottom_layer_projector_duty_cycle_pwm);
    push_u32(out, build.layer_xor_key);
    push_u32(out, slicer_offset); //
    push_u32(out, slicer_size); //
}

fn write_ctb_print_parameters(out: &mut Vec<u8>, timing: CtbTimingModel) {
    // CTB print-parameter lift heights are TOTAL heights (stage1 + stage2).
    // UVTools/ChiTuBox derive stage1 lift height as (total_height - stage2_height).
    let bottom_lift_total_mm = timing.bottom_lift_distance_mm + timing.bottom_lift_distance2_mm;
    let lift_total_mm = timing.lift_distance_mm + timing.lift_distance2_mm;

    push_f32(out, bottom_lift_total_mm.max(0.0));
    push_f32(out, timing.bottom_lift_speed_mm_min);
    push_f32(out, lift_total_mm.max(0.0));
    push_f32(out, timing.lift_speed_mm_min);
    push_f32(out, timing.retract_speed_mm_min);
    // UVtools ChituboxFile.cs PrintParameters [5..7]: VolumeMl, WeightG, CostDollars
    // (sn4k3/UVtools @ 7793720b). RayCraft has no real values for them -> 0.
    // Retract 2 / speed 2 belong to SlicerInfo [4]/[5] (write_ctb_slicer_info_fixed).
    push_f32(out, 0.0);
    push_f32(out, 0.0);
    push_f32(out, 0.0);
    push_f32(out, timing.bottom_light_off_delay_sec);
    push_f32(out, timing.light_off_delay_sec);
    push_u32(out, timing.bottom_layer_count);
    push_u32(out, 0);
    push_u32(out, 0);
    push_u32(out, 0);
    push_u32(out, 0);
}

fn write_ctb_slicer_info_fixed(
    out: &mut Vec<u8>,
    build: &CtbBuildModel,
    timing: CtbTimingModel,
    machine_name_offset: u32,
    machine_name_size: u32,
    print_parameters_v4_address: u32,
    per_layer_settings_flag: u8,
) {
    // CTB v4/v5 slicer-info fields (UVTools/ChiTuBox semantics):
    //   [0] BottomLiftHeight2, [1] BottomLiftSpeed2,
    //   [2] LiftHeight2,       [3] LiftSpeed2,
    //   [4] RetractHeight2,    [5] RetractSpeed2,
    //   [6] RestTimeAfterLift.
    push_f32(out, timing.bottom_lift_distance2_mm);
    push_f32(out, timing.bottom_lift_speed2_mm_min);
    push_f32(out, timing.lift_distance2_mm);
    push_f32(out, timing.lift_speed2_mm_min);
    push_f32(out, timing.retract_distance2_mm);
    push_f32(out, timing.retract_speed2_mm_min);
    push_f32(out, timing.wait_time_after_lift_sec);

    push_u32(out, machine_name_offset);
    push_u32(out, machine_name_size);

    push_u8(
        out,
        if build.anti_alias_level > 1 {
            0x0f
        } else {
            0x07
        },
    );
    push_u16(out, 0);

    push_u8(out, per_layer_settings_flag);

    push_u32(out, build.modified_date_unix / 60);
    push_u32(out, build.anti_alias_level);
    push_u32(out, parse_machine_software_version(build.version));

    push_f32(out, timing.wait_time_before_cure_sec);
    push_f32(out, timing.wait_time_after_lift_sec);
    push_u32(out, timing.transition_layer_count);
    push_u32(out, print_parameters_v4_address);
    push_u32(out, 0);
    push_u32(out, 0);
}

fn write_ctb_print_parameters_v4(
    out: &mut Vec<u8>,
    timing: CtbTimingModel,
    layer_count: u32,
    extended_offsets: CtbExtendedOffsets,
) {
    push_f32(out, timing.bottom_retract_speed_mm_min);
    push_f32(out, timing.bottom_retract_speed2_mm_min);
    push_u32(out, 0);
    push_f32(out, timing.retract_distance_mm.max(0.0));
    push_u32(out, 0);
    push_f32(out, timing.retract_distance2_mm.max(0.0));
    push_f32(out, timing.wait_time_before_cure_sec);
    push_f32(out, timing.wait_time_after_lift_sec);
    push_f32(out, timing.wait_time_after_cure_sec);
    push_f32(out, timing.bottom_retract_height2_mm);
    push_u32(out, 0);
    push_u32(out, 0);
    push_u32(out, 5);
    push_u32(out, layer_count.saturating_sub(1));
    push_u32(out, 0);
    push_u32(out, 0);
    push_u32(out, 0);
    push_u32(out, 0);
    push_u32(out, extended_offsets.disclaimer_offset);
    push_u32(out, extended_offsets.disclaimer_length);
    push_u32(out, extended_offsets.resin_parameters_offset);
    out.extend_from_slice(&[0u8; CTB_PRINT_PARAMETERS_V4_RESERVED_SIZE]);
}

fn prepare_resin_payload(
    build: &CtbBuildModel,
    resin: &CtbResinModel,
    aes_enabled: bool,
    resin_params: bool,
) -> CtbResinPayload {
    let mut machine_name_bytes = build.machine_name.as_bytes().to_vec();
    let mut resin_type_bytes = resin.resin_type.as_bytes().to_vec();
    let mut resin_name_bytes = resin.resin_name.as_bytes().to_vec();

    if resin_params {
        if !machine_name_bytes.ends_with(&[0]) {
            machine_name_bytes.push(0);
        }
        if !resin_type_bytes.ends_with(&[0]) {
            resin_type_bytes.push(0);
        }
        if !resin_name_bytes.ends_with(&[0]) {
            resin_name_bytes.push(0);
        }
    }

    let base_len =
        40usize + resin_type_bytes.len() + resin_name_bytes.len() + machine_name_bytes.len();
    let tail_padding_bytes = if aes_enabled {
        (16 - (base_len % 16)) % 16
    } else {
        0
    };

    CtbResinPayload {
        machine_name_bytes,
        resin_type_bytes,
        resin_name_bytes,
        tail_padding_bytes,
    }
}

fn resin_payload_len(payload: &CtbResinPayload) -> u32 {
    40 + payload.resin_type_bytes.len() as u32
        + payload.resin_name_bytes.len() as u32
        + payload.machine_name_bytes.len() as u32
        + payload.tail_padding_bytes as u32
}

fn write_ctb_resin_parameters(
    out: &mut Vec<u8>,
    resin_offset: u32,
    payload: &CtbResinPayload,
    resin: &CtbResinModel,
) {
    let fixed_size = 40u32;
    let resin_type_address = resin_offset + fixed_size;
    let resin_name_address = resin_type_address + payload.resin_type_bytes.len() as u32;
    let machine_name_address = resin_name_address + payload.resin_name_bytes.len() as u32;

    push_u32(out, 0);
    push_u8(out, resin.color_rgba[2]);
    push_u8(out, resin.color_rgba[1]);
    push_u8(out, resin.color_rgba[0]);
    push_u8(out, resin.color_rgba[3]);

    push_u32(out, machine_name_address);
    push_u32(out, payload.resin_type_bytes.len() as u32);
    push_u32(out, resin_type_address);
    push_u32(out, payload.resin_name_bytes.len() as u32);
    push_u32(out, resin_name_address);
    push_u32(out, payload.machine_name_bytes.len() as u32);
    push_f32(out, resin.resin_density);
    push_u32(out, 0);

    out.extend_from_slice(&payload.resin_type_bytes);
    out.extend_from_slice(&payload.resin_name_bytes);
    out.extend_from_slice(&payload.machine_name_bytes);
    if payload.tail_padding_bytes != 0 {
        out.resize(out.len() + payload.tail_padding_bytes, 0);
    }
}

enum LayerDefLayout {
    Basic,     // V2: 36-byte def, no extended fields
    Extended,  // V3+: 84-byte def with extended fields
    Encrypted, // All encrypted versions: 88-byte def, different field ordering
}

/// Exposure of transition layer `k` (1-based, k = 1..=T) between the bottom and
/// the normal exposure.
///
/// The step is `(bottom - normal) / (T + 1)`, as CHITUBOX writes it: all T
/// transition layers lie strictly between the two exposures and the first normal
/// layer follows as the (T + 1)-th step. Dividing by `T` instead made the last
/// transition layer equal the normal exposure, so a file asked for T transition
/// layers only carried T - 1 (UVtools then reports T - 1).
pub(super) fn transition_layer_exposure_sec(
    bottom_exposure_sec: f32,
    normal_exposure_sec: f32,
    transition_layer_count: u32,
    k: u32,
) -> f32 {
    if transition_layer_count == 0 || k == 0 || k > transition_layer_count {
        return normal_exposure_sec;
    }
    let step = (bottom_exposure_sec - normal_exposure_sec) / (transition_layer_count as f32 + 1.0);
    bottom_exposure_sec - step * k as f32
}

fn interpolate_transition_layer_exposure(
    layer_index: u32,
    timing: &CtbTimingModel
) -> f32 {
    transition_layer_exposure_sec(
        timing.bottom_exposure_sec,
        timing.normal_exposure_sec,
        timing.transition_layer_count,
        layer_index - timing.bottom_layer_count + 1,
    )
}

/// Per-layer values exactly as `write_layer_def_ex` writes them into the layer
/// table. The header print time is computed from the same values.
#[derive(Debug, Clone, Copy)]
struct CtbLayerValues {
    exposure_sec: f32,
    light_off_sec: f32,
    /// LiftHeight in the table: total of stage 1 + stage 2.
    lift_height_total: f32,
    lift_speed: f32,
    lift_height_2: f32,
    lift_speed2: f32,
    retract_speed: f32,
    retract_height_2: f32,
    retract_speed2: f32,
    wait_time_after_cure: f32,
    wait_time_after_lift: f32,
    wait_time_before_cure: f32,
    projector_duty_cycle_pwm: f32,
}

fn ctb_layer_values(layer_index: u32, is_bottom: bool, timing: &CtbTimingModel) -> CtbLayerValues {
    let clamp_non_negative = |value: f32| {
        if !value.is_finite() || value <= 0.0 {
            0.0
        } else {
            value
        }
    };

    let is_bottom_wait = layer_index < timing.wait_time_bottom_layer_count;

    // Use bottom lift distance for bottom layers, normal for others
    let lift_distance = if is_bottom {
        timing.bottom_lift_distance_mm
    } else {
        timing.lift_distance_mm
    };
    let lift_distance2 = if is_bottom {
        timing.bottom_lift_distance2_mm
    } else {
        timing.lift_distance2_mm
    };
    let lift_speed = if is_bottom {
        timing.bottom_lift_speed_mm_min
    } else {
        timing.lift_speed_mm_min
    };
    let lift_speed2 = if is_bottom {
        timing.bottom_lift_speed2_mm_min
    } else {
        timing.lift_speed2_mm_min
    };
    let retract_speed = if is_bottom {
        timing.bottom_retract_speed_mm_min
    } else {
        timing.retract_speed_mm_min
    };
    let retract_speed2 = if is_bottom {
        timing.bottom_retract_speed2_mm_min
    } else {
        timing.retract_speed2_mm_min
    };
    let wait_time_after_cure = if is_bottom_wait {
        timing.bottom_wait_time_after_cure_sec
    } else {
        timing.wait_time_after_cure_sec
    };
    let wait_time_after_lift = if is_bottom_wait {
        timing.bottom_wait_time_after_lift_sec
    } else {
        timing.wait_time_after_lift_sec
    };
    let wait_time_before_cure = if is_bottom_wait {
        timing.bottom_wait_time_before_cure_sec
    } else {
        timing.wait_time_before_cure_sec
    };
    let projector_duty_cycle_pwm = if is_bottom {
        timing.bottom_layer_projector_duty_cycle_pwm
    } else {
        timing.projector_duty_cycle_pwm
    };
    let exposure_sec = if is_bottom {
        timing.bottom_exposure_sec
    } else {
        if layer_index < (timing.bottom_layer_count + timing.transition_layer_count as u32) {
                interpolate_transition_layer_exposure(layer_index, timing)
            } else { timing.normal_exposure_sec } //Layer exposure time
    };
    let light_off_sec = if is_bottom {
        timing.bottom_light_off_delay_sec
    } else {
        timing.light_off_delay_sec
    };


    // Per-layer CTBv4/v5 semantics follow Chitubox/UVtools LayerDefEx:
    // LiftHeight is total (stage1 + stage2), RetractHeight2 is stage2 retract distance.
    let lift_height_1 = clamp_non_negative(lift_distance);
    let lift_height_2 = clamp_non_negative(lift_distance2);
    let lift_height_total = clamp_non_negative(lift_height_1 + lift_height_2);
    let retract_height_2 = clamp_non_negative(timing.retract_distance2_mm).min(lift_height_total);

    CtbLayerValues {
        exposure_sec,
        light_off_sec,
        lift_height_total,
        lift_speed: clamp_non_negative(lift_speed),
        lift_height_2,
        lift_speed2: clamp_non_negative(lift_speed2),
        retract_speed: clamp_non_negative(retract_speed),
        retract_height_2,
        retract_speed2: clamp_non_negative(retract_speed2),
        wait_time_after_cure: clamp_non_negative(wait_time_after_cure),
        wait_time_after_lift: clamp_non_negative(wait_time_after_lift),
        wait_time_before_cure: clamp_non_negative(wait_time_before_cure),
        projector_duty_cycle_pwm: clamp_non_negative(projector_duty_cycle_pwm as f32), //test as u32/u16
    }
}

fn write_layer_def_ex(
    out: &mut Vec<u8>,
    layer: &CtbPreparedLayer,
    position_z_mm: f32,
    timing: CtbTimingModel,
    layer_data_abs_offset: u64,
    layout: LayerDefLayout,
    is_bottom: bool,
) {
    let (page_number, data_offset) = page_number_and_offset(layer_data_abs_offset);

    let table_size = match layout {
        LayerDefLayout::Encrypted => CTB_ENCRYPTED_LAYER_DEF_SIZE,
        LayerDefLayout::Extended  => CTB_LAYER_DEF_EX_SIZE,
        LayerDefLayout::Basic     => CTB_LAYER_DEF_SIZE,
    };

    let v = ctb_layer_values(layer.index as u32, is_bottom, &timing);
    let exposure_sec = v.exposure_sec;
    let light_off_sec = v.light_off_sec;

    match layout {
        LayerDefLayout::Encrypted => {
            push_u32(out, table_size);
            push_f32(out, position_z_mm);
            push_f32(out, exposure_sec);
            push_f32(out, light_off_sec);
            push_u32(out, data_offset);
            push_u32(out, page_number);
            push_u32(out, layer.encoded.len() as u32);
            push_u32(out, 0); push_u32(out, 0); push_u32(out, 0);
        }
        LayerDefLayout::Basic | LayerDefLayout::Extended => {
            push_f32(out, position_z_mm);
            push_f32(out, exposure_sec);
            push_f32(out, light_off_sec);
            push_u32(out, data_offset);
            push_u32(out, layer.encoded.len() as u32);
            push_u32(out, page_number);
            push_u32(out, table_size);
            push_u32(out, 0); push_u32(out, 0);

            if matches!(layout, LayerDefLayout::Basic) {
                return;
            }
            push_u32(out, table_size + layer.encoded.len() as u32);
        }
    }

    push_f32(out, v.lift_height_total);
    push_f32(out, v.lift_speed);
    push_f32(out, v.lift_height_2);
    push_f32(out, v.lift_speed2);
    push_f32(out, v.retract_speed);
    push_f32(out, v.retract_height_2);
    push_f32(out, v.retract_speed2);
    push_f32(out, v.wait_time_after_cure);
    push_f32(out, v.wait_time_after_lift);
    push_f32(out, v.wait_time_before_cure);
    push_f32(out, v.projector_duty_cycle_pwm);


    if matches!(layout, LayerDefLayout::Encrypted) { push_u32(out, 0); }
}

/// Seconds to travel `distance_mm` at `speed_mm_min` (CTB speeds are mm/min).
/// Distance or speed 0 (or not finite) contributes nothing instead of dividing by zero.
fn travel_seconds(distance_mm: f32, speed_mm_min: f32) -> f64 {
    if distance_mm.is_finite() && speed_mm_min.is_finite() && distance_mm > 0.0 && speed_mm_min > 0.0 {
        distance_mm as f64 / (speed_mm_min as f64 / 60.0)
    } else {
        0.0
    }
}

/// Header print time from the per-layer values written into the layer table
/// (`ctb_layer_values`, same bottom/transition/normal choice as the encoders).
/// Per layer as UVtools Layer.CalculatePrintTime for a CTB (no G-code), see
/// sn4k3/UVtools @ 7793720b, Layers/Layer.cs and Operations/OperationCalculator.cs
/// (LightOffDelayC): exposure + wait before cure + wait after cure + wait after lift
/// + max(motion, light-off delay), motion = lift 1 + lift 2 + retract 2 + retract 1,
/// each distance / speed. Retract 1 is the rest of the total lift after retract 2.
/// UVtools' fixed 300 s extra and its 4 s tilt-vat constant are not taken over.
fn compute_print_time_seconds(prepared_count: usize, timing: CtbTimingModel) -> u32 {
    let mut total = 0.0_f64;
    for i in 0..prepared_count {
        let index = i as u32;
        let v = ctb_layer_values(index, index < timing.bottom_layer_count, &timing);
        let lift_height_1 = (v.lift_height_total - v.lift_height_2).max(0.0);
        let retract_height_1 = (v.lift_height_total - v.retract_height_2).max(0.0);
        let motion = travel_seconds(lift_height_1, v.lift_speed)
            + travel_seconds(v.lift_height_2, v.lift_speed2)
            + travel_seconds(v.retract_height_2, v.retract_speed2)
            + travel_seconds(retract_height_1, v.retract_speed);
        let light_off = if v.light_off_sec.is_finite() { v.light_off_sec.max(0.0) as f64 } else { 0.0 };
        let exposure = if v.exposure_sec.is_finite() { v.exposure_sec.max(0.0) as f64 } else { 0.0 };
        total += exposure
            + v.wait_time_before_cure as f64
            + v.wait_time_after_cure as f64
            + v.wait_time_after_lift as f64
            + motion.max(light_off);
    }
    if !total.is_finite() {
        return 0;
    }
    total.round().clamp(0.0, u32::MAX as f64) as u32
}

pub(super) fn build_ctb_container_bytes_with_progress(
    job: &SliceJobV3,
    prepared: &[CtbPreparedLayer],
    on_progress: Option<&dyn Fn(u32, u32)>,
) -> Result<Vec<u8>, SlicerV3Error> {
    let timing = parse_timing_model_from_metadata(&job.metadata_json);
    let build = parse_ctb_build_model_from_job(job);
    let caps = ctb_version_caps(build.version);
    let resin = parse_ctb_resin_model_from_job(job, &build.machine_name);

    let previews = build_previews(job)?;

    let mut machine_name_bytes = build.machine_name.as_bytes().to_vec();
    if caps.resin_params && !machine_name_bytes.ends_with(&[0]) {
        machine_name_bytes.push(0);
    }
    let machine_name_size = machine_name_bytes.len() as u32;

    let layer_count = prepared.len() as u32;

    let mut offset = CTB_HEADER_SIZE;

    let large_preview_record_offset = offset;
    let large_preview_image_offset = large_preview_record_offset + CTB_PREVIEW_RECORD_SIZE;
    offset = large_preview_image_offset + previews[0].encoded.len() as u32;

    let small_preview_record_offset = offset;
    let small_preview_image_offset = small_preview_record_offset + CTB_PREVIEW_RECORD_SIZE;
    offset = small_preview_image_offset + previews[1].encoded.len() as u32;

    let print_parameters_offset = offset;
    offset += CTB_PRINT_PARAMETERS_SIZE;

    let slicer_offset = offset;
    let slicer_size = CTB_SLICER_INFO_FIXED_SIZE;
    offset += slicer_size;

    let machine_name_offset = offset;
    offset += machine_name_size;

    let disclaimer_bytes = decode_embedded_disclaimer_bytes()?;

    let resin_payload = prepare_resin_payload(&build, &resin, false, caps.resin_params);

    let mut extended_offsets = CtbExtendedOffsets {
        disclaimer_offset: 0,
        disclaimer_length: 0,
        print_parameters_v4_offset: 0,
        resin_parameters_offset: 0,
    };

    if caps.print_params_v4 {
        extended_offsets.disclaimer_offset = offset;
        extended_offsets.disclaimer_length = CTB_DISCLAIMER_SIZE as u32;
        offset += CTB_DISCLAIMER_SIZE as u32;

        extended_offsets.print_parameters_v4_offset = offset;
        offset += CTB_PRINT_PARAMETERS_V4_SIZE;

        if caps.resin_params {
            extended_offsets.resin_parameters_offset = offset;
            offset += resin_payload_len(&resin_payload);
        }
    }

    let layers_definition_offset = offset;

    let mut layer_defs_data = Vec::with_capacity(prepared.len() * CTB_LAYER_DEF_EX_SIZE as usize);
    let mut layer_payload_data = Vec::new();

    let print_time_sec = compute_print_time_seconds(prepared.len(), timing);

    let preview_offsets = CtbPreviewOffsets {
        large_record_offset: large_preview_record_offset,
        small_record_offset: small_preview_record_offset,
    };

    let mut out = Vec::new();
    write_ctb_header(
        &mut out,
        caps.magic,
        build.version,
        job,
        layer_count,
        timing,
        &build,
        preview_offsets.clone(),
        print_parameters_offset,
        layers_definition_offset,
        print_time_sec,
        slicer_offset,
        slicer_size,
    );

    assert_eq!(out.len(), CTB_HEADER_SIZE as usize);

    write_preview_record(
        &mut out,
        previews[0].width,
        previews[0].height,
        large_preview_image_offset,
        previews[0].encoded.len() as u32,
    );
    out.extend_from_slice(&previews[0].encoded);

    write_preview_record(
        &mut out,
        previews[1].width,
        previews[1].height,
        small_preview_image_offset,
        previews[1].encoded.len() as u32,
    );
    out.extend_from_slice(&previews[1].encoded);

    write_ctb_print_parameters(&mut out, timing);
    assert_eq!(
        out.len(),
        print_parameters_offset as usize + CTB_PRINT_PARAMETERS_SIZE as usize
    );

    let pls_flag = if build.per_layer_settings { caps.per_layer_settings_active_flag } else { 0x00 };
    write_ctb_slicer_info_fixed(
        &mut out,
        &build,
        timing,
        machine_name_offset,
        machine_name_size,
        extended_offsets.print_parameters_v4_offset,
        pls_flag,
    );
    assert_eq!(out.len(), slicer_offset as usize + slicer_size as usize);

    out.extend_from_slice(&machine_name_bytes);
    assert_eq!(
        out.len(),
        machine_name_offset as usize + machine_name_size as usize
    );

    if caps.print_params_v4 {
        push_bytes_padded(&mut out, &disclaimer_bytes, CTB_DISCLAIMER_SIZE);
        assert_eq!(
            out.len(),
            extended_offsets.disclaimer_offset as usize + CTB_DISCLAIMER_SIZE
        );

        write_ctb_print_parameters_v4(&mut out, timing, layer_count, extended_offsets);
        assert_eq!(
            out.len(),
            extended_offsets.print_parameters_v4_offset as usize
                + CTB_PRINT_PARAMETERS_V4_SIZE as usize
        );

        if caps.resin_params {
            write_ctb_resin_parameters(
                &mut out,
                extended_offsets.resin_parameters_offset,
                &resin_payload,
                &resin,
            );
            assert_eq!(
                out.len(),
                extended_offsets.resin_parameters_offset as usize
                    + resin_payload_len(&resin_payload) as usize
            );
        }
    }

    assert_eq!(out.len(), layers_definition_offset as usize);

    let layer_def_record_size = CTB_LAYER_DEF_SIZE as usize;
    let layer_defs_total_size = prepared.len() * layer_def_record_size;
    let layer_data_start_abs = (layers_definition_offset as u64) + (layer_defs_total_size as u64);

    let total_prepared = prepared.len() as u32;
    for (idx, layer) in prepared.iter().enumerate() {
        let layer_data_blob_abs = layer_data_start_abs + (layer_payload_data.len() as u64);
        let layer_data_abs = if caps.extended_layer_def {
            layer_data_blob_abs + CTB_LAYER_DEF_EX_SIZE as u64
        } else {
            layer_data_blob_abs
        };

        let position_z_mm = (layer.index as f32 + 1.0) * job.layer_height_mm;

        let mut layer_def_bytes = Vec::new();

        let is_bottom = (layer.index as u32) < timing.bottom_layer_count;
        let layout = if caps.extended_layer_def { LayerDefLayout::Extended } else { LayerDefLayout::Basic };
        write_layer_def_ex(
            &mut layer_def_bytes,
            layer,
            position_z_mm,
            timing,
            layer_data_abs,
            layout,
            is_bottom,
        );

        if caps.extended_layer_def {
            layer_defs_data.extend_from_slice(&layer_def_bytes[..CTB_LAYER_DEF_SIZE as usize]);
            layer_payload_data.extend_from_slice(&layer_def_bytes);
        } else {
            layer_defs_data.extend_from_slice(&layer_def_bytes);
        }

        layer_payload_data.extend_from_slice(&layer.encoded);

        if let Some(progress) = on_progress {
            progress((idx as u32) + 1, total_prepared.max(1));
        }
    }

    out.extend_from_slice(&layer_defs_data);
    out.extend_from_slice(&layer_payload_data);

    Ok(out)
}

fn write_encrypted_settings(
    out: &mut Vec<u8>,
    build: &CtbBuildModel,
    job: &SliceJobV3,
    timing: CtbTimingModel,
    layer_count: u32,
    print_time_sec: u32,
    large_preview_offset: u32,
    small_preview_offset: u32,
    machine_name_offset: u32,
    machine_name_size: u32,
    disclaimer_offset: u32,
    resin_parameters_address: u32,
    layer_pointers_offset: u32,
    checksum_value: u64,
) {
    // CTB print-parameter lift heights are TOTAL heights (stage1 + stage2).
    let bottom_lift_total_mm = timing.bottom_lift_distance_mm + timing.bottom_lift_distance2_mm;
    let lift_total_mm = timing.lift_distance_mm + timing.lift_distance2_mm;

    push_u64(out, checksum_value);
    push_u32(out, layer_pointers_offset);
    push_f32(out, job.build_width_mm);
    push_f32(out, job.build_depth_mm);
    push_f32(out, build.bed_size_z_mm.max(0.0));
    push_u32(out, build.created_date_unix);
    push_u32(out, build.modified_date_unix);
    push_f32(out, job.layer_height_mm * layer_count as f32);
    push_f32(out, job.layer_height_mm);
    push_f32(out, timing.normal_exposure_sec);
    push_f32(out, timing.bottom_exposure_sec);
    push_f32(out, timing.light_off_delay_sec);
    push_u32(out, timing.bottom_layer_count);
    push_u32(out, job.source_width_px);
    push_u32(out, job.source_height_px);
    push_u32(out, layer_count);
    push_u32(out, large_preview_offset);
    push_u32(out, small_preview_offset);
    push_u32(out, print_time_sec);
    push_u32(out, build.projector_type);
    push_f32(out, bottom_lift_total_mm.max(0.0));
    push_f32(out, timing.bottom_lift_speed_mm_min);
    push_f32(out, lift_total_mm.max(0.0));
    push_f32(out, timing.lift_speed_mm_min);
    push_f32(out, timing.retract_speed_mm_min);
    // UVtools CTBEncryptedFile.cs SlicerSettings [25..27]: MaterialMilliliters,
    // MaterialGrams, MaterialCost (sn4k3/UVtools @ 7793720b). No real values -> 0.
    // Retract 2 / speed 2 are written to [37]/[38] below.
    push_f32(out, 0.0);
    push_f32(out, 0.0);
    push_f32(out, 0.0);
    push_f32(out, timing.bottom_light_off_delay_sec);
    push_u32(out, 1);
    push_u16(out, timing.projector_duty_cycle_pwm);
    push_u16(out, timing.bottom_layer_projector_duty_cycle_pwm);
    push_u32(out, build.layer_xor_key);
    // Slots: BottomLiftHeight2, BottomLiftSpeed2, LiftHeight2, LiftSpeed2, RetractHeight2, RetractSpeed2.
    push_f32(out, timing.bottom_lift_distance2_mm);
    push_f32(out, timing.bottom_lift_speed2_mm_min);
    push_f32(out, timing.lift_distance2_mm);
    push_f32(out, timing.lift_speed2_mm_min);
    push_f32(out, timing.retract_distance2_mm);
    push_f32(out, timing.retract_speed2_mm_min);
    push_f32(out, timing.wait_time_after_lift_sec);
    push_u32(out, machine_name_offset);
    push_u32(out, machine_name_size);
    push_u8(out, if build.anti_alias_level > 1 { 0x0f } else { 0x07 });
    push_u16(out, 0);
    push_u8(out, if build.per_layer_settings { 0x40 } else { 0x00 });
    push_u32(out, build.modified_date_unix / 60);
    push_u32(out, build.anti_alias_level);
    push_f32(out, timing.wait_time_before_cure_sec);
    push_f32(out, timing.wait_time_after_lift_sec);
    push_u32(out, timing.transition_layer_count);
    push_f32(out, timing.bottom_retract_speed_mm_min);
    push_f32(out, timing.bottom_retract_speed2_mm_min);
    push_u32(out, 0);
    push_f32(out, timing.retract_distance_mm.max(0.0));
    push_u32(out, 0);
    push_f32(out, timing.retract_distance2_mm.max(0.0));
    push_f32(out, timing.wait_time_before_cure_sec);
    push_f32(out, timing.wait_time_after_lift_sec);
    push_f32(out, timing.wait_time_after_cure_sec);
    push_f32(out, timing.bottom_retract_height2_mm);
    push_u32(out, 0);
    push_u32(out, 0);
    push_u32(out, 4);
    push_u32(out, layer_count.saturating_sub(1));
    push_u32(out, 0);
    push_u32(out, 0);
    push_u32(out, 0);
    push_u32(out, 0);
    push_u32(out, disclaimer_offset);
    push_u32(out, CTB_DISCLAIMER_SIZE as u32);
    push_u32(out, 0);
    push_u32(out, resin_parameters_address);
    push_u32(out, 0);
    push_u32(out, 0);
}

fn write_encrypted_header(
    out: &mut Vec<u8>,
    version: u32,
    signature_len: u32,
    signature_offset: u32,
) {
    push_u32(out, CTB_MAGIC_V5_ENCRYPTED);
    push_u32(out, CTB_ENCRYPTED_SETTINGS_SIZE);
    push_u32(out, CTB_ENCRYPTED_SETTINGS_OFFSET);
    push_u32(out, 0);
    push_u32(out, version);
    push_u32(out, signature_len);
    push_u32(out, signature_offset);
    push_u32(out, 0);
    push_u16(out, 1);
    push_u16(out, 1);
    push_u32(out, 0);
    push_u32(out, 42);
    push_u32(out, 0);
}

pub(super) fn build_ctb_encrypted_container_bytes_with_progress(
    job: &SliceJobV3,
    prepared: &[CtbPreparedLayer],
    on_progress: Option<&dyn Fn(u32, u32)>,
) -> Result<Vec<u8>, SlicerV3Error> {
    let timing = parse_timing_model_from_metadata(&job.metadata_json);
    let mut build = parse_ctb_build_model_from_job(job);
    // Encrypted format supports V3–V5; clamp to that range, defaulting to V5.
    if build.version < 3 || build.version > 5 {
        build.version = 5;
    }
    let caps = ctb_version_caps(build.version);
    let resin = parse_ctb_resin_model_from_job(job, &build.machine_name);
    let previews = build_previews(job)?;
    let disclaimer_bytes = decode_embedded_disclaimer_bytes()?;
    let (key, iv) = ctb_default_key_iv();

    let layer_count = prepared.len() as u32;
    let print_time_sec = compute_print_time_seconds(prepared.len(), timing);
    let machine_name_bytes = build.machine_name.as_bytes().to_vec();
    let machine_name_size = machine_name_bytes.len() as u32;

    let mut out = vec![0u8; (CTB_ENCRYPTED_HEADER_SIZE + CTB_ENCRYPTED_SETTINGS_SIZE) as usize];

    let large_preview_offset = out.len() as u32;
    write_preview_record(&mut out, previews[0].width, previews[0].height, large_preview_offset + CTB_PREVIEW_RECORD_SIZE, previews[0].encoded.len() as u32);
    out.extend_from_slice(&previews[0].encoded);

    let small_preview_offset = out.len() as u32;
    write_preview_record(&mut out, previews[1].width, previews[1].height, small_preview_offset + CTB_PREVIEW_RECORD_SIZE, previews[1].encoded.len() as u32);
    out.extend_from_slice(&previews[1].encoded);

    let machine_name_offset = out.len() as u32;
    out.extend_from_slice(&machine_name_bytes);

    let disclaimer_offset = out.len() as u32;
    let mut disclaimer_padded = Vec::new();
    if disclaimer_bytes.len() >= CTB_DISCLAIMER_SIZE {
        disclaimer_padded.extend_from_slice(&disclaimer_bytes[..CTB_DISCLAIMER_SIZE]);
    } else {
        disclaimer_padded.extend_from_slice(&disclaimer_bytes);
        disclaimer_padded.resize(CTB_DISCLAIMER_SIZE, 0);
    }
    out.extend_from_slice(&disclaimer_padded);

    // V5enc only: ResinParameters block (resin color, type, name, density).
    let resin_parameters_address = if caps.resin_params {
        let mut enc_resin = resin.clone();
        if enc_resin.resin_type.is_empty() { enc_resin.resin_type = "Standard".to_string(); }
        if enc_resin.resin_name.is_empty() { enc_resin.resin_name = "DragonFruit Resin".to_string(); }
        let payload = prepare_resin_payload(&build, &enc_resin, false, false);
        let addr = out.len() as u32;
        write_ctb_resin_parameters(&mut out, addr, &payload, &enc_resin);
        addr
    } else {
        0u32
    };

    let layer_pointers_offset = out.len() as u32;
    let layer_pointer_table_size = layer_count as usize * 16;
    let layer_pointers_table_start = out.len();
    out.resize(out.len() + layer_pointer_table_size, 0);

    let mut layer_pointer_entries: Vec<(u32, u32)> = Vec::with_capacity(layer_count as usize);
    let total_layers = prepared.len() as u32;
    for (idx, layer) in prepared.iter().enumerate() {
        let layer_def_abs = out.len() as u64;
        let layer_data_abs = layer_def_abs + CTB_ENCRYPTED_LAYER_DEF_SIZE as u64;
        let (layer_page, layer_offset) = page_number_and_offset(layer_def_abs);
        layer_pointer_entries.push((layer_offset, layer_page));

        let is_bottom = (layer.index as u32) < timing.bottom_layer_count;
        write_layer_def_ex(&mut out, layer, (layer.index as f32 + 1.0) * job.layer_height_mm, timing, layer_data_abs, LayerDefLayout::Encrypted, is_bottom);
        out.extend_from_slice(&layer.encoded);

        if let Some(progress) = on_progress {
            progress((idx as u32) + 1, total_layers.max(1));
        }
    }

    // V5enc only: 8-byte post-layer footer required by firmware.
    if caps.resin_params {
        push_u32(&mut out, 1_109_414_650);
        push_u32(&mut out, 0);
    }

    let checksum_value: u64 = 0xCAFE_BABE;
    let checksum_hash = Sha256::digest(checksum_value.to_le_bytes());
    let mut signature = checksum_hash.to_vec();
    ctb_encrypt_in_place_no_padding(&mut signature, &key, &iv)?;
    let signature_offset = out.len() as u32;
    out.extend_from_slice(&signature);
    // V4enc+: 4-byte trailing marker.
    if caps.print_params_v4 {
        push_u32(&mut out, 1_833_054_899);
    }

    for (i, (layer_offset, layer_page)) in layer_pointer_entries.iter().enumerate() {
        let base = layer_pointers_table_start + i * 16;
        out[base..base + 4].copy_from_slice(&layer_offset.to_le_bytes());
        out[base + 4..base + 8].copy_from_slice(&layer_page.to_le_bytes());
        out[base + 8..base + 12].copy_from_slice(&CTB_ENCRYPTED_LAYER_DEF_SIZE.to_le_bytes());
        out[base + 12..base + 16].copy_from_slice(&0u32.to_le_bytes());
    }

    let mut settings = Vec::with_capacity(CTB_ENCRYPTED_SETTINGS_SIZE as usize);
    write_encrypted_settings(&mut settings, &build, job, timing, layer_count, print_time_sec, large_preview_offset, small_preview_offset, machine_name_offset, machine_name_size, disclaimer_offset, resin_parameters_address, layer_pointers_offset, checksum_value);
    if settings.len() != CTB_ENCRYPTED_SETTINGS_SIZE as usize {
        return Err(SlicerV3Error::UnsupportedOutput(format!(
            "internal encrypted CTB settings size mismatch: expected {}, got {}",
            CTB_ENCRYPTED_SETTINGS_SIZE, settings.len()
        )));
    }
    ctb_encrypt_in_place_no_padding(&mut settings, &key, &iv)?;
    let settings_start = CTB_ENCRYPTED_SETTINGS_OFFSET as usize;
    out[settings_start..settings_start + CTB_ENCRYPTED_SETTINGS_SIZE as usize].copy_from_slice(&settings);

    let mut header = Vec::with_capacity(CTB_ENCRYPTED_HEADER_SIZE as usize);
    write_encrypted_header(&mut header, build.version, signature.len() as u32, signature_offset);
    if header.len() != CTB_ENCRYPTED_HEADER_SIZE as usize {
        return Err(SlicerV3Error::UnsupportedOutput(format!(
            "internal encrypted CTB header size mismatch: expected {}, got {}",
            CTB_ENCRYPTED_HEADER_SIZE, header.len()
        )));
    }
    out[..CTB_ENCRYPTED_HEADER_SIZE as usize].copy_from_slice(&header);

    Ok(out)
}

#[cfg(test)]
mod print_time_and_header_tests {
    // R21 S2: print time from the values in the layer table, header slots after
    // the UVtools layout (ChituboxFile.cs PrintParameters, CTBEncryptedFile.cs
    // SlicerSettings, sn4k3/UVtools @ 7793720b). Expected times worked out by hand.
    use super::*;
    use crate::types::SliceJobV3;

    fn base_timing() -> CtbTimingModel {
        let mut t = parse_timing_model_from_metadata("{}");
        t.normal_exposure_sec = 2.0;
        t.bottom_exposure_sec = 20.0;
        t.light_off_delay_sec = 0.0;
        t.bottom_light_off_delay_sec = 0.0;
        t.bottom_layer_count = 0;
        t.transition_layer_count = 0;
        t.lift_distance_mm = 0.0;
        t.lift_distance2_mm = 0.0;
        t.lift_speed_mm_min = 0.0;
        t.lift_speed2_mm_min = 0.0;
        t.retract_distance_mm = 0.0;
        t.retract_distance2_mm = 0.0;
        t.retract_speed_mm_min = 0.0;
        t.retract_speed2_mm_min = 0.0;
        t.bottom_lift_distance_mm = 0.0;
        t.bottom_lift_distance2_mm = 0.0;
        t.bottom_lift_speed_mm_min = 0.0;
        t.bottom_lift_speed2_mm_min = 0.0;
        t.bottom_retract_speed_mm_min = 0.0;
        t.bottom_retract_speed2_mm_min = 0.0;
        t.bottom_retract_height2_mm = 0.0;
        t.wait_time_before_cure_sec = 0.0;
        t.wait_time_after_cure_sec = 0.0;
        t.wait_time_after_lift_sec = 0.0;
        t.wait_time_bottom_layer_count = 0;
        t.bottom_wait_time_before_cure_sec = 0.0;
        t.bottom_wait_time_after_cure_sec = 0.0;
        t.bottom_wait_time_after_lift_sec = 0.0;
        t
    }

    #[test]
    fn print_time_single_stage_with_bottom_layers() {
        // 2 bottom: 20 s + 6 mm @ 30 mm/min (12 s) + 6 mm back @ 100 mm/min (3.6 s) = 35.6 s
        // 8 normal:  2 s + 5 mm @ 60 mm/min (5 s)  + 5 mm back @ 150 mm/min (2 s)  = 9 s
        // 71.2 + 72 = 143.2 -> 143 (before: 2*20 + 8*2 + 10*5 "mm as s" = 106)
        let mut t = base_timing();
        t.bottom_layer_count = 2;
        t.wait_time_bottom_layer_count = 2;
        t.bottom_lift_distance_mm = 6.0;
        t.bottom_lift_speed_mm_min = 30.0;
        t.bottom_retract_speed_mm_min = 100.0;
        t.lift_distance_mm = 5.0;
        t.lift_speed_mm_min = 60.0;
        t.retract_speed_mm_min = 150.0;
        assert_eq!(compute_print_time_seconds(10, t), 143);
    }

    #[test]
    fn print_time_two_stage_with_all_waits() {
        // lift 2 mm @ 60 (2 s) + 4 mm @ 240 (1 s); retract 3 mm @ 60 (3 s) + rest 3 mm @ 120 (1.5 s);
        // waits 0.5 + 0.25 + 0.75; exposure 2 -> 11 s per layer, 10 layers = 110 (before: 40)
        let mut t = base_timing();
        t.lift_distance_mm = 2.0;
        t.lift_speed_mm_min = 60.0;
        t.lift_distance2_mm = 4.0;
        t.lift_speed2_mm_min = 240.0;
        t.retract_distance2_mm = 3.0;
        t.retract_speed2_mm_min = 60.0;
        t.retract_speed_mm_min = 120.0;
        t.wait_time_before_cure_sec = 0.5;
        t.wait_time_after_cure_sec = 0.25;
        t.wait_time_after_lift_sec = 0.75;
        assert_eq!(compute_print_time_seconds(10, t), 110);
    }

    #[test]
    fn print_time_uses_transition_exposures_and_bottom_waits() {
        // 2 bottom x 30 s, T = 3: step 28/4 = 7 -> 23, 16, 9 s, then 3 x 2 s. Exposure 114 s.
        // Every layer 1 mm @ 60 up and down = 2 s (16 s); bottom wait before cure 1 s x 2.
        // 114 + 16 + 2 = 132 (before: 60 + 6*2 + 8*1 = 80)
        let mut t = base_timing();
        t.bottom_layer_count = 2;
        t.wait_time_bottom_layer_count = 2;
        t.bottom_exposure_sec = 30.0;
        t.transition_layer_count = 3;
        t.bottom_lift_distance_mm = 1.0;
        t.bottom_lift_speed_mm_min = 60.0;
        t.bottom_retract_speed_mm_min = 60.0;
        t.lift_distance_mm = 1.0;
        t.lift_speed_mm_min = 60.0;
        t.retract_speed_mm_min = 60.0;
        t.bottom_wait_time_before_cure_sec = 1.0;
        assert_eq!(compute_print_time_seconds(8, t), 132);
    }

    #[test]
    fn print_time_speed_zero_adds_no_travel_and_stays_finite() {
        // Speeds 0: travel counts 0 s (no division by zero), only exposure: 10 x 2 = 20 (before: 70)
        let mut t = base_timing();
        t.lift_distance_mm = 5.0;
        t.lift_distance2_mm = 2.0;
        t.retract_distance2_mm = 2.0;
        assert_eq!(compute_print_time_seconds(10, t), 20);
        assert_eq!(compute_print_time_seconds(0, t), 0);
    }

    #[test]
    fn print_time_light_off_delay_covers_motion_like_uvtools() {
        // UVtools Layer.CalculatePrintTime (no G-code): max(motion, light-off delay).
        // motion 1 mm @ 60 up + 1 mm @ 60 down = 2 s; light-off 5 s -> 2 + 5 = 7 s; light-off 1 s -> 2 + 2 = 4 s
        let mut t = base_timing();
        t.lift_distance_mm = 1.0;
        t.lift_speed_mm_min = 60.0;
        t.retract_speed_mm_min = 60.0;
        t.light_off_delay_sec = 5.0;
        assert_eq!(compute_print_time_seconds(10, t), 70);
        t.light_off_delay_sec = 1.0;
        assert_eq!(compute_print_time_seconds(10, t), 40);
    }

    fn job(version_hint: &str) -> SliceJobV3 {
        SliceJobV3 {
            output_format: ".ctb".to_string(),
            source_width_px: 4,
            source_height_px: 4,
            width_px: 4,
            height_px: 4,
            build_width_mm: 10.0,
            build_depth_mm: 20.0,
            layer_height_mm: 0.05,
            total_layers: 9,
            anti_aliasing_level: "Off".to_string(),
            format_version: Some(version_hint.to_string()),
            metadata_json: r#"{ "ctb": {
                "version": 5, "settingsMode": "twostage",
                "normalExposureSec": 2.5, "bottomExposureSec": 20.0, "bottomLayerCount": 2,
                "transitionLayerCount": 3, "lightOffDelaySec": 0.5, "bottomLightOffDelaySec": 1.0,
                "liftDistanceMm": 1.5, "liftSpeedMmMin": 65.0, "liftDistance2Mm": 4.0, "liftSpeed2MmMin": 240.0,
                "bottomLiftDistanceMm": 2.0, "bottomLiftSpeedMmMin": 45.0,
                "bottomLiftDistance2Mm": 5.0, "bottomLiftSpeed2MmMin": 180.0,
                "retractDistanceMm": 4.5, "retractDistance2Mm": 1.25, "retractSpeedMmMin": 150.0,
                "retractSpeed2MmMin": 70.0, "bottomRetractSpeedMmMin": 110.0, "bottomRetractSpeed2MmMin": 55.0,
                "waitTimeBeforeCureSec": 0.4, "waitTimeAfterCureSec": 0.3, "waitTimeAfterLiftSec": 0.2,
                "bottomWaitTimeBeforeCureSec": 1.1, "bottomWaitTimeAfterCureSec": 0.9, "bottomWaitTimeAfterLiftSec": 0.7
            } }"#
                .to_string(),
            ..Default::default()
        }
    }

    fn layers(n: usize) -> Vec<CtbPreparedLayer> {
        (0..n)
            .map(|i| CtbPreparedLayer { index: i, source_len: 16, encoded: vec![2, (i % 7) as u8, 255] })
            .collect()
    }

    fn f32_at(b: &[u8], o: usize) -> f32 {
        f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
    }
    fn u32_at(b: &[u8], o: usize) -> u32 {
        u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
    }

    fn decrypted_settings(bytes: &[u8]) -> Vec<u8> {
        let mut s = bytes[CTB_ENCRYPTED_SETTINGS_OFFSET as usize
            ..(CTB_ENCRYPTED_SETTINGS_OFFSET + CTB_ENCRYPTED_SETTINGS_SIZE) as usize]
            .to_vec();
        let (key, iv) = ctb_default_key_iv();
        super::super::ctb_crypto::ctb_decrypt_in_place_no_padding(&mut s, &key, &iv).unwrap();
        s
    }

    /// Time from the per-layer values read back out of a plain v5 file's
    /// extended layer definitions (UVtools OperationCalculator.LightOffDelayC +
    /// Layer.CalculatePrintTime, without its fixed 300 s extra and tilt 4 s).
    fn time_from_plain_layer_table(bytes: &[u8]) -> f64 {
        let defs = u32_at(bytes, 64) as usize;
        let count = u32_at(bytes, 68) as usize;
        let travel = |d: f32, v: f32| if d > 0.0 && v > 0.0 { d as f64 / (v as f64 / 60.0) } else { 0.0 };
        let mut total = 0.0;
        for i in 0..count {
            let basic = defs + i * CTB_LAYER_DEF_SIZE as usize;
            let ex = u32_at(bytes, basic + 12) as usize - CTB_LAYER_DEF_EX_SIZE as usize;
            assert_eq!(&bytes[basic..basic + 36], &bytes[ex..ex + 36]);
            let exposure = f32_at(bytes, ex + 4) as f64;
            let light_off = f32_at(bytes, ex + 8) as f64;
            let (lift_total, lift_v, lift2, lift2_v) =
                (f32_at(bytes, ex + 40), f32_at(bytes, ex + 44), f32_at(bytes, ex + 48), f32_at(bytes, ex + 52));
            let (ret_v, ret2, ret2_v) = (f32_at(bytes, ex + 56), f32_at(bytes, ex + 60), f32_at(bytes, ex + 64));
            let waits = (f32_at(bytes, ex + 68) + f32_at(bytes, ex + 72) + f32_at(bytes, ex + 76)) as f64;
            let motion = travel(lift_total - lift2, lift_v)
                + travel(lift2, lift2_v)
                + travel(ret2, ret2_v)
                + travel(lift_total - ret2, ret_v);
            total += exposure + waits + motion.max(light_off);
        }
        total
    }

    #[test]
    fn header_print_time_matches_the_layer_table() {
        let bytes = build_ctb_container_bytes_with_progress(&job("v5"), &layers(9), None).unwrap();
        let want = time_from_plain_layer_table(&bytes).round() as u32;
        assert_eq!(u32_at(&bytes, 76), want, "plain header PrintTime");
        let enc = build_ctb_encrypted_container_bytes_with_progress(&job("v5enc"), &layers(9), None).unwrap();
        assert_eq!(u32_at(&decrypted_settings(&enc), 76), want, "encrypted SlicerSettings PrintTime");
    }

    #[test]
    fn plain_print_parameters_follow_uvtools_layout() {
        let bytes = build_ctb_container_bytes_with_progress(&job("v5"), &layers(9), None).unwrap();
        let pp = u32_at(bytes.as_slice(), 84) as usize;
        assert_eq!(f32_at(&bytes, pp), 7.0); // BottomLiftHeight (total 2 + 5)
        assert_eq!(f32_at(&bytes, pp + 4), 45.0); // BottomLiftSpeed
        assert_eq!(f32_at(&bytes, pp + 8), 5.5); // LiftHeight (total 1.5 + 4)
        assert_eq!(f32_at(&bytes, pp + 12), 65.0); // LiftSpeed
        assert_eq!(f32_at(&bytes, pp + 16), 150.0); // RetractSpeed
        assert_eq!(f32_at(&bytes, pp + 20), 0.0); // VolumeMl: no real value -> 0
        assert_eq!(f32_at(&bytes, pp + 24), 0.0); // WeightG
        assert_eq!(f32_at(&bytes, pp + 28), 0.0); // CostDollars
        assert_eq!(f32_at(&bytes, pp + 32), 1.0); // BottomLightOffDelay
        assert_eq!(f32_at(&bytes, pp + 36), 0.5); // LightOffDelay
        assert_eq!(u32_at(&bytes, pp + 40), 2); // BottomLayerCount
        // Retract 2 / speed 2 live in SlicerInfo [4]/[5].
        let si = u32_at(&bytes, 104) as usize; // SlicerOffset (after two u16 PWM fields)
        assert_eq!(f32_at(&bytes, si + 16), 1.25); // RetractHeight2
        assert_eq!(f32_at(&bytes, si + 20), 70.0); // RetractSpeed2
    }

    #[test]
    fn encrypted_settings_follow_uvtools_layout() {
        let enc = build_ctb_encrypted_container_bytes_with_progress(&job("v5enc"), &layers(9), None).unwrap();
        let s = decrypted_settings(&enc);
        assert_eq!(f32_at(&s, 100), 150.0); // RetractSpeed
        assert_eq!(f32_at(&s, 104), 0.0); // MaterialMilliliters
        assert_eq!(f32_at(&s, 108), 0.0); // MaterialGrams
        assert_eq!(f32_at(&s, 112), 0.0); // MaterialCost
        assert_eq!(f32_at(&s, 116), 1.0); // BottomLightOffDelay
        assert_eq!(u32_at(&s, 120), 1); // Unknown3
        assert_eq!(f32_at(&s, 148), 1.25); // RetractHeight2
        assert_eq!(f32_at(&s, 152), 70.0); // RetractSpeed2
    }

    fn sha_hex(b: &[u8]) -> String {
        Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn layer_table_bytes_unchanged() {
        // Hashes taken from the code before R21 S2: the layer definitions and
        // everything after the header must stay byte-identical.
        let plain = build_ctb_container_bytes_with_progress(&job("v5"), &layers(9), None).unwrap();
        let defs = u32_at(&plain, 64) as usize;
        let enc = build_ctb_encrypted_container_bytes_with_progress(&job("v5enc"), &layers(9), None).unwrap();
        let after_settings = (CTB_ENCRYPTED_SETTINGS_OFFSET + CTB_ENCRYPTED_SETTINGS_SIZE) as usize;
        assert_eq!(sha_hex(&plain[defs..]), "22f4b586da6a6b4316e9cabacadf31a0ba6f0171d6cc34f2d2d3efa3b0d3e224", "plain layer table + data");
        assert_eq!(sha_hex(&enc[after_settings..]), "c334d223a848ca6aec85de6652e6976150f382299d3b5ada5766bd6e315b1e55", "encrypted body");
    }
}