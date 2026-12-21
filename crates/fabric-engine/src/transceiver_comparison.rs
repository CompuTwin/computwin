//! Exact persisted-record comparison, separate from physical validation.
#[cfg(test)]
use fabric_model::TransceiverDef;

#[cfg(test)]
pub(crate) fn equal(a: &TransceiverDef, b: &TransceiverDef) -> anyhow::Result<bool> {
    // Exhaustive patterns require review when the serialized record gains a field.
    let TransceiverDef {
        id: a_id,
        catalog_ref: a_catalog_ref,
        form_factor: a_form_factor,
        capacity_bps: a_capacity_bps,
        bind_port: a_bind_port,
        connector_ids: a_connector_ids,
        connector_types: a_connector_types,
        connector_lane_ports: a_connector_lane_ports,
        device_path: a_device_path,
        port_index: a_port_index,
        port_label: a_port_label,
        part: a_part,
    } = a;
    let TransceiverDef {
        id: b_id,
        catalog_ref: b_catalog_ref,
        form_factor: b_form_factor,
        capacity_bps: b_capacity_bps,
        bind_port: b_bind_port,
        connector_ids: b_connector_ids,
        connector_types: b_connector_types,
        connector_lane_ports: b_connector_lane_ports,
        device_path: b_device_path,
        port_index: b_port_index,
        port_label: b_port_label,
        part: b_part,
    } = b;
    // Part prices retain serde_json semantics (including nonfinite values).
    let part_equal = parts_equal(a_part, b_part)?;
    Ok(a_id == b_id
        && a_catalog_ref == b_catalog_ref
        && a_form_factor == b_form_factor
        && a_capacity_bps == b_capacity_bps
        && a_bind_port == b_bind_port
        && a_connector_ids == b_connector_ids
        && a_connector_types == b_connector_types
        && a_connector_lane_ports == b_connector_lane_ports
        && a_device_path == b_device_path
        && a_port_index == b_port_index
        && a_port_label == b_port_label
        && part_equal)
}

#[cfg(test)]
fn parts_equal(
    a: &Option<fabric_model::PartSpec>,
    b: &Option<fabric_model::PartSpec>,
) -> anyhow::Result<bool> {
    let (a, b) = match (a, b) {
        (None, None) => return Ok(true),
        (Some(a), Some(b)) => (a, b),
        _ => return Ok(false),
    };
    let fabric_model::PartSpec {
        manufacturer: a_manufacturer,
        part_number: a_part_number,
        sku: a_sku,
        vendor: a_vendor,
        model: a_model,
        description: a_description,
        uom: a_uom,
        qty: a_qty,
        tags: a_tags,
        unit_price: a_unit_price,
        currency: a_currency,
    } = a;
    let fabric_model::PartSpec {
        manufacturer: b_manufacturer,
        part_number: b_part_number,
        sku: b_sku,
        vendor: b_vendor,
        model: b_model,
        description: b_description,
        uom: b_uom,
        qty: b_qty,
        tags: b_tags,
        unit_price: b_unit_price,
        currency: b_currency,
    } = b;
    // Preserve JSON null/nonfinite and signed-zero equality at the scalar boundary.
    let price_equal = serde_json::to_value(a_unit_price)? == serde_json::to_value(b_unit_price)?;
    Ok(a_manufacturer == b_manufacturer
        && a_part_number == b_part_number
        && a_sku == b_sku
        && a_vendor == b_vendor
        && a_model == b_model
        && a_description == b_description
        && a_uom == b_uom
        && a_qty == b_qty
        && a_tags == b_tags
        && a_currency == b_currency
        && price_equal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> TransceiverDef {
        serde_json::from_value(json!({
            "id":"r/光\\\"", "catalog_ref":"catalog", "form_factor":"OSFP",
            "capacity_bps":400_000_000_000u64, "bind_port":"r/a", "connector_ids":["r/a","r/b"],
            "connector_types":["Mpo8","Mpo8"], "connector_lane_ports":[["a","b"],["c","d"]],
            "device_path":"r", "port_index":7, "port_label":"port 7",
            "part":{"manufacturer":"m","part_number":"p","sku":null,"vendor":null,
                "model":null,"description":null,"uom":"each","qty":1,"tags":["a","b"],
                "unit_price":0.0,"currency":"USD"}
        }))
        .unwrap()
    }

    #[test]
    fn every_field_matches_the_existing_json_oracle() {
        let a = fixture();
        let baseline = serde_json::to_value(&a).unwrap();
        let changes = json!({
            "id":"different", "catalog_ref":null, "form_factor":null,
            "capacity_bps":400_000_000_001u64, "bind_port":"different", "connector_ids":["r/b","r/a"],
            "connector_types":[], "connector_lane_ports":[["b","a"],["c","d"]],
            "device_path":null, "port_index":null, "port_label":null, "part":null
        });
        assert!(equal(&a, &a).unwrap());
        for (field, value) in changes.as_object().unwrap() {
            let mut changed = baseline.clone();
            changed[field] = value.clone();
            let b: TransceiverDef = serde_json::from_value(changed).unwrap();
            assert!(!equal(&a, &b).unwrap(), "omitted field {field}");
            assert_eq!(
                equal(&a, &b).unwrap(),
                baseline == serde_json::to_value(&b).unwrap()
            );
        }
        let part_changes = json!({"manufacturer":"x","part_number":"x","sku":"x",
            "vendor":"x","model":"x","description":"x","uom":"x","qty":2,
            "tags":["b","a"],"unit_price":1.0,"currency":null});
        for (field, value) in part_changes.as_object().unwrap() {
            let mut changed = baseline.clone();
            changed["part"][field] = value.clone();
            let b: TransceiverDef = serde_json::from_value(changed).unwrap();
            assert!(!equal(&a, &b).unwrap(), "omitted part field {field}");
        }
    }

    #[test]
    fn prices_retain_json_null_and_signed_zero_semantics() {
        let prices = [
            None,
            Some(0.0),
            Some(-0.0),
            Some(1.0),
            Some(f64::NAN),
            Some(f64::INFINITY),
            Some(f64::NEG_INFINITY),
        ];
        for x in prices {
            for y in prices {
                let mut a = fixture();
                let mut b = fixture();
                a.part.as_mut().unwrap().unit_price = x;
                b.part.as_mut().unwrap().unit_price = y;
                assert_eq!(
                    equal(&a, &b).unwrap(),
                    serde_json::to_value(&a).unwrap() == serde_json::to_value(&b).unwrap(),
                    "prices {x:?} and {y:?}"
                );
            }
        }
    }
}
