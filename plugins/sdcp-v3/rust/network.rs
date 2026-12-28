use reqwest::Client;
use serde::Serialize;
use serde_json::{json, Value};
use log::{info, warn};
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tungstenite::{stream::MaybeTlsStream, Message};
use base64::Engine;

#[derive(Clone, Serialize)]
pub struct PluginNetworkResponse {
    pub status: u16,
    pub body: Value,
}

static HTTP_CLIENT: OnceLock<Client> = OnceLock::new();
static WEBCAM_STREAM_CACHE: OnceLock<Mutex<HashMap<String, WebcamStreamCacheEntry>>> = OnceLock::new();
static MAINBOARD_ID_CACHE: OnceLock<Mutex<HashMap<String, MainboardIdCacheEntry>>> = OnceLock::new();

const DEFAULT_SDCP_PORT: u16 = 3030;
const DEFAULT_SDCP_DISCOVERY_PORT: u16 = 3000;
// const SDCP_STATUS_PROBE_TIMEOUT_MS: u64 = 6_500;
const SDCP_STATUS_WS_TIMEOUT_MS: u64 = 6_500;
const MAINBOARD_ID_CACHE_TTL_MS: u64 = 5 * 60 * 1000;

struct WebcamStreamCacheEntry {
    external_stream_url: String,
    updated_at: Instant,
}

struct MainboardIdCacheEntry {
    mainboard_id: String,
    updated_at: Instant,
}

const WEBCAM_STREAM_CACHE_TTL_MS: u64 = 45_000;

fn webcam_stream_cache() -> &'static Mutex<HashMap<String, WebcamStreamCacheEntry>> {
    WEBCAM_STREAM_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn mainboard_id_cache() -> &'static Mutex<HashMap<String, MainboardIdCacheEntry>> {
    MAINBOARD_ID_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn webcam_cache_key(host: &str, port: u16, mainboard_id: &str) -> String {
    format!("{}:{}:{}", host.trim().to_lowercase(), port, mainboard_id.trim().to_lowercase())
}

fn mainboard_cache_key(host: &str, port: u16) -> String {
    format!("{}:{}", host.trim().to_lowercase(), port)
}

fn read_cached_mainboard_id(host: &str, port: u16) -> Option<String> {
    let mut cache = mainboard_id_cache().lock().ok()?;
    let ttl = Duration::from_millis(MAINBOARD_ID_CACHE_TTL_MS);
    cache.retain(|_, entry| entry.updated_at.elapsed() <= ttl);

    let key = mainboard_cache_key(host, port);
    let entry = cache.get_mut(&key)?;
    entry.updated_at = Instant::now();

    let candidate = entry.mainboard_id.trim().to_string();
    if looks_like_mainboard_id(&candidate) {
        Some(candidate)
    } else {
        None
    }
}

fn store_cached_mainboard_id(host: &str, port: u16, mainboard_id: &str) {
    let candidate = mainboard_id.trim().to_string();
    if !looks_like_mainboard_id(&candidate) {
        return;
    }

    if let Ok(mut cache) = mainboard_id_cache().lock() {
        cache.insert(
            mainboard_cache_key(host, port),
            MainboardIdCacheEntry {
                mainboard_id: candidate,
                updated_at: Instant::now(),
            },
        );
    }
}

fn forget_cached_mainboard_id(host: &str, port: u16) {
    if let Ok(mut cache) = mainboard_id_cache().lock() {
        cache.remove(&mainboard_cache_key(host, port));
    }
}

fn read_cached_webcam_urls(cache_key: &str) -> Option<String> {
    let mut cache = webcam_stream_cache().lock().ok()?;
    let ttl = Duration::from_millis(WEBCAM_STREAM_CACHE_TTL_MS);
    cache.retain(|_, entry| entry.updated_at.elapsed() <= ttl);

    let entry = cache.get_mut(cache_key)?;
    entry.updated_at = Instant::now();
    let external = entry.external_stream_url.trim().to_string();
    if external.is_empty() {
        return None;
    }

    Some(external)
}

fn store_cached_webcam_urls(cache_key: &str, external_stream_url: &str) {
    let external = external_stream_url.trim().to_string();
    if external.is_empty() {
        return;
    }

    if let Ok(mut cache) = webcam_stream_cache().lock() {
        cache.insert(
            cache_key.to_string(),
            WebcamStreamCacheEntry {
                external_stream_url: external,
                updated_at: Instant::now(),
            },
        );
    }
}

fn http_client() -> &'static Client {
    HTTP_CLIENT.get_or_init(|| {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(4)
            .no_proxy()
            .build()
            .expect("failed to create SDCP HTTP client")
    })
}

fn parse_host_and_port(input: &str) -> Option<(String, u16)> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);

    let authority = without_scheme.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return None;
    }

    if let Some(colon_idx) = authority.rfind(':') {
        let host_part = authority[..colon_idx].trim();
        let port_part = authority[colon_idx + 1..].trim();
        if !host_part.is_empty() {
            if let Ok(port) = port_part.parse::<u16>() {
                if port >= 1 {
                    return Some((host_part.to_string(), port));
                }
            }
        }
    }

    Some((authority.to_string(), DEFAULT_SDCP_PORT))
}

fn resolve_port(value: Option<&Value>, fallback: u16) -> u16 {
    value
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
        .and_then(|v| u16::try_from(v).ok())
        .filter(|&p| p >= 1)
        .unwrap_or(fallback)
}

