use crate::plugin_registry::PluginNetworkResponse;

pub use dragonfruit_rtsp_relay::RelayStatusResponse;

/// Default plugin network request handler that dispatches through registered plugins
#[tauri::command]
pub async fn plugin_network_request(request_json: String) -> Result<PluginNetworkResponse, String> {
    let (plugin, operation) = request_label(&request_json);
    let started = std::time::Instant::now();
    let result = crate::plugin_registry::dispatch_network_request(request_json).await;
    let elapsed = started.elapsed();
    match &result {
        Ok(response) => {
            let error = response.body.get("error").and_then(|e| e.as_str());
            crate::diagnostics::log_network_result(&plugin, &operation, response.status, elapsed, error);
        }
        Err(e) => crate::diagnostics::log_network_result(&plugin, &operation, 0, elapsed, Some(e)),
    }
    result
}

/// Plugin id and operation of a request, for the log only.
fn request_label(request_json: &str) -> (String, String) {
    // Only these two fields; the payload is skipped, not copied.
    #[derive(serde::Deserialize, Default)]
    struct Label {
        #[serde(rename = "pluginId", default)]
        plugin_id: String,
        #[serde(default)]
        operation: String,
    }
    let label: Label = serde_json::from_str(request_json).unwrap_or_default();
    let short = |s: &str| s.trim().chars().take(80).collect::<String>();
    (short(&label.plugin_id).to_lowercase(), short(&label.operation))
}

/// Native RTSP relay status handler for desktop runtime.
#[tauri::command]
pub async fn ensure_rtsp_relay(rtsp_url: Option<String>) -> Result<RelayStatusResponse, String> {
    Ok(dragonfruit_rtsp_relay::ensure_rtsp_relay_status(
        rtsp_url.as_deref(),
    ))
}
