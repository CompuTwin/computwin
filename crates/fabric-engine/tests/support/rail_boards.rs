use serde_json::json;
use std::fs;

pub fn rail_boards() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = json!({"title": "fixture", "reference": "fixture", "revision": "1"});
    let interface = |direction: &str, terminal: &str| {
        json!({"direction": direction, "granularity": "link",
               "binding": {"kind": "fixed", "terminals": [terminal]}, "required": true})
    };
    let mode = json!({"id": "v", "protocol": "power", "voltage_min_mv": 5000,
                      "voltage_max_mv": 5000, "current_limit_ma": 1000});
    let part = |id: &str, direction: &str| {
        json!({"id": id, "revision": "1", "kind": "component", "source": source,
               "interfaces": {"p": interface(direction, "p")},
               "terminals": [{"id": "p", "modes": ["v"]}], "modes": [mode], "facts": {}})
    };
    let rail = json!({"id": "fx.rail.v1", "revision": "1", "kind": "internal_link",
        "source": source,
        "interfaces": {"a": interface("inout", "a"), "b": interface("inout", "b")},
        "terminals": [{"id": "a", "modes": ["v"]}, {"id": "b", "modes": ["v"]}],
        "modes": [{"id": "v", "protocol": "power", "voltage_min_mv": 5000,
                   "voltage_max_mv": 5000}],
        "facts": {"current_rating": {"value": {"literal": 20000}, "unit": "milliamps"},
                  "length": {"value": {"literal": 1000}, "unit": "millimeters"}},
        "internal_link": {"protocol": "power", "mode": "v", "topology": "point_to_point",
                          "bidirectional": false}});
    let board = json!({"id": "fx.board.v1", "revision": "1", "kind": "board", "source": source,
                       "interfaces": {}, "terminals": [], "modes": [], "facts": {}});
    let specs = json!({"format": "computwin.specifications.v1",
        "components": [board, part("fx.src.v1", "output"), part("fx.dst.v1", "input"), rail]});
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"
(* blackbox, rt_spec = "fx.src.v1" *) module src(output wire p); endmodule
(* blackbox, rt_spec = "fx.dst.v1" *) module dst(input wire p); endmodule
(* blackbox, rt_spec = "fx.rail.v1" *) module rail(inout wire a, b); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w1, w2;
    src s(.p(w1));
    dst d(.p(w2));
    rail r(.a(w1), .b(w2));
endmodule
module design;
    board b1();
    board b2();
endmodule
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    dir
}