fn resolve_raw_host(payload: &Value) -> String {
    payload
        .get("host")
        .or_else(|| payload.get("ipAddress"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn to_broadcast_address(ip: Ipv4Addr, mask: Ipv4Addr) -> Ipv4Addr {
    let ip_u32 = u32::from(ip);
    let mask_u32 = u32::from(mask);
    Ipv4Addr::from((ip_u32 & mask_u32) | (!mask_u32))
}

fn find_deep_string(node: &Value, keys: &[&str]) -> String {
    fn visit(node: &Value, keys: &[&str]) -> String {
        match node {
            Value::Array(items) => {
                for item in items {
                    let found = visit(item, keys);
                    if !found.is_empty() {
                        return found;
                    }
                }
                String::new()
            }
            Value::Object(map) => {
                for key in keys {
                    if let Some(value) = map.get(*key).and_then(|v| v.as_str()) {
                        let trimmed = value.trim();
                        if !trimmed.is_empty() {
                            return trimmed.to_string();
                        }
                    }
                }

                for value in map.values() {
                    let found = visit(value, keys);
                    if !found.is_empty() {
                        return found;
                    }
                }

                String::new()
            }
            _ => String::new(),
        }
    }

    let normalized_keys: Vec<String> = keys.iter().map(|k| k.to_lowercase()).collect();

    fn visit_case_insensitive(node: &Value, normalized_keys: &[String]) -> String {
        match node {
            Value::Array(items) => {
                for item in items {
                    let found = visit_case_insensitive(item, normalized_keys);
                    if !found.is_empty() {
                        return found;
                    }
                }
                String::new()
            }
            Value::Object(map) => {
                for (key, value) in map {
                    if normalized_keys.iter().any(|k| k == &key.to_lowercase()) {
                        if let Some(text) = value.as_str() {
                            let trimmed = text.trim();
                            if !trimmed.is_empty() {
                                return trimmed.to_string();
                            }
                        }
                    }
                }

                for value in map.values() {
                    let found = visit_case_insensitive(value, normalized_keys);
                    if !found.is_empty() {
                        return found;
                    }
                }

                String::new()
            }
            _ => String::new(),
        }
    }

    let exact = visit(node, keys);
    if !exact.is_empty() {
        return exact;
    }

    visit_case_insensitive(node, &normalized_keys)
}

fn parse_sdcp_discovery_response(text: &str) -> Value {
    let trimmed = text.trim();
    match serde_json::from_str::<Value>(trimmed) {
        Ok(parsed) => {
            let ip_address = find_deep_string(&parsed, &["MainboardIP", "ipAddress", "ip"]);
            let host_name = find_deep_string(&parsed, &["MainboardID", "hostName", "hostname"]);
            let printer_name =
                find_deep_string(&parsed, &["Name", "PrinterName", "printerName", "machineName"]);
            let printer_model = find_deep_string(&parsed, &["Model", "printerModel"]);
            let firmware_version = find_deep_string(&parsed, &["Version", "firmwareVersion"]);

            json!({
                "MainboardIP": ip_address,
                "MainboardID": host_name,
                "Name": printer_name,
                "Model": if printer_model.is_empty() { "SDCP 3.0.0" } else { printer_model.as_str() },
                "Version": firmware_version,
            })
        }
        Err(_) => {
            fn extract_loose_value(text: &str, keys: &[&str]) -> String {
                let lower_text = text.to_lowercase();

                for key in keys {
                    let lower_key = key.to_lowercase();
                    let mut search_from = 0usize;

                    while let Some(relative_pos) = lower_text[search_from..].find(&lower_key) {
                        let key_pos = search_from + relative_pos;
                        let mut cursor = key_pos + lower_key.len();

                        while cursor < lower_text.len() {
                            let c = lower_text.as_bytes()[cursor] as char;
                            if c.is_whitespace() || c == '"' {
                                cursor += 1;
                                continue;
                            }
                            break;
                        }

                        if cursor >= lower_text.len() {
                            break;
                        }

                        let separator = lower_text.as_bytes()[cursor] as char;
                        if separator != ':' && separator != '=' {
                            search_from = key_pos + 1;
                            continue;
                        }
                        cursor += 1;

                        while cursor < lower_text.len() {
                            let c = lower_text.as_bytes()[cursor] as char;
                            if c.is_whitespace() || c == '"' {
                                cursor += 1;
                                continue;
                            }
                            break;
                        }

                        let start = cursor;
                        while cursor < lower_text.len() {
                            let c = lower_text.as_bytes()[cursor] as char;
                            if c == '"' || c == ',' || c == ';' || c == '\n' || c == '\r' || c == '}' {
                                break;
                            }
                            cursor += 1;
                        }

                        if start < cursor {
                            let raw_value = text[start..cursor].trim();
                            if !raw_value.is_empty() {
                                return raw_value.to_string();
                            }
                        }

                        search_from = key_pos + 1;
                    }
                }

                String::new()
            }

            let ip_address = extract_loose_value(trimmed, &["MainboardIP", "ipAddress", "ip"]);
            let host_name = extract_loose_value(trimmed, &["MainboardID", "hostName", "hostname"]);
            let printer_name = extract_loose_value(trimmed, &["Name", "PrinterName", "printerName", "machineName"]);
            let printer_model = extract_loose_value(trimmed, &["Model", "printerModel"]);
            let firmware_version = extract_loose_value(trimmed, &["Version", "firmwareVersion"]);

            json!({
                "MainboardIP": ip_address,
                "MainboardID": host_name,
                "Name": printer_name,
                "Model": if printer_model.is_empty() { "SDCP 3.0.0" } else { printer_model.as_str() },
                "Version": firmware_version,
            })
        }
    }
}

fn has_useful_identity_fields(identity: &Value) -> bool {
    let host_name = identity
        .get("MainboardID")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let printer_name = identity
        .get("Name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let printer_model = identity
        .get("Model")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();

    !host_name.is_empty() || !printer_name.is_empty() || !printer_model.is_empty()
}

fn resolve_sdcp_identity_via_websocket(host: &str, port: u16, timeout_ms: u64) -> Option<Value> {
    let url = format!("ws://{host}:{port}/websocket");
    let (mut socket, _) = tungstenite::connect(url.as_str()).ok()?;

    if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(timeout_ms.clamp(300, 4000))));
    }

    let _ = socket.send(Message::Text("ping".into()));

    let started = Instant::now();
    let deadline = Duration::from_millis(timeout_ms.clamp(300, 4000));
    while started.elapsed() < deadline {
        match socket.read() {
            Ok(Message::Text(text)) => {
                let parsed = parse_sdcp_discovery_response(&text);
                if has_useful_identity_fields(&parsed) {
                    return Some(parsed);
                }
            }
            Ok(Message::Binary(data)) => {
                let text = String::from_utf8_lossy(&data);
                let parsed = parse_sdcp_discovery_response(&text);
                if has_useful_identity_fields(&parsed) {
                    return Some(parsed);
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }

    None
}

fn enrich_sdcp_device_identity_via_websocket(mut device: Value, timeout_ms: u64) -> Value {
    let host = device
        .get("ipAddress")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if host.is_empty() {
        return device;
    }

    let port = device
        .get("port")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
        .and_then(|v| u16::try_from(v).ok())
        .filter(|&p| p >= 1)
        .unwrap_or(DEFAULT_SDCP_PORT);

    let Some(identity) = resolve_sdcp_identity_via_websocket(&host, port, timeout_ms) else {
        return device;
    };

    let host_name = identity
        .get("MainboardID")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let printer_name = identity
        .get("Name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let printer_model = identity
        .get("Model")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let firmware_version = identity
        .get("Version")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();

    if let Some(obj) = device.as_object_mut() {
        if !host_name.is_empty() {
            obj.insert("hostName".to_string(), Value::String(host_name.to_string()));
        }
        if !printer_name.is_empty() {
            obj.insert("printerName".to_string(), Value::String(printer_name.to_string()));
        }
        if !printer_model.is_empty() {
            obj.insert("printerModel".to_string(), Value::String(printer_model.to_string()));
        }
        if !firmware_version.is_empty() {
            obj.insert(
                "firmwareVersion".to_string(),
                Value::String(firmware_version.to_string()),
            );
        }
    }

    device
}

fn now_unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn now_unix_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn looks_like_mainboard_id(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.parse::<Ipv4Addr>().is_ok() {
        return false;
    }
    !trimmed.is_empty()
        && trimmed.len() >= 4
        && trimmed.len() <= 128
        && !trimmed.chars().any(|c| c.is_whitespace())
        && !trimmed.contains('/')
        && trimmed.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn hash_plate_id_from_path(path: &str) -> i64 {
    let mut hash: u32 = 2_166_136_261;
    for b in path.as_bytes() {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(16_777_619);
    }

    let normalized = (hash & 0x7fff_ffff) as i64;
    if normalized <= 0 { 1 } else { normalized }
}

fn normalize_sdcp_comparable_path(value: &str) -> String {
    value
        .trim()
        .replace('\\', "/")
        .split('/')
        .filter(|segment| !segment.trim().is_empty())
        .collect::<Vec<_>>()
        .join("/")
        .to_lowercase()
}

fn sdcp_path_tail(value: &str) -> String {
    let normalized = normalize_sdcp_comparable_path(value);
    normalized
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Whether a listed path is the uploaded file: the whole name with its extension, either
/// as the last path segment or, when a prefix is given, as the full path.
fn is_sdcp_uploaded_file(listed_path: &str, file_name: &str) -> bool {
    let collapse = |value: &str| value.trim().split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/");
    let listed = collapse(listed_path);
    let wanted = file_name.trim();
    if listed.is_empty() || wanted.is_empty() {
        return false;
    }
    if wanted.contains('/') {
        return listed == collapse(wanted);
    }
    listed.rsplit('/').next() == Some(wanted)
}

fn has_file_extension(name: &str) -> bool {
    name.rsplit_once('.')
        .map(|(base, ext)| !base.is_empty() && !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or(false)
}

fn resolve_sdcp_file_list(frame: &Value) -> Vec<Value> {
    frame
        .pointer("/Data/Data/FileList")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
}

fn find_sdcp_plate_path_from_file_list(files: &[Value], plate_id: Option<i64>, name_hint: &str) -> Option<String> {
    let normalized_hint = normalize_sdcp_comparable_path(name_hint);

    for file in files {
        let file_type = file
            .get("type")
            .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)))
            .unwrap_or(1);
        if file_type != 1 {
            continue;
        }

        let full_path = file
            .get("name")
            .or_else(|| file.get("Name"))
            .or_else(|| file.get("path"))
            .or_else(|| file.get("Path"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if full_path.is_empty() {
            continue;
        }

        if let Some(target_id) = plate_id {
            let derived = hash_plate_id_from_path(&full_path);
            if derived == target_id {
                return Some(full_path);
            }
        }

        if !normalized_hint.is_empty() {
            let normalized_path = normalize_sdcp_comparable_path(&full_path);
            let normalized_tail = sdcp_path_tail(&full_path);
            if normalized_path.contains(&normalized_hint) || normalized_tail == normalized_hint {
                return Some(full_path);
            }
        }
    }

    None
}

fn extract_sdcp_string_field(record: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(value) = record.get(*key).and_then(|v| v.as_str()) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn extract_sdcp_i64_field(record: &Value, keys: &[&str]) -> Option<i64> {
    for key in keys {
        if let Some(value) = record.get(*key) {
            if let Some(parsed) = value.as_i64() {
                return Some(parsed);
            }
            if let Some(parsed) = value.as_u64() {
                return i64::try_from(parsed).ok();
            }
            if let Some(parsed) = value.as_f64() {
                if parsed.is_finite() {
                    return Some(parsed.round() as i64);
                }
            }
        }
    }
    None
}

fn parse_sdcp_task_ids_from_response(frame: &Value) -> Vec<String> {
    let data = frame.pointer("/Data/Data").unwrap_or(&Value::Null);
    let mut ids = Vec::<String>::new();

    let candidate_arrays = [
        "HistoryData",
        "historyData",
        "TaskIdList",
        "taskIdList",
        "HistoryTaskIdList",
        "historyTaskIdList",
        "TaskList",
    ];

    for key in candidate_arrays {
        if let Some(values) = data.get(key).and_then(|v| v.as_array()) {
            for value in values {
                if let Some(text) = value.as_str() {
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        ids.push(trimmed.to_string());
                        continue;
                    }
                }

                if let Some(obj) = value.as_object() {
                    for candidate_key in ["TaskId", "taskId", "ID", "id"] {
                        if let Some(text) = obj.get(candidate_key).and_then(|v| v.as_str()) {
                            let trimmed = text.trim();
                            if !trimmed.is_empty() {
                                ids.push(trimmed.to_string());
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    let mut seen = HashSet::<String>::new();
    ids.into_iter().filter(|id| seen.insert(id.to_lowercase())).collect()
}

fn parse_sdcp_task_details_from_response(frame: &Value) -> Vec<Value> {
    let data = frame.pointer("/Data/Data").unwrap_or(&Value::Null);

    for key in [
        "HistoryDetailList",
        "historyDetailList",
        "TaskDetailList",
        "taskDetailList",
        "TaskList",
        "taskList",
        "HistoryList",
        "historyList",
    ] {
        if let Some(values) = data.get(key).and_then(|v| v.as_array()) {
            return values
                .iter()
                .filter(|item| item.is_object())
                .cloned()
                .collect();
        }
    }

    Vec::new()
}

fn is_sdcp_task_status_active(task_status: Option<i64>) -> bool {
    match task_status {
        // SDCP docs describe: 0=Other, 1=Completed, 2=Exceptional, 3=Stopped.
        // Some firmware reports 1 while task is still running, so only explicit
        // exceptional/stopped states are treated as terminal.
        Some(status) => status != 2 && status != 3,
        None => false,
    }
}

fn extract_sdcp_non_negative_i64_field(record: &Value, keys: &[&str]) -> Option<i64> {
    extract_sdcp_i64_field(record, keys).filter(|value| *value >= 0)
}

fn extract_sdcp_positive_i64_field(record: &Value, keys: &[&str]) -> Option<i64> {
    extract_sdcp_i64_field(record, keys).filter(|value| *value > 0)
}

fn parse_sdcp_progress_percent_value(value: &Value) -> Option<f64> {
    let mut numeric = value
        .as_f64()
        .or_else(|| value.as_i64().map(|v| v as f64))
        .or_else(|| value.as_u64().map(|v| v as f64))?;
    if !numeric.is_finite() || numeric < 0.0 {
        return None;
    }
    if numeric <= 1.0 {
        numeric *= 100.0;
    }
    Some(numeric.clamp(0.0, 100.0))
}

fn parse_sdcp_loose_f64_value(value: &Value) -> Option<f64> {
    if let Some(numeric) = value
        .as_f64()
        .or_else(|| value.as_i64().map(|v| v as f64))
        .or_else(|| value.as_u64().map(|v| v as f64))
    {
        return if numeric.is_finite() { Some(numeric) } else { None };
    }

    let raw = value.as_str()?.trim();
    if raw.is_empty() {
        return None;
    }

    let normalized = if raw.contains(',') && raw.contains('.') {
        raw.replace(',', "")
    } else {
        raw.replace(',', ".")
    };

    if let Ok(parsed) = normalized.parse::<f64>() {
        if parsed.is_finite() {
            return Some(parsed);
        }
    }

    let mut token = String::new();
    let mut started = false;
    let mut seen_dot = false;

    for ch in normalized.chars() {
        if !started && (ch == '-' || ch.is_ascii_digit()) {
            token.push(ch);
            started = true;
            continue;
        }

        if started {
            if ch.is_ascii_digit() {
                token.push(ch);
                continue;
            }
            if ch == '.' && !seen_dot {
                token.push(ch);
                seen_dot = true;
                continue;
            }
            break;
        }
    }

    if token.is_empty() || token == "-" || token == "." || token == "-." {
        return None;
    }

    token.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_sdcp_positive_f64_value(value: &Value) -> Option<f64> {
    let numeric = parse_sdcp_loose_f64_value(value)?;
    if !numeric.is_finite() || numeric <= 0.0 {
        return None;
    }
    Some(numeric)
}

fn extract_sdcp_positive_f64_field(record: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|key| record.get(*key).and_then(parse_sdcp_positive_f64_value))
}

fn is_likely_sdcp_total_layer_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();

    if normalized.is_empty() {
        return false;
    }

    if normalized.contains("bottom")
        || normalized.contains("firstlayer")
        || normalized.contains("transition")
        || normalized.contains("current")
        || normalized.contains("already")
        || normalized.contains("printed")
    {
        return false;
    }

    if [
        "totallayer",
        "totallayers",
        "totallayercount",
        "layercount",
        "layerscount",
        "layertotal",
        "totalprintlayer",
        "slicelayercount",
    ]
    .contains(&normalized.as_str())
    {
        return true;
    }

    normalized.contains("layer")
        && (normalized.contains("count") || normalized.contains("total"))
}

fn collect_sdcp_total_layer_candidates(value: &Value, out: &mut Vec<i64>, depth: usize) {
    if depth > 8 {
        return;
    }

    match value {
        Value::Array(items) => {
            for item in items {
                collect_sdcp_total_layer_candidates(item, out, depth + 1);
            }
        }
        Value::Object(map) => {
            for (key, child) in map {
                if is_likely_sdcp_total_layer_key(key) {
                    let parsed = child
                        .as_i64()
                        .or_else(|| child.as_u64().and_then(|v| i64::try_from(v).ok()))
                        .or_else(|| child.as_f64().map(|v| v.round() as i64));
                    if let Some(value) = parsed.filter(|v| *v > 0) {
                        out.push(value);
                    }
                }
                collect_sdcp_total_layer_candidates(child, out, depth + 1);
            }
        }
        _ => {}
    }
}

fn select_sdcp_best_total_layer_candidate(candidates: &[i64], current_layer: Option<i64>) -> Option<i64> {
    let mut unique: Vec<i64> = candidates.iter().copied().filter(|v| *v > 0).collect();
    unique.sort_unstable();
    unique.dedup();
    if unique.is_empty() {
        return None;
    }

    if let Some(current) = current_layer.filter(|v| *v >= 0) {
        let compatible: Vec<i64> = unique.into_iter().filter(|candidate| *candidate >= current).collect();
        return compatible.into_iter().max();
    }

    unique.into_iter().max()
}

fn is_likely_sdcp_current_layer_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();

    if normalized.is_empty() {
        return false;
    }

    if normalized.contains("bottom")
        || normalized.contains("firstlayer")
        || normalized.contains("transition")
        || normalized.contains("count")
        || normalized.contains("total")
        || normalized == "layer"
        || normalized == "layers"
    {
        return false;
    }

    normalized == "currentlayer"
        || normalized == "printedlayer"
        || (normalized.contains("current") && normalized.contains("layer"))
        || (normalized.contains("printed") && normalized.contains("layer"))
}

fn collect_sdcp_current_layer_candidates(value: &Value, out: &mut Vec<i64>, depth: usize) {
    if depth > 8 {
        return;
    }

    match value {
        Value::Array(items) => {
            for item in items {
                collect_sdcp_current_layer_candidates(item, out, depth + 1);
            }
        }
        Value::Object(map) => {
            for (key, child) in map {
                if is_likely_sdcp_current_layer_key(key) {
                    let parsed = child
                        .as_i64()
                        .or_else(|| child.as_u64().and_then(|v| i64::try_from(v).ok()))
                        .or_else(|| child.as_f64().map(|v| v.round() as i64));
                    if let Some(value) = parsed.filter(|v| *v >= 0) {
                        out.push(value);
                    }
                }
                collect_sdcp_current_layer_candidates(child, out, depth + 1);
            }
        }
        _ => {}
    }
}

fn select_sdcp_best_current_layer_candidate(candidates: &[i64], total_layers: Option<i64>) -> Option<i64> {
    let mut unique: Vec<i64> = candidates.iter().copied().filter(|v| *v >= 0).collect();
    unique.sort_unstable();
    unique.dedup();
    if unique.is_empty() {
        return None;
    }

    if let Some(total) = total_layers.filter(|v| *v > 0) {
        let compatible: Vec<i64> = unique.iter().copied().filter(|candidate| *candidate <= total).collect();
        if !compatible.is_empty() {
            return compatible.into_iter().max();
        }
    }

    unique.into_iter().max()
}

fn extract_sdcp_layer_progress_from_task_detail(detail: Option<&Value>) -> (Option<i64>, Option<i64>, Option<f64>) {
    let Some(detail) = detail else {
        return (None, None, None);
    };

    let slice_info = detail
        .get("SliceInformation")
        .or_else(|| detail.get("sliceInformation"))
        .or_else(|| detail.get("SliceInfo"))
        .or_else(|| detail.get("sliceInfo"));

    let explicit_progress = ["Progress", "progress", "ProgressPct", "progressPct", "PrintProgress", "printProgress", "TaskProgress", "taskProgress"]
        .iter()
        .find_map(|key| detail.get(*key).and_then(parse_sdcp_progress_percent_value));

    let end_time = extract_sdcp_non_negative_i64_field(
        detail,
        &["EndTime", "endTime", "FinishTime", "finishTime", "CompleteTime", "completeTime"],
    );
    let task_likely_ended = matches!(end_time, Some(value) if value > 0);

    let direct_current_layer = extract_sdcp_non_negative_i64_field(
        detail,
        &[
            "CurrentLayer", "currentLayer", "current_layer",
            "PrintedLayer", "printedLayer", "printed_layer",
        ],
    );
    let already_printed_layer = extract_sdcp_non_negative_i64_field(
        detail,
        &["AlreadyPrintLayer", "alreadyPrintLayer", "already_print_layer"],
    );

    let direct_total_layers = extract_sdcp_positive_i64_field(
        detail,
        &[
            "TotalLayer", "totalLayer", "LayerCount", "layerCount", "LayersCount", "layersCount", "layer_count", "TotalLayers", "totalLayers",
            "total_layer", "total_layers",
            "total_layer_numbers", "totalLayerNumbers",
            "TotalLayerCount", "totalLayerCount", "LayerTotal", "layerTotal", "TotalPrintLayer", "totalPrintLayer",
            "SliceLayerCount", "sliceLayerCount", "slice_layer_count",
        ],
    )
    .or_else(|| {
        slice_info.and_then(|info| {
            extract_sdcp_positive_i64_field(
                info,
                &[
                    "TotalLayer", "totalLayer", "LayerCount", "layerCount", "LayersCount", "layersCount", "layer_count", "TotalLayers", "totalLayers",
                    "total_layer", "total_layers",
                    "total_layer_numbers", "totalLayerNumbers",
                    "TotalLayerCount", "totalLayerCount", "LayerTotal", "layerTotal", "TotalPrintLayer", "totalPrintLayer",
                    "SliceLayerCount", "sliceLayerCount", "slice_layer_count",
                ],
            )
        })
    });

    let mut recursive_candidates: Vec<i64> = Vec::new();
    collect_sdcp_total_layer_candidates(detail, &mut recursive_candidates, 0);
    if let Some(info) = slice_info {
        collect_sdcp_total_layer_candidates(info, &mut recursive_candidates, 0);
    }
    let recursive_total_layers = select_sdcp_best_total_layer_candidate(&recursive_candidates, direct_current_layer);
    let total_layers = direct_total_layers.or(recursive_total_layers);

    let mut recursive_current_candidates: Vec<i64> = Vec::new();
    collect_sdcp_current_layer_candidates(detail, &mut recursive_current_candidates, 0);
    if let Some(info) = slice_info {
        collect_sdcp_current_layer_candidates(info, &mut recursive_current_candidates, 0);
    }
    let printed_volume_ml = extract_sdcp_positive_f64_field(
        detail,
        &[
            "CurrentLayerTalVolume", "CurrentLayerTotalVolume",
            "currentLayerTalVolume", "currentLayerTotalVolume",
            "PrintedVolume", "printedVolume",
        ],
    );
    let model_volume_ml = slice_info.and_then(|info| {
        extract_sdcp_positive_f64_field(
            info,
            &["volume", "Volume", "modelVolume", "model_volume"],
        )
    });
    let volume_progress_pct = match (printed_volume_ml, model_volume_ml) {
        (Some(printed), Some(total)) if total > 0.0 => Some(((printed / total) * 100.0).clamp(0.0, 100.0)),
        _ => None,
    };
    let volume_derived_current_layer = match (volume_progress_pct, total_layers) {
        (Some(progress), Some(total)) if total > 0 => {
            let raw = (((progress / 100.0) * total as f64).round() as i64).min(total);
            if raw > 0 { Some(raw) } else { None }
        }
        _ => None,
    };
    let progress_derived_current_layer = match (explicit_progress, total_layers) {
        (Some(progress), Some(total)) if total > 0 => {
            let raw = (((progress / 100.0) * total as f64).round() as i64).min(total);
            if raw > 0 { Some(raw) } else { None }
        }
        _ => None,
    };
    let already_printed_layer_candidate = match (already_printed_layer, total_layers) {
        (Some(already), None) => Some(already),
        (Some(already), Some(total)) if total <= 0 => Some(already),
        (Some(already), Some(total)) if already < total => Some(already),
        (Some(already), Some(total)) if already > total => None,
        (Some(already), Some(_total)) => {
            let near_complete = matches!(explicit_progress, Some(progress) if progress >= 99.5)
                || matches!(volume_progress_pct, Some(progress) if progress >= 99.5)
                || task_likely_ended;
            if near_complete { Some(already) } else { None }
        }
        _ => None,
    };
    let suspicious_direct_current = match (direct_current_layer, total_layers, volume_progress_pct) {
        (Some(current), Some(total), _) if current >= total => {
            matches!(explicit_progress, Some(progress) if progress < 99.5)
                || matches!(volume_progress_pct, Some(progress) if progress < 99.5)
                || (!task_likely_ended && explicit_progress.is_none() && volume_progress_pct.is_none())
        }
        _ => false,
    };
    let current_layer = if suspicious_direct_current { None } else { direct_current_layer }
        .or(select_sdcp_best_current_layer_candidate(&recursive_current_candidates, total_layers))
        .or(volume_derived_current_layer)
        .or(progress_derived_current_layer)
        .or(already_printed_layer_candidate);

    let derived_progress = match (current_layer, total_layers) {
        (Some(current), Some(total)) if total > 0 => Some(((current as f64 / total as f64) * 100.0).clamp(0.0, 100.0)),
        _ => None,
    };

    (current_layer, total_layers, explicit_progress.or(derived_progress).or(volume_progress_pct))
}

fn is_sdcp_task_detail_likely_active(detail: Option<&Value>) -> bool {
    let Some(detail) = detail else {
        return false;
    };

    let end_time = extract_sdcp_i64_field(detail, &["EndTime", "endTime", "FinishTime", "finishTime", "CompleteTime", "completeTime"]);
    if end_time.unwrap_or(0) > 0 {
        return false;
    }

    let task_status = extract_sdcp_i64_field(detail, &["TaskStatus", "taskStatus", "Status", "status"]);
    if matches!(task_status, Some(2 | 3)) {
        return false;
    }

    let has_task_identity = extract_sdcp_string_field(detail, &["TaskId", "taskId", "Id", "id"])
        .is_some()
        || extract_sdcp_string_field(detail, &["Filename", "filename", "FileName", "fileName", "Path", "path", "File", "file"])
            .is_some()
        || extract_sdcp_string_field(detail, &["TaskName", "taskName", "Name", "name"])
            .is_some();
    let begin_time = extract_sdcp_i64_field(detail, &["BeginTime", "beginTime", "StartTime", "startTime"]);
    let printed_layer = extract_sdcp_i64_field(detail, &["AlreadyPrintLayer", "alreadyPrintLayer", "CurrentLayer", "currentLayer"]);

    has_task_identity || begin_time.is_some() || printed_layer.is_some() || task_status.is_some()
}

fn resolve_sdcp_active_task_detail(task_details: &[Value], task_id: Option<&str>, job_name: Option<&str>) -> Option<Value> {
    if task_details.is_empty() {
        return None;
    }

    let normalized_task_id = task_id
        .map(|v| v.trim().to_lowercase())
        .filter(|v| !v.is_empty());
    if let Some(target_task_id) = normalized_task_id {
        if let Some(found) = task_details.iter().find(|detail| {
            extract_sdcp_string_field(detail, &["TaskId", "taskId", "Id", "id"])
                .map(|value| value.to_lowercase() == target_task_id)
                .unwrap_or(false)
        }) {
            return Some(found.clone());
        }
    }

    let normalized_job_name = job_name
        .map(normalize_sdcp_comparable_path)
        .filter(|value| !value.is_empty());
    if let Some(target_job_name) = normalized_job_name {
        if let Some(found) = task_details.iter().find(|detail| {
            let detail_path = extract_sdcp_string_field(detail, &["Filename", "filename", "FileName", "fileName", "Path", "path", "File", "file"])
                .unwrap_or_default();
            let detail_task_name = extract_sdcp_string_field(detail, &["TaskName", "taskName", "Name", "name"])
                .unwrap_or_default();
            let comparable_path = normalize_sdcp_comparable_path(&detail_path);
            let comparable_tail = sdcp_path_tail(&detail_path);
            let comparable_task_name = normalize_sdcp_comparable_path(&detail_task_name);
            comparable_path.contains(&target_job_name)
                || comparable_tail == target_job_name
                || comparable_task_name.contains(&target_job_name)
        }) {
            return Some(found.clone());
        }
    }

    if let Some(found) = task_details
        .iter()
        .find(|detail| is_sdcp_task_detail_likely_active(Some(detail)))
    {
        return Some(found.clone());
    }

    task_details.first().cloned()
}

    fn resolve_sdcp_device_via_udp_discovery(host: &str, timeout_ms: u64) -> Option<Value> {
        let normalized_host = host.trim().to_lowercase();
        if normalized_host.is_empty() {
            return None;
        }

        let devices = discover_sdcp_devices_via_udp(timeout_ms);
        devices.into_iter().find(|device| {
            let ip_matches = device
                .get("ipAddress")
                .and_then(|v| v.as_str())
                .map(|ip| ip.trim().eq_ignore_ascii_case(&normalized_host))
                .unwrap_or(false);
            let name_matches = device
                .get("hostName")
                .and_then(|v| v.as_str())
                .map(|name| name.trim().eq_ignore_ascii_case(&normalized_host))
                .unwrap_or(false);
            ip_matches || name_matches
        })
    }

fn frame_topic_lower(frame: &Value) -> String {
    frame
        .get("Topic")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase()
}

/// A loopback host never answers a LAN broadcast, so discovery skips it (and a local
/// stand-in printer never makes the broadcast reach a real one).
fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim();
    trimmed.eq_ignore_ascii_case("localhost") || trimmed.parse::<Ipv4Addr>().map(|ip| ip.is_loopback()).unwrap_or(false)
}

async fn resolve_mainboard_id_for_host(host: &str, port: u16) -> String {
    if is_loopback_host(host) {
        return resolve_mainboard_id_via_websocket(host, port, 1800);
    }
    if let Some(device) = resolve_sdcp_device_via_udp_discovery(host, 1800) {
        let candidate = device
            .get("hostName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if looks_like_mainboard_id(&candidate) {
            return candidate;
        }
    }

    let ws_discovered = resolve_mainboard_id_via_websocket(host, port, 1800);
    if looks_like_mainboard_id(&ws_discovered) {
        return ws_discovered;
    }

    let udp_discovered = resolve_mainboard_id_via_udp(host, 1400);
    if looks_like_mainboard_id(&udp_discovered) {
        return udp_discovered;
    }

    let Some(device) = probe_sdcp_host(host, port, 1800).await else {
        return String::new();
    };
    let enriched = enrich_sdcp_device_identity_via_websocket(device, 1400);
    let host_name = enriched
        .get("hostName")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if looks_like_mainboard_id(&host_name) && !host_name.eq_ignore_ascii_case(host) {
        host_name
    } else {
        String::new()
    }
}

fn resolve_mainboard_id_via_udp(target_host: &str, timeout_ms: u64) -> String {
    let devices = discover_sdcp_devices_via_udp(timeout_ms.clamp(400, 4000));
    let normalized_target = target_host.trim().to_lowercase();
    let matched = devices.into_iter().find(|device| {
        device
            .get("ipAddress")
            .and_then(|v| v.as_str())
            .map(|ip| ip.trim().eq_ignore_ascii_case(&normalized_target))
            .unwrap_or(false)
    });

    let Some(device) = matched else {
        return String::new();
    };

    let candidate = device
        .get("hostName")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    if looks_like_mainboard_id(&candidate) {
        candidate
    } else {
        String::new()
    }
}

fn resolve_mainboard_id_via_websocket(host: &str, port: u16, timeout_ms: u64) -> String {
    let url = format!("ws://{host}:{port}/websocket");
    let Ok((mut socket, _)) = tungstenite::connect(url.as_str()) else {
        return String::new();
    };

    if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(timeout_ms.clamp(500, 5000))));
    }

    let _ = socket.send(Message::Text("ping".into()));

    let started = Instant::now();
    let deadline = Duration::from_millis(timeout_ms.clamp(500, 5000));
    while started.elapsed() < deadline {
        match socket.read() {
            Ok(Message::Text(text)) => {
                if text.trim().eq_ignore_ascii_case("pong") {
                    continue;
                }

                let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let mainboard = frame
                    .pointer("/Data/MainboardID")
                    .and_then(|v| v.as_str())
                    .or_else(|| frame.get("MainboardID").and_then(|v| v.as_str()))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                if looks_like_mainboard_id(&mainboard) {
                    return mainboard;
                }

                let topic = frame_topic_lower(&frame);
                let from_topic = topic.split('/').last().unwrap_or("").trim().to_string();
                if looks_like_mainboard_id(&from_topic) {
                    return from_topic;
                }
            }
            Ok(Message::Binary(data)) => {
                let text = String::from_utf8_lossy(&data).to_string();
                if text.trim().eq_ignore_ascii_case("pong") {
                    continue;
                }

                let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let mainboard = frame
                    .pointer("/Data/MainboardID")
                    .and_then(|v| v.as_str())
                    .or_else(|| frame.get("MainboardID").and_then(|v| v.as_str()))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                if looks_like_mainboard_id(&mainboard) {
                    return mainboard;
                }

                let topic = frame_topic_lower(&frame);
                let from_topic = topic.split('/').last().unwrap_or("").trim().to_string();
                if looks_like_mainboard_id(&from_topic) {
                    return from_topic;
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }

    String::new()
}

/// The board answers each part with `success`; a refusal carries a numeric code in `messages`.
fn read_sdcp_upload_reply(text: &str) -> Option<Value> {
    let parsed: Value = serde_json::from_str(text).ok()?;
    parsed.get("success").and_then(|v| v.as_bool())?;
    Some(parsed)
}

fn sdcp_upload_refusal_code(reply: &Value) -> Option<i64> {
    reply
        .get("messages")
        .and_then(|v| v.as_array())?
        .iter()
        .find_map(|entry| entry.get("message").and_then(|v| v.as_i64()))
}

fn sdcp_upload_reply_outcome(offset: u64, text: &str) -> (u16, Value) {
    let reply = read_sdcp_upload_reply(text);
    info!(
        "[sdcp-v3] upload chunk reply offset={} code={} success={} messages={}",
        offset,
        reply.as_ref().and_then(|r| r.get("code")).cloned().unwrap_or(Value::Null),
        reply.as_ref().and_then(|r| r.get("success")).cloned().unwrap_or(Value::Null),
        reply.as_ref().and_then(|r| r.get("messages")).cloned().unwrap_or(Value::Null),
    );
    let Some(reply) = reply else {
        return (
            502,
            json!({ "ok": false, "unreadable": true, "error": format!("SDCP upload reply at offset {offset} could not be read") }),
        );
    };
    if reply.get("success").and_then(|v| v.as_bool()) == Some(true) {
        return (200, json!({ "ok": true }));
    }
    let printer_code = sdcp_upload_refusal_code(&reply);
    (
        200,
        json!({
            "ok": false,
            "refused": true,
            "printerCode": printer_code,
            "error": format!(
                "SDCP printer refused the chunk at offset {offset} (code {})",
                printer_code.map(|c| c.to_string()).unwrap_or_else(|| "none".to_string())
            ),
        }),
    )
}

async fn sdcp_upload_chunk(payload: &Value) -> (u16, Value) {
    let raw_host = resolve_raw_host(payload);
    let parsed = match parse_host_and_port(&raw_host) {
        Some(parsed) => parsed,
        None => return (400, json!({ "ok": false, "error": "Invalid host or IP address" })),
    };

    let port = resolve_port(payload.get("port"), parsed.1);
    let uuid = payload.get("uuid").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let file_name = payload
        .get("fileName")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let total_size = payload
        .get("totalSize")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.0) as u64)))
        .unwrap_or(0);
    let offset = payload
        .get("offset")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.0) as u64)))
        .unwrap_or(0);
    let chunk_base64 = payload
        .get("chunkBase64")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let file_md5 = payload
        .get("fileMd5")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();

    if uuid.is_empty() || file_name.is_empty() || chunk_base64.is_empty() {
        return (
            400,
            json!({ "ok": false, "error": "Missing required SDCP upload chunk fields" }),
        );
    }
    if file_md5.len() != 32 || !file_md5.chars().all(|c| c.is_ascii_hexdigit()) {
        return (400, json!({ "ok": false, "error": "Missing or invalid MD5 of the whole file" }));
    }

    let chunk_bytes = match base64::engine::general_purpose::STANDARD.decode(chunk_base64.as_bytes()) {
        Ok(bytes) if !bytes.is_empty() => bytes,
        _ => return (400, json!({ "ok": false, "error": "Invalid chunkBase64 payload" })),
    };

    let file_part = match reqwest::multipart::Part::bytes(chunk_bytes)
        .file_name(file_name.clone())
        .mime_str("application/octet-stream")
    {
        Ok(part) => part,
        Err(_) => return (500, json!({ "ok": false, "error": "Failed to prepare SDCP upload chunk" })),
    };

    let form = reqwest::multipart::Form::new()
        .text("S-File-MD5", file_md5)
        .text("Check", "1")
        .text("Offset", offset.to_string())
        .text("Uuid", uuid)
        .text("TotalSize", total_size.to_string())
        .part("File", file_part);

    let response = http_client()
        .post(format!("http://{}:{}/uploadFile/upload", parsed.0, port))
        .multipart(form)
        .timeout(Duration::from_millis(15_000))
        .send()
        .await;

    match response {
        Ok(resp) if resp.status().is_success() => {
            let text = resp.text().await.unwrap_or_default();
            sdcp_upload_reply_outcome(offset, &text)
        }
        Ok(resp) => (
            resp.status().as_u16(),
            json!({
                "ok": false,
                "error": format!("SDCP upload chunk failed (HTTP {})", resp.status().as_u16()),
            }),
        ),
        Err(err) => (502, json!({ "ok": false, "error": err.to_string() })),
    }
}

fn send_sdcp_command_and_await_response(
    host: &str,
    port: u16,
    mainboard_id: &str,
    cmd: u64,
    data: Value,
    timeout_ms: u64,
) -> Option<Value> {
    send_sdcp_command_reporting_send(host, port, mainboard_id, cmd, data, timeout_ms).1
}

/// Like `send_sdcp_command_and_await_response`, but also tells whether the command left
/// this computer at all (`false` = no connection, nothing was sent).
fn send_sdcp_command_reporting_send(
    host: &str,
    port: u16,
    mainboard_id: &str,
    cmd: u64,
    data: Value,
    timeout_ms: u64,
) -> (bool, Option<Value>) {
    let url = format!("ws://{host}:{port}/websocket");
    let (mut socket, _) = match tungstenite::connect(url.as_str()) {
        Ok(connection) => connection,
        Err(_) => return (false, None),
    };

    let effective_timeout_ms = timeout_ms.clamp(700, 7000);

    if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(effective_timeout_ms)));
    }

    let request_id = format!("sdcp-{}-{}-{}", now_unix_millis(), std::process::id(), cmd);
    let payload = json!({
        "Id": "dragonfruit",
        "Data": {
            "Cmd": cmd,
            "Data": data,
            "RequestID": request_id,
            "MainboardID": mainboard_id,
            "TimeStamp": now_unix_seconds(),
            "From": 0
        },
        "Topic": format!("sdcp/request/{mainboard_id}")
    });

    let _ = socket.send(Message::Text("ping".into()));
    if socket.send(Message::Text(payload.to_string().into())).is_err() {
        return (false, None);
    }

    let started = Instant::now();
    let deadline = Duration::from_millis(effective_timeout_ms);
    let expected_topic_prefix = format!("sdcp/response/{}", mainboard_id.to_lowercase());

    while started.elapsed() < deadline {
        match socket.read() {
            Ok(Message::Text(text)) => {
                if text.trim().eq_ignore_ascii_case("pong") {
                    continue;
                }

                let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let topic = frame_topic_lower(&frame);
                if !topic.starts_with(&expected_topic_prefix) {
                    continue;
                }

                let frame_cmd = frame.pointer("/Data/Cmd").and_then(|v| v.as_u64()).unwrap_or(u64::MAX);
                if frame_cmd != cmd {
                    continue;
                }

                let frame_request_id = frame
                    .pointer("/Data/RequestID")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if frame_request_id != request_id {
                    continue;
                }

                return (true, Some(frame));
            }
            Ok(Message::Binary(data)) => {
                let text = String::from_utf8_lossy(&data).to_string();
                if text.trim().eq_ignore_ascii_case("pong") {
                    continue;
                }

                let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let topic = frame_topic_lower(&frame);
                if !topic.starts_with(&expected_topic_prefix) {
                    continue;
                }

                let frame_cmd = frame.pointer("/Data/Cmd").and_then(|v| v.as_u64()).unwrap_or(u64::MAX);
                if frame_cmd != cmd {
                    continue;
                }

                let frame_request_id = frame
                    .pointer("/Data/RequestID")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if frame_request_id != request_id {
                    continue;
                }

                return (true, Some(frame));
            }
            Ok(_) => {}
            Err(err) => {
                let _ = err;
                break;
            }
        }
    }

    (true, None)
}

