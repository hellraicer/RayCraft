"""Writes the shared test data of the actions contract v2 (this folder).

Run from anywhere: python make_fixtures.py
Every case is listed in index.json with what a correct checker answers.
Both sides test against these files: the SDK (`actions` tests) and a plugin.
Limits on whole messages (1 MiB per resultBlock, 64 blocks, 8 MiB per job)
are tested in code, not with files.
"""
import copy
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
CASES = []


def t(en, de=None):
    return {"en": en, "de": de if de is not None else en}


def dump(name, value):
    with open(os.path.join(HERE, name), "w", encoding="utf-8", newline="\n") as f:
        compact = json.dumps(value, ensure_ascii=False, separators=(",", ":"))
        # Large limit cases stay on one line; the rest is readable.
        f.write(compact if len(compact) > 20000 else json.dumps(value, ensure_ascii=False, indent=1))
        f.write("\n")


def case(name, kind, expect, value, **extra):
    dump(name, value)
    CASES.append({"file": name, "kind": kind, "expect": expect, **extra})


CAPS = ["sceneRead", "meshRead"]
FEATURES = ["actions2"]

BASE_ACTION = {
    "id": "geometry.check", "group": "overview", "order": 10, "icon": "cube",
    "title": t("Geometry check", "Geometrie prüfen"),
    "subtitle": t("Volume, area, overhang", "Volumen, Fläche, Überhang"),
    "category": "analysis", "requires": ["sceneRead", "meshRead"],
    "scopes": ["all", "plates", "models"], "defaultScope": "all", "timeoutS": 600, "needs": [],
    "options": [
        {"id": "detail", "type": "choice", "default": "normal", "label": t("Detail", "Genauigkeit"),
         "choices": [{"value": "fast", "label": t("Fast", "Schnell")}, {"value": "normal", "label": t("Normal")}]},
        {"id": "limit", "type": "toggle", "default": False, "label": t("Limit", "Grenze")},
        {"id": "limit-n", "type": "number", "unit": "n", "min": 1, "max": 500, "step": 0.5, "decimals": 1,
         "default": 50, "visibleIf": {"option": "limit", "equals": True}, "label": t("Limit (N)", "Grenze (N)")},
        {"id": "passes", "type": "integer", "min": 1, "max": 10, "default": 3, "label": t("Passes", "Durchläufe")},
        {"id": "note", "type": "text", "maxLength": 20, "default": "", "label": t("Note", "Notiz")},
        {"id": "resin", "type": "profile", "source": "host.resin", "required": False, "label": t("Resin", "Harz")},
    ],
}
FEEDBACK = {
    "id": "feedback.add", "group": "history", "order": 10, "icon": "feedback",
    "title": t("Print feedback", "Druck bewerten"), "category": "input",
    "requires": ["pluginData"], "scopes": ["none"], "accepts": ["printSettings"],
    "confirm": t("Save this feedback?", "Rückmeldung speichern?"),
    "options": [{"id": "result", "type": "choice", "default": "ok", "label": t("Result", "Ergebnis"),
                 "choices": [{"value": "ok", "label": t("Good", "Gut")}, {"value": "failed", "label": t("Failed", "Fehlgeschlagen")}]},
                {"id": "text", "type": "text", "maxLength": 500, "multiline": True, "default": "", "remember": False,
                 "label": t("Note", "Notiz")}],
}
BASE = {"contractVersion": 2,
        "groups": [{"id": "overview", "order": 10, "title": t("Overview", "Übersicht")},
                   {"id": "history", "order": 20, "title": t("History", "Verlauf")}],
        "items": [BASE_ACTION, FEEDBACK]}


def menu(name, expect, actions, caps=CAPS, features=FEATURES, **extra):
    case(name, "menu", expect, {"capabilities": caps, "hostFeatures": features, "actions": actions}, **extra)


def with_action(**changes):
    actions = copy.deepcopy(BASE)
    for key, value in changes.items():
        if value is None:
            actions["items"][0].pop(key, None)
        else:
            actions["items"][0][key] = value
    return actions


