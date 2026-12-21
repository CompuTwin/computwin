//! Pins checked against a supplied vendor pin table (RT-ARCH-799 work 5).
//!
//! A manifest may name a CSV of `ball,function` for any part's specification: a package, a die, a
//! connector cage, a board. A pin is a terminal's id and its function is the child port the
//! terminal exports (none for a terminal that exports nothing), so there is nothing new on a
//! terminal to compare: the table is read against those two facts and every disagreement is named.
//! CompuTwin reads no vendor-native format and records no digest of the file; the comparison
//! reports a pin that is wrong, where a hash would report only that a file changed. A design that
//! supplies no table is told, in `validate`, that its package pins were not compared.
use crate::verilog::BoundComponents;
use anyhow::{bail, ensure, Context, Result};
use fabric_verilog::project::Project;
use fabric_verilog::specification::SpecificationRegistry;
use std::collections::BTreeMap;

/// The pins of a vendor table: ball to function (empty when the vendor lists none).
fn read_table(path: &str, text: &str) -> Result<BTreeMap<String, String>> {
    let mut pins = BTreeMap::new();
    let mut header = false;
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = index + 1;
        let columns: Vec<&str> = line.split(',').map(str::trim).collect();
        if !header {
            ensure!(
                columns == ["ball", "function"],
                "{path}:{at}: the header must be `ball,function`"
            );
            header = true;
            continue;
        }
        ensure!(
            columns.len() == 2,
            "{path}:{at}: a row has the columns ball and function, found {}",
            columns.len()
        );
        ensure!(!columns[0].is_empty(), "{path}:{at}: a row has no pin");
        ensure!(
            pins.insert(columns[0].to_owned(), columns[1].to_owned())
                .is_none(),
            "{path}:{at}: pin {} is listed more than once",
            columns[0]
        );
    }
    ensure!(header, "{path}: the table has no `ball,function` header");
    Ok(pins)
}

/// Every disagreement between a vendor table and the (ball, function) pairs of a specification's
/// terminals: the one comparison of the flat check and of the check per term.
fn differences(table: &BTreeMap<String, String>, balls: &BTreeMap<&str, &str>) -> Vec<String> {
    let mut differences = Vec::new();
    for (ball, function) in balls {
        match table.get(*ball) {
            None => differences.push(format!(
                "pin {ball}: the specification has it but the vendor table does not"
            )),
            Some(vendor) if vendor != function => {
                let named = |function: &str, none: &str| {
                    if function.is_empty() {
                        none.to_owned()
                    } else {
                        function.to_owned()
                    }
                };
                differences.push(format!(
                    "pin {ball} function: the specification exports {}, the vendor table says {}",
                    if function.is_empty() {
                        "no child port".to_owned()
                    } else {
                        format!("child port {function}")
                    },
                    named(vendor, "no function")
                ));
            }
            Some(_) => {}
        }
    }
    for (ball, function) in table {
        if !balls.contains_key(ball.as_str()) {
            differences.push(format!(
                "pin {ball}: the vendor table has it (function {function}) but the specification does not"
            ));
        }
    }
    differences
}

/// A count of pins, in the singular for one.
fn pins(count: usize) -> String {
    match count {
        1 => "1 pin".to_owned(),
        n => format!("{n} pins"),
    }
}

/// One line per specification the design uses that a table names, and per package specification
/// whether or not one does, saying whether its pins were compared with a vendor table. The
/// comparison itself ran in lowering, so a declared table here has agreed. The notice that pins
/// were not compared is given for packages only: every design with a wrapper that exports
/// terminals would otherwise carry one, and a package's balls are what a vendor lists.
pub fn lines(project: &Project, components: &BoundComponents) -> Vec<String> {
    lines_of_specifications(
        project,
        components.values().map(|bound| &bound.specification),
    )
}