fn request_sdcp_status_and_attributes(
    host: &str,
    port: u16,
    mainboard_id: &str,
    timeout_ms: u64,
) -> (Option<Value>, Option<Value>) {
    let url = format!("ws://{host}:{port}/websocket");
    let Ok((mut socket, _)) = tungstenite::connect(url.as_str()) else {
        return (None, None);
    };

    if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(timeout_ms.clamp(900, 7000))));
    }

    let _ = socket.send(Message::Text("ping".into()));

    let status_request = json!({
        "Id": "dragonfruit",
        "Data": {
            "Cmd": 0,
            "Data": {},
            "RequestID": format!("sdcp-status-{}", now_unix_seconds()),
            "MainboardID": mainboard_id,
            "TimeStamp": now_unix_seconds(),
            "From": 0
        },
        "Topic": format!("sdcp/request/{mainboard_id}")
    });
    let attr_request = json!({
        "Id": "dragonfruit",
        "Data": {
            "Cmd": 1,
            "Data": {},
            "RequestID": format!("sdcp-attr-{}", now_unix_seconds()),
            "MainboardID": mainboard_id,
            "TimeStamp": now_unix_seconds(),
            "From": 0
        },
        "Topic": format!("sdcp/request/{mainboard_id}")
    });
    let _ = socket.send(Message::Text(status_request.to_string().into()));
    let _ = socket.send(Message::Text(attr_request.to_string().into()));

    let started = Instant::now();
    let deadline = Duration::from_millis(timeout_ms.clamp(900, 7000));
    let status_prefix = format!("sdcp/status/{}", mainboard_id.to_lowercase());
    let attr_prefix = format!("sdcp/attributes/{}", mainboard_id.to_lowercase());
    let mut status_frame: Option<Value> = None;
    let mut attributes_frame: Option<Value> = None;

    while started.elapsed() < deadline {
        match socket.read() {
            Ok(Message::Text(text)) => {
                if text.trim().eq_ignore_ascii_case("pong") {
                    continue;
                }
                let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let topic = frame_topic_lower(&frame);
                if topic.starts_with(&status_prefix) {
                    status_frame = Some(frame);
                } else if topic.starts_with(&attr_prefix) {
                    attributes_frame = Some(frame);
                }
                if status_frame.is_some() && attributes_frame.is_some() {
                    break;
                }
            }
            Ok(Message::Binary(data)) => {
                let text = String::from_utf8_lossy(&data).to_string();
                if text.trim().eq_ignore_ascii_case("pong") {
                    continue;
                }
                let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let topic = frame_topic_lower(&frame);
                if topic.starts_with(&status_prefix) {
                    status_frame = Some(frame);
                } else if topic.starts_with(&attr_prefix) {
                    attributes_frame = Some(frame);
                }
                if status_frame.is_some() && attributes_frame.is_some() {
                    break;
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }

    (status_frame, attributes_frame)
}

fn extract_print_info_from_status_frame(status_frame: Option<&Value>) -> Value {
    let status_obj = status_frame
        .and_then(|f| {
            f.pointer("/Data/Status")
                .or_else(|| f.pointer("/Status"))
                .or_else(|| f.pointer("/Data"))
        })
        .cloned()
        .unwrap_or_else(|| json!({}));
    let print_info = status_frame
        .and_then(|f| {
            f.pointer("/Data/Status/PrintInfo")
                .or_else(|| f.pointer("/Status/PrintInfo"))
                .or_else(|| f.pointer("/Data/PrintInfo"))
                .or_else(|| f.pointer("/PrintInfo"))
        })
        .cloned()
        .unwrap_or_else(|| json!({}));

    let current_machine_statuses: Vec<i64> = if let Some(values) = status_obj.get("CurrentStatus").and_then(|v| v.as_array()) {
        values
            .iter()
            .filter_map(|value| value.as_i64().or_else(|| value.as_u64().and_then(|v| i64::try_from(v).ok())))
            .collect()
    } else {
        status_obj
            .get("CurrentStatus")
            .and_then(|value| value.as_i64().or_else(|| value.as_u64().and_then(|v| i64::try_from(v).ok())))
            .map(|value| vec![value])
            .unwrap_or_default()
    };

    let machine_status_printing = current_machine_statuses.iter().any(|status| *status == 1);
    let machine_status_processing = current_machine_statuses
        .iter()
        .any(|status| *status == 2 || *status == 3 || *status == 4);

    let print_status = print_info.get("Status").and_then(|v| v.as_i64()).unwrap_or(-1);
    let current_layer = extract_sdcp_non_negative_i64_field(
        &print_info,
        &[
            "CurrentLayer", "currentLayer", "current_layer",
            "AlreadyPrintLayer", "alreadyPrintLayer", "already_print_layer",
            "PrintedLayer", "printedLayer", "printed_layer",
        ],
    );
    let total_layers = extract_sdcp_positive_i64_field(
        &print_info,
        &[
            "TotalLayer", "totalLayer", "LayerCount", "layerCount", "LayersCount", "layersCount", "layer_count", "TotalLayers", "totalLayers",
            "total_layer", "total_layers",
            "TotalLayerCount", "totalLayerCount", "LayerTotal", "layerTotal", "TotalPrintLayer", "totalPrintLayer",
            "SliceLayerCount", "sliceLayerCount", "slice_layer_count",
        ],
    );
    let current_ticks = print_info.get("CurrentTicks").and_then(|v| v.as_i64());
    let total_ticks = print_info.get("TotalTicks").and_then(|v| v.as_i64());
    let filename = print_info
        .get("Filename")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let task_id = print_info
        .get("TaskId")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let progress_from_layer = match (current_layer, total_layers) {
        (Some(current), Some(total)) if total > 0 => {
            Some(((current as f64 / total as f64) * 100.0).clamp(0.0, 100.0))
        }
        _ => None,
    };
    let progress_from_ticks = match (current_ticks, total_ticks) {
        (Some(current), Some(total)) if total > 0 => {
            Some(((current as f64 / total as f64) * 100.0).clamp(0.0, 100.0))
        }
        _ => None,
    };
    let eta_sec = match (current_ticks, total_ticks) {
        (Some(current), Some(total)) if total >= current => Some(((total - current) / 1000).max(0)),
        _ => None,
    };

    let (base_state_text, base_state, base_is_printing, base_is_paused) = match print_status {
        0 => ("Idle", "idle", false, false),
        1..=5 => ("Printing", "printing", true, false),
        6 => ("Paused", "paused", true, true),
        7 => ("Stopping", "canceling", false, false),
        8 | 9 => ("Idle", "idle", false, false),
        10 => ("Processing", "processing", false, false),
        _ => ("Online", "online", false, false),
    };

    let is_paused = base_is_paused;
    let is_printing = if is_paused {
        true
    } else {
        base_is_printing || machine_status_printing
    };
    let state = if is_paused {
        "paused"
    } else if is_printing {
        "printing"
    } else if base_state == "online" && machine_status_processing {
        "processing"
    } else {
        base_state
    };
    let state_text = if is_paused {
        "Paused"
    } else if is_printing {
        "Printing"
    } else if base_state_text == "Online" && machine_status_processing {
        "Processing"
    } else {
        base_state_text
    };

    json!({
        "stateText": state_text,
        "state": state,
        "isPrinting": is_printing,
        "isPaused": is_paused,
        "progressPct": progress_from_layer.or(progress_from_ticks),
        "currentLayer": current_layer,
        "totalLayers": total_layers,
        "etaSec": eta_sec,
        "jobName": filename,
        "taskId": task_id,
    })
}

fn discover_sdcp_devices_via_udp(timeout_ms: u64) -> Vec<Value> {
    let socket = match UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)) {
        Ok(socket) => socket,
        Err(_) => return Vec::new(),
    };

    if socket.set_broadcast(true).is_err() {
        return Vec::new();
    }

    let _ = socket.set_read_timeout(Some(Duration::from_millis(120)));

    let mut targets: Vec<Ipv4Addr> = vec![Ipv4Addr::new(255, 255, 255, 255)];
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }

            if let if_addrs::IfAddr::V4(v4) = iface.addr {
                targets.push(to_broadcast_address(v4.ip, v4.netmask));
            }
        }
    }

    let packet = b"M99999";
    for target in targets {
        let _ = socket.send_to(packet, SocketAddrV4::new(target, DEFAULT_SDCP_DISCOVERY_PORT));
    }

    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let start = Instant::now();
    let total_timeout = Duration::from_millis(timeout_ms.clamp(300, 12_000));

    while start.elapsed() < total_timeout {
        let mut buffer = [0u8; 4096];
        match socket.recv_from(&mut buffer) {
            Ok((size, sender)) => {
                let ip = sender.ip().to_string();
                if !seen.insert(ip.clone()) {
                    continue;
                }

                let parsed = parse_sdcp_discovery_response(std::str::from_utf8(&buffer[..size]).unwrap_or(""));

                let host_name = parsed
                    .get("MainboardID")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let printer_name = parsed
                    .get("Name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let printer_model = parsed
                    .get("Model")
                    .and_then(|v| v.as_str())
                    .unwrap_or("SDCP 3.0.0")
                    .trim()
                    .to_string();
                let firmware_version = parsed
                    .get("Version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();

                found.push(json!({
                    "ipAddress": ip,
                    "port": DEFAULT_SDCP_PORT,
                    "hostName": if host_name.is_empty() { sender.ip().to_string() } else { host_name },
                    "printerName": if printer_name.is_empty() { "SDCP Printer" } else { printer_name.as_str() },
                    "printerModel": printer_model,
                    "statusText": "Discovered via SDCP UDP broadcast",
                    "state": "online",
                    "firmwareVersion": firmware_version,
                }));
            }
            Err(_) => {
                // timeout tick; continue until total timeout elapses
            }
        }
    }

    found
}

async fn probe_sdcp_host(host: &str, port: u16, timeout_ms: u64) -> Option<Value> {
    let response = http_client()
        .head(format!("http://{host}:{port}/uploadFile/upload"))
        .timeout(Duration::from_millis(timeout_ms))
        .send()
        .await
        .ok()?;

    let status = response.status().as_u16();

    Some(json!({
        "ipAddress": host,
        "port": port,
        "hostName": host,
        "printerName": "SDCP Printer",
        "printerModel": "SDCP 3.0.0",
        "statusText": format!("Reachable (HTTP {status})"),
        "state": "online",
        "firmwareVersion": "",
    }))
}

async fn sdcp_connect(payload: &Value) -> (u16, Value) {
    let raw_host = resolve_raw_host(payload);
    let parsed = match parse_host_and_port(&raw_host) {
        Some(parsed) => parsed,
        None => return (400, json!({ "error": "Invalid host or IP address" })),
    };

    let port = resolve_port(payload.get("port"), parsed.1);
    match probe_sdcp_host(&parsed.0, port, 3500).await {
        Some(device) => {
            // enrich_sdcp_device_identity_via_websocket uses synchronous tungstenite
            // (blocking up to 1800 ms). Move it off the async executor thread.
            let enriched = tokio::task::spawn_blocking(move || enrich_sdcp_device_identity_via_websocket(device, 1800))
                .await
                .unwrap_or_else(|_| json!({}));
            (
            200,
            json!({
                "connected": true,
                "mode": "sdcp",
                "hostName": enriched.get("hostName").cloned().unwrap_or(Value::String(parsed.0.clone())),
                "printerName": enriched.get("printerName").cloned().unwrap_or(Value::String("SDCP Printer".to_string())),
                "printerModel": enriched.get("printerModel").cloned().unwrap_or(Value::String("SDCP 3.0.0".to_string())),
                "ipAddress": enriched.get("ipAddress").cloned().unwrap_or(Value::String(parsed.0.clone())),
                "port": port,
                "statusText": enriched.get("statusText").cloned().unwrap_or(Value::String("Reachable".to_string())),
                "state": enriched.get("state").cloned().unwrap_or(Value::String("online".to_string())),
                "firmwareVersion": enriched.get("firmwareVersion").cloned().unwrap_or(Value::String("".to_string())),
            }),
        )
        }
        None => (
            200,
            json!({
                "connected": false,
                "mode": "sdcp",
                "hostName": parsed.0,
                "printerName": "",
                "ipAddress": parsed.0,
                "port": port,
                "statusText": "SDCP host unreachable",
                "state": "",
                "firmwareVersion": "",
            }),
        ),
    }
}

async fn sdcp_discover(payload: &Value) -> (u16, Value) {
    let mode = payload.get("mode").and_then(|v| v.as_str()).unwrap_or("sdcp");
    if mode != "sdcp" {
        return (400, json!({ "error": "Unsupported network mode" }));
    }

    let scan_scope = match payload.get("scanScope").and_then(|v| v.as_str()) {
        Some("all") | Some("local-hostnames") | Some("subnet") => {
            payload.get("scanScope").and_then(|v| v.as_str()).unwrap_or("all")
        }
        _ => "all",
    };

    let progressive = payload
        .get("progressive")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let batch_start = payload
        .get("batchStart")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
        .unwrap_or(0);

    let probe_timeout_ms = payload
        .get("probeTimeoutMs")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
        .map(|v| v.clamp(250, 8000))
        .unwrap_or(1200);

    info!("[sdcp/discover] starting UDP broadcast (timeout={}ms)", probe_timeout_ms);
    // discover_sdcp_devices_via_udp blocks on a UDP socket for the full probe_timeout_ms.
    // Running synchronous socket work on a dedicated blocking thread prevents stalling
    // the Tokio executor and keeps the Tauri/tao event loop alive on Windows.
    let mut devices = tokio::task::spawn_blocking(move || discover_sdcp_devices_via_udp(probe_timeout_ms))
        .await
        .unwrap_or_default();
    info!("[sdcp/discover] UDP broadcast complete: {} device(s) found", devices.len());

    // Optional fallback probe for manually supplied host when UDP is blocked.
    let raw_host = resolve_raw_host(payload);
    if let Some((host, port)) = parse_host_and_port(&raw_host) {
        let already_present = devices.iter().any(|device| {
            let ip_matches = device
                .get("ipAddress")
                .and_then(|v| v.as_str())
                .map(|ip| ip.eq_ignore_ascii_case(&host))
                .unwrap_or(false);
            let host_matches = device
                .get("hostName")
                .and_then(|v| v.as_str())
                .map(|name| name.eq_ignore_ascii_case(&host))
                .unwrap_or(false);
            ip_matches || host_matches
        });

        if !already_present {
            if let Some(device) = probe_sdcp_host(&host, port, probe_timeout_ms).await {
                devices.push(device);
            }
        }
    }

    // Enrich each device in parallel using blocking threads — sequential enrichment
    // (each taking up to 1500 ms via tungstenite) would hold the executor for N×1500 ms.
    info!("[sdcp/discover] enriching {} device(s) in parallel", devices.len());
    let handles: Vec<_> = devices
        .into_iter()
        .map(|device| tokio::task::spawn_blocking(move || enrich_sdcp_device_identity_via_websocket(device, 1500)))
        .collect();
    let mut enriched = Vec::with_capacity(handles.len());
    for handle in handles {
        match handle.await {
            Ok(device) => enriched.push(device),
            Err(e) => warn!("[sdcp/discover] enrichment task panicked: {e}"),
        }
    }
    devices = enriched;
    info!("[sdcp/discover] enrichment complete");

    (
        200,
        json!({
            "mode": "sdcp",
            "devices": devices,
            "scannedHosts": devices.len(),
            "scannedEndpoints": devices.len(),
            "scannedLocalHostnames": 0,
            "scannedSubnetHosts": 0,
            "scanScope": scan_scope,
            "progressive": progressive,
            "totalEndpoints": devices.len(),
            "batchStart": batch_start,
            "batchSize": devices.len(),
            "nextBatchStart": batch_start,
            "done": true,
        }),
    )
}

async fn sdcp_printer_status(payload: &Value) -> (u16, Value) {
    let raw_host = resolve_raw_host(payload);
    let parsed = match parse_host_and_port(&raw_host) {
        Some(parsed) => parsed,
        None => {
            warn!(
                "[sdcp-v3][printer/status] invalid-host {}",
                json!({
                    "rawHost": raw_host,
                    "payloadMainboardId": payload.get("mainboardId").and_then(|v| v.as_str()).unwrap_or("").trim(),
                })
            );
            return (
                400,
                json!({
                    "ok": false,
                    "connected": false,
                    "error": "Invalid host or IP address",
                }),
            )
        }
    };

    let port = resolve_port(payload.get("port"), parsed.1);

    let Some(probed_device) = probe_sdcp_host(&parsed.0, port, 6500).await else {
        warn!(
            "[sdcp-v3][printer/status] probe-failed {}",
            json!({
                "host": parsed.0,
                "port": port,
            })
        );
        return (
            503,
            json!({
                "ok": false,
                "connected": false,
                "mode": "sdcp",
                "hostName": parsed.0,
                "printerName": "",
                "ipAddress": parsed.0,
                "port": port,
                "stateText": "Offline",
                "statusText": "SDCP discovery did not respond",
                "state": "offline",
                "isPrinting": false,
                "isPaused": false,
                "progressPct": Value::Null,
                "currentLayer": Value::Null,
                "totalLayers": Value::Null,
                "plateId": Value::Null,
                "jobName": Value::Null,
                "etaSec": Value::Null,
            }),
        );
    };

    let device = enrich_sdcp_device_identity_via_websocket(probed_device, 1400);

    let payload_mainboard = payload
        .get("mainboardId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    if looks_like_mainboard_id(&payload_mainboard) {
        store_cached_mainboard_id(&parsed.0, port, &payload_mainboard);
    }

    let mainboard_id = if looks_like_mainboard_id(&payload_mainboard) {
        payload_mainboard
    } else if let Some(cached) = read_cached_mainboard_id(&parsed.0, port) {
        cached
    } else {
        let resolved = resolve_mainboard_id_for_host(&parsed.0, port).await;
        if looks_like_mainboard_id(&resolved) {
            store_cached_mainboard_id(&parsed.0, port, &resolved);
            resolved
        } else {
            String::new()
        }
    };

    if looks_like_mainboard_id(&mainboard_id) {
        store_cached_mainboard_id(&parsed.0, port, &mainboard_id);
    }

    let (status_frame, attributes_frame) = if mainboard_id.is_empty() {
        (None, None)
    } else {
        request_sdcp_status_and_attributes(&parsed.0, port, &mainboard_id, SDCP_STATUS_WS_TIMEOUT_MS)
    };

    let print_info = extract_print_info_from_status_frame(status_frame.as_ref());
    let mut task_detail_ack: Option<i64> = None;
    let mut active_task_detail: Option<Value> = None;

    if !mainboard_id.is_empty() {
        let explicit_task_id = print_info
            .get("taskId")
            .and_then(|v| v.as_str())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let task_ids = if let Some(task_id) = explicit_task_id.clone() {
            vec![task_id]
        } else {
            let history_response = send_sdcp_command_and_await_response(
                &parsed.0,
                port,
                &mainboard_id,
                320,
                json!({}),
                3200,
            );
            history_response
                .as_ref()
                .map(parse_sdcp_task_ids_from_response)
                .unwrap_or_default()
                .into_iter()
                .take(20)
                .collect::<Vec<_>>()
        };
        if !task_ids.is_empty() {
            let detail_response = send_sdcp_command_and_await_response(
                &parsed.0,
                port,
                &mainboard_id,
                321,
                json!({
                    "TaskIdList": task_ids,
                    "Id": task_ids,
                }),
                4200,
            );

            task_detail_ack = detail_response
                .as_ref()
                .and_then(|f| f.pointer("/Data/Data/Ack"))
                .and_then(|v| v.as_i64());

            let task_details = detail_response
                .as_ref()
                .map(parse_sdcp_task_details_from_response)
                .unwrap_or_default();

            let print_task_id = print_info.get("taskId").and_then(|v| v.as_str());
            let print_job_name = print_info.get("jobName").and_then(|v| v.as_str());
            active_task_detail = resolve_sdcp_active_task_detail(&task_details, print_task_id, print_job_name);
        }
    }

    let active_task_status = active_task_detail
        .as_ref()
        .and_then(|detail| extract_sdcp_i64_field(detail, &["TaskStatus", "taskStatus", "Status", "status"]));
    let active_task_thumbnail = active_task_detail
        .as_ref()
        .and_then(|detail| extract_sdcp_string_field(detail, &["Thumbnail", "thumbnail", "ThumbnailUrl", "thumbnailUrl", "ThumbnailPath", "thumbnailPath"]));
    let active_task_id = active_task_detail
        .as_ref()
        .and_then(|detail| extract_sdcp_string_field(detail, &["TaskId", "taskId", "Id", "id"]));
    let active_task_path = active_task_detail
        .as_ref()
        .and_then(|detail| extract_sdcp_string_field(detail, &["Filename", "filename", "FileName", "fileName", "Path", "path", "File", "file"]));
    let active_task_name = active_task_detail
        .as_ref()
        .and_then(|detail| extract_sdcp_string_field(detail, &["TaskName", "taskName", "Name", "name"]));
    let has_current_task_identity = print_info
        .get("taskId")
        .and_then(|v| v.as_str())
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
        || print_info
            .get("jobName")
            .and_then(|v| v.as_str())
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
    let has_active_task_heuristic = is_sdcp_task_detail_likely_active(active_task_detail.as_ref());
    let has_resolved_active_task_identity = active_task_id.is_some()
        || active_task_path.is_some()
        || active_task_name.is_some();
    let active_task_definitely_ended = active_task_detail.is_some() && !has_active_task_heuristic;
    let active_task_running = !active_task_definitely_ended
        && (has_current_task_identity || has_active_task_heuristic || has_resolved_active_task_identity)
        && is_sdcp_task_status_active(active_task_status);
    let (task_detail_current_layer, task_detail_total_layers, task_detail_progress_pct) =
        extract_sdcp_layer_progress_from_task_detail(active_task_detail.as_ref());

    let print_info_current_layer = print_info
        .get("currentLayer")
        .and_then(|v| v.as_i64())
        .filter(|v| *v > 0);
    let print_info_total_layers = print_info
        .get("totalLayers")
        .and_then(|v| v.as_i64())
        .filter(|v| *v > 0);
    let print_info_progress_pct = print_info
        .get("progressPct")
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| v.clamp(0.0, 100.0));

    let resolved_current_layer = print_info_current_layer.or(task_detail_current_layer);
    let suspicious_task_detail_total = print_info_total_layers.is_none()
        && active_task_running
        && resolved_current_layer.is_some()
        && resolved_current_layer.unwrap_or(0) > 0
        && task_detail_total_layers.is_some()
        && task_detail_total_layers.unwrap_or(0) <= resolved_current_layer.unwrap_or(0);
    let resolved_total_layers = print_info_total_layers
        .or_else(|| if suspicious_task_detail_total { None } else { task_detail_total_layers });
    let resolved_progress_pct = print_info_progress_pct
        .or_else(|| match (resolved_current_layer, resolved_total_layers) {
            (Some(current), Some(total)) if total > 0 => {
                Some(((current as f64 / total as f64) * 100.0).clamp(0.0, 100.0))
            }
            _ => if resolved_total_layers.is_some() { task_detail_progress_pct } else { None },
        });

    let print_info_is_printing = print_info
        .get("isPrinting")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let print_info_is_paused = print_info
        .get("isPaused")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let resolved_is_printing = print_info_is_printing || active_task_running;
    let resolved_state = if print_info_is_paused {
        "paused".to_string()
    } else if resolved_is_printing {
        "printing".to_string()
    } else {
        print_info
            .get("state")
            .and_then(|v| v.as_str())
            .unwrap_or("online")
            .to_string()
    };
    let resolved_state_text = if print_info_is_paused {
        "Paused".to_string()
    } else if resolved_is_printing {
        "Printing".to_string()
    } else {
        print_info
            .get("stateText")
            .and_then(|v| v.as_str())
            .unwrap_or("Online")
            .to_string()
    };
    let resolved_job_name = print_info
        .get("jobName")
        .and_then(|v| v.as_str())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or(active_task_name.clone())
        .or_else(|| {
            active_task_path.as_ref().map(|path| {
                path
                    .split('/')
                    .filter(|s| !s.is_empty())
                    .last()
                    .unwrap_or(path.as_str())
                    .to_string()
            })
        });
    let resolved_plate_key = active_task_path
        .clone()
        .or(active_task_id.clone())
        .or_else(|| {
            print_info
                .get("taskId")
                .and_then(|v| v.as_str())
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        })
        .or_else(|| resolved_job_name.clone());

    let firmware_from_attrs = attributes_frame
        .as_ref()
        .and_then(|f| {
            f.pointer("/Data/Attributes/FirmwareVersion")
                .or_else(|| f.pointer("/Attributes/FirmwareVersion"))
        })
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    (
        200,
        json!({
            "ok": true,
            "connected": true,
            "mode": "sdcp",
            "hostName": device.get("hostName").cloned().unwrap_or(Value::String(parsed.0.clone())),
            "printerName": device.get("printerName").cloned().unwrap_or(Value::String("SDCP Printer".to_string())),
            "printerModel": device.get("printerModel").cloned().unwrap_or(Value::String("SDCP 3.0.0".to_string())),
            "ipAddress": device.get("ipAddress").cloned().unwrap_or(Value::String(parsed.0.clone())),
            "port": port,
            "mainboardId": mainboard_id,
            "firmwareVersion": if firmware_from_attrs.is_empty() {
                device.get("firmwareVersion").cloned().unwrap_or(Value::String("".to_string()))
            } else {
                Value::String(firmware_from_attrs)
            },
            "stateText": resolved_state_text,
            "statusText": device.get("statusText").cloned().unwrap_or(Value::String("Online".to_string())),
            "state": resolved_state,
            "isPrinting": resolved_is_printing,
            "isPaused": print_info_is_paused,
            "progressPct": resolved_progress_pct,
            "currentLayer": resolved_current_layer,
            "totalLayers": resolved_total_layers,
            "plateId": resolved_plate_key
                .as_ref()
                .map(|v| Value::from(hash_plate_id_from_path(v)))
                .unwrap_or(Value::Null),
            "jobName": resolved_job_name.map(Value::String).unwrap_or(Value::Null),
            "etaSec": print_info.get("etaSec").cloned().unwrap_or(Value::Null),
            "taskId": active_task_id
                .or_else(|| {
                    print_info
                        .get("taskId")
                        .and_then(|v| v.as_str())
                        .map(|v| v.trim().to_string())
                        .filter(|v| !v.is_empty())
                })
                .map(Value::String)
                .unwrap_or(Value::Null),
            "taskStatus": active_task_status.map(Value::from).unwrap_or(Value::Null),
            "thumbnailPath": active_task_thumbnail.map(Value::String).unwrap_or(Value::Null),
            "taskDetailOk": task_detail_ack.map(|ack| ack == 0).map(Value::Bool).unwrap_or(Value::Null),
        }),
    )
}

