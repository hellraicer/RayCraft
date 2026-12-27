//! Log hygiene: redaction of personal data, clearing the log files, the local
//! bug report, the unclean-exit marker and rate-limited network entries.
//!
//! Nothing here sends data anywhere; the bug report is written to a path the
//! user picked.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// File stem of the log written by `tauri-plugin-log` (`raycraft.log`).
pub const LOG_FILE_STEM: &str = "raycraft";
/// File stem used before the rename (`dragonfruit.log`). Still shown, cleaned
/// and attached to bug reports, but never written any more.
pub const LEGACY_LOG_FILE_STEM: &str = "dragonfruit";
const LOG_FILE_STEMS: [&str; 2] = [LOG_FILE_STEM, LEGACY_LOG_FILE_STEM];
const SESSION_PREFIX: &str = "raycraft-session-";
const SESSION_SUFFIX: &str = ".lock";
const UNCLEAN_NOTICE_FILE: &str = "raycraft-unclean-exit.txt";

// ── Redaction ────────────────────────────────────────────────────────────────

/// What `redact` treats as personal beyond the generic patterns.
#[derive(Debug, Clone, Default)]
pub struct RedactContext {
    pub home: Option<String>,
    pub user_names: Vec<String>,
    pub host_names: Vec<String>,
}

impl RedactContext {
    pub fn from_env() -> Self {
        let home = std::env::var("USERPROFILE")
            .ok()
            .or_else(|| std::env::var("HOME").ok())
            .filter(|h| h.trim().len() > 3);
        let mut user_names: Vec<String> = ["USERNAME", "USER", "LOGNAME"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .collect();
        if let Some(last) = home.as_deref().and_then(|h| {
            Path::new(h).file_name().map(|n| n.to_string_lossy().to_string())
        }) {
            user_names.push(last);
        }
        let host_names: Vec<String> = ["COMPUTERNAME", "HOSTNAME"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .collect();
        Self::new(home, user_names, host_names)
    }

    pub fn new(home: Option<String>, user_names: Vec<String>, host_names: Vec<String>) -> Self {
        let clean = |v: Vec<String>| {
            let mut out: Vec<String> = v
                .into_iter()
                .map(|s| s.trim().to_string())
                // One- and two-letter names ("al") would hit ordinary words.
                .filter(|s| s.chars().count() >= 3)
                .collect();
            out.sort_by_key(|s| std::cmp::Reverse(s.len()));
            out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
            out
        };
        Self {
            home,
            user_names: clean(user_names),
            host_names: clean(host_names),
        }
    }
}

fn global_context() -> &'static RedactContext {
    static CTX: OnceLock<RedactContext> = OnceLock::new();
    CTX.get_or_init(RedactContext::from_env)
}

/// Replaces user names, paths, model file names, IP addresses, private host
/// names and secrets with placeholders such as `<path>`.
pub fn redact(input: &str) -> String {
    redact_with(input, global_context())
}

pub fn redact_with(input: &str, ctx: &RedactContext) -> String {
    let mut s: Vec<char> = input.chars().collect();
    s = redact_home(&s, ctx);
    s = redact_urls(&s);
    s = redact_paths(&s);
    s = redact_ips(&s);
    s = redact_bare_private_hosts(&s);
    s = redact_secrets(&s);
    s = redact_long_tokens(&s);
    s = redact_model_files(&s);
    s = redact_names(&s, ctx);
    s.into_iter().collect()
}

const MODEL_EXTENSIONS: &[&str] = &[
    "stl", "obj", "3mf", "ply", "amf", "step", "stp", "fbx", "gltf", "glb", "off", "voxl", "lys",
    "goo", "ctb", "cbddlp", "photon", "photons", "pwmx", "pwma", "pws", "pw0", "pwmo", "pwms",
    "pwmb", "pwc", "pm3", "pm3m", "pm3r", "pm4n", "prz", "sl1", "sl1s", "nanodlp", "jxs", "fdg",
    "phz", "lgs", "lgs30", "lgs120", "lgs4k", "osla", "cws", "zcode", "chitubox", "lychee",
    "zcodex", "uvj", "vdt",
];

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn starts_with_ci(s: &[char], at: usize, pat: &str) -> bool {
    let mut i = at;
    for p in pat.chars() {
        match s.get(i) {
            Some(c) if c.to_lowercase().eq(p.to_lowercase()) => i += 1,
            _ => return false,
        }
    }
    true
}

fn push_str(out: &mut Vec<char>, text: &str) {
    out.extend(text.chars());
}

/// Last `.ext` of a path or file name, if it looks like an extension.
fn extension_of(chars: &[char]) -> Option<String> {
    let last_sep = chars.iter().rposition(|&c| c == '\\' || c == '/').map_or(0, |p| p + 1);
    let name = &chars[last_sep..];
    let dot = name.iter().rposition(|&c| c == '.')?;
    if dot == 0 {
        return None;
    }
    let ext: String = name[dot + 1..].iter().collect();
    let plausible = (1..=7).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric());
    plausible.then(|| ext.to_ascii_lowercase())
}

// URLs ──

fn url_end(s: &[char], from: usize) -> usize {
    let mut j = from;
    let mut depth = 0i32;
    while j < s.len() {
        let c = s[j];
        if c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | '|' | '{' | '}') {
            break;
        }
        if c == '(' {
            depth += 1;
        } else if c == ')' {
            if depth == 0 {
                break;
            }
            depth -= 1;
        }
        j += 1;
    }
    while j > from && matches!(s[j - 1], '.' | ',' | ';' | ':' | '!' | ']') {
        j -= 1;
    }
    j
}

fn is_private_host(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if h.is_empty() || h == "localhost" {
        return false;
    }
    if !h.contains('.') {
        return true;
    }
    const PRIVATE_SUFFIXES: &[&str] = &[
        ".local", ".lan", ".home", ".internal", ".intranet", ".localdomain", ".home.arpa",
        ".fritz.box", ".corp", ".private", ".box", ".router",
    ];
    PRIVATE_SUFFIXES.iter().any(|s| h.ends_with(s))
}

fn is_loopback_literal(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    match h.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback() || ip.is_unspecified(),
        Err(_) => false,
    }
}

