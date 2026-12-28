//! Checks `.dfplugin` packages the way RayCraft does at import (manifest,
//! signature, protocol, capabilities) without unsealing them.
//!
//! ```text
//! cargo run --example inspect -- a.dfplugin [b.dfplugin ...] [--host-api N]
//! ```
//! `--host-api N` also applies the host's `hostApi` check (beta.10: 1).
//! Exit code 0 when every package is accepted, 1 otherwise.

use dragonfruit_plugin_package as package;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let host_api = args
        .iter()
        .position(|a| a == "--host-api")
        .and_then(|i| args.get(i + 1))
        .map(|v| v.parse::<u32>().expect("--host-api needs a number"));
    let files: Vec<&String> = args
        .iter()
        .enumerate()
        .filter(|(i, a)| !a.starts_with("--") && (*i == 0 || args[i - 1] != "--host-api"))
        .map(|(_, a)| a)
        .collect();
    if files.is_empty() {
        eprintln!("usage: inspect <package.dfplugin>... [--host-api N]");
        std::process::exit(2);
    }
    let mut failed = 0;
    for file in files {
        let result = std::fs::read(file)
            .map_err(|e| e.to_string())
            .and_then(|bytes| package::inspect(&bytes).map_err(|e| e.to_string()))
            .and_then(|inspected| match host_api {
                Some(level) => package::check_host_api(&inspected.manifest, level)
                    .map(|_| inspected)
                    .map_err(|e| e.to_string()),
                None => Ok(inspected),
            });
        match result {
            Ok(inspected) => {
                let m = &inspected.manifest;
                let capabilities: Vec<String> = m
                    .capabilities
                    .iter()
                    .map(|c| serde_json::to_value(c).unwrap().as_str().unwrap_or("?").to_string())
                    .collect();
                println!(
                    "ANGENOMMEN {file}: {} {} proto {} hostApi {:?} Faehigkeiten {:?} versiegelt {} Fingerabdruck {}",
                    m.id, m.version, m.entry.proto, m.host_api, capabilities, inspected.sealed,
                    &inspected.publisher_fingerprint[..16]
                );
            }
            Err(error) => {
                failed += 1;
                println!("ABGELEHNT  {file}: {error}");
            }
        }
    }
    std::process::exit(if failed == 0 { 0 } else { 1 });
}