async fn sdcp_plates_list(payload: &Value) -> (u16, Value) {
    let raw_host = resolve_raw_host(payload);
    let parsed = match parse_host_and_port(&raw_host) {
        Some(parsed) => parsed,
        None => {
            return (
                400,
                json!({ "ok": false, "metadataReady": false, "error": "Invalid host or IP address", "plates": [] }),
            )
        }
    };
    let port = resolve_port(payload.get("port"), parsed.1);
    let payload_mainboard = payload
        .get("mainboardId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let mainboard_id = if looks_like_mainboard_id(&payload_mainboard) {
        payload_mainboard
    } else {
        resolve_mainboard_id_for_host(&parsed.0, port).await
    };

    if mainboard_id.is_empty() {
        return (
            200,
            json!({
                "ok": false,
                "metadataReady": false,
                "error": "Unable to resolve SDCP mainboard ID for file list command.",
                "matchedPlate": Value::Null,
                "plates": [],
            }),
        );
    }

    let storage_path = normalize_sdcp_storage_path(
        payload.get("storagePath")
            .or_else(|| payload.get("source"))
            .or_else(|| payload.get("url")),
    );

    let response = send_sdcp_command_and_await_response(
        &parsed.0,
        port,
        &mainboard_id,
        258,
        json!({ "Url": storage_path }),
        3200,
    );
    let ack = response
        .as_ref()
        .and_then(|f| f.pointer("/Data/Data/Ack"))
        .and_then(|v| v.as_i64())
        .unwrap_or(-1);

    let files = response
        .as_ref()
        .and_then(|f| f.pointer("/Data/Data/FileList"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut plates: Vec<Value> = Vec::new();
    for file in files {
        let file_type = file.get("type").and_then(|v| v.as_i64()).unwrap_or(-1);
        if file_type != 1 {
            continue;
        }

        let full_path = file
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if full_path.is_empty() {
            continue;
        }
        let plate_name = full_path
            .split('/')
            .filter(|s| !s.is_empty())
            .last()
            .unwrap_or(full_path.as_str())
            .to_string();
        let plate_id = hash_plate_id_from_path(&full_path);

        plates.push(json!({
            "PlateID": plate_id,
            "plateId": plate_id,
            "Path": full_path,
            "path": full_path,
            "Name": plate_name,
            "name": plate_name,
        }));
    }

    let requested_plate_id = payload.get("plateId").and_then(|v| v.as_i64());
    let requested_file = payload
        .get("fileName")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let requested_job = payload
        .get("jobName")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();

    let matched_plate = plates.iter().find(|plate| {
        if !requested_file.is_empty() {
            let path = plate.get("Path").and_then(|v| v.as_str()).unwrap_or("");
            return is_sdcp_uploaded_file(path, &requested_file);
        }
        if let Some(id) = requested_plate_id {
            return plate
                .get("PlateID")
                .and_then(|v| v.as_i64())
                .map(|pid| pid == id)
                .unwrap_or(false);
        }

        if !requested_job.is_empty() {
            let path = plate
                .get("Path")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            let name = plate
                .get("Name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            return path.contains(&requested_job) || name.contains(&requested_job);
        }

        false
    }).cloned();

    (
        200,
        json!({
            "ok": ack == 0,
            "metadataReady": matched_plate.is_some() || (requested_job.is_empty() && requested_file.is_empty()),
            "matchedPlate": matched_plate.unwrap_or(Value::Null),
            "plates": plates,
            "error": if ack == 0 { Value::Null } else { Value::String("SDCP file list request failed.".to_string()) },
        }),
    )
}

async fn sdcp_webcam_info(payload: &Value) -> (u16, Value) {
    let raw_host = resolve_raw_host(payload);
    let parsed = match parse_host_and_port(&raw_host) {
        Some(parsed) => parsed,
        None => {
            return (
                400,
                json!({ "ok": false, "available": false, "message": "Invalid host or IP address" }),
            )
        }
    };

    let port = resolve_port(payload.get("port"), parsed.1);
    let payload_mainboard = payload
        .get("mainboardId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let key_mainboard = if payload_mainboard.is_empty() {
        "passive-rtsp".to_string()
    } else {
        payload_mainboard
    };
    let cache_key = webcam_cache_key(&parsed.0, port, &key_mainboard);

    if let Some(cached_stream_url) = read_cached_webcam_urls(&cache_key) {
        let cached_stream_is_rtsp = cached_stream_url.starts_with("rtsp://")
            || cached_stream_url.starts_with("rtsps://");

        if cached_stream_is_rtsp {
            return (
                200,
                json!({
                    "ok": true,
                    "available": true,
                    "streamUrl": Value::String(cached_stream_url.clone()),
                    "externalStreamUrl": Value::String(cached_stream_url),
                    "snapshotUrl": Value::Null,
                    "message": "Using cached SDCP RTSP stream (direct).".to_string(),
                }),
            );
        }

        return (
            200,
            json!({
                "ok": true,
                "available": true,
                "streamUrl": Value::String(cached_stream_url.clone()),
                "externalStreamUrl": Value::String(cached_stream_url),
                "snapshotUrl": Value::Null,
                "message": "Using cached SDCP webcam stream.".to_string(),
            }),
        );
    }

    let direct_rtsp_url = format!("rtsp://{}:554/video", parsed.0);
    store_cached_webcam_urls(&cache_key, &direct_rtsp_url);

    (
        200,
        json!({
            "ok": true,
            "available": true,
            "streamUrl": Value::String(direct_rtsp_url.clone()),
            "externalStreamUrl": Value::String(direct_rtsp_url),
            "snapshotUrl": Value::Null,
            "message": "Using direct SDCP RTSP stream (no local proxy).".to_string(),
        }),
    )
}

fn normalize_sdcp_storage_path(value: Option<&Value>) -> String {
    let raw = value
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if raw.is_empty() {
        return "/local/".to_string();
    }

    let lower = raw.to_lowercase();
    match lower.as_str() {
        "local" | "/local" => "/local/".to_string(),
        "usb" | "/usb" => "/usb/".to_string(),
        _ if lower.starts_with("/usb/") => {
            let remainder = raw.get(5..).unwrap_or("").trim_start_matches('/');
            if remainder.is_empty() {
                "/usb/".to_string()
            } else {
                format!("/usb/{}", remainder)
            }
        }
        _ if lower.starts_with("/local/") => {
            let remainder = raw.get(7..).unwrap_or("").trim_start_matches('/');
            if remainder.is_empty() {
                "/local/".to_string()
            } else {
                format!("/local/{}", remainder)
            }
        }
        _ if raw.starts_with('/') => raw,
        _ => format!("/{}", raw),
    }
}

async fn sdcp_toggle_feature(payload: &Value, cmd: u64, feature_label: &str, enabled: bool) -> (u16, Value) {
    let raw_host = resolve_raw_host(payload);
    let parsed = match parse_host_and_port(&raw_host) {
        Some(parsed) => parsed,
        None => return (400, json!({ "ok": false, "error": "Invalid host or IP address" })),
    };
    let port = resolve_port(payload.get("port"), parsed.1);

    let payload_mainboard = payload
        .get("mainboardId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let mainboard_id = if looks_like_mainboard_id(&payload_mainboard) {
        payload_mainboard
    } else {
        resolve_mainboard_id_for_host(&parsed.0, port).await
    };

    if mainboard_id.is_empty() {
        return (
            200,
            json!({ "ok": false, "error": format!("Unable to resolve SDCP mainboard ID for {feature_label} command.") }),
        );
    }

    let response = send_sdcp_command_and_await_response(
        &parsed.0,
        port,
        &mainboard_id,
        cmd,
        json!({ "Enable": if enabled { 1 } else { 0 } }),
        3200,
    );
    let ack = response
        .as_ref()
        .and_then(|f| f.pointer("/Data/Data/Ack"))
        .and_then(|v| v.as_i64())
        .unwrap_or(-1);
    let ack_description = match (cmd, ack) {
        (386, 0) => "success",
        (386, 1) => "exceeded maximum simultaneous streaming limit",
        (386, 2) => "camera does not exist",
        (386, 3) => "unknown error",
        (387, 0) => "success",
        (387, 1) => "unknown error",
        (_, -1) => "no/invalid Ack in SDCP response",
        _ => "unknown Ack",
    };
    let normalized_feature_label = if feature_label.trim().is_empty() {
        "feature"
    } else {
        feature_label.trim()
    };
    let ack_label = if ack < 0 { "unknown".to_string() } else { ack.to_string() };

    (
        200,
        json!({
            "ok": ack == 0,
            "ack": ack,
            "ackDescription": ack_description,
            "message": if ack == 0 {
                format!("SDCP command {normalized_feature_label} {} accepted.", if enabled { "enable" } else { "disable" })
            } else {
                format!("SDCP command {normalized_feature_label} {} rejected (Ack {}: {}).", if enabled { "enable" } else { "disable" }, ack_label, ack_description)
            },
            "error": if ack == 0 {
                Value::Null
            } else {
                Value::String(format!("SDCP {normalized_feature_label} {} failed (Ack {}: {}).", if enabled { "enable" } else { "disable" }, ack_label, ack_description))
            },
            "rawResponse": response.unwrap_or(Value::Null),
        }),
    )
}

async fn sdcp_control_operation(payload: &Value, cmd: u64, op_label: &str) -> (u16, Value) {
    let raw_host = resolve_raw_host(payload);
    let parsed = match parse_host_and_port(&raw_host) {
        Some(parsed) => parsed,
        None => return (400, json!({ "ok": false, "error": "Invalid host or IP address" })),
    };
    let port = resolve_port(payload.get("port"), parsed.1);

    let payload_mainboard = payload
        .get("mainboardId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let mainboard_id = if looks_like_mainboard_id(&payload_mainboard) {
        payload_mainboard
    } else {
        resolve_mainboard_id_for_host(&parsed.0, port).await
    };
    if mainboard_id.is_empty() {
        return (200, json!({ "ok": false, "error": "Unable to resolve SDCP mainboard ID for control command." }));
    }

    let mut data = json!({});
    if cmd == 128 {
        let filename = payload
            .get("filename")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let job_name = payload
            .get("jobName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let path = payload
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let resolved_filename = if !filename.is_empty() {
            filename
        } else if !path.is_empty() {
            path
        } else if !job_name.is_empty() {
            if has_file_extension(&job_name) { job_name } else { String::new() }
        } else {
            let requested_plate_id = payload
                .get("plateId")
                .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)));
            let plate_name_hint = payload
                .get("plateName")
                .or_else(|| payload.get("jobName"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();

            let storage_path = normalize_sdcp_storage_path(
                payload
                    .get("storagePath")
                    .or_else(|| payload.get("source"))
                    .or_else(|| payload.get("url")),
            );

            let list_response = send_sdcp_command_and_await_response(
                &parsed.0,
                port,
                &mainboard_id,
                258,
                json!({ "Url": storage_path }),
                3200,
            );

            list_response
                .as_ref()
                .map(resolve_sdcp_file_list)
                .and_then(|files| find_sdcp_plate_path_from_file_list(&files, requested_plate_id, &plate_name_hint))
                .unwrap_or_default()
        };

        if resolved_filename.is_empty() {
            return (
                400,
                json!({
                    "ok": false,
                    "error": "Start printing requires filename/path/jobName, or a resolvable plateId for SDCP Cmd 128.",
                }),
            );
        }

        data = json!({
            "Filename": resolved_filename,
            "StartLayer": 0
        });
    }

    let response = send_sdcp_command_and_await_response(&parsed.0, port, &mainboard_id, cmd, data, 3200);
    let ack = response
        .as_ref()
        .and_then(|f| f.pointer("/Data/Data/Ack"))
        .and_then(|v| v.as_i64())
        .unwrap_or(-1);

    (
        200,
        json!({
            "ok": ack == 0,
            "ack": ack,
            "message": if ack == 0 {
                format!("SDCP command {op_label} accepted.")
            } else {
                format!("SDCP command {op_label} rejected (Ack {}).", if ack < 0 { "unknown".to_string() } else { ack.to_string() })
            },
            "error": if ack == 0 { Value::Null } else { Value::String(format!("SDCP {op_label} failed.")) },
        }),
    )
}

const SDCP_READ_TIMEOUT_MS: u64 = 3200;
const SDCP_START_ACK_TIMEOUT_MS: u64 = 3200;
/// After a start without an answer, status is read for about this long, never longer.
const SDCP_START_SETTLE_BUDGET_MS: u64 = 10_000;
const SDCP_START_SETTLE_PROBE_MS: u64 = 2500;
/// Spreads the few probes over the budget: a board may need seconds to switch to printing.
const SDCP_START_SETTLE_PAUSE_MS: u64 = 2500;
const SDCP_START_SETTLE_MAX_PROBES: u32 = 4;

enum SdcpStatusProbe {
    /// The board answered under this ID; the status frame when it came in time.
    Answered(Option<Value>),
    /// Another board answered on this host: the ID belongs to a different device.
    ForeignId,
    NoAnswer,
}

fn ws_message_text(message: Message) -> Option<String> {
    let text = match message {
        Message::Text(text) => text.to_string(),
        Message::Binary(data) => String::from_utf8_lossy(&data).to_string(),
        _ => return None,
    };
    if text.trim().eq_ignore_ascii_case("pong") { None } else { Some(text) }
}

/// One read-only status request (Cmd 0). Changes nothing on the printer.
fn probe_sdcp_status(host: &str, port: u16, mainboard_id: &str, timeout_ms: u64) -> SdcpStatusProbe {
    let url = format!("ws://{host}:{port}/websocket");
    let Ok((mut socket, _)) = tungstenite::connect(url.as_str()) else {
        return SdcpStatusProbe::NoAnswer;
    };
    let timeout = Duration::from_millis(timeout_ms.clamp(300, 7000));
    if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
        let _ = stream.set_read_timeout(Some(timeout));
    }
    let request = json!({
        "Id": "dragonfruit",
        "Data": {
            "Cmd": 0,
            "Data": {},
            "RequestID": format!("sdcp-status-{}", now_unix_millis()),
            "MainboardID": mainboard_id,
            "TimeStamp": now_unix_seconds(),
            "From": 0
        },
        "Topic": format!("sdcp/request/{mainboard_id}")
    });
    if socket.send(Message::Text(request.to_string().into())).is_err() {
        return SdcpStatusProbe::NoAnswer;
    }

    let wanted = mainboard_id.trim().to_lowercase();
    let started = Instant::now();
    let mut answered = false;
    while started.elapsed() < timeout {
        let Ok(message) = socket.read() else { break };
        let Some(text) = ws_message_text(message) else { continue };
        let Ok(frame) = serde_json::from_str::<Value>(&text) else { continue };
        let topic = frame_topic_lower(&frame);
        let segments: Vec<&str> = topic.split('/').collect();
        let topic_id = if segments.len() >= 3 && segments[0] == "sdcp" { segments[segments.len() - 1].to_string() } else { String::new() };
        let frame_id = frame
            .pointer("/Data/MainboardID")
            .or_else(|| frame.get("MainboardID"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_lowercase())
            .unwrap_or_default();
        let foreign = [&topic_id, &frame_id].iter().any(|id| looks_like_mainboard_id(id) && **id != wanted);
        if foreign {
            return SdcpStatusProbe::ForeignId;
        }
        if topic == format!("sdcp/status/{wanted}") {
            return SdcpStatusProbe::Answered(Some(frame));
        }
        if topic_id == wanted {
            answered = true;
        }
    }
    if answered { SdcpStatusProbe::Answered(None) } else { SdcpStatusProbe::NoAnswer }
}

/// Read-only, so one more try after a timeout is safe.
fn probe_sdcp_status_with_retry(host: &str, port: u16, mainboard_id: &str) -> SdcpStatusProbe {
    match probe_sdcp_status(host, port, mainboard_id, SDCP_READ_TIMEOUT_MS) {
        SdcpStatusProbe::NoAnswer => probe_sdcp_status(host, port, mainboard_id, SDCP_READ_TIMEOUT_MS),
        other => other,
    }
}

async fn resolve_mainboard_id_with_retry(host: &str, port: u16) -> String {
    let first = resolve_mainboard_id_for_host(host, port).await;
    if looks_like_mainboard_id(&first) {
        return first;
    }
    resolve_mainboard_id_for_host(host, port).await
}

/// Both name the same file: the same full path, or the same last segment (case kept).
fn is_same_sdcp_file(reported: &str, started: &str) -> bool {
    let collapse = |value: &str| value.trim().split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/");
    let (a, b) = (collapse(reported), collapse(started));
    !a.is_empty() && !b.is_empty() && (a == b || a.rsplit('/').next() == b.rsplit('/').next())
}

fn sdcp_status_shows_file_printing(status_frame: &Value, file: &str) -> bool {
    let info = extract_print_info_from_status_frame(Some(status_frame));
    info.get("isPrinting").and_then(|v| v.as_bool()) == Some(true)
        && info.get("jobName").and_then(|v| v.as_str()).map(|job| is_same_sdcp_file(job, file)).unwrap_or(false)
}

/// The file to start: the upload's confirmed path when it is the chosen plate, else the
/// old way. Returns the file and how it was found.
fn resolve_sdcp_start_file(payload: &Value, host: &str, port: u16, mainboard_id: &str) -> (String, &'static str) {
    let text = |key: &str| payload.get(key).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let plate_id = payload.get("plateId").and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)));
    let confirmed = text("confirmedPath");
    if !confirmed.is_empty() {
        let tail = confirmed.rsplit('/').next().unwrap_or("");
        if plate_id == Some(hash_plate_id_from_path(&confirmed)) && has_file_extension(tail) {
            return (confirmed, "skipped");
        }
    }
    let (filename, path, job_name) = (text("filename"), text("path"), text("jobName"));
    if !filename.is_empty() {
        return (filename, "not-needed");
    }
    if !path.is_empty() {
        return (path, "not-needed");
    }
    if !job_name.is_empty() {
        return (if has_file_extension(&job_name) { job_name } else { String::new() }, "not-needed");
    }
    let name_hint = text("plateName");
    let storage_path = normalize_sdcp_storage_path(
        payload.get("storagePath").or_else(|| payload.get("source")).or_else(|| payload.get("url")),
    );
    let list = || send_sdcp_command_and_await_response(host, port, mainboard_id, 258, json!({ "Url": storage_path }), SDCP_READ_TIMEOUT_MS);
    let response = list().or_else(list);
    let found = response
        .as_ref()
        .map(resolve_sdcp_file_list)
        .and_then(|files| find_sdcp_plate_path_from_file_list(&files, plate_id, &name_hint))
        .unwrap_or_default();
    (found, "queried")
}