/// [`lines`] for a term model: the specifications its bindings table holds are the ones its
/// components are bound to, so the lines are the same without a flat component list.
pub fn lines_of_term_bindings(
    project: &Project,
    specifications: &BTreeMap<String, serde_json::Value>,
) -> Result<Vec<String>> {
    let specifications = specifications
        .values()
        .map(|value| {
            serde_json::from_value::<fabric_verilog::specification::ComponentSpecification>(
                value.clone(),
            )
            .map_err(anyhow::Error::from)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(lines_of_specifications(project, specifications.iter()))
}

pub fn lines_of_specifications<'a>(
    project: &Project,
    specifications: impl Iterator<Item = &'a fabric_verilog::specification::ComponentSpecification>,
) -> Vec<String> {
    let mut packages: BTreeMap<&str, usize> = BTreeMap::new();
    for specification in specifications {
        let declared = project
            .manifest
            .vendor_pin_tables
            .iter()
            .any(|table| table.specification == specification.id);
        if (specification.kind.carries_vendor_pins() || declared)
            && !specification.terminals.is_empty()
        {
            packages.insert(&specification.id, specification.terminals.len());
        }
    }
    packages
        .into_iter()
        .map(|(id, count)| {
            match project
                .manifest
                .vendor_pin_tables
                .iter()
                .find(|table| table.specification == id)
            {
                Some(table) => {
                    format!(
                        "Pin table: {id}: {} compared with {}",
                        pins(count),
                        table.path
                    )
                }
                None => format!(
                    "Pin table: {id}: {} not compared (the manifest names no \
                     vendor_pin_tables entry for it)",
                    pins(count)
                ),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::pins;

    #[test]
    fn pins_are_counted_in_the_singular_for_one() {
        assert_eq!(pins(1), "1 pin");
        assert_eq!(pins(0), "0 pins");
        assert_eq!(pins(9), "9 pins");
    }
}

/// [`check`] for the term track (RT-ARCH-1019): each part type is compared once, from its own
/// export map (a function of the type, the same on every placement), and a disagreement is worded
/// with the first placement of the type in depth-first term order.
pub fn check_terms(
    cx: &crate::build::BuildCx<'_>,
    project: &Project,
    registry: &SpecificationRegistry,
) -> Result<()> {
    use crate::build::{
        board::Parents,
        parts::{bound_of, Bound},
        wiring::{render_chain, terms_along, Structure, WireSource},
    };
    let parents = Parents::of(cx);
    let root = cx.root();
    for declaration in &project.manifest.vendor_pin_tables {
        let (id, path) = (&declaration.specification, &declaration.path);
        let specification = registry.components.get(id).with_context(|| {
            format!("vendor pin table {path} names specification {id}, which no specification file defines")
        })?;
        let _ = specification;
        let text = std::fs::read_to_string(project.root.join(path))
            .with_context(|| format!("read vendor pin table {path}"))?;
        let table = read_table(path, &text)?;
        let mut used = false;
        // The first disagreeing type: its first placement, and the words.
        let mut first: Option<(Vec<crate::build::LocalCell>, Vec<String>)> = None;
        for &term in parents.terms() {
            let bound = cx.get::<Bound>(term)?;
            let Some(bound) = bound_of(&bound) else {
                continue;
            };
            if bound.specification.id != *id {
                continue;
            }
            used = true;
            let exports = cx.exports(term)?;
            let mut balls: BTreeMap<String, String> = BTreeMap::new();
            for (pin, terminal) in bound.specification.terminals.iter().enumerate() {
                let function = match exports.get(&(pin as u32)) {
                    Some((below, target)) => {
                        let at = *terms_along(cx, term, below).last().expect("a part");
                        cx.terminal_id(at, *target)?
                    }
                    None => String::new(),
                };
                balls.insert(terminal.id.clone(), function);
            }
            let balls: BTreeMap<&str, &str> = balls
                .iter()
                .map(|(ball, function)| (ball.as_str(), function.as_str()))
                .collect();
            let found = differences(&table, &balls);
            if found.is_empty() {
                continue;
            }
            let at = parents.first_path(root, term);
            if first.as_ref().map_or(true, |(known, _)| at < *known) {
                first = Some((at, found));
            }
        }
        if let Some((at, differences)) = first {
            bail!(
                "vendor pin table {path} disagrees with specification {id} at {}: {}",
                render_chain(cx, root, &at),
                differences.join("; ")
            );
        }
        ensure!(
            used,
            "vendor pin table {path} names specification {id}, which the design does not use"
        );
    }
    Ok(())
}
