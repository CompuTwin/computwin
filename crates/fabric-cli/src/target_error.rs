//! Typed local target failures; never infer a category from diagnostic text.
use fabric_dev_context::term_session::TermSessionError;
use fabric_dev_context::{
    connections::ConnectionIndexError,
    contract::ContractError,
    generated::RtCommonErrorResultErrorCode as Code,
    input::{InputError, InputErrorKind},
    native::NativeLoadError,
    pagination::PageError,
    projection::ProjectionError,
    query_facade::QueryError,
    resolve::ResolveError,
    target_session::TargetSessionError,
};
use serde_json::{json, Value};
use std::{error::Error, fmt};

#[derive(Debug)]
struct RequestFailure {
    code: Code,
    message: String,
}
impl fmt::Display for RequestFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl Error for RequestFailure {}

pub fn reject(code: Code, message: impl fmt::Display) -> anyhow::Error {
    anyhow::Error::new(RequestFailure {
        code,
        message: message.to_string(),
    })
}
pub fn invalid_argument(error: impl fmt::Display) -> anyhow::Error {
    reject(Code::InvalidArgument, error)
}
pub fn ensure(condition: bool, code: Code, message: &str) -> anyhow::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(reject(code, message))
    }
}

fn input(error: &InputError) -> Code {
    match error.kind {
        InputErrorKind::InvalidArgument => Code::InvalidArgument,
        InputErrorKind::RootDenied => Code::RootDenied,
        InputErrorKind::SourceNotFound => Code::SourceNotFound,
        InputErrorKind::InputChanged => Code::InputChanged,
        InputErrorKind::ResourceLimit => Code::ResourceLimit,
        InputErrorKind::DependencyUntracked => Code::DependencyUntracked,
        InputErrorKind::Cancelled => Code::Cancelled,
        InputErrorKind::ReadFailed => Code::ResolutionFailed,
    }
}
fn connection(error: &ConnectionIndexError) -> Code {
    match error {
        ConnectionIndexError::UnknownEntity(_) => Code::EntityNotFound,
        ConnectionIndexError::UnresolvedPort(_) => Code::BindingInvalid,
        ConnectionIndexError::InvalidLimit => Code::InvalidArgument,
        ConnectionIndexError::ResourceLimit => Code::ResourceLimit,
        ConnectionIndexError::Cancelled => Code::Cancelled,
        _ => Code::ResolutionFailed,
    }
}
fn projection(error: &ProjectionError) -> Code {
    match error {
        ProjectionError::UnknownEntity
        | ProjectionError::UnknownHierarchyScope(_)
        | ProjectionError::UnknownRelation => Code::EntityNotFound,
        ProjectionError::ArtifactChanged => Code::StaleSnapshot,
        ProjectionError::Input(error) => input(error),
        ProjectionError::Connection(error) => connection(error),
        ProjectionError::ArtifactLimit => Code::ResourceLimit,
        ProjectionError::RecordLimit => Code::ResultTooLarge,
        ProjectionError::Cancelled => Code::Cancelled,
        // Native projection produced a record outside its own contract.
        ProjectionError::Contract(_) => Code::Internal,
        // Json can wrap artifact-write I/O, so it stays an unclassified failure.
        ProjectionError::Io(_)
        | ProjectionError::InvalidLimit
        | ProjectionError::InvalidScratch
        | ProjectionError::InvalidHierarchy
        | ProjectionError::Disclosure(_)
        | ProjectionError::Json(_) => Code::ResolutionFailed,
    }
}
fn page(error: &PageError) -> Code {
    match error {
        PageError::InvalidCursor => Code::InvalidCursor,
        PageError::InvalidPageSize => Code::InvalidArgument,
        PageError::ResourceLimit => Code::ResourceLimit,
        PageError::ResultTooLarge => Code::ResultTooLarge,
        PageError::Cancelled => Code::Cancelled,
        PageError::Projection(error) => projection(error),
        PageError::Contract(_) => Code::InvalidArgument,
        PageError::ResultContract(_) => Code::Internal,
        _ => Code::ResolutionFailed,
    }
}
fn query(error: &QueryError) -> Code {
    match error {
        QueryError::SnapshotMismatch => Code::SnapshotExpired,
        QueryError::InvalidLimits
        | QueryError::InvalidHierarchyKinds
        | QueryError::InvalidNoConnectKinds
        | QueryError::PropertiesWithoutInclude
        | QueryError::Contract(_) => Code::InvalidArgument,
        QueryError::DependencyLimit => Code::ResourceLimit,
        QueryError::Cancelled => Code::Cancelled,
        QueryError::Projection(error) => projection(error),
        QueryError::Connection(error) => connection(error),
        QueryError::Page(error) => page(error),
        _ => Code::ResolutionFailed,
    }
}
fn native(error: &NativeLoadError) -> Code {
    match error {
        NativeLoadError::Input(error) => input(error),
        NativeLoadError::InvalidSource { .. } => Code::DecodeFailed,
        NativeLoadError::Unsupported(_) => Code::CapabilityUnsupported,
    }
}