struct SdcpStartLog {
    outcome: &'static str,
    via: &'static str,
    ack: Option<i64>,
    id_source: &'static str,
    file_list: &'static str,
    sent: bool,
    status_probes: u32,
    elapsed_ms: u128,
}

/// No host, IP, mainboard ID, file name or token: only what happened.
fn format_sdcp_start_log(entry: &SdcpStartLog) -> String {
    format!(
        "[sdcp-v3][printer/start] outcome={} via={} ack={} mainboardId={} fileList={} sent={} statusProbes={} elapsedMs={}",
        entry.outcome,
        entry.via,
        entry.ack.map(|a| a.to_string()).unwrap_or_else(|| "none".to_string()),
        entry.id_source,
        entry.file_list,
        entry.sent,
        entry.status_probes,
        entry.elapsed_ms,
    )
}

fn write_sdcp_start_log(entry: &SdcpStartLog) {
    let line = format_sdcp_start_log(entry);
    if entry.outcome == "confirmed" {
        info!("{line}");
    } else {
        warn!("{line}");
    }
}

/// Start a print (Cmd 128) exactly once. The result is confirmed, rejected by the printer
/// (with its code), or without an answer; the last is never retried here: a read-only
/// status check decides whether the printer is printing this file.
async fn sdcp_start_print(payload: &Value) -> (u16, Value) {
    let started = Instant::now();
    let raw_host = resolve_raw_host(payload);
    let Some((host, parsed_port)) = parse_host_and_port(&raw_host) else {
        return (400, json!({ "ok": false, "error": "Invalid host or IP address" }));
    };
    let port = resolve_port(payload.get("port"), parsed_port);
    let mut log = SdcpStartLog {
        outcome: "not-sent",
        via: "none",
        ack: None,
        id_source: "payload",
        file_list: "none",
        sent: false,
        status_probes: 0,
        elapsed_ms: 0,
    };

    let payload_mainboard = payload.get("mainboardId").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let mut pre_status: Option<Value> = None;
    let mainboard_id = if looks_like_mainboard_id(&payload_mainboard) {
        payload_mainboard
    } else {
        let mut confirmed = String::new();
        if let Some(cached) = read_cached_mainboard_id(&host, port) {
            match probe_sdcp_status_with_retry(&host, port, &cached) {
                SdcpStatusProbe::Answered(frame) => {
                    pre_status = frame;
                    confirmed = cached;
                    log.id_source = "cache";
                }
                SdcpStatusProbe::ForeignId | SdcpStatusProbe::NoAnswer => forget_cached_mainboard_id(&host, port),
            }
        }
        if confirmed.is_empty() {
            log.id_source = "resolved";
            let resolved = resolve_mainboard_id_with_retry(&host, port).await;
            if looks_like_mainboard_id(&resolved) {
                store_cached_mainboard_id(&host, port, &resolved);
                confirmed = resolved;
            }
        }
        confirmed
    };
    if mainboard_id.is_empty() {
        log.elapsed_ms = started.elapsed().as_millis();
        write_sdcp_start_log(&log);
        return (200, json!({ "ok": false, "error": "Unable to resolve SDCP mainboard ID for control command." }));
    }

    let (filename, file_list) = resolve_sdcp_start_file(payload, &host, port, &mainboard_id);
    log.file_list = file_list;
    if filename.is_empty() {
        log.elapsed_ms = started.elapsed().as_millis();
        write_sdcp_start_log(&log);
        return (
            400,
            json!({
                "ok": false,
                "error": "Start printing requires filename/path/jobName, or a resolvable plateId for SDCP Cmd 128.",
            }),
        );
    }

    let (sent, reply) = send_sdcp_command_reporting_send(
        &host,
        port,
        &mainboard_id,
        128,
        json!({ "Filename": filename, "StartLayer": 0 }),
        SDCP_START_ACK_TIMEOUT_MS,
    );
    log.sent = sent;
    let ack = reply.as_ref().and_then(|f| f.pointer("/Data/Data/Ack")).and_then(|v| v.as_i64());
    log.ack = ack;

    let body = match ack {
        Some(0) => {
            log.outcome = "confirmed";
            log.via = "ack";
            json!({ "ok": true, "outcome": "confirmed", "confirmedBy": "ack", "ack": 0, "message": "SDCP command printer/start accepted." })
        }
        Some(code) => {
            log.outcome = "rejected";
            log.via = "ack";
            json!({
                "ok": false,
                "outcome": "rejected",
                "rejected": true,
                "ack": code,
                "printerCode": code,
                "error": format!("The printer rejected the start (code {code})."),
            })
        }
        None => {
            // Never sent again: the printer may have started without answering.
            let already_printing_it = pre_status.as_ref().map(|f| sdcp_status_shows_file_printing(f, &filename)).unwrap_or(false);
            let deadline = Instant::now() + Duration::from_millis(SDCP_START_SETTLE_BUDGET_MS);
            let mut printing = false;
            while sent && !already_printing_it && log.status_probes < SDCP_START_SETTLE_MAX_PROBES {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                log.status_probes += 1;
                let budget = (deadline - now).as_millis() as u64;
                if let SdcpStatusProbe::Answered(Some(frame)) =
                    probe_sdcp_status(&host, port, &mainboard_id, budget.min(SDCP_START_SETTLE_PROBE_MS))
                {
                    if sdcp_status_shows_file_printing(&frame, &filename) {
                        printing = true;
                        break;
                    }
                }
                let pause = Duration::from_millis(SDCP_START_SETTLE_PAUSE_MS);
                if Instant::now() + pause >= deadline {
                    break;
                }
                std::thread::sleep(pause);
            }
            if printing {
                log.outcome = "confirmed";
                log.via = "status";
                json!({ "ok": true, "outcome": "confirmed", "confirmedBy": "status", "ack": Value::Null, "message": "SDCP printer is printing the file." })
            } else {
                log.outcome = "no-answer";
                log.via = if sent { "status" } else { "not-sent" };
                json!({
                    "ok": false,
                    "outcome": "noAnswer",
                    "noAnswer": true,
                    "sent": sent,
                    "ack": Value::Null,
                    "error": "No answer from the printer. Check on the printer whether the print is running before you start again.",
                })
            }
        }
    };
    log.elapsed_ms = started.elapsed().as_millis();
    write_sdcp_start_log(&log);
    (200, body)
}

