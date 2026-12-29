use super::*;
use serde_json::json;
use std::path::PathBuf;

/// The shared fixtures: `docs/dev/plugins-sdk/fixtures/actions2` in RayCraft,
/// or `fixtures/actions2` next to this crate in a handed-over copy.
fn fixture_dir() -> PathBuf {
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo = crate_dir.join("../../docs/dev/plugins-sdk/fixtures/actions2");
    if repo.join("index.json").is_file() {
        return repo;
    }
    crate_dir.join("fixtures/actions2")
}

fn load(name: &str) -> Value {
    let path = fixture_dir().join(name);
    serde_json::from_slice(&std::fs::read(&path).unwrap_or_else(|_| panic!("fixture {}", path.display())))
        .expect("fixture json")
}

fn strs(value: &Value) -> Vec<&str> {
    value.as_array().map(|list| list.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
}

fn menu_of(file: &Value) -> Result<Menu, Vec<String>> {
    parse_menu(&file["actions"], &strs(&file["capabilities"]), &strs(&file["hostFeatures"]))
}

#[test]
fn every_fixture_gets_the_expected_answer() {
    let index = load("index.json");
    let mut wrong = Vec::new();
    let cases = index.as_array().expect("index list");
    assert!(cases.len() >= 90, "fixtures incomplete");
    for case in cases {
        let name = case["file"].as_str().unwrap();
        let expect = case["expect"].as_str().unwrap();
        let file = load(name);
        let got = match case["kind"].as_str().unwrap() {
            "menu" => match menu_of(&file) {
                Ok(menu) => {
                    for id in strs(&case["expectActions"]) {
                        if menu.action(id).is_none() {
                            wrong.push(format!("{name}: action {id} missing"));
                        }
                    }
                    let hidden: Vec<&str> = menu.hidden.iter().map(|h| h.id.as_str()).collect();
                    if case.get("expectHidden").is_some() && hidden != strs(&case["expectHidden"]) {
                        wrong.push(format!("{name}: hidden {hidden:?}"));
                    }
                    for id in strs(&case["expectLocked"]) {
                        if menu.action(id).and_then(|a| a.locked.as_ref()).is_none() {
                            wrong.push(format!("{name}: {id} not locked"));
                        }
                    }
                    if let Some(icons) = case["expectIcons"].as_object() {
                        for (id, icon) in icons {
                            if menu.action(id).map(|a| a.icon.as_str()) != icon.as_str() {
                                wrong.push(format!("{name}: icon of {id}"));
                            }
                        }
                    }
                    "valid".to_string()
                }
                Err(_) => "invalid".to_string(),
            },
            "options" => {
                let menu = menu_of(&load(file["menu"].as_str().unwrap())).expect("base menu");
                let action = menu.action(file["action"].as_str().unwrap()).expect("action");
                match check_options(action, &file["options"]) {
                    Ok(normalized) => {
                        if let Some(want) = case.get("normalized") {
                            if &Value::Object(normalized.clone()) != want {
                                wrong.push(format!("{name}: normalized {}", Value::Object(normalized)));
                            }
                        }
                        "valid".to_string()
                    }
                    Err(_) => "invalid".to_string(),
                }
            }
            "block" => {
                let ctx = BlockContext {
                    model_ids: file["modelIds"].as_array().map(|ids| ids.iter().filter_map(|id| id.as_str().map(str::to_string)).collect()),
                    choices_job: file["choicesJob"].as_bool().unwrap_or(false),
                };
                match check_block(&file["block"], &ctx) {
                    BlockVerdict::Valid(_) => "valid",
                    BlockVerdict::Hidden(_) => "hidden",
                    BlockVerdict::Invalid(_) => "invalid",
                }
                .to_string()
            }
            "jobDone" => {
                let raw = serde_json::to_vec(&file).unwrap().len();
                let problems = crate::read::check_job_done_with(&file, raw, case["sceneless"].as_bool().unwrap_or(false));
                if problems.is_empty() { "valid" } else { "invalid" }.to_string()
            }
            other => panic!("unknown kind {other}"),
        };
        if got != expect {
            wrong.push(format!("{name}: expected {expect}, got {got}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_menu_is_sorted_and_keeps_its_declarations() {
    let menu = menu_of(&load("menu_valid.json")).expect("menu");
    assert_eq!(menu.groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["overview", "history"]);
    let feedback = menu.action("feedback.add").unwrap();
    assert!(feedback.sceneless());
    assert_eq!(feedback.timeout_s, limits::MAX_TIMEOUT_S, "default timeout");
    assert_eq!(feedback.accepts, ["printSettings"]);
    let wire = serde_json::to_value(&menu).unwrap();
    assert_eq!(wire["actions"][0]["defaultScope"], "all", "camelCase for the UI");
    assert_eq!(wire["actions"][0]["timeoutS"], 600);
}

#[test]
fn block_budget_holds_message_count_and_total_limits() {
    let mut budget = BlockBudget::default();
    assert_eq!(budget.admit(limits::MAX_BLOCK_MESSAGE_BYTES + 1), Err(codes::RESULT_TOO_LARGE));
    assert_eq!(budget.admit(limits::MAX_BLOCK_MESSAGE_BYTES), Ok(()));
    // 8 MiB in total: seven more full messages fit, then one byte is too much.
    for _ in 0..7 {
        budget.admit(limits::MAX_BLOCK_MESSAGE_BYTES).unwrap();
    }
    assert_eq!(budget.bytes, limits::MAX_BLOCKS_TOTAL_BYTES);
    assert_eq!(budget.admit(1), Err(codes::RESULT_TOO_LARGE));

    let mut count = BlockBudget::default();
    for _ in 0..limits::MAX_BLOCKS {
        count.admit(10).unwrap();
    }
    assert_eq!(count.admit(10), Err(codes::TOO_MANY_BLOCKS));
    assert!(count.claim_id("a"));
    assert!(!count.claim_id("a"));
}

#[test]
fn attachments_only_print_settings_and_only_where_accepted() {
    let menu = menu_of(&load("menu_valid.json")).unwrap();
    let feedback = menu.action("feedback.add").unwrap();
    let geometry = menu.action("geometry.check").unwrap();
    let settings = json!([{ "kind": "printSettings", "printer": {}, "resin": {} }]);
    assert_eq!(check_attachments(feedback, &settings), Ok(()));
    assert!(check_attachments(geometry, &settings).is_err(), "not accepted there");
    assert!(check_attachments(feedback, &json!([{ "kind": "sliceSummary" }])).is_err());
    assert!(check_attachments(feedback, &json!([settings[0], settings[0]])).is_err(), "at most one");
    let big = json!([{ "kind": "printSettings", "printer": { "pad": "x".repeat(limits::MAX_ATTACHMENT_BYTES) }, "resin": {} }]);
    assert!(check_attachments(feedback, &big).is_err());
}

#[test]
fn job_request_accessors() {
    let job = JobRequest::new(7, "j", JOB_KIND_ACTION, json!({"action":"a.b","scope":{"kind":"none"},"locale":"de"}));
    assert_eq!(job.action(), Some("a.b"));
    assert_eq!(job.options(), &json!({}));
    assert_eq!(job.locale(), "de");
    assert!(job.sceneless());
    assert_eq!(job.scope(), crate::read::JobScope::NoScene);
    let v1 = JobRequest::new(7, "j", "analyze", json!({"scope":{"kind":"all"}}));
    assert!(!v1.sceneless());
    assert_eq!(v1.locale(), "en");
    let choices = JobRequest::new(8, "j", JOB_KIND_CHOICES, json!({}));
    assert!(choices.sceneless());
}

#[test]
fn locked_actions_refuse_options() {
    let file = load("menu_soft_problems.json");
    let menu = menu_of(&file).unwrap();
    let locked = menu.action("future.option").unwrap();
    assert!(check_options(locked, &json!({})).is_err());
}
