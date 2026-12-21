//! RT261: independent pre-extraction ordering/serialization oracle.
//! These bounded grouped shapes exercise the writer, not complete showcase
//! elaboration or the separate peak-memory acceptance requirement.
use fabric_verilog::constraints::*;
use std::collections::BTreeMap;
use std::fmt::Write;

fn kind(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Cell => "cell",
        ObjectKind::Port => "port",
        ObjectKind::Pin => "pin",
        ObjectKind::Net => "net",
        ObjectKind::Domain => "domain",
        ObjectKind::Plane => "plane",
        ObjectKind::Contract => "contract",
        ObjectKind::WiringRule => "wiring_rule",
    }
}

// Retains the pre-extraction Vec + BTreeMap algorithm from f7877a2,
// independently of ObjectInventory/OrderedInventory and production encoders.
fn old_rows(objects: &[ConstraintObject]) -> (Vec<u8>, String) {
    let mut ordered = objects.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|object| (object.kind, object.path.as_str()));
    let mut ordinals = BTreeMap::new();
    let mut paths = Vec::new();
    let mut safe = BTreeMap::new();
    for object in &ordered {
        safe.entry(object.kind)
            .and_modify(|v| *v &= object.path.bytes().all(|b| (32..=126).contains(&b)))
            .or_insert_with(|| object.path.bytes().all(|b| (32..=126).contains(&b)));
        if !ordinals.contains_key(object.path.as_str()) {
            ordinals.insert(object.path.as_str(), paths.len());
            paths.push(object.path.as_str());
        }
    }
    let mut output = format!("computwin.constraint-inventory.v1\n{}\n", paths.len());
    for chunk in paths.chunks(4096) {
        for path in chunk {
            // Ordered substitutions encode literal backslashes before escapes.
            let escaped = path
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', "\\n")
                .replace('\r', "\\r")
                .replace('\t', "\\t")
                .replace('\u{b}', "\\v")
                .replace('\u{c}', "\\f")
                .replace('\0', "\\u0000");
            write!(output, "\"{escaped}\" ").unwrap();
        }
        output.push('\n');
    }
    writeln!(output, "{}", ordered.len()).unwrap();
    for group in ordered.chunk_by(|a, b| a.kind == b.kind) {
        for chunk in group.chunks(4096) {
            write!(output, "{} ", kind(chunk[0].kind)).unwrap();
            for object in chunk {
                write!(output, "{} ", ordinals[object.path.as_str()]).unwrap();
            }
            output.push('\n');
        }
    }
    let before = safe
        .into_iter()
        .map(|(k, v)| format!("dict set query_binary {} {}\n", kind(k), u8::from(v)))
        .collect();
    (output.into_bytes(), before)
}

fn actual(objects: &[ConstraintObject]) -> anyhow::Result<(Vec<u8>, EvaluatorInputs)> {
    let mut inventory = ObjectInventory::new();
    for object in objects {
        inventory.push(object.kind, &object.path);
    }
    let annotated = objects
        .iter()
        .filter(|o| !o.facts.is_empty() || !o.defaults.is_empty() || !o.configurable.is_empty())
        .collect::<Vec<_>>();
    let limits = ConstraintLimits {
        enabled_properties: ConstraintProperty::ALL.into_iter().collect(),
        ..Default::default()
    };
    let mut rows = Vec::new();
    let inputs = write_evaluator_inputs(&inventory, &annotated, &limits, &mut rows)?;
    Ok((rows, inputs))
}

#[test]
fn grouped_shapes_preserve_pre_extraction_rows_and_replay_metadata() {
    // CM-5 row/rack/node, LUMI group/router, Frontier group/router shapes.
    // Widths intentionally cross the 4096-path AND per-kind row chunk boundary.
    for (label, groups, width) in [
        ("cm5/row", 16, 512),
        ("lumi/group", 24, 192),
        ("frontier/group", 74, 64),
    ] {
        let mut objects = Vec::new();
        for group in 0..groups {
            objects.push(ConstraintObject::new(
                format!("DC/{label}[{group}]/rack"),
                ObjectKind::Cell,
            ));
            for bit in 0..width {
                let path = format!("DC/{label}[{group}]/router/link[{bit}]");
                objects.push(ConstraintObject::new(&path, ObjectKind::Pin));
                objects.push(ConstraintObject::new(&path, ObjectKind::Net));
            }
        }
        objects.push(ConstraintObject::new("uplink", ObjectKind::Port));
        objects.push(ConstraintObject::new("fabric", ObjectKind::Domain));
        // Producer insertion order must not affect the canonical emitted bytes.
        objects.reverse();
        let expected = old_rows(&objects);
        let (rows, program) = actual(&objects).unwrap();
        assert_eq!(rows, expected.0, "{label}: inventory bytes changed");
        assert_eq!(
            program.before_load, expected.1,
            "{label}: query metadata changed"
        );
        assert_eq!(program.after_load, "");
    }
}

#[test]
fn escaped_paths_have_literal_inert_encoding_and_native_equality_fallback() {
    let objects = [ConstraintObject::new(
        "a\"\\\n\r\t\u{b}\u{c}\0é[$x]",
        ObjectKind::Pin,
    )];
    let (rows, program) = actual(&objects).unwrap();
    assert_eq!(rows, b"computwin.constraint-inventory.v1\n1\n\"a\\\"\\\\\\n\\r\\t\\v\\f\\u0000\xc3\xa9[$x]\" \n1\npin 0 \n");
    assert_eq!(program.before_load, "dict set query_binary pin 0\n");
    assert_eq!(rows, old_rows(&objects).0);
}

#[test]
fn shared_paths_keep_first_kind_ordinal_and_annotation_row_identity() {
    let mut rack = ConstraintObject::new("z", ObjectKind::Cell);
    rack.facts
        .insert("RT_RACK_U".into(), ConstraintValue::Unsigned(3));
    rack.configurable.insert("RT_RACK_U".into());
    let mut default = ConstraintObject::new("a", ObjectKind::Cell);
    default
        .defaults
        .insert("RT_RACK_U".into(), ConstraintValue::Unsigned(7));
    let objects = [
        ConstraintObject::new("z", ObjectKind::Net),
        rack,
        default,
        ConstraintObject::new("a", ObjectKind::Pin),
    ];
    let (rows, program) = actual(&objects).unwrap();
    assert_eq!(
        rows,
        b"computwin.constraint-inventory.v1\n2\n\"a\" \"z\" \n4\ncell 0 1 \npin 0 \nnet 1 \n"
    );
    assert_eq!(program.after_load, concat!(
        "dict set defaults [list o0 [decode {52545f5241434b5f55}]] [normalize [decode {52545f5241434b5f55}] unsigned [decode {37}]]\n",
        "dict set facts [list o1 [decode {52545f5241434b5f55}]] [normalize [decode {52545f5241434b5f55}] unsigned [decode {33}]]\n",
        "dict set configurable [list o1 [decode {52545f5241434b5f55}]] 1\n"));
}

#[test]
fn duplicate_objects_and_detached_annotations_are_rejected() {
    let object = ConstraintObject::new("rack", ObjectKind::Cell);
    assert!(actual(&[object.clone(), object.clone()])
        .unwrap_err()
        .to_string()
        .contains("duplicate constraint object"));
    let inventory = ObjectInventory::new();
    let error = write_evaluator_inputs(
        &inventory,
        &[&object],
        &ConstraintLimits::default(),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("not in the inventory"));
}