async fn sdcp_plate_delete(payload: &Value) -> (u16, Value) {
    let raw_host = resolve_raw_host(payload);
    let parsed = match parse_host_and_port(&raw_host) {
        Some(parsed) => parsed,
        None => return (400, json!({ "ok": false, "error": "Invalid host or IP address" })),
    };
    let port = resolve_port(payload.get("port"), parsed.1);

    let payload_mainboard = payload
        .get("mainboardId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let mainboard_id = if looks_like_mainboard_id(&payload_mainboard) {
        payload_mainboard
    } else {
        resolve_mainboard_id_for_host(&parsed.0, port).await
    };
    if mainboard_id.is_empty() {
        return (200, json!({ "ok": false, "error": "Unable to resolve SDCP mainboard ID for delete command." }));
    }

    let direct_path = payload
        .get("path")
        .or_else(|| payload.get("filename"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let requested_plate_id = payload
        .get("plateId")
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)));
    let name_hint = payload
        .get("jobName")
        .or_else(|| payload.get("plateName"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let resolved_path = if !direct_path.is_empty() {
        direct_path
    } else {
        let storage_path = normalize_sdcp_storage_path(
            payload
                .get("storagePath")
                .or_else(|| payload.get("source"))
                .or_else(|| payload.get("url")),
        );

        let list_response = send_sdcp_command_and_await_response(
            &parsed.0,
            port,
            &mainboard_id,
            258,
            json!({ "Url": storage_path }),
            3200,
        );

        list_response
            .as_ref()
            .map(resolve_sdcp_file_list)
            .and_then(|files| find_sdcp_plate_path_from_file_list(&files, requested_plate_id, &name_hint))
            .unwrap_or_default()
    };

    if resolved_path.is_empty() {
        return (
            400,
            json!({
                "ok": false,
                "error": "Unable to resolve SDCP file path for delete command. Provide path or filename.",
            }),
        );
    }

    let response = send_sdcp_command_and_await_response(
        &parsed.0,
        port,
        &mainboard_id,
        259,
        json!({
            "FileList": [resolved_path.clone()],
            "FolderList": [],
        }),
        3200,
    );

    let ack = response
        .as_ref()
        .and_then(|f| f.pointer("/Data/Data/Ack"))
        .and_then(|v| v.as_i64())
        .unwrap_or(-1);

    (
        200,
        json!({
            "ok": ack == 0,
            "ack": ack,
            "path": resolved_path,
            "message": if ack == 0 {
                format!("Deleted SDCP plate file {}.", resolved_path)
            } else {
                format!("SDCP plate delete rejected (Ack {}).", if ack < 0 { "unknown".to_string() } else { ack.to_string() })
            },
            "error": if ack == 0 { Value::Null } else { Value::String("SDCP plate delete failed.".to_string()) },
        }),
    )
}

async fn sdcp_task_history_list(payload: &Value) -> (u16, Value) {
    let raw_host = resolve_raw_host(payload);
    let parsed = match parse_host_and_port(&raw_host) {
        Some(parsed) => parsed,
        None => return (400, json!({ "ok": false, "error": "Invalid host or IP address" })),
    };
    let port = resolve_port(payload.get("port"), parsed.1);

    let payload_mainboard = payload
        .get("mainboardId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let mainboard_id = if looks_like_mainboard_id(&payload_mainboard) {
        payload_mainboard
    } else {
        resolve_mainboard_id_for_host(&parsed.0, port).await
    };
    if mainboard_id.is_empty() {
        return (200, json!({ "ok": false, "error": "Unable to resolve SDCP mainboard ID for task history command." }));
    }

    let response = send_sdcp_command_and_await_response(
        &parsed.0,
        port,
        &mainboard_id,
        320,
        json!({}),
        3200,
    );
    let ack = response
        .as_ref()
        .and_then(|f| f.pointer("/Data/Data/Ack"))
        .and_then(|v| v.as_i64())
        .unwrap_or(-1);
    let task_ids = response
        .as_ref()
        .map(parse_sdcp_task_ids_from_response)
        .unwrap_or_default();

    (
        200,
        json!({
            "ok": ack == 0,
            "ack": ack,
            "taskIds": task_ids,
            "error": if ack == 0 { Value::Null } else { Value::String("SDCP task history request failed.".to_string()) },
            "rawResponse": response.unwrap_or(Value::Null),
        }),
    )
}

async fn sdcp_task_details(payload: &Value) -> (u16, Value) {
    let raw_host = resolve_raw_host(payload);
    let parsed = match parse_host_and_port(&raw_host) {
        Some(parsed) => parsed,
        None => return (400, json!({ "ok": false, "error": "Invalid host or IP address" })),
    };
    let port = resolve_port(payload.get("port"), parsed.1);

    let payload_mainboard = payload
        .get("mainboardId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let mainboard_id = if looks_like_mainboard_id(&payload_mainboard) {
        payload_mainboard
    } else {
        resolve_mainboard_id_for_host(&parsed.0, port).await
    };
    if mainboard_id.is_empty() {
        return (200, json!({ "ok": false, "error": "Unable to resolve SDCP mainboard ID for task details command." }));
    }

    let mut task_ids: Vec<String> = payload
        .get("taskIds")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|value| value.as_str())
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    if task_ids.is_empty() {
        let history_response = send_sdcp_command_and_await_response(
            &parsed.0,
            port,
            &mainboard_id,
            320,
            json!({}),
            3200,
        );
        task_ids = history_response
            .as_ref()
            .map(parse_sdcp_task_ids_from_response)
            .unwrap_or_default();
    }

    if task_ids.is_empty() {
        return (
            200,
            json!({
                "ok": true,
                "ack": 0,
                "taskIds": [],
                "taskDetails": [],
            }),
        );
    }

    task_ids.truncate(60);
    let response = send_sdcp_command_and_await_response(
        &parsed.0,
        port,
        &mainboard_id,
        321,
        json!({
            "TaskIdList": task_ids,
            "Id": task_ids,
        }),
        4200,
    );
    let ack = response
        .as_ref()
        .and_then(|f| f.pointer("/Data/Data/Ack"))
        .and_then(|v| v.as_i64())
        .unwrap_or(-1);
    let task_details = response
        .as_ref()
        .map(parse_sdcp_task_details_from_response)
        .unwrap_or_default();

    (
        200,
        json!({
            "ok": ack == 0,
            "ack": ack,
            "taskIds": task_ids,
            "taskDetails": task_details,
            "error": if ack == 0 { Value::Null } else { Value::String("SDCP task detail request failed.".to_string()) },
            "rawResponse": response.unwrap_or(Value::Null),
        }),
    )
}