# ---- menus
menu("menu_valid.json", "valid", BASE, expectActions=["geometry.check", "feedback.add"])
later = copy.deepcopy(BASE)
later["items"].append(dict(copy.deepcopy(BASE_ACTION), id="orient.preview", needs=["actions2.preview"]))
later["items"].append(dict(copy.deepcopy(BASE_ACTION), id="weird.group", group="missing"))
later["items"].append(dict(copy.deepcopy(BASE_ACTION), id="weird.category", category="magic"))
later["items"].append(dict(copy.deepcopy(BASE_ACTION), id="weird.icon", icon="rocket"))
locked = dict(copy.deepcopy(BASE_ACTION), id="future.option")
locked["options"] = [{"id": "color", "type": "colour", "label": t("Colour", "Farbe"), "default": "red"}]
later["items"].append(locked)
menu("menu_soft_problems.json", "valid", later,
     expectHidden=["orient.preview", "weird.group", "weird.category"], expectLocked=["future.option"],
     expectIcons={"weird.icon": "dot"})
menu("menu_needs_served.json", "valid", later, features=["actions2", "actions2.preview"],
     expectHidden=["weird.group", "weird.category"])
menu("menu_bad_version.json", "invalid", dict(BASE, contractVersion=3))
menu("menu_not_object.json", "invalid", [BASE])
menu("menu_requires_undeclared.json", "invalid", BASE, caps=["sceneRead"])
menu("menu_none_with_scene.json", "invalid", with_action(scopes=["none"], defaultScope="none"))
menu("menu_none_not_alone.json", "invalid", with_action(scopes=["none", "all"], defaultScope="all", requires=[]))
menu("menu_default_scope_missing.json", "invalid", with_action(defaultScope="models", scopes=["all"]))
menu("menu_duplicate_action.json", "invalid", dict(BASE, items=[BASE_ACTION, BASE_ACTION]))
menu("menu_bad_default.json", "invalid", with_action(options=[dict(BASE_ACTION["options"][3], default=11)]))
menu("menu_visible_if_later.json", "invalid",
     with_action(options=[dict(BASE_ACTION["options"][2]), BASE_ACTION["options"][1]]))
menu("menu_html_is_text.json", "valid", with_action(title=t("<b>Bold</b>")))
menu("menu_control_char.json", "invalid", with_action(title=t("Tab\there")))
# limits ±1
for n, expect in [(16, "valid"), (17, "invalid")]:
    groups = [{"id": f"g{i}", "order": i, "title": t(f"G{i}")} for i in range(n)]
    menu(f"menu_groups_{n}.json", expect, {"contractVersion": 2, "groups": groups, "items": []})
for n, expect in [(64, "valid"), (65, "invalid")]:
    items = [dict(copy.deepcopy(FEEDBACK), id=f"a{i}") for i in range(n)]
    menu(f"menu_actions_{n}.json", expect, dict(BASE, items=items))
for n, expect in [(32, "valid"), (33, "invalid")]:
    options = [{"id": f"o{i}", "type": "toggle", "default": False, "label": t(f"O{i}")} for i in range(n)]
    menu(f"menu_options_{n}.json", expect, with_action(options=options))
for n, expect in [(1, "invalid"), (2, "valid"), (32, "valid"), (33, "invalid")]:
    choices = [{"value": f"c{i}", "label": t(f"C{i}")} for i in range(n)]
    menu(f"menu_choices_{n}.json", expect,
         with_action(options=[{"id": "c", "type": "choice", "default": "c0", "label": t("C"), "choices": choices}]))
for s, expect in [(9, "invalid"), (10, "valid"), (1800, "valid"), (1801, "invalid")]:
    menu(f"menu_timeout_{s}.json", expect, with_action(timeoutS=s))
for n, expect in [(48, "valid"), (49, "invalid")]:
    menu(f"menu_id_{n}.json", expect, with_action(id="a" * n))
    menu(f"menu_title_{n}.json", expect, with_action(title=t("T" * n)))
for n, expect in [(8, "valid"), (9, "invalid")]:
    menu(f"menu_needs_{n}.json", expect, with_action(needs=["actions2"] * n), features=FEATURES)
for size, expect in [(256 * 1024, "valid"), (256 * 1024 + 1, "invalid")]:
    padded = copy.deepcopy(BASE)
    padded["x-pad"] = ""
    raw = len(json.dumps(padded, ensure_ascii=False, separators=(",", ":")).encode("utf-8"))
    padded["x-pad"] = "p" * (size - raw)
    assert len(json.dumps(padded, ensure_ascii=False, separators=(",", ":")).encode("utf-8")) == size
    menu(f"menu_bytes_{size}.json", expect, padded, note="unknown field x-pad only pads the size")

# ---- options (against menu_valid.json)
def options(name, expect, action, values, **extra):
    case(name, "options", expect, {"menu": "menu_valid.json", "action": action, "options": values}, **extra)


options("options_defaults.json", "valid", "geometry.check", {},
        normalized={"detail": "normal", "limit": False, "passes": 3, "note": "", "resin": None})