fn redact_url(url: &[char], scheme: &str) -> Vec<char> {
    let mut out = Vec::new();
    if scheme.eq_ignore_ascii_case("file") {
        push_str(&mut out, "<path>");
        if let Some(ext) = extension_of(url) {
            push_str(&mut out, &format!(".{ext}"));
        }
        return out;
    }
    let after = scheme.chars().count() + 3;
    out.extend_from_slice(&url[..after]);
    let rest = &url[after..];
    let auth_end = rest.iter().position(|&c| matches!(c, '/' | '?' | '#')).unwrap_or(rest.len());
    let authority: String = rest[..auth_end].iter().collect();
    let (userinfo, hostport) = match authority.rfind('@') {
        Some(at) => (true, authority[at + 1..].to_string()),
        None => (false, authority.clone()),
    };
    if userinfo {
        push_str(&mut out, "<redacted>@");
    }
    let (host, port) = if hostport.starts_with('[') {
        match hostport.find(']') {
            Some(end) => (hostport[..=end].to_string(), hostport[end + 1..].to_string()),
            None => (hostport.clone(), String::new()),
        }
    } else {
        match hostport.rfind(':') {
            Some(p) if hostport[p + 1..].chars().all(|c| c.is_ascii_digit()) => {
                (hostport[..p].to_string(), hostport[p..].to_string())
            }
            _ => (hostport.clone(), String::new()),
        }
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.parse::<std::net::IpAddr>().is_ok() {
        if is_loopback_literal(&host) {
            push_str(&mut out, &host);
        } else {
            push_str(&mut out, "<ip>");
        }
    } else if is_private_host(&host) {
        push_str(&mut out, "<host>");
    } else {
        push_str(&mut out, &host);
    }
    push_str(&mut out, &port);
    out.extend_from_slice(&rest[auth_end..]);
    out
}

fn redact_urls(s: &[char]) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == ':' && s.get(i + 1) == Some(&'/') && s.get(i + 2) == Some(&'/') {
            // Walk back over the scheme already copied to `out`.
            let mut k = out.len();
            while k > 0 && (out[k - 1].is_ascii_alphanumeric() || matches!(out[k - 1], '+' | '-' | '.')) {
                k -= 1;
            }
            while k < out.len() && !out[k].is_ascii_alphabetic() {
                k += 1;
            }
            let scheme: String = out[k..].iter().collect();
            if scheme.len() >= 2 && (k == 0 || !is_word(out[k - 1])) {
                let start = i - scheme.chars().count();
                let end = url_end(s, i + 3);
                out.truncate(k);
                out.extend(redact_url(&s[start..end], &scheme));
                i = end;
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

// Paths ──

fn is_path_stop(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\t' | '"' | '\'' | '`' | '<' | '>' | '|' | '*' | '?' | ';' | ':' | '{' | '}'
            | '“' | '”' | '„' | '«' | '»' | '‘' | '’'
    )
}

fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

/// Whether a path continues across the space at `j`: another separator follows
/// within the same phrase, or the next word is the file name with an extension.
fn continues_after_space(s: &[char], j: usize) -> bool {
    let mut k = j + 1;
    let mut spaces = 0;
    let limit = (j + 120).min(s.len());
    let mut word_start = k;
    while k < limit {
        let c = s[k];
        if is_sep(c) {
            return true;
        }
        if is_path_stop(c) || c == ',' {
            break;
        }
        if c == ' ' {
            if spaces == 0 && is_file_word(&s[word_start..k]) {
                return true;
            }
            spaces += 1;
            if spaces > 2 {
                return false;
            }
            word_start = k + 1;
        }
        k += 1;
    }
    spaces == 0 && k > word_start && is_file_word(&s[word_start..k])
}

/// A word that ends in a file extension with a letter, unlike `192.168.0.2` or `1.5`.
fn is_file_word(word: &[char]) -> bool {
    extension_of(word).is_some_and(|ext| ext.chars().any(|c| c.is_ascii_alphabetic()))
}

fn consume_path(s: &[char], body_start: usize) -> usize {
    let mut j = body_start;
    let mut depth = 0i32;
    loop {
        while j < s.len() {
            let c = s[j];
            if is_path_stop(c) || c == ' ' {
                break;
            }
            if c == ',' && s.get(j + 1).is_none_or(|n| n.is_whitespace()) {
                break;
            }
            if c == '(' || c == '[' {
                depth += 1;
            } else if c == ')' || c == ']' {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            j += 1;
        }
        if j < s.len() && s[j] == ' ' && continues_after_space(s, j) {
            j += 1;
            continue;
        }
        break;
    }
    while j > body_start && matches!(s[j - 1], '.' | ',') {
        j -= 1;
    }
    j
}

const UNIX_ROOTS: &[&str] = &[
    "home", "Users", "tmp", "var", "mnt", "media", "Volumes", "private", "root", "opt", "run",
    "srv", "data", "Library", "usr", "etc",
];

/// Start of a path at `i` and where its body begins.
fn path_start(s: &[char], i: usize) -> Option<usize> {
    let prev = if i == 0 { None } else { Some(s[i - 1]) };
    let at_boundary = prev.is_none_or(|p| !is_word(p) && p != '.' && p != '-' && p != '<' && p != '>');
    let c = s[i];
    // <home>\… after the home folder was replaced
    if c == '<' && starts_with_ci(s, i, "<home>") && s.get(i + 6).is_some_and(|&n| is_sep(n)) {
        return Some(i + 6);
    }
    // \\?\C:\…, \\server\share, escaped \\\\server
    if c == '\\' && s.get(i + 1) == Some(&'\\') && prev.is_none_or(|p| p != '\\') && at_boundary {
        let mut k = i;
        while k < s.len() && (s[k] == '\\' || s[k] == '?' || s[k] == '.') {
            k += 1;
        }
        if k < s.len() && s[k].is_ascii_alphabetic() && s.get(k + 1) == Some(&':') {
            return s.get(k + 2).is_some_and(|&n| is_sep(n)).then_some(k + 3);
        }
        if k < s.len() && (s[k].is_alphanumeric() || s[k] == '_') {
            return Some(k);
        }
        return None;
    }
    // C:\ or C:/
    if c.is_ascii_alphabetic()
        && at_boundary
        && s.get(i + 1) == Some(&':')
        && s.get(i + 2).is_some_and(|&n| is_sep(n))
    {
        return Some(i + 3);
    }
    // ~/…
    if c == '~' && at_boundary && s.get(i + 1) == Some(&'/') {
        return Some(i + 2);
    }
    // /a/b
    if c == '/' {
        let ok_prev = prev.is_none_or(|p| p.is_whitespace() || matches!(p, '"' | '\'' | '(' | '[' | '`' | '='));
        if !ok_prev {
            return None;
        }
        let first_end = (i + 1..s.len())
            .find(|&k| !(s[k].is_alphanumeric() || matches!(s[k], '_' | '.' | '-' | '~')))
            .unwrap_or(s.len());
        if first_end == i + 1 {
            return None;
        }
        let first: String = s[i + 1..first_end].iter().collect();
        let known_root = UNIX_ROOTS.contains(&first.as_str());
        let has_second = s.get(first_end) == Some(&'/')
            && s.get(first_end + 1).is_some_and(|&n| n.is_alphanumeric() || n == '_' || n == '.');
        let equals_prev = prev == Some('=');
        if known_root || (has_second && !equals_prev) {
            return Some(i + 1);
        }
    }
    None
}

/// A path that opens right after a quote ends at the closing quote on the same
/// line, so file names with several spaces stay inside it: `"D:\a\Mein Teil (2).ctb"`.
fn quoted_path_end(s: &[char], start: usize, body: usize) -> Option<usize> {
    let quote = *s.get(start.checked_sub(1)?)?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let limit = (body + 400).min(s.len());
    let close = (body..limit).take_while(|&k| s[k] != '\n' && s[k] != '\r').find(|&k| s[k] == quote)?;
    // `\"` in an escaped string: the backslash belongs to the quote.
    let mut end = close;
    while end > body && s[end - 1] == '\\' {
        end -= 1;
    }
    (end > body).then_some(end)
}

fn redact_paths(s: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if let Some(body) = path_start(s, i) {
            let end = quoted_path_end(s, i, body).unwrap_or_else(|| consume_path(s, body));
            if end > body {
                push_str(&mut out, "<path>");
                if let Some(ext) = extension_of(&s[body..end]) {
                    push_str(&mut out, &format!(".{ext}"));
                }
                i = end;
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

// IP addresses ──

fn redact_ips(s: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        let candidate_char = |c: char| c.is_ascii_hexdigit() || c == ':' || c == '.';
        if candidate_char(c) && (i == 0 || !(candidate_char(s[i - 1]) || is_word(s[i - 1]))) {
            let mut j = i;
            while j < s.len() && candidate_char(s[j]) {
                j += 1;
            }
            let run_end = j;
            let followed_by_word = s.get(run_end).is_some_and(|&n| is_word(n));
            let mut end = run_end;
            while end > i && matches!(s[end - 1], '.' | ':') {
                end -= 1;
            }
            let text: String = s[i..end].iter().collect();
            if !followed_by_word {
                if let Some(replacement) = ip_replacement(&text) {
                    push_str(&mut out, replacement);
                    out.extend_from_slice(&s[end..run_end]);
                    i = run_end;
                    continue;
                }
                // IPv4 with :port
                if let Some(colon) = text.rfind(':') {
                    let (host, port) = text.split_at(colon);
                    if port.len() > 1 && port[1..].chars().all(|c| c.is_ascii_digit()) {
                        if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
                            if ip.is_loopback() || ip.is_unspecified() {
                                out.extend_from_slice(&s[i..run_end]);
                            } else {
                                push_str(&mut out, "<ip>");
                                push_str(&mut out, port);
                                out.extend_from_slice(&s[end..run_end]);
                            }
                            i = run_end;
                            continue;
                        }
                    }
                }
            }
            out.extend_from_slice(&s[i..run_end]);
            i = run_end;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn ip_replacement(text: &str) -> Option<&'static str> {
    if let Ok(ip) = text.parse::<std::net::Ipv4Addr>() {
        return (!(ip.is_loopback() || ip.is_unspecified())).then_some("<ip>");
    }
    if text.matches(':').count() >= 2 && text.chars().any(|c| c.is_ascii_digit()) {
        if let Ok(ip) = text.parse::<std::net::Ipv6Addr>() {
            return (!(ip.is_loopback() || ip.is_unspecified())).then_some("<ip>");
        }
    }
    None
}

// Host names outside URLs ──

/// `drucker.fritz.box` or `athena.local` in plain text. Only suffixes that are
/// clearly local networks; a bare word without a dot is left alone here.
fn redact_bare_private_hosts(s: &[char]) -> Vec<char> {
    const SUFFIXES: &[&str] = &[
        ".local", ".lan", ".fritz.box", ".home.arpa", ".localdomain", ".internal", ".intranet",
    ];
    let host_char = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let boundary = i == 0 || !(host_char(s[i - 1]) || is_word(s[i - 1]) || matches!(s[i - 1], '<' | '>' | '@'));
        if s[i].is_ascii_alphanumeric() && boundary {
            let mut j = i;
            while j < s.len() && host_char(s[j]) {
                j += 1;
            }
            let mut end = j;
            while end > i && s[end - 1] == '.' {
                end -= 1;
            }
            let word: String = s[i..end].iter().collect::<String>().to_ascii_lowercase();
            let followed_by_word = s.get(j).is_some_and(|&c| is_word(c));
            let is_host = !followed_by_word
                && SUFFIXES.iter().any(|suf| word.len() > suf.len() && word.ends_with(suf));
            if is_host {
                push_str(&mut out, "<host>");
                out.extend_from_slice(&s[end..j]);
            } else {
                out.extend_from_slice(&s[i..j]);
            }
            i = j;
            continue;
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

// Secrets ──

fn is_secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    const EXACT: &[&str] = &[
        "key", "auth", "sig", "signature", "pwd", "pass", "session", "sid", "cookie",
        "set-cookie", "jwt", "otp", "pin",
    ];
    const CONTAINS: &[&str] = &[
        "token", "secret", "password", "passwd", "apikey", "api_key", "api-key", "access_key",
        "accesskey", "private_key", "privatekey", "authorization", "credential", "sessionid",
        "session_id", "client_secret",
    ];
    EXACT.contains(&k.as_str()) || CONTAINS.iter().any(|c| k.contains(c))
}

fn value_end(s: &[char], from: usize) -> usize {
    let mut j = from;
    while j < s.len()
        && !s[j].is_whitespace()
        && !matches!(s[j], '&' | '"' | '\'' | ',' | ';' | ')' | ']' | '}' | '<' | '>')
    {
        j += 1;
    }
    j
}

fn redact_secrets(s: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if starts_with_ci(s, i, "bearer ") && (i == 0 || !is_word(s[i - 1])) {
            let v = i + "bearer ".len();
            let end = value_end(s, v);
            if end > v && s[v] != '<' {
                out.extend_from_slice(&s[i..v]);
                push_str(&mut out, "<redacted>");
                i = end;
                continue;
            }
        }
        // key=value, key: value, "key":"value"
        if is_word(s[i]) && (i == 0 || !(is_word(s[i - 1]) || s[i - 1] == '-')) {
            let mut k = i;
            while k < s.len() && (is_word(s[k]) || s[k] == '-') {
                k += 1;
            }
            let key: String = s[i..k].iter().collect();
            if is_secret_key(&key) {
                let mut v = k;
                if s.get(v) == Some(&'"') {
                    v += 1;
                }
                while s.get(v) == Some(&' ') {
                    v += 1;
                }
                if matches!(s.get(v), Some('=') | Some(':')) {
                    v += 1;
                    while s.get(v) == Some(&' ') {
                        v += 1;
                    }
                    let quote = match s.get(v) {
                        Some(&q @ ('"' | '\'')) => Some(q),
                        _ => None,
                    };
                    let value_start = if quote.is_some() { v + 1 } else { v };
                    let mut end = match quote {
                        Some(q) => (value_start..s.len()).find(|&e| s[e] == q).unwrap_or(s.len()),
                        None => value_end(s, value_start),
                    };
                    // "Authorization: Bearer xyz" takes both words.
                    let first: String = s[value_start..end].iter().collect();
                    if quote.is_none()
                        && ["bearer", "basic", "token"].contains(&first.to_ascii_lowercase().as_str())
                        && s.get(end) == Some(&' ')
                    {
                        end = value_end(s, end + 1);
                    }
                    if end > value_start && s[value_start] != '<' {
                        out.extend_from_slice(&s[i..value_start]);
                        push_str(&mut out, "<redacted>");
                        i = end;
                        continue;
                    }
                }
            }
            out.extend_from_slice(&s[i..k]);
            i = k;
            continue;
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

fn redact_long_tokens(s: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    let tok = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    while i < s.len() {
        if tok(s[i]) && (i == 0 || !tok(s[i - 1])) {
            let mut j = i;
            while j < s.len() && tok(s[j]) {
                j += 1;
            }
            let run = &s[i..j];
            let has_digit = run.iter().any(|c| c.is_ascii_digit());
            let has_alpha = run.iter().any(|c| c.is_ascii_alphabetic());
            let words = run.split(|&c| c == '_' || c == '-').filter(|w| !w.is_empty()).count();
            // Long opaque strings; snake_case identifiers have several short words.
            let opaque = run.len() >= 32 && has_digit && has_alpha && (words <= 2 || run.len() >= 48);
            let separator_before = i > 0 && matches!(s[i - 1], '.' | '=');
            let after_jwt = s.get(j) == Some(&'.') && run.starts_with(&['e', 'y', 'J']);
            if opaque || (after_jwt && run.len() >= 16 && !separator_before) {
                push_str(&mut out, "<token>");
                // A JWT is three dot-separated parts.
                let mut e = j;
                if after_jwt {
                    while e < s.len() && (tok(s[e]) || s[e] == '.') {
                        e += 1;
                    }
                }
                i = e;
                continue;
            }
            out.extend_from_slice(run);
            i = j;
            continue;
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

// Model file names ──

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '(' | ')' | '[' | ']' | '+' | '~' | '#' | '!' | '$' | '%' | '&')
}

fn redact_model_files(s: &[char]) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == '.' && i > 0 && is_name_char(s[i - 1]) && s[i - 1] != '>' {
            let mut j = i + 1;
            while j < s.len() && s[j].is_ascii_alphanumeric() {
                j += 1;
            }
            let ext: String = s[i + 1..j].iter().collect::<String>().to_ascii_lowercase();
            let ends_cleanly = s.get(j).is_none_or(|&n| !n.is_alphanumeric());
            if ends_cleanly && MODEL_EXTENSIONS.contains(&ext.as_str()) {
                // Walk back over the name already copied to `out`.
                let mut k = out.len();
                while k > 0 && is_name_char(out[k - 1]) {
                    k -= 1;
                }
                // "(Drache.stl)" keeps its opening bracket; "figur (2).stl" does not.
                if out.get(k) == Some(&'(') && !out[k..].contains(&')') {
                    k += 1;
                }
                if k < out.len() {
                    // A quoted name may contain spaces: "my model.stl".
                    let mut q = k;
                    while q > 0 && out.len() - q < 120 {
                        let c = out[q - 1];
                        if matches!(c, '"' | '\'' | '“' | '„' | '«' | '‘') {
                            let closing = s.get(j).is_some_and(|&n| matches!(n, '"' | '\'' | '”' | '“' | '»' | '’'));
                            if closing {
                                k = q;
                            }
                            break;
                        }
                        if c == '\n' || matches!(c, '<' | '>' | '=' | ':' | ',') {
                            break;
                        }
                        q -= 1;
                    }
                    out.truncate(k);
                    push_str(&mut out, &format!("<file>.{ext}"));
                    i = j;
                    continue;
                }
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

// User, home and computer names ──

fn replace_ci(s: &[char], needle: &str, replacement: &str, whole_word: bool) -> Vec<char> {
    let n: Vec<char> = needle.chars().collect();
    if n.is_empty() {
        return s.to_vec();
    }
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if i + n.len() <= s.len() && starts_with_ci(s, i, needle) {
            // Identifiers (`max_file_size`, `max-height`, `cfg.max`) and placeholders
            // (`<user>`) are not names.
            let before_ok = i == 0 || !(is_word(s[i - 1]) || matches!(s[i - 1], '-' | '.' | '<'));
            let after = i + n.len();
            let after_ok = match s.get(after) {
                None => true,
                Some(&c) if is_word(c) || matches!(c, '-' | '>') => false,
                Some('.') => !s.get(after + 1).is_some_and(|&c| is_word(c)),
                Some(_) => true,
            };
            if !whole_word || (before_ok && after_ok) {
                push_str(&mut out, replacement);
                i += n.len();
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

fn redact_home(s: &[char], ctx: &RedactContext) -> Vec<char> {
    let mut out = s.to_vec();
    if let Some(home) = ctx.home.as_deref() {
        let variants = [
            home.to_string(),
            home.replace('\\', "/"),
            home.replace('\\', "\\\\"),
            home.replace('/', "\\"),
        ];
        for v in variants {
            if v.len() > 3 {
                out = replace_ci(&out, &v, "<home>", false);
            }
        }
    }
    out
}

fn redact_names(s: &[char], ctx: &RedactContext) -> Vec<char> {
    let mut out = s.to_vec();
    for user in &ctx.user_names {
        out = replace_ci(&out, user, "<user>", true);
    }
    for host in &ctx.host_names {
        out = replace_ci(&out, host, "<host>", true);
    }
    out
}

// ── Log files ────────────────────────────────────────────────────────────────

/// A file the plugin rotated (`raycraft_<date>.log`, `…log.bak`), also with the
/// old `dragonfruit_` prefix.
pub fn is_rotated_log_name(name: &str) -> bool {
    LOG_FILE_STEMS.iter().any(|stem| {
        let Some(rest) = name.strip_prefix(stem).and_then(|r| r.strip_prefix('_')) else {
            return false;
        };
        let date = rest
            .strip_suffix(".log.bak")
            .or_else(|| rest.strip_suffix(".log"));
        date.is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit() || c == '-' || c == '_'))
    })
}

pub fn active_log_path(dir: &Path) -> PathBuf {
    dir.join(format!("{LOG_FILE_STEM}.log"))
}

/// The log from before the rename (`dragonfruit.log`).
pub fn legacy_active_log_path(dir: &Path) -> PathBuf {
    dir.join(format!("{LEGACY_LOG_FILE_STEM}.log"))
}

/// The log to show: `raycraft.log`, or the old `dragonfruit.log` while no new
/// one exists yet.
pub fn viewable_log_path(dir: &Path) -> PathBuf {
    let active = active_log_path(dir);
    let legacy = legacy_active_log_path(dir);
    if !active.exists() && legacy.exists() {
        legacy
    } else {
        active
    }
}

fn rotated_with_stem(dir: &Path, stem: &str) -> Vec<PathBuf> {
    let prefix = format!("{stem}_");
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.starts_with(&prefix) && is_rotated_log_name(&name)
        })
        .map(|e| e.path())
        .collect();
    files.sort();
    files
}

/// Rotated log files of both names, oldest first (old names before new ones).
pub fn rotated_log_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = rotated_with_stem(dir, LEGACY_LOG_FILE_STEM);
    files.extend(rotated_with_stem(dir, LOG_FILE_STEM));
    files
}

/// Empties the active log files and deletes the rotated ones (new and old names).
///
/// The log plugin keeps the active file open for appending. Deleting it would
/// leave that handle writing to a file without a name, so it is truncated:
/// the next append lands at the new end.
pub fn clear_log_files(dir: &Path) -> Result<usize, String> {
    let mut removed = 0;
    for file in rotated_log_files(dir) {
        match fs::remove_file(&file) {
            Ok(()) => removed += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Failed to delete an old log file: {}", redact(&e.to_string()))),
        }
    }
    for active in [active_log_path(dir), legacy_active_log_path(dir)] {
        match fs::OpenOptions::new().write(true).open(&active) {
            Ok(file) => file
                .set_len(0)
                .map_err(|e| format!("Failed to empty the log file: {}", redact(&e.to_string())))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Failed to open the log file: {}", redact(&e.to_string()))),
        }
    }
    Ok(removed)
}

fn read_lossy(path: &Path) -> Option<String> {
    fs::read(path).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The last `max` lines of the log; the newest rotated file fills in when the
/// active one is shorter.
pub fn read_log_lines(dir: &Path, max: usize) -> Vec<String> {
    let mut lines: Vec<String> = read_lossy(&active_log_path(dir))
        .map(|t| t.lines().map(str::to_string).collect())
        .unwrap_or_default();
    if lines.len() < max {
        // Order in time: old rotated < old active < new rotated.
        let mut earlier = rotated_with_stem(dir, LEGACY_LOG_FILE_STEM);
        earlier.push(legacy_active_log_path(dir));
        earlier.extend(rotated_with_stem(dir, LOG_FILE_STEM));
        if let Some(previous) = earlier
            .into_iter()
            .filter(|p| p.extension().is_some_and(|e| e == "log") && p.is_file())
            .next_back()
            .and_then(|p| read_lossy(&p))
        {
            let mut older: Vec<String> = previous.lines().map(str::to_string).collect();
            older.append(&mut lines);
            lines = older;
        }
    }
    if lines.len() > max {
        lines.drain(..lines.len() - max);
    }
    lines
}

// ── Platform description ─────────────────────────────────────────────────────

#[cfg(windows)]
fn windows_version() -> Option<(u32, u32, u32)> {
    #[repr(C)]
    struct OsVersionInfoW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        csd: [u16; 128],
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }
    let mut info = OsVersionInfoW {
        size: std::mem::size_of::<OsVersionInfoW>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        csd: [0; 128],
    };
    // SAFETY: `info` is a correctly sized OSVERSIONINFOW owned by this frame.
    let status = unsafe { RtlGetVersion(&mut info) };
    (status == 0).then_some((info.major, info.minor, info.build))
}

/// "Windows 11 (10.0.26100)" and the like.
pub fn os_description() -> String {
    #[cfg(windows)]
    {
        match windows_version() {
            Some((major, minor, build)) => {
                let name = if major == 10 && build >= 22000 { "Windows 11" } else if major == 10 { "Windows 10" } else { "Windows" };
                format!("{name} ({major}.{minor}.{build})")
            }
            None => "Windows (version unknown)".to_string(),
        }
    }
    #[cfg(not(windows))]
    {
        std::env::consts::OS.to_string()
    }
}

/// Local time as `YYYY-MM-DD HH:MM:SS`, plus the UTC offset when asked.
pub fn local_timestamp(with_offset: bool) -> String {
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    let base = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    );
    if with_offset {
        let (h, m, _) = now.offset().as_hms();
        format!("{base} {}{:02}:{:02}", if h < 0 || m < 0 { '-' } else { '+' }, h.abs(), m.abs())
    } else {
        base
    }
}

// ── Bug report ───────────────────────────────────────────────────────────────

pub struct ReportInput<'a> {
    pub version: &'a str,
    pub os: &'a str,
    pub arch: &'a str,
    pub cores: &'a str,
    pub gpu: &'a str,
    pub portable: bool,
    pub created: &'a str,
    pub log_lines: &'a [String],
}

pub fn build_report(input: &ReportInput<'_>, ctx: &RedactContext) -> String {
    let r = |s: &str| redact_with(s, ctx);
    let mut out = String::new();
    out.push_str("RayCraft bug report\n");
    out.push_str("===================\n");
    out.push_str(&format!("Created: {}\n", input.created));
    out.push_str(&format!("RayCraft version: {}\n", r(input.version)));
    out.push_str(&format!("Operating system: {}\n", r(input.os)));
    out.push_str(&format!("Architecture: {}\n", input.arch));
    out.push_str(&format!("CPU cores: {}\n", input.cores));
    out.push_str(&format!("GPU: {}\n", r(input.gpu)));
    out.push_str(&format!("Portable: {}\n", if input.portable { "yes" } else { "no" }));
    out.push('\n');
    out.push_str(
        "User names, paths, model file names, IP addresses, private host names and tokens\n\
         were replaced by placeholders such as <path>. Nothing was sent; please read this\n\
         file before you share it.\n",
    );
    out.push_str(&format!("\n--- Last {} log lines ---\n", input.log_lines.len()));
    for line in input.log_lines {
        out.push_str(&r(line));
        out.push('\n');
    }
    out
}

// ── Unclean-exit marker ──────────────────────────────────────────────────────
//
// Each running instance owns `raycraft-session-<pid>.lock` in the log folder.
// On Windows the file stays open without delete sharing, so another instance
// cannot remove it while its owner lives. A marker that can be removed at
// start-up belongs to a process that ended without `RunEvent::Exit`, which
// also fires on Windows shutdown (WM_ENDSESSION). The updater removes the
// marker before its installer ends the process.

struct Session {
    path: PathBuf,
    file: Option<fs::File>,
    contents: String,
}

fn session() -> &'static Mutex<Option<Session>> {
    static SESSION: OnceLock<Mutex<Option<Session>>> = OnceLock::new();
    SESSION.get_or_init(|| Mutex::new(None))
}

fn session_file_name(pid: u32) -> String {
    format!("{SESSION_PREFIX}{pid}{SESSION_SUFFIX}")
}

fn open_marker(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        options.share_mode(FILE_SHARE_READ);
    }
    options.open(path)
}

#[cfg(not(windows))]
fn process_alive(pid: u32) -> bool {
    let proc_root = Path::new("/proc");
    proc_root.is_dir() && proc_root.join(pid.to_string()).exists()
}

/// Claims this instance's marker and reports markers left by instances that
/// ended uncleanly. Returns whether one was found.
pub fn session_start(dir: &Path, version: &str) -> bool {
    session_start_with_pid(dir, version, std::process::id())
}

fn session_start_with_pid(dir: &Path, version: &str, pid: u32) -> bool {
    let own = session_file_name(pid);
    let mut stale: Option<String> = None;
    for entry in fs::read_dir(dir).into_iter().flatten().filter_map(|e| e.ok()) {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(other_pid) = name
            .strip_prefix(SESSION_PREFIX)
            .and_then(|r| r.strip_suffix(SESSION_SUFFIX))
            .and_then(|p| p.parse::<u32>().ok())
        else {
            continue;
        };
        if name == own {
            continue;
        }
        #[cfg(not(windows))]
        if process_alive(other_pid) {
            continue;
        }
        let _ = other_pid;
        let contents = fs::read_to_string(entry.path()).unwrap_or_default();
        // Fails while the owning instance still holds the file.
        if fs::remove_file(entry.path()).is_ok() {
            stale = Some(contents);
        }
    }
    if let Some(contents) = &stale {
        let _ = fs::write(dir.join(UNCLEAN_NOTICE_FILE), contents);
    }

    let contents = format!("version={version}\nstarted={}\n", local_timestamp(true));
    let path = dir.join(own);
    let file = open_marker(&path).and_then(|mut f| {
        f.write_all(contents.as_bytes())?;
        f.flush()?;
        Ok(f)
    });
    match file {
        Ok(file) => {
            if let Ok(mut guard) = session().lock() {
                *guard = Some(Session { path, file: Some(file), contents });
            }
        }
        Err(e) => log::warn!("[session] could not create the session marker: {}", redact(&e.to_string())),
    }
    stale.is_some()
}

/// Clean end of this instance: removes its marker.
pub fn session_end() {
    if let Ok(mut guard) = session().lock() {
        if let Some(mut s) = guard.take() {
            s.file.take();
            let _ = fs::remove_file(&s.path);
        }
    }
}

/// Before the updater's installer ends the process: the exit is expected.
pub fn session_suspend() {
    if let Ok(mut guard) = session().lock() {
        if let Some(s) = guard.as_mut() {
            s.file.take();
            let _ = fs::remove_file(&s.path);
        }
    }
}

/// The installer did not start: keep watching this session.
pub fn session_resume() {
    if let Ok(mut guard) = session().lock() {
        if let Some(s) = guard.as_mut() {
            if s.file.is_none() {
                s.file = open_marker(&s.path)
                    .and_then(|mut f| f.write_all(s.contents.as_bytes()).map(|_| f))
                    .ok();
            }
        }
    }
}

/// When the last unclean exit started (local time), if one is still unreported.
pub fn unclean_notice(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join(UNCLEAN_NOTICE_FILE)).ok()?;
    let started = text
        .lines()
        .find_map(|l| l.strip_prefix("started="))
        .unwrap_or("")
        .trim()
        .to_string();
    Some(started)
}

pub fn ack_unclean_notice(dir: &Path) {
    let _ = fs::remove_file(dir.join(UNCLEAN_NOTICE_FILE));
}

// ── Network entries ──────────────────────────────────────────────────────────

/// Read-only operations the UI repeats on a timer.
pub fn is_polling_operation(operation: &str) -> bool {
    let op = operation.to_ascii_lowercase();
    ["status", "progress", "list", "data", "info", "discover", "poll", "ping", "webcam", "state", "materials"]
        .iter()
        .any(|p| op.contains(p))
        && !op.contains("edit")
}

#[derive(Default)]
pub struct NetworkLogState {
    last_ok: HashMap<String, bool>,
    window_start: Option<Instant>,
    in_window: u32,
    suppressed: u32,
}

const NETWORK_LINES_PER_MINUTE: u32 = 30;

impl NetworkLogState {
    /// The line to write for one finished request, or `None` to stay quiet:
    /// polling is logged only when its outcome changes, and all entries are
    /// capped per minute.
    pub fn line(
        &mut self,
        now: Instant,
        plugin: &str,
        operation: &str,
        status: u16,
        elapsed: Duration,
        error: Option<&str>,
    ) -> Option<(log::Level, String)> {
        let ok = (200..400).contains(&status);
        let key = format!("{plugin}/{operation}");
        let previous = self.last_ok.insert(key, ok);
        if is_polling_operation(operation) && previous.unwrap_or(true) == ok {
            return None;
        }
        if self.window_start.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(60)) {
            self.window_start = Some(now);
            self.in_window = 0;
        }
        if self.in_window >= NETWORK_LINES_PER_MINUTE {
            self.suppressed += 1;
            return None;
        }
        self.in_window += 1;
        let suppressed = std::mem::take(&mut self.suppressed);
        let note = if suppressed > 0 { format!(" ({suppressed} entries skipped)") } else { String::new() };
        let op = redact(operation);
        let ms = elapsed.as_millis();
        Some(if ok {
            let verb = if previous == Some(false) { "recovered" } else { "ok" };
            (log::Level::Info, format!("[network] {plugin} {op}: {verb} status={status} duration={ms}ms{note}"))
        } else {
            let reason = error.map(|e| format!(" error={}", redact(e))).unwrap_or_default();
            (log::Level::Warn, format!("[network] {plugin} {op}: failed status={status} duration={ms}ms{reason}{note}"))
        })
    }
}

pub fn log_network_result(plugin: &str, operation: &str, status: u16, elapsed: Duration, error: Option<&str>) {
    static STATE: OnceLock<Mutex<NetworkLogState>> = OnceLock::new();
    let state = STATE.get_or_init(|| Mutex::new(NetworkLogState::default()));
    let Ok(mut state) = state.lock() else { return };
    if let Some((level, line)) = state.line(Instant::now(), plugin, operation, status, elapsed, error) {
        log::log!(level, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> RedactContext {
        RedactContext::new(
            Some(r"C:\Users\Max Müller".to_string()),
            vec!["mmueller".to_string(), "Max Müller".to_string()],
            vec!["DESKTOP-AB12CD".to_string()],
        )
    }

    fn r(s: &str) -> String {
        redact_with(s, &ctx())
    }

    fn assert_clean(out: &str, forbidden: &[&str]) {
        for f in forbidden {
            assert!(!out.contains(f), "{f:?} still in {out:?}");
        }
    }

    #[test]
    fn windows_paths() {
        assert_eq!(r(r"open C:\Temp\a\b.txt failed"), "open <path>.txt failed");
        assert_eq!(r("open D:/Daten/Druck/teil.goo now"), "open <path>.goo now");
        assert_eq!(r(r"c:\x\y"), "<path>");
        let out = r(r"Failed C:\Users\Max Müller\Desktop\Neuer Ordner\mein modell.stl: Zugriff verweigert");
        assert_eq!(out, "Failed <path>.stl: Zugriff verweigert");
        let out = r(r#"path "E:\Projekte 2026\Ärger & Co\figur (2).3mf" missing"#);
        assert_eq!(out, r#"path "<path>.3mf" missing"#);
        assert_eq!(r(r"x (C:\a\b.stl)"), "x (<path>.stl)");
        assert_eq!(r(r"see C:\a\b.stl (os error 2)"), "see <path>.stl (os error 2)");
        assert_eq!(r(r"from C:\a\b, retrying"), "from <path>, retrying");
    }

    #[test]
    fn escaped_unc_and_verbatim_paths() {
        assert_eq!(r(r#"{"path":"C:\\Users\\max\\Downloads\\x.stl"}"#), r#"{"path":"<path>.stl"}"#);
        assert_eq!(r(r"share \\nas-keller\druck\job.ctb done"), "share <path>.ctb done");
        assert_eq!(r(r"esc \\\\nas\\druck\\job.ctb"), "esc <path>.ctb");
        assert_eq!(r(r"\\?\C:\Users\a\b.lys"), "<path>.lys");
    }

    #[test]
    fn unix_paths() {
        assert_eq!(r("read /home/anna/models/cat.stl ok"), "read <path>.stl ok");
        assert_eq!(r("dir=/Users/anna/Library/Caches"), "dir=<path>");
        assert_eq!(r("cfg ~/raycraft/config.json"), "cfg <path>.json");
        assert_eq!(r("/tmp/x y/z.stl"), "<path>.stl");
        assert_eq!(r("op=/nanodlp/job/import"), "op=/nanodlp/job/import");
        assert_eq!(r("speed 12 layers/s and 1/2"), "speed 12 layers/s and 1/2");
    }

    #[test]
    fn file_urls() {
        assert_eq!(r("file:///C:/Users/anna/a%20b.stl"), "<path>.stl");
        assert_eq!(r("open file:///home/anna/x.goo now"), "open <path>.goo now");
    }

    #[test]
    fn ip_addresses() {
        assert_eq!(r("printer at 192.168.178.23 ok"), "printer at <ip> ok");
        assert_eq!(r("connect 10.0.0.5:8080"), "connect <ip>:8080");
        assert_eq!(r("v6 fe80::1c2b:3aff:fe4d:5e6f%12"), "v6 <ip>%12");
        assert_eq!(r("[2001:db8::42]"), "[<ip>]");
        assert_eq!(r("mapped ::ffff:192.168.1.10."), "mapped <ip>.");
        assert_eq!(r("loopback 127.0.0.1:47823 and ::1"), "loopback 127.0.0.1:47823 and ::1");
    }

    #[test]
    fn versions_times_and_code_are_not_ips() {
        for keep in [
            "RayCraft 0.4.0-beta.3",
            "version 0.4.0",
            "Windows 11 (10.0.26300)",
            "build 10.0.19045.3803",
            "at 12:30:45",
            "[2026-12-27][10:23:45][INFO]",
            "time 10:23:45.123",
            "std::io::Error",
            "f32::EPSILON",
            "dead::beef",
            "aa:bb:cc:dd:ee:ff",
            "ratio 1.5 and 3.14159",
            "date 27.12.2026",
            "v1.2.3.4",
        ] {
            assert_eq!(r(keep), keep);
        }
    }

    #[test]
    fn urls_with_private_and_public_hosts() {
        assert_eq!(r("GET http://192.168.1.20/api/status"), "GET http://<ip>/api/status");
        assert_eq!(r("GET http://nanodlp.local:8080/x"), "GET http://<host>:8080/x");
        assert_eq!(r("ws://druckerkeller/ws"), "ws://<host>/ws");
        assert_eq!(r("https://user:geheim@example.com/a"), "https://<redacted>@example.com/a");
        assert_eq!(
            r("https://github.com/hellraicer/RayCraft/releases/latest.json"),
            "https://github.com/hellraicer/RayCraft/releases/latest.json"
        );
        assert_eq!(r("http://127.0.0.1:47823/mcp"), "http://127.0.0.1:47823/mcp");
        assert_eq!(r("rtsp://[fe80::1]:554/s"), "rtsp://<ip>:554/s");
    }

    #[test]
    fn secrets() {
        assert_eq!(r("Authorization: Bearer abc.def-123"), "Authorization: <redacted>");
        assert_eq!(r("header bearer XYZ123"), "header bearer <redacted>");
        assert_eq!(r("https://x.com/a?token=s3cr3t&page=2"), "https://x.com/a?token=<redacted>&page=2");
        assert_eq!(r("api_key=abcd1234 next"), "api_key=<redacted> next");
        assert_eq!(r(r#"{"password":"hunter2","user":"x"}"#), r#"{"password":"<redacted>","user":"x"}"#);
        assert_eq!(r("RAYCRAFT_API_TOKEN=0123456789abcdef"), "RAYCRAFT_API_TOKEN=<redacted>");
        assert_eq!(r("?sig=AbC&key=zzz"), "?sig=<redacted>&key=<redacted>");
        assert_eq!(r("author: Anna; keyboard: de"), "author: Anna; keyboard: de");
    }

    #[test]
    fn long_tokens() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";
        assert_eq!(r(&format!("jwt {jwt} end")), "jwt <token> end");
        let hex = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        assert_eq!(r(&format!("sha {hex}")), "sha <token>");
        assert_eq!(r("plugin_sideload_encoder_register_installed"), "plugin_sideload_encoder_register_installed");
        assert_eq!(r("short abc123"), "short abc123");
    }

    #[test]
    fn model_file_names() {
        assert_eq!(r("loaded Drache_v2.stl in 3s"), "loaded <file>.stl in 3s");
        assert_eq!(r("export Büste.final.3MF"), "export <file>.3mf");
        assert_eq!(r(r#"name "mein schönes Modell.voxl" saved"#), r#"name "<file>.voxl" saved"#);
        assert_eq!(r("format goo, 120 layers"), "format goo, 120 layers");
        assert_eq!(r("wrote .goo container"), "wrote .goo container");
        assert_eq!(r("layer_0001.png ok"), "layer_0001.png ok");
        assert_eq!(r("stl export"), "stl export");
    }

    #[test]
    fn user_home_and_computer_names() {
        assert_eq!(r("user mmueller logged in"), "user <user> logged in");
        assert_eq!(r("hallo Max Müller"), "hallo <user>");
        assert_eq!(r("host DESKTOP-AB12CD up"), "host <host> up");
        assert_eq!(r("mmuellerx stays"), "mmuellerx stays");
        let out = r(r"profile C:\Users\Max Müller");
        assert_clean(&out, &["Müller", "Users"]);
    }

    #[test]
    fn numbers_after_a_path_are_not_part_of_it() {
        assert_eq!(r(r"open C:\a\b.stl 192.168.0.2 now"), "open <path>.stl <ip> now");
        assert_eq!(r(r"read C:\a\b.stl 1.5 s"), "read <path>.stl 1.5 s");
    }

    #[test]
    fn redaction_is_idempotent_and_keeps_placeholders() {
        let once = r(r"a C:\Users\x\b.stl 192.168.0.2 token=abc");
        assert_eq!(r(&once), once);
        assert_eq!(once, "a <path>.stl <ip> token=<redacted>");
    }

    #[test]
    fn plain_text_is_unchanged() {
        for keep in [
            "[slice] done format=goo layers=812 size=48213 bytes duration=8123ms",
            "Main window created successfully",
            "Öffnen fehlgeschlagen: Zugriff verweigert (os error 5)",
            "",
        ] {
            assert_eq!(r(keep), keep);
        }
    }

    #[test]
    fn quoted_paths_keep_every_word_of_the_file_name() {
        assert_eq!(r(r#"{"p":"D:\\Daten\\Mein Teil (2).ctb","x":1}"#), r#"{"p":"<path>.ctb","x":1}"#);
        assert_eq!(r(r#"Datei "D:\Druck\Mein schönes neues Modell.stl" fehlt"#), r#"Datei "<path>.stl" fehlt"#);
        assert_eq!(r("open '/home/anna/a b c/d e f.goo' failed"), "open '<path>.goo' failed");
        assert_eq!(r(r#"msg "open \"C:\\x y\\a b c.stl\" failed""#), r#"msg "open \"<path>.stl\" failed""#);
        // Unquoted paths in a sentence still end at the sentence.
        assert_eq!(r(r"von D:\Druck\Mein Modell.stl weil Zugriff verweigert"), "von <path>.stl weil Zugriff verweigert");
        assert_eq!(r(r"von D:\Druck\Modell.stl, weil"), "von <path>.stl, weil");
    }

    #[test]
    fn short_user_names_leave_ordinary_text_alone() {
        let c = RedactContext::new(None, vec!["al".to_string(), "max".to_string()], vec![]);
        let r = |s: &str| redact_with(s, &c);
        assert_eq!(r("also alles al, Al Gore, metal"), "also alles al, Al Gore, metal");
        assert_eq!(r("max_file_size=5000000 max-height cfg.max"), "max_file_size=5000000 max-height cfg.max");
        assert_eq!(r("user max logged in."), "user <user> logged in.");
        // A name that equals a placeholder word does not break placeholders.
        let c = RedactContext::new(None, vec!["path".to_string(), "user".to_string()], vec!["host".to_string()]);
        let once = redact_with(r"open C:\a\b.stl at http://drucker/x", &c);
        assert_eq!(once, "open <path>.stl at http://<host>/x");
        assert_eq!(redact_with(&once, &c), once);
    }

    #[test]
    fn private_host_names_outside_urls() {
        assert_eq!(r("printer drucker-keller.fritz.box answered"), "printer <host> answered");
        assert_eq!(r("found athena.local:8080."), "found <host>:8080.");
        assert_eq!(r("nas.home.arpa, ok"), "<host>, ok");
        for keep in ["github.com", "window.localStorage", "tauri.localhost", "x.localhost", "AppData Local"] {
            assert_eq!(r(keep), keep);
        }
    }

    #[test]
    fn other_counterexamples() {
        assert_eq!(r(r"\\?\UNC\nas\share\Mein Modell.stl"), "<path>.stl");
        assert_eq!(r("file:///C:/Users/J%C3%B6rg/Mein%20Modell.stl"), "<path>.stl");
        assert_eq!(r("v6 2001:db8:85a3::8a2e:370:7334 and [fe80::1]:8080"), "v6 <ip> and [<ip>]:8080");
        assert_eq!(r("X-Api-Key: 12345"), "X-Api-Key: <redacted>");
        assert_eq!(r("user MMUELLER and max müller"), "user <user> and <user>");
    }

    #[test]
    fn never_panics_and_stays_fast_on_large_input() {
        let alphabet: Vec<char> =
            r#"ab:/\.?"' ()[]<>=@&%~-_0123456789ÄöüßC🎉{},;|*eyJ"#.chars().chain(['\u{301}', '\u{0}', '\n']).collect();
        let mut rng: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..20_000 {
            let mut t = String::new();
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            for _ in 0..(rng % 60) {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                t.push(alphabet[(rng % alphabet.len() as u64) as usize]);
            }
            let _ = r(&t);
        }
        // About 5 MB in one line; quadratic behaviour would take minutes.
        for unit in ["a/", r"C:\a ", "a.", "x.local ", "\"C:\\"] {
            let big = unit.repeat(5_000_000 / unit.len());
            let started = Instant::now();
            let _ = r(&big);
            assert!(started.elapsed() < Duration::from_secs(30), "{unit:?}: {:?}", started.elapsed());
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("raycraft-diag-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn rotated_names() {
        assert!(is_rotated_log_name("raycraft_2026-12-27_10-23-45.log"));
        assert!(is_rotated_log_name("raycraft_2026-12-27_10-23-45.log.bak"));
        assert!(is_rotated_log_name("dragonfruit_2026-12-27_10-23-45.log"));
        assert!(is_rotated_log_name("dragonfruit_2026-12-27_10-23-45.log.bak"));
        assert!(!is_rotated_log_name("raycraft.log"));
        assert!(!is_rotated_log_name("raycraft_notes.log"));
        assert!(!is_rotated_log_name("dragonfruit.log"));
        assert!(!is_rotated_log_name("dragonfruit_notes.log"));
        assert!(!is_rotated_log_name("dragonfruit_2026.txt"));
        assert!(!is_rotated_log_name("other_2026-12-27.log"));
    }

    #[test]
    fn clearing_keeps_the_open_handle_writing() {
        let dir = temp_dir("clear");
        let active = active_log_path(&dir);
        let mut writer = fs::OpenOptions::new().create(true).append(true).open(&active).unwrap();
        writer.write_all(b"old line 1\nold line 2\n").unwrap();
        writer.flush().unwrap();
        fs::write(dir.join("dragonfruit_2026-12-26_09-00-00.log"), "older\n").unwrap();
        fs::write(dir.join("dragonfruit_2026-12-25_09-00-00.log.bak"), "bak\n").unwrap();
        fs::write(dir.join("raycraft_2026-12-24_09-00-00.log"), "new name\n").unwrap();
        fs::write(legacy_active_log_path(&dir), "legacy active\n").unwrap();
        fs::write(dir.join("other.log"), "keep\n").unwrap();
        fs::write(dir.join("dragonfruit-notes.txt"), "keep\n").unwrap();

        assert_eq!(clear_log_files(&dir).unwrap(), 3);
        assert_eq!(fs::read_to_string(legacy_active_log_path(&dir)).unwrap(), "");
        writer.write_all(b"new line\n").unwrap();
        writer.flush().unwrap();
        drop(writer);

        assert_eq!(fs::read_to_string(&active).unwrap(), "new line\n");
        assert!(dir.join("other.log").exists());
        assert!(dir.join("dragonfruit-notes.txt").exists());
        assert!(rotated_log_files(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn viewable_log_prefers_new_and_falls_back_to_old() {
        let dir = temp_dir("viewable");
        assert_eq!(viewable_log_path(&dir), active_log_path(&dir));
        fs::write(legacy_active_log_path(&dir), "old\n").unwrap();
        assert_eq!(viewable_log_path(&dir), legacy_active_log_path(&dir));
        fs::write(active_log_path(&dir), "new\n").unwrap();
        assert_eq!(viewable_log_path(&dir), active_log_path(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_reaches_back_into_the_old_named_log() {
        let dir = temp_dir("tail-legacy");
        fs::write(dir.join("dragonfruit_2026-12-25_09-00-00.log"), "a1\n").unwrap();
        fs::write(legacy_active_log_path(&dir), "o1\no2\n").unwrap();
        fs::write(active_log_path(&dir), "n1\n").unwrap();
        assert_eq!(read_log_lines(&dir, 10), vec!["o1", "o2", "n1"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clearing_without_files_is_fine() {
        let dir = temp_dir("clear-empty");
        assert_eq!(clear_log_files(&dir).unwrap(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_falls_back_to_the_newest_rotated_file() {
        let dir = temp_dir("tail");
        fs::write(dir.join("dragonfruit_2026-12-25_09-00-00.log"), "a1\na2\n").unwrap();
        fs::write(dir.join("dragonfruit_2026-12-26_09-00-00.log"), "b1\nb2\nb3\n").unwrap();
        fs::write(active_log_path(&dir), "c1\nc2\n").unwrap();
        assert_eq!(read_log_lines(&dir, 4), vec!["b2", "b3", "c1", "c2"]);
        assert_eq!(read_log_lines(&dir, 2), vec!["c1", "c2"]);
        assert_eq!(read_log_lines(&dir, 100), vec!["b1", "b2", "b3", "c1", "c2"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn report_is_redacted_and_complete() {
        let lines = vec![
            r"[2026-12-27][10:00:00][INFO][x] loaded C:\Users\Max Müller\Desktop\Drache.stl".to_string(),
            "[2026-12-27][10:00:01][WARN][x] printer 192.168.1.50 timeout".to_string(),
        ];
        let report = build_report(
            &ReportInput {
                version: "0.4.0-beta.4",
                os: "Windows 11 (10.0.26300)",
                arch: "x86_64",
                cores: "16",
                gpu: "ANGLE (NVIDIA GeForce RTX 3080 Direct3D11)",
                portable: false,
                created: "2026-12-27 10:00:02 +01:00",
                log_lines: &lines,
            },
            &ctx(),
        );
        assert!(report.contains("RayCraft version: 0.4.0-beta.4"));
        assert!(report.contains("Operating system: Windows 11 (10.0.26300)"));
        assert!(report.contains("GPU: ANGLE (NVIDIA GeForce RTX 3080 Direct3D11)"));
        assert!(report.contains("--- Last 2 log lines ---"));
        assert!(report.contains("loaded <path>.stl"));
        assert!(report.contains("printer <ip> timeout"));
        assert_clean(&report, &["Müller", "Drache", "192.168"]);
    }

    #[test]
    fn os_description_names_the_platform() {
        let os = os_description();
        #[cfg(windows)]
        assert!(os.starts_with("Windows"), "{os}");
        assert!(!os.is_empty());
    }

    // The session state is process-wide.
    static MARKER_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn marker_detects_an_unclean_exit_once() {
        let _serial = MARKER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir("marker");
        // A previous instance that never removed its marker.
        fs::write(dir.join(session_file_name(999_999_901)), "version=0.4.0\nstarted=2026-12-27 09:00:00 +01:00\n").unwrap();
        assert!(session_start_with_pid(&dir, "0.4.0", 999_999_902));
        assert_eq!(unclean_notice(&dir).as_deref(), Some("2026-12-27 09:00:00 +01:00"));
        assert!(!dir.join(session_file_name(999_999_901)).exists());
        assert!(dir.join(session_file_name(999_999_902)).exists());
        ack_unclean_notice(&dir);
        assert_eq!(unclean_notice(&dir), None);

        session_end();
        assert!(!dir.join(session_file_name(999_999_902)).exists());
        // Clean end: the next start finds nothing.
        assert!(!session_start_with_pid(&dir, "0.4.0", 999_999_903));
        assert_eq!(unclean_notice(&dir), None);

        // Updater: suspended marker is gone, so the next start raises nothing.
        session_suspend();
        assert!(!dir.join(session_file_name(999_999_903)).exists());
        session_resume();
        assert!(dir.join(session_file_name(999_999_903)).exists());
        session_suspend();
        drop(session().lock().unwrap().take());
        assert!(!session_start_with_pid(&dir, "0.4.0", 999_999_904));
        session_end();
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn marker_of_a_live_instance_is_left_alone() {
        let _serial = MARKER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir("marker-live");
        let live = dir.join(session_file_name(999_999_911));
        let held = open_marker(&live).unwrap();
        // Another process (simulated by a second pid) starts while it runs.
        let found = session_start_with_pid(&dir, "0.4.0", 999_999_912);
        assert!(!found);
        assert!(live.exists());
        assert_eq!(unclean_notice(&dir), None);
        session_end();
        drop(held);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn polling_is_logged_only_on_change() {
        let mut state = NetworkLogState::default();
        let t = Instant::now();
        let d = Duration::from_millis(12);
        assert!(state.line(t, "athena", "nanodlp/printer/status", 200, d, None).is_none());
        assert!(state.line(t, "athena", "nanodlp/printer/status", 200, d, None).is_none());
        let (level, line) = state.line(t, "athena", "nanodlp/printer/status", 503, d, Some("timed out at 192.168.1.9")).unwrap();
        assert_eq!(level, log::Level::Warn);
        assert!(line.contains("failed status=503"), "{line}");
        assert!(line.contains("<ip>") && !line.contains("192.168"), "{line}");
        assert!(state.line(t, "athena", "nanodlp/printer/status", 503, d, None).is_none());
        let (level, line) = state.line(t, "athena", "nanodlp/printer/status", 200, d, None).unwrap();
        assert_eq!(level, log::Level::Info);
        assert!(line.contains("recovered"), "{line}");
    }

    #[test]
    fn actions_are_logged_and_capped() {
        let mut state = NetworkLogState::default();
        let t = Instant::now();
        let d = Duration::from_millis(1500);
        let (_, line) = state.line(t, "athena", "nanodlp/job/import", 200, d, None).unwrap();
        assert_eq!(line, "[network] athena nanodlp/job/import: ok status=200 duration=1500ms");
        for _ in 1..NETWORK_LINES_PER_MINUTE {
            assert!(state.line(t, "athena", "nanodlp/printer/start", 200, d, None).is_some());
        }
        assert!(state.line(t, "athena", "nanodlp/printer/start", 200, d, None).is_none());
        let later = t + Duration::from_secs(61);
        let (_, line) = state.line(later, "athena", "nanodlp/printer/start", 200, d, None).unwrap();
        assert!(line.ends_with("(1 entries skipped)"), "{line}");
    }
}