fn unsupported_operation_response(operation: &str) -> (u16, Value) {
    (
        404,
        json!({
            "error": format!("Unsupported SDCP operation: {operation}"),
            "note": "SDCP backend does not expose remote material profile operations.",
        }),
    )
}

async fn handle_sdcp_network(operation: &str, payload: &Value) -> (u16, Value) {
    let normalized_operation = operation.trim().trim_start_matches('/').trim_end_matches('/');
    let op = normalized_operation
        .strip_prefix("sdcp/")
        .unwrap_or(normalized_operation);

    match op {
        "connect" => sdcp_connect(payload).await,
        "discover" => sdcp_discover(payload).await,
        "printer/status" => sdcp_printer_status(payload).await,
        "printer/webcam/info" => sdcp_webcam_info(payload).await,
        "printer/webcam/enable" => sdcp_toggle_feature(payload, 386, "video-stream", true).await,
        "printer/webcam/disable" => sdcp_toggle_feature(payload, 386, "video-stream", false).await,
        "printer/timelapse/enable" => sdcp_toggle_feature(payload, 387, "time-lapse", true).await,
        "printer/timelapse/disable" => sdcp_toggle_feature(payload, 387, "time-lapse", false).await,
        "plates/list/json" => sdcp_plates_list(payload).await,
        "printer/start" => sdcp_start_print(payload).await,
        "printer/pause" => sdcp_control_operation(payload, 129, op).await,
        "printer/cancel" => sdcp_control_operation(payload, 130, op).await,
        "printer/stop" | "printer/force-stop" => sdcp_control_operation(payload, 130, op).await,
        "printer/resume" => sdcp_control_operation(payload, 131, op).await,
        "printer/unpause" => sdcp_control_operation(payload, 131, op).await,
        "upload/chunk" => sdcp_upload_chunk(payload).await,
        "plate/delete" => sdcp_plate_delete(payload).await,
        "task/history/list" => sdcp_task_history_list(payload).await,
        "task/details" => sdcp_task_details(payload).await,
        "materials" | "materials/edit" | "unsupported" => unsupported_operation_response(op),
        _ => (
            404,
            json!({ "error": format!("Unknown SDCP operation: {normalized_operation}") }),
        ),
    }
}

