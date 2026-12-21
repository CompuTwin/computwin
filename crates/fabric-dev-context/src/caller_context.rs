//! Caller context (RT-ARCH-808): runtime facts the caller supplies with a request.
//!
//! The document is returned under its own heading, marked as supplied by the caller and
//! unverified, with its digest. It is never merged into model facts. A claim that disagrees
//! with a model fact is reported, and the model fact stands.

use crate::generated::RtCommonCallerContext;
use serde_json::{json, Value};

/// A model fact that a caller claim of the same `field` is compared with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelFact {
    /// The context field the fact answers: `isa`, `toolchain`, `memory_interface` or
    /// `communication`.
    pub field: &'static str,
    pub value: String,
    /// Where the model states it, as a path in the answer, for example `runtime.execution.isa`.
    pub source: String,
}

/// The `caller_context` block of an answer: the document as supplied, its digest, and each claim
/// that contradicts one of `facts`. Text is compared without case or surrounding space.
pub fn report(context: &RtCommonCallerContext, facts: &[ModelFact]) -> serde_json::Result<Value> {
    let document = serde_json::to_value(context)?;
    let contradictions: Vec<Value> = facts
        .iter()
        .filter_map(|fact| {
            let claimed = document.get(fact.field)?.as_str()?;
            (!claimed.trim().eq_ignore_ascii_case(fact.value.trim())).then(|| {
                json!({
                    "field": fact.field,
                    "caller_value": claimed,
                    "model_value": fact.value,
                    "model_fact": fact.source,
                    "resolution": "model_fact_stands",
                })
            })
        })
        .collect();
    Ok(json!({
        "supplied_by": "caller",
        "verified": false,
        "format": document["format"],
        "sha256": crate::resolve::json_digest(&document),
        "document": document,
        "contradictions": contradictions,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(text: &str) -> RtCommonCallerContext {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn a_claim_that_contradicts_a_model_fact_is_reported_and_the_model_fact_stands() {
        let supplied =
            context(r#"{"format":"computwin.caller-context.v1","isa":"x86_64","toolchain":"gcc"}"#);
        let facts = [ModelFact {
            field: "isa",
            value: "rv32i".into(),
            source: "runtime.execution.isa".into(),
        }];
        let report = report(&supplied, &facts).unwrap();
        assert_eq!(report["supplied_by"], "caller");
        assert_eq!(report["verified"], false);
        assert_eq!(report["document"]["isa"], "x86_64");
        assert_eq!(
            report["contradictions"],
            json!([{"field":"isa","caller_value":"x86_64","model_value":"rv32i",
                    "model_fact":"runtime.execution.isa","resolution":"model_fact_stands"}])
        );
    }

    #[test]
    fn an_agreeing_or_unmodeled_claim_is_not_a_contradiction() {
        let supplied = context(r#"{"format":"computwin.caller-context.v1","isa":" RV32I "}"#);
        let facts = [ModelFact {
            field: "isa",
            value: "rv32i".into(),
            source: "runtime.execution.isa".into(),
        }];
        assert_eq!(
            report(&supplied, &facts).unwrap()["contradictions"],
            json!([])
        );
        assert_eq!(report(&supplied, &[]).unwrap()["contradictions"], json!([]));
    }

    #[test]
    fn the_digest_ignores_key_order_and_changes_with_a_claim() {
        let a =
            context(r#"{"format":"computwin.caller-context.v1","isa":"rv32i","toolchain":"c"}"#);
        let b =
            context(r#"{"toolchain":"c","isa":"rv32i","format":"computwin.caller-context.v1"}"#);
        let c =
            context(r#"{"format":"computwin.caller-context.v1","isa":"rv64i","toolchain":"c"}"#);
        let digest = |x: &RtCommonCallerContext| report(x, &[]).unwrap()["sha256"].clone();
        assert_eq!(digest(&a), digest(&b));
        assert_ne!(digest(&a), digest(&c));
    }
}