options("options_visible.json", "valid", "geometry.check",
        {"limit": True, "limit-n": 12.5, "unknownKey": 1, "resin": {"source": "host.resin", "id": "r-1"}},
        normalized={"detail": "normal", "limit": True, "limit-n": 12.5, "passes": 3, "note": "",
                    "resin": {"source": "host.resin", "id": "r-1"}})
options("options_hidden_dropped.json", "valid", "geometry.check", {"limit": False, "limit-n": 9999},
        normalized={"detail": "normal", "limit": False, "passes": 3, "note": "", "resin": None})
for value, expect in [(1, "valid"), (500, "valid"), (0.5, "invalid"), (500.5, "invalid"), (12.25, "invalid")]:
    options(f"options_number_{value}.json", expect, "geometry.check", {"limit": True, "limit-n": value})
for n, expect in [(20, "valid"), (21, "invalid")]:
    options(f"options_text_{n}.json", expect, "geometry.check", {"note": "x" * n})
options("options_text_newline.json", "invalid", "geometry.check", {"note": "a\nb"})
options("options_multiline.json", "valid", "feedback.add", {"text": "line 1\nline 2"})
options("options_choice_unknown.json", "invalid", "geometry.check", {"detail": "slow"})
options("options_integer_float.json", "invalid", "geometry.check", {"passes": 2.5})
options("options_profile_wrong_source.json", "invalid", "geometry.check", {"resin": {"source": "host.printer", "id": "p"}})
options("options_not_object.json", "invalid", "geometry.check", [1, 2])


# ---- blocks
def block(name, expect, value, choices_job=False, model_ids=None):
    case(name, "block", expect, {"block": value, "choicesJob": choices_job, "modelIds": model_ids})


def metric(i):
    return {"key": f"k{i}", "label": t(f"M{i}"), "value": i, "unit": "mm3", "decimals": 1, "rating": "ok"}


block("block_metrics.json", "valid", {"type": "metrics", "id": "m1", "title": t("Geometry", "Geometrie"),
      "items": [metric(0), {"key": "tight", "label": t("Watertight", "Dicht"), "value": True, "unit": "none",
                            "rating": None, "modelId": "m-1"}]}, model_ids=["m-1"])
block("block_metrics_foreign_model.json", "invalid", {"type": "metrics", "id": "m1", "items": [dict(metric(0), modelId="m-9")]},
      model_ids=["m-1"])
for n, expect in [(64, "valid"), (65, "invalid")]:
    block(f"block_metrics_{n}.json", expect, {"type": "metrics", "id": "m", "items": [metric(i) for i in range(n)]})
block("block_metrics_string_value.json", "invalid", {"type": "metrics", "id": "m", "items": [dict(metric(0), value="12")]})
finding = {"severity": "warning", "code": "island", "text": t("New island", "Neue Insel"), "modelId": None}
for n, expect in [(500, "valid"), (501, "invalid")]:
    block(f"block_findings_{n}.json", expect, {"type": "findings", "id": "f", "items": [finding] * n})
block("block_findings_severity.json", "invalid", {"type": "findings", "id": "f", "items": [dict(finding, severity="fatal")]})
for n, expect in [(400, "valid"), (401, "invalid")]:
    block(f"block_finding_text_{n}.json", expect, {"type": "findings", "id": "f", "items": [dict(finding, text=t("x" * n))]})
cols = [{"key": "name", "label": t("Name"), "kind": "text"}, {"key": "v", "label": t("Volume"), "unit": "ml", "kind": "number"},
        {"key": "ok", "label": t("OK"), "kind": "bool"}]
block("block_table.json", "valid", {"type": "table", "id": "t", "columns": cols,
      "rows": [{"name": "A", "v": 1.5, "ok": True}, {"name": None, "v": None}]})
block("block_table_wrong_cell.json", "invalid", {"type": "table", "id": "t", "columns": cols, "rows": [{"v": "1.5"}]})
for n, expect in [(16, "valid"), (17, "invalid")]:
    block(f"block_table_columns_{n}.json", expect, {"type": "table", "id": "t", "rows": [],
          "columns": [{"key": f"c{i}", "label": t(f"C{i}"), "kind": "number"} for i in range(n)]})
for n, expect in [(1000, "valid"), (1001, "invalid")]:
    block(f"block_table_rows_{n}.json", expect, {"type": "table", "id": "t", "columns": cols[1:2], "rows": [{"v": 1}] * n})
for n, expect in [(200, "valid"), (201, "invalid")]:
    block(f"block_table_cell_{n}.json", expect, {"type": "table", "id": "t", "columns": cols[:1], "rows": [{"name": "x" * n}]})