pub async fn dispatch_plugin_network_request(request_json: String) -> Result<PluginNetworkResponse, String> {
    let request: Value =
        serde_json::from_str(&request_json).map_err(|e| format!("Invalid request JSON: {e}"))?;

    let plugin_id = request
        .get("pluginId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let operation = request
        .get("operation")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    if plugin_id.is_empty() {
        return Ok(PluginNetworkResponse {
            status: 400,
            body: json!({ "error": "pluginId is required" }),
        });
    }

    if operation.is_empty() {
        return Ok(PluginNetworkResponse {
            status: 400,
            body: json!({ "error": "operation is required" }),
        });
    }

    let (status, body) = match plugin_id.as_str() {
        "sdcp-v3" => handle_sdcp_network(&operation, &request).await,
        _ => (
            404,
            json!({ "error": format!("Unknown network plugin: {plugin_id}") }),
        ),
    };

    Ok(PluginNetworkResponse { status, body })
}

#[cfg(test)]
mod upload_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[derive(Debug, Clone)]
    struct ReceivedPart {
        fields: HashMap<String, String>,
        file_name: String,
        bytes: Vec<u8>,
    }

    fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    fn parse_multipart(content_type: &str, body: &[u8]) -> ReceivedPart {
        let boundary = format!("--{}", content_type.split("boundary=").nth(1).unwrap().trim());
        let mut part = ReceivedPart { fields: HashMap::new(), file_name: String::new(), bytes: Vec::new() };
        let mut rest = &body[find(body, boundary.as_bytes()).unwrap() + boundary.len()..];
        while let Some(end) = find(rest, boundary.as_bytes()) {
            let section = &rest[2..end - 2];
            let split = find(section, b"\r\n\r\n").unwrap();
            let headers = String::from_utf8_lossy(&section[..split]).to_string();
            let value = &section[split + 4..];
            let name = headers.split("name=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
            if let Some(file_name) = headers.split("filename=\"").nth(1) {
                part.file_name = file_name.split('"').next().unwrap().to_string();
                part.bytes = value.to_vec();
            } else {
                part.fields.insert(name, String::from_utf8_lossy(value).to_string());
            }
            rest = &rest[end + boundary.len()..];
        }
        part
    }

    /// A printer stand-in on 127.0.0.1 answering each upload request with the reply chosen for it.
    fn start_test_printer(replies: Vec<String>) -> (u16, thread::JoinHandle<Vec<ReceivedPart>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            let mut parts = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut data = Vec::new();
                let mut buf = [0u8; 65536];
                let header_end = loop {
                    let n = stream.read(&mut buf).unwrap();
                    data.extend_from_slice(&buf[..n]);
                    if let Some(pos) = find(&data, b"\r\n\r\n") {
                        break pos + 4;
                    }
                };
                let headers = String::from_utf8_lossy(&data[..header_end]).to_lowercase();
                let header_value = |key: &str| {
                    headers.lines().find_map(|l| l.strip_prefix(key).map(|v| v.trim().to_string())).unwrap()
                };
                let length: usize = header_value("content-length:").parse().unwrap();
                while data.len() < header_end + length {
                    let n = stream.read(&mut buf).unwrap();
                    data.extend_from_slice(&buf[..n]);
                }
                let raw_headers = String::from_utf8_lossy(&data[..header_end]).to_string();
                let content_type = raw_headers
                    .lines()
                    .find(|l| l.to_lowercase().starts_with("content-type:"))
                    .unwrap()
                    .to_string();
                parts.push(parse_multipart(&content_type, &data[header_end..header_end + length]));
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    reply.len(),
                    reply
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            parts
        });
        (port, handle)
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    const SUCCESS: &str = r#"{"code":"000000","messages":null,"data":null,"success":true}"#;
    const MD5: &str = "0123456789abcdef0123456789abcdef";

    fn chunk_payload(port: u16, file_name: &str, total: usize, offset: usize, bytes: &[u8]) -> Value {
        json!({
            "host": "127.0.0.1",
            "port": port,
            "uuid": "same-uuid",
            "fileName": file_name,
            "fileMd5": MD5,
            "totalSize": total,
            "offset": offset,
            "chunkBase64": base64::engine::general_purpose::STANDARD.encode(bytes),
        })
    }

    #[test]
    fn upload_parts_carry_md5_check_offset_uuid_and_reassemble_to_the_file() {
        let file: Vec<u8> = (0..5000u32).map(|i| (i * 131 + 17) as u8).collect();
        let chunk = 2048;
        let offsets: Vec<usize> = (0..file.len()).step_by(chunk).collect();
        let (port, server) = start_test_printer(vec![SUCCESS.to_string(); offsets.len()]);
        let rt = runtime();
        for &offset in &offsets {
            let end = (offset + chunk).min(file.len());
            let (status, body) = rt.block_on(sdcp_upload_chunk(&chunk_payload(port, "part.goo", file.len(), offset, &file[offset..end])));
            assert_eq!((status, body["ok"].as_bool()), (200, Some(true)), "{body}");
        }
        let parts = server.join().unwrap();
        let mut assembled = vec![0u8; file.len()];
        for (part, &offset) in parts.iter().zip(&offsets) {
            assert_eq!(part.file_name, "part.goo");
            assert_eq!(part.fields["S-File-MD5"], MD5);
            assert_eq!(part.fields["Check"], "1");
            assert_eq!(part.fields["Uuid"], "same-uuid");
            assert_eq!(part.fields["Offset"], offset.to_string());
            assert_eq!(part.fields["TotalSize"], file.len().to_string());
            assembled[offset..offset + part.bytes.len()].copy_from_slice(&part.bytes);
        }
        assert_eq!(assembled, file);
    }

    #[test]
    fn upload_reply_success_false_or_unreadable_is_a_failure() {
        let refusal = r#"{"code":"111111","success":false,"messages":[{"field":"common_field","message":-3}]}"#;
        let (port, server) = start_test_printer(vec![refusal.to_string(), "<html>busy</html>".to_string()]);
        let rt = runtime();
        let (_, refused) = rt.block_on(sdcp_upload_chunk(&chunk_payload(port, "part.ctb", 4, 0, b"abcd")));
        assert_eq!(refused["ok"], json!(false));
        assert_eq!(refused["refused"], json!(true));
        assert_eq!(refused["printerCode"], json!(-3));
        let (status, unreadable) = rt.block_on(sdcp_upload_chunk(&chunk_payload(port, "part.ctb", 4, 0, b"abcd")));
        assert_eq!(status, 502);
        assert_eq!(unreadable["unreadable"], json!(true));
        let parts = server.join().unwrap();
        assert_eq!(parts[0].file_name, "part.ctb");
    }

    #[test]
    fn upload_without_whole_file_md5_is_not_sent() {
        let mut payload = chunk_payload(1, "part.goo", 4, 0, b"abcd");
        payload["fileMd5"] = json!("");
        let (status, body) = runtime().block_on(sdcp_upload_chunk(&payload));
        assert_eq!(status, 400);
        assert_eq!(body["ok"], json!(false));
    }

    #[test]
    fn uploaded_file_is_matched_by_exact_name_with_extension() {
        assert!(is_sdcp_uploaded_file("/local/part.goo", "part.goo"));
        assert!(is_sdcp_uploaded_file("/local/part.goo", "/local/part.goo"));
        assert!(!is_sdcp_uploaded_file("/local/part.ctb", "part.goo"));
        assert!(!is_sdcp_uploaded_file("/local/part.goo.bak", "part.goo"));
        assert!(!is_sdcp_uploaded_file("/local/my_part.goo", "part.goo"));
        assert!(!is_sdcp_uploaded_file("/local/Part.goo", "part.goo"));
        assert!(!is_sdcp_uploaded_file("/usb/part.goo", "/local/part.goo"));
    }

    #[test]
    fn print_start_resolves_the_confirmed_file_and_never_appends_ctb() {
        let files = vec![
            json!({ "name": "/local/part.ctb", "type": 1 }),
            json!({ "name": "/local/part.goo", "type": 1 }),
        ];
        let plate_id = hash_plate_id_from_path("/local/part.goo");
        assert_eq!(find_sdcp_plate_path_from_file_list(&files, Some(plate_id), "").as_deref(), Some("/local/part.goo"));
        assert!(has_file_extension("part.goo"));
        assert!(has_file_extension("part.ctb"));
        assert!(!has_file_extension("part"));
        assert!(!has_file_extension(".goo"));
    }
}

#[cfg(test)]
mod start_tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::thread;

    #[derive(Clone, Copy)]
    enum StartReply {
        Ack(i64),
        AckAfterMs(u64),
        Silent,
    }

    #[derive(Default)]
    struct Seen {
        start_cmds: AtomicUsize,
        foreign_start_cmds: AtomicUsize,
        list_cmds: AtomicUsize,
        status_cmds: AtomicUsize,
        started: AtomicBool,
        started_file: Mutex<String>,
    }

    /// A stand-in SDCP board on 127.0.0.1. It announces its ID on connect and ignores
    /// requests addressed to another ID.
    fn start_board(id: &'static str, start: StartReply, prints_after_start: bool, files: Vec<&'static str>) -> (u16, Arc<Seen>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Seen::default());
        let shared = seen.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let seen = shared.clone();
                let files = files.clone();
                thread::spawn(move || {
                    let Ok(mut ws) = tungstenite::accept(stream) else { return };
                    let hello = json!({ "Topic": format!("sdcp/attributes/{id}"), "MainboardID": id, "Attributes": {} });
                    let _ = ws.send(Message::Text(hello.to_string().into()));
                    while let Ok(message) = ws.read() {
                        let Some(text) = ws_message_text(message) else {
                            let _ = ws.send(Message::Text("pong".into()));
                            continue;
                        };
                        if text == "ping" {
                            let _ = ws.send(Message::Text("pong".into()));
                            continue;
                        }
                        let Ok(request) = serde_json::from_str::<Value>(&text) else { continue };
                        let cmd = request.pointer("/Data/Cmd").and_then(|v| v.as_u64()).unwrap_or(u64::MAX);
                        let request_id = request.pointer("/Data/RequestID").cloned().unwrap_or(Value::Null);
                        let addressed = request.pointer("/Data/MainboardID").and_then(|v| v.as_str()) == Some(id);
                        if !addressed {
                            if cmd == 128 {
                                seen.foreign_start_cmds.fetch_add(1, Ordering::SeqCst);
                            }
                            continue;
                        }
                        let reply = |ack: i64, extra: Value| {
                            let mut data = json!({ "Ack": ack });
                            if let (Some(target), Some(source)) = (data.as_object_mut(), extra.as_object()) {
                                target.extend(source.clone());
                            }
                            json!({ "Topic": format!("sdcp/response/{id}"), "Data": { "Cmd": cmd, "RequestID": request_id, "MainboardID": id, "Data": data } })
                        };
                        match cmd {
                            0 => {
                                seen.status_cmds.fetch_add(1, Ordering::SeqCst);
                                let _ = ws.send(Message::Text(reply(0, json!({})).to_string().into()));
                                let printing = prints_after_start && seen.started.load(Ordering::SeqCst);
                                let file = seen.started_file.lock().unwrap().clone();
                                let status = json!({
                                    "Topic": format!("sdcp/status/{id}"),
                                    "MainboardID": id,
                                    "Status": {
                                        "CurrentStatus": [if printing { 1 } else { 0 }],
                                        "PrintInfo": { "Status": if printing { 3 } else { 0 }, "Filename": if printing { file } else { String::new() } }
                                    }
                                });
                                let _ = ws.send(Message::Text(status.to_string().into()));
                            }
                            258 => {
                                seen.list_cmds.fetch_add(1, Ordering::SeqCst);
                                let list: Vec<Value> = files.iter().map(|f| json!({ "name": f, "type": 1 })).collect();
                                let _ = ws.send(Message::Text(reply(0, json!({ "FileList": list })).to_string().into()));
                            }
                            128 => {
                                seen.start_cmds.fetch_add(1, Ordering::SeqCst);
                                let file = request.pointer("/Data/Data/Filename").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                *seen.started_file.lock().unwrap() = file;
                                match start {
                                    StartReply::Ack(code) => {
                                        if code == 0 {
                                            seen.started.store(true, Ordering::SeqCst);
                                        }
                                        let _ = ws.send(Message::Text(reply(code, json!({})).to_string().into()));
                                    }
                                    StartReply::AckAfterMs(ms) => {
                                        seen.started.store(true, Ordering::SeqCst);
                                        thread::sleep(Duration::from_millis(ms));
                                        let _ = ws.send(Message::Text(reply(0, json!({})).to_string().into()));
                                    }
                                    StartReply::Silent => seen.started.store(true, Ordering::SeqCst),
                                }
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
        (port, seen)
    }

    const BOARD: &str = "board0001aa";

    fn start(port: u16, extra: Value) -> Value {
        let mut payload = json!({ "host": "127.0.0.1", "port": port });
        payload.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(sdcp_start_print(&payload)).1
    }

    fn confirmed(path: &str) -> Value {
        json!({ "plateId": hash_plate_id_from_path(path), "confirmedPath": path })
    }

    #[test]
    fn fast_answer_uses_the_cached_id_and_the_confirmed_path_without_a_file_list() {
        let (port, seen) = start_board(BOARD, StartReply::Ack(0), true, vec![]);
        store_cached_mainboard_id("127.0.0.1", port, BOARD);
        let body = start(port, confirmed("/local/part.goo"));
        assert_eq!((body["ok"].as_bool(), body["confirmedBy"].as_str()), (Some(true), Some("ack")), "{body}");
        assert_eq!(seen.start_cmds.load(Ordering::SeqCst), 1);
        assert_eq!(seen.list_cmds.load(Ordering::SeqCst), 0);
        assert_eq!(*seen.started_file.lock().unwrap(), "/local/part.goo");
    }

    #[test]
    fn slow_answer_within_the_wait_is_confirmed() {
        let (port, seen) = start_board(BOARD, StartReply::AckAfterMs(1800), true, vec![]);
        store_cached_mainboard_id("127.0.0.1", port, BOARD);
        let body = start(port, confirmed("/local/part.goo"));
        assert_eq!(body["outcome"], json!("confirmed"), "{body}");
        assert_eq!(seen.start_cmds.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn no_answer_but_status_shows_the_file_printing_is_success_with_one_start() {
        let (port, seen) = start_board(BOARD, StartReply::Silent, true, vec![]);
        store_cached_mainboard_id("127.0.0.1", port, BOARD);
        let body = start(port, confirmed("/local/part.goo"));
        assert_eq!((body["ok"].as_bool(), body["confirmedBy"].as_str()), (Some(true), Some("status")), "{body}");
        assert_eq!(seen.start_cmds.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn no_answer_and_idle_reports_no_answer_with_one_start_in_bounded_time() {
        let (port, seen) = start_board(BOARD, StartReply::Silent, false, vec![]);
        store_cached_mainboard_id("127.0.0.1", port, BOARD);
        let began = Instant::now();
        let body = start(port, confirmed("/local/part.goo"));
        assert_eq!((body["ok"].as_bool(), body["outcome"].as_str()), (Some(false), Some("noAnswer")), "{body}");
        assert_eq!(body["noAnswer"], json!(true));
        assert_eq!(seen.start_cmds.load(Ordering::SeqCst), 1);
        let status_after_start = seen.status_cmds.load(Ordering::SeqCst) - 1;
        assert!((1..=SDCP_START_SETTLE_MAX_PROBES as usize).contains(&status_after_start), "{status_after_start}");
        let elapsed = began.elapsed();
        assert!(elapsed >= Duration::from_millis(SDCP_START_ACK_TIMEOUT_MS + 3 * SDCP_START_SETTLE_PAUSE_MS), "{elapsed:?}");
        assert!(elapsed < Duration::from_millis(SDCP_START_ACK_TIMEOUT_MS + SDCP_START_SETTLE_BUDGET_MS + 1500), "{elapsed:?}");
    }

    #[test]
    fn rejection_stays_a_rejection_with_the_printer_code() {
        let (port, seen) = start_board(BOARD, StartReply::Ack(1), true, vec![]);
        store_cached_mainboard_id("127.0.0.1", port, BOARD);
        let body = start(port, confirmed("/local/part.goo"));
        assert_eq!((body["ok"].as_bool(), body["outcome"].as_str()), (Some(false), Some("rejected")), "{body}");
        assert_eq!(body["printerCode"], json!(1));
        assert_eq!(seen.start_cmds.load(Ordering::SeqCst), 1);
        assert_eq!(seen.status_cmds.load(Ordering::SeqCst), 1, "only the ID check before the start");
    }

    #[test]
    fn stale_cached_id_of_another_device_is_never_used() {
        let (port, seen) = start_board(BOARD, StartReply::Ack(0), true, vec![]);
        store_cached_mainboard_id("127.0.0.1", port, "stale0000zz");
        let body = start(port, confirmed("/local/part.goo"));
        assert_eq!(body["ok"], json!(true), "{body}");
        assert_eq!(seen.foreign_start_cmds.load(Ordering::SeqCst), 0);
        assert_eq!(seen.start_cmds.load(Ordering::SeqCst), 1);
        assert_eq!(read_cached_mainboard_id("127.0.0.1", port).as_deref(), Some(BOARD));
    }

    #[test]
    fn file_name_with_space_and_umlaut_starts_exactly_that_file() {
        let wanted = "/local/Teil mit Ümlaut.goo";
        let (port, seen) = start_board(BOARD, StartReply::Ack(0), true, vec!["/local/Teil mit Ümlaut.ctb", wanted]);
        store_cached_mainboard_id("127.0.0.1", port, BOARD);
        assert_eq!(start(port, confirmed(wanted))["ok"], json!(true));
        assert_eq!(*seen.started_file.lock().unwrap(), wanted);
        assert_eq!(seen.list_cmds.load(Ordering::SeqCst), 0);

        // A confirmed path that is not the chosen plate is ignored: the list decides.
        let body = start(port, json!({ "plateId": hash_plate_id_from_path(wanted), "confirmedPath": "/local/Teil mit Ümlaut.ctb" }));
        assert_eq!(body["ok"], json!(true), "{body}");
        assert_eq!(*seen.started_file.lock().unwrap(), wanted);
        assert_eq!(seen.list_cmds.load(Ordering::SeqCst), 1);
        assert_eq!(seen.start_cmds.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn start_log_line_names_no_ip_id_or_file() {
        let line = format_sdcp_start_log(&SdcpStartLog {
            outcome: "no-answer",
            via: "status",
            ack: None,
            id_source: "cache",
            file_list: "skipped",
            sent: true,
            status_probes: 4,
            elapsed_ms: 13_200,
        });
        assert!(line.contains("outcome=no-answer") && line.contains("mainboardId=cache"), "{line}");
        for forbidden in ["127.0.0.1", BOARD, ".goo", "token"] {
            assert!(!line.contains(forbidden), "{forbidden} in {line}");
        }
    }

    #[test]
    fn same_file_check_is_exact() {
        assert!(is_same_sdcp_file("Teil mit Ümlaut.goo", "/local/Teil mit Ümlaut.goo"));
        assert!(!is_same_sdcp_file("/local/Teil mit Ümlaut.ctb", "/local/Teil mit Ümlaut.goo"));
        assert!(!is_same_sdcp_file("", "/local/a.goo"));
    }
}