pub fn code(error: &anyhow::Error) -> Code {
    // Explicitly descend typed wrapper variants: transparent Error wrappers do
    // not necessarily expose their contained enum as a source-chain element.
    for cause in error.chain() {
        if let Some(error) = cause.downcast_ref::<RequestFailure>() {
            return error.code.clone();
        }
        if let Some(error) = cause.downcast_ref::<TermSessionError>() {
            return match error {
                TermSessionError::Query(error) => query(error),
                TermSessionError::Page(error) => page(error),
                TermSessionError::Contract(_) => Code::InvalidArgument,
                TermSessionError::SnapshotMismatch => Code::SnapshotExpired,
                TermSessionError::Changed(_) => Code::StaleSnapshot,
                TermSessionError::Cancelled => Code::Cancelled,
                _ => Code::ResolutionFailed,
            };
        }
        if let Some(error) = cause.downcast_ref::<QueryError>() {
            return query(error);
        }
        if let Some(error) = cause.downcast_ref::<ProjectionError>() {
            return projection(error);
        }
        if let Some(error) = cause.downcast_ref::<PageError>() {
            return page(error);
        }
        if let Some(error) = cause.downcast_ref::<ConnectionIndexError>() {
            return connection(error);
        }
        if let Some(error) = cause.downcast_ref::<InputError>() {
            return input(error);
        }
        if let Some(error) = cause.downcast_ref::<NativeLoadError>() {
            return native(error);
        }
        if let Some(error) = cause.downcast_ref::<TargetSessionError>() {
            return match error {
                TargetSessionError::Closed => Code::SnapshotExpired,
                TargetSessionError::Stale => Code::StaleSnapshot,
                TargetSessionError::InvalidExportSelection
                | TargetSessionError::InvalidQueryRequest(_)
                | TargetSessionError::UnsupportedOperation(_) => Code::InvalidArgument,
                TargetSessionError::UnsupportedFrozenMode => Code::CapabilityUnsupported,
                TargetSessionError::DocumentContract(..) => Code::Internal,
            };
        }
        if let Some(error) = cause.downcast_ref::<ResolveError>() {
            return match error {
                ResolveError::Native(error) => native(error),
                ResolveError::InvalidArgument(_) => Code::InvalidArgument,
                _ => Code::ResolutionFailed,
            };
        }
        if cause.downcast_ref::<ContractError>().is_some() {
            return Code::InvalidArgument;
        }
        if let Some(error) = cause.downcast_ref::<std::io::Error>() {
            return match error.kind() {
                std::io::ErrorKind::NotFound => Code::SourceNotFound,
                std::io::ErrorKind::AlreadyExists => Code::InvalidArgument,
                _ => Code::ResolutionFailed,
            };
        }
    }
    Code::ResolutionFailed
}

pub fn fields(error: &anyhow::Error) -> Value {
    json!({"code":code(error),"message":fabric_engine::verilog_diagnostics::cause_first(error)})
}