line = {"key": "area", "label": t("Area", "Fläche"), "unit": "mm2", "values": [1.0, None, 3]}
block("block_series.json", "valid", {"type": "series", "id": "s", "layerHeightMm": 0.05,
      "x": {"kind": "layer", "label": t("Layer", "Schicht"), "unit": "layers"}, "lines": [line],
      "thresholds": [{"lineKey": "area", "value": 2, "rating": "warn"}]})
block("block_series_no_height.json", "invalid", {"type": "series", "id": "s",
      "x": {"kind": "layer", "label": t("Layer"), "unit": "layers"}, "lines": [line]})
block("block_series_lengths.json", "invalid", {"type": "series", "id": "s", "x": {"kind": "index", "label": t("i")},
      "lines": [line, dict(line, key="b", values=[1])]})
for n, expect in [(8, "valid"), (9, "invalid")]:
    block(f"block_series_lines_{n}.json", expect, {"type": "series", "id": "s", "x": {"kind": "index", "label": t("i")},
          "lines": [dict(line, key=f"l{i}") for i in range(n)]})
for n, expect in [(20000, "valid"), (20001, "invalid")]:
    block(f"block_series_points_{n}.json", expect, {"type": "series", "id": "s", "x": {"kind": "zMm", "label": t("Z"), "unit": "mm"},
          "lines": [dict(line, values=[0] * n)]})
block("block_text.json", "valid", {"type": "text", "id": "x", "paragraphs": [t("First line\nsecond", "Erste\nzweite")]})
for n, expect in [(20, "valid"), (21, "invalid")]:
    block(f"block_text_paragraphs_{n}.json", expect, {"type": "text", "id": "x", "paragraphs": [t("p")] * n})
for n, expect in [(4000, "valid"), (4001, "invalid")]:
    block(f"block_text_chars_{n}.json", expect, {"type": "text", "id": "x", "paragraphs": [t("y" * n)]})
for n, expect in [(80, "valid"), (81, "invalid")]:
    block(f"block_title_{n}.json", expect, {"type": "text", "id": "x", "title": t("T" * n), "paragraphs": [t("p")]})
block("block_text_missing_de.json", "invalid", {"type": "text", "id": "x", "paragraphs": [{"en": "only English"}]})
block("block_bad_id.json", "invalid", {"type": "text", "id": "Bad Id", "paragraphs": [t("p")]})
block("block_unknown_type.json", "hidden", {"type": "hologram", "id": "h", "anything": [1, 2, 3]})
block("block_later_markers.json", "hidden", {"type": "markers", "id": "mk", "points": [[0, 0, 0]]})
block("block_choices.json", "valid", {"type": "choices", "id": "c", "items": [{"value": "p:1", "label": t("Profile 1", "Profil 1")}]},
      choices_job=True)
block("block_choices_outside.json", "invalid", {"type": "choices", "id": "c", "items": []})
for n, expect in [(200, "valid"), (201, "invalid")]:
    block(f"block_choices_{n}.json", expect, {"type": "choices", "id": "c",
          "items": [{"value": f"v{i}", "label": t(f"V{i}")} for i in range(n)]}, choices_job=True)

# ---- jobDone of a sceneless job
done = {"type": "jobDone", "id": 7, "sceneRevision": None, "summary": {"status": "ok", "code": None,
        "title": "Gespeichert", "message": "Rückmeldung gespeichert.", "modelsTotal": None, "modelsProcessed": 0,
        "warnings": [], "resultId": None}}
case("jobdone_sceneless_ok.json", "jobDone", "valid", done, sceneless=True)
case("jobdone_v1_null_ok.json", "jobDone", "invalid", done, sceneless=False)

# ---- wire examples (not checked; for reading)
dump("example_job_action.json", {"type": "job", "id": 7, "jobId": "hs-1-j3", "kind": "action", "params": {
    "scope": {"kind": "all"}, "includeHidden": False, "action": "geometry.check",
    "options": {"detail": "normal", "limit": False, "passes": 3, "note": "", "resin": None},
    "sceneRevisionAtStart": 42, "hostSessionId": "hs-1", "locale": "de", "attachments": []}})
dump("example_job_choices.json", {"type": "job", "id": 8, "jobId": "hs-1-j4", "kind": "choices", "params": {
    "scope": {"kind": "none"}, "action": "models.status", "option": "profile", "listId": "profiles", "locale": "en"}})
dump("index.json", CASES)
print(len(CASES), "cases")