#[derive(Debug)]
pub struct CommandFailure {
    pub json: bool,
    pub fields: Value,
}
impl fmt::Display for CommandFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.fields["message"])
    }
}
impl Error for CommandFailure {}
pub fn command(error: anyhow::Error, json: bool) -> anyhow::Error {
    anyhow::Error::new(CommandFailure {
        json,
        fields: fields(&error),
    })
}
pub fn report(error: &anyhow::Error) -> bool {
    let Some(error) = error.downcast_ref::<CommandFailure>() else {
        return false;
    };
    use std::io::Write;
    // A closed stderr must not turn the report into a panic.
    let mut stderr = std::io::stderr();
    let _ = if error.json {
        writeln!(
            stderr,
            "{}",
            json!({"format":"computwin.target-error.v1","version":1,"status":"error","error":error.fields})
        )
    } else {
        writeln!(
            stderr,
            "Error [{}]: {}",
            error.fields["code"].as_str().unwrap_or("RESOLUTION_FAILED"),
            error.fields["message"].as_str().unwrap_or("target failed")
        )
    };
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_dev_context::contract::Stage;

    fn contract() -> ContractError {
        ContractError {
            stage: Stage::Schema,
            issues: vec![
                "value is not valid under any of the schemas listed in the 'oneOf' keyword".into(),
            ],
        }
    }

    #[test]
    fn contract_invalid_server_output_is_internal() {
        // Server output that fails its own contract is a CompuTwin defect, never
        // RESOLUTION_FAILED (which points at inputs) or INVALID_ARGUMENT.
        let server = [
            QueryError::Projection(ProjectionError::Contract(contract())),
            QueryError::Page(PageError::Projection(ProjectionError::Contract(contract()))),
            QueryError::Page(PageError::ResultContract(contract())),
        ];
        for error in server {
            assert_eq!(
                code(&anyhow::Error::new(error).context("RESOLUTION_FAILED INVALID_ARGUMENT")),
                Code::Internal
            );
        }
        let request = [
            anyhow::Error::new(QueryError::Contract(contract())),
            anyhow::Error::new(QueryError::Page(PageError::Contract(contract()))),
            anyhow::Error::new(contract()),
        ];
        for error in request {
            assert_eq!(code(&error.context("INTERNAL")), Code::InvalidArgument);
        }
    }

    #[test]
    fn typed_wrappers_survive_context_and_misleading_messages() {
        let cases = [
            (
                QueryError::Projection(ProjectionError::UnknownEntity),
                Code::EntityNotFound,
            ),
            (
                QueryError::Page(PageError::Projection(ProjectionError::ArtifactChanged)),
                Code::StaleSnapshot,
            ),
            (
                QueryError::Page(PageError::InvalidCursor),
                Code::InvalidCursor,
            ),
            (QueryError::SnapshotMismatch, Code::SnapshotExpired),
            (QueryError::Cancelled, Code::Cancelled),
        ];
        for (error, wanted) in cases {
            assert_eq!(
                code(&anyhow::Error::new(error).context("CANCELLED DECODE_FAILED INPUT_CHANGED")),
                wanted
            );
        }
        assert_eq!(
            code(&anyhow::anyhow!(
                "unknown projection entity INPUT_CHANGED CANCELLED"
            )),
            Code::ResolutionFailed
        );
        assert_eq!(
            code(&anyhow::Error::new(TargetSessionError::Stale)),
            Code::StaleSnapshot
        );
        assert_eq!(
            code(&anyhow::Error::new(TargetSessionError::Closed)),
            Code::SnapshotExpired
        );
        // A produced document that misses its schema is our defect.
        assert_eq!(
            code(&anyhow::Error::new(TargetSessionError::DocumentContract(
                "target-brief.schema.json",
                contract()
            ))),
            Code::Internal
        );
        assert_eq!(
            code(&anyhow::Error::new(
                TargetSessionError::UnsupportedFrozenMode
            )),
            Code::CapabilityUnsupported
        );
        let malformed = serde_json::from_str::<u64>("false").unwrap_err();
        assert_eq!(code(&anyhow::Error::new(malformed)), Code::ResolutionFailed);
        // Every request-decoding stage is the caller's invalid argument.
        for stage in [
            Stage::Decode,
            Stage::Schema,
            Stage::Semantic,
            Stage::Context,
        ] {
            let malformed = ContractError {
                stage,
                ..contract()
            };
            assert_eq!(
                code(&anyhow::Error::new(
                    TargetSessionError::InvalidQueryRequest(malformed)
                )),
                Code::InvalidArgument
            );
        }

        assert_eq!(
            code(&anyhow::Error::new(InputError {
                kind: InputErrorKind::InputChanged,
                path: "opaque".into(),
                message: "unknown projection entity".into()
            })),
            Code::InputChanged
        );
    }

    /// RT-ARCH-771: the machine-readable message leads with the root cause,
    /// with the outer context after it, as the text error does. A bare
    /// operating-system error leads together with the context that names
    /// its path (XIAO w3).
    #[test]
    fn fields_message_leads_with_the_root_cause() {
        let error = anyhow::Error::new(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "No such file or directory (os error 2)",
        ))
        .context("cannot open target model /x");
        let fields = fields(&error);
        assert_eq!(fields["code"], "SOURCE_NOT_FOUND");
        let message = fields["message"].as_str().unwrap();
        assert!(
            message.starts_with("cannot open target model /x: No such file"),
            "{message}"
        );
        let error =
            anyhow::Error::msg("unknown projection entity").context("cannot open target model /x");
        let message = super::fields(&error)["message"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            message.starts_with("unknown projection entity"),
            "{message}"
        );
        assert!(message.contains("/x"), "{message}");
    }
}
