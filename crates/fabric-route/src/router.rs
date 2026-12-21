//! Router plug-in interface and the Freerouting adapter.
//!
//! Freerouting is GPL-3.0 and is never bundled, downloaded or linked: the
//! user installs it and passes the jar and Java paths, and it runs as a
//! separate process.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::connectivity::analyze;
use crate::contract::{FileIdentity, Provenance, RouteResult, RouterCapabilities};
use crate::specctra::{parse_dsn, parse_ses};
use crate::RouteError;

/// Router settings only (effort, passes, threads). Never design inputs: the
/// board, layer count, placement and rules come from the board file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RouterSettings(pub BTreeMap<String, String>);

impl RouterSettings {
    pub fn validate(&self) -> Result<(), RouteError> {
        for (key, value) in &self.0 {
            let key_ok = !key.is_empty()
                && key
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
                && !key.starts_with('-');
            if !key_ok {
                return Err(RouteError::InvalidJob(format!(
                    "router setting '{key}' is not a dotted setting name"
                )));
            }
            if key.starts_with("gui.") {
                return Err(RouteError::InvalidJob(format!(
                    "router setting '{key}' is controlled by the harness"
                )));
            }
            if value.is_empty() || value.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(RouteError::InvalidJob(format!(
                    "router setting '{key}' has an empty or non-printable value"
                )));
            }
        }
        Ok(())
    }
}

/// One router run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouterRun {
    pub provenance: Provenance,
    /// The session file, when the router produced one.
    pub session: Option<PathBuf>,
    pub stdout_log: PathBuf,
    pub stderr_log: PathBuf,
}

/// A routing engine the harness can drive.
pub trait Router {
    fn capabilities(&self) -> RouterCapabilities;
    /// The names of the nets (links name them) that `board` offers, so a job
    /// that names an unknown net is rejected before the router runs.
    fn board_nets(&self, board: &Path) -> Result<BTreeSet<String>, RouteError>;
    /// Route `board`, writing the session to `session_out`. A run that fails
    /// or times out still returns its provenance; only a router that cannot
    /// start returns an error.
    fn route(
        &self,
        board: &Path,
        session_out: &Path,
        settings: &RouterSettings,
    ) -> Result<RouterRun, RouteError>;
    /// Read the session of a finished run into a result on the board whose
    /// digest is `board_sha256`. The result is not yet bound to provenance:
    /// the harness does that.
    fn read_result(
        &self,
        board: &Path,
        board_sha256: &str,
        session: &Path,
    ) -> Result<RouteResult, RouteError>;
}

/// The nets of a Specctra DSN board (`Router::board_nets` of Specctra routers).
pub fn specctra_board_nets(board: &Path) -> Result<BTreeSet<String>, RouteError> {
    let text = std::fs::read_to_string(board)
        .map_err(|e| RouteError::Io(format!("{}: {e}", board.display())))?;
    Ok(parse_dsn(&text)?.nets.keys().cloned().collect())
}

/// A Specctra session read onto its board (`Router::read_result` of Specctra
/// routers). The session's copper is combined with the board's `fix` and
/// `protect` wiring, which Freerouting keeps but leaves out of the session;
/// the board's `normal` wiring is not added because the router may have
/// ripped it up. Duplicates are counted once.
pub fn specctra_result(
    board: &Path,
    board_sha256: &str,
    session: &Path,
) -> Result<RouteResult, RouteError> {
    // One read: the bytes parsed are the bytes whose digest is checked.
    let text = read_board_text(board, board_sha256)?;
    let dsn = parse_dsn(&text)?;
    let copper = std::fs::read_to_string(session)
        .map_err(|e| RouteError::Io(format!("{}: {e}", session.display())))
        .and_then(|t| parse_ses(&t))?;
    analyze(
        &dsn,
        &dsn.wiring.kept_by_router().merged(&copper),
        board_sha256,
    )
}

/// The error for a board whose bytes are not the ones the job names.
pub fn board_changed(board: &Path, now: &str) -> RouteError {
    RouteError::BoardChanged(format!(
        "board {} changed during the run (digest {now}); the harness never changes the design",
        board.display()
    ))
}

/// Read `board` once, and return its text only if the bytes read have the
/// digest `expected`; otherwise `RouteError::BoardChanged`. The digest and
/// the text come from the same read.
pub fn read_board_text(board: &Path, expected: &str) -> Result<String, RouteError> {
    let bytes =
        std::fs::read(board).map_err(|e| RouteError::Io(format!("{}: {e}", board.display())))?;
    let now = sha256_bytes(&bytes);
    if now != expected {
        return Err(board_changed(board, &now));
    }
    String::from_utf8(bytes).map_err(|e| RouteError::Io(format!("{}: {e}", board.display())))
}

/// The SHA-256 of `bytes`, lower-case hex.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn sha256_file(path: &Path) -> Result<String, RouteError> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| RouteError::Io(format!("{}: {e}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 1 << 16];
    loop {
        let n = file
            .read(&mut buffer)
            .map_err(|e| RouteError::Io(format!("{}: {e}", path.display())))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn identity(path: &Path) -> Result<FileIdentity, RouteError> {
    Ok(FileIdentity {
        path: path.display().to_string(),
        sha256: sha256_file(path)?,
    })
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Resolve an executable name through `PATH`, following symlinks.
pub fn resolve_executable(program: &Path) -> Result<PathBuf, RouteError> {
    let found = if program.components().count() > 1 {
        program.is_file().then(|| program.to_path_buf())
    } else {
        std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|dir| dir.join(program))
                .find(|candidate| candidate.is_file())
        })
    };
    let found = found.ok_or_else(|| {
        RouteError::Router(format!(
            "executable '{}' was not found; install it or pass its full path",
            program.display()
        ))
    })?;
    std::fs::canonicalize(&found).map_err(|e| RouteError::Io(format!("{}: {e}", found.display())))
}

/// Run a short command and capture its combined output.
fn capture(program: &Path, args: &[&str], timeout: Duration) -> Result<String, RouteError> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| RouteError::Router(format!("cannot run {}: {e}", program.display())))?;
    let started = Instant::now();
    loop {
        if child
            .try_wait()
            .map_err(|e| RouteError::Router(e.to_string()))?
            .is_some()
        {
            break;
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(RouteError::Router(format!(
                "{} {} timed out",
                program.display(),
                args.join(" ")
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child
        .wait_with_output()
        .map_err(|e| RouteError::Router(e.to_string()))?;
    let mut text = String::from_utf8_lossy(&output.stderr).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stdout));
    Ok(text.trim().to_string())
}

/// Freerouting, run from a user-installed jar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Freerouting {
    /// Java executable, by path or by name on `PATH`.
    pub java: PathBuf,
    pub jar: PathBuf,
    /// Extra JVM options such as `-Xmx4g`.
    pub java_options: Vec<String>,
    pub timeout: Duration,
}

impl Freerouting {
    /// The `--key=value` arguments for router settings. The harness always
    /// adds `--gui.enabled=false`.
    pub fn arguments(
        &self,
        board: &Path,
        session_out: &Path,
        settings: &RouterSettings,
    ) -> Vec<String> {
        let mut args: Vec<String> = self.java_options.clone();
        args.push("-Djava.awt.headless=true".into());
        args.push("-jar".into());
        args.push(self.jar.display().to_string());
        args.push("-de".into());
        args.push(board.display().to_string());
        args.push("-do".into());
        args.push(session_out.display().to_string());
        args.extend(settings.0.iter().map(|(k, v)| format!("--{k}={v}")));
        args.push("--gui.enabled=false".into());
        args
    }
}

/// The version Freerouting prints in its log, such as `2.5.0`.
pub fn freerouting_version(log: &str) -> Option<String> {
    let start = log.find("Freerouting v")? + "Freerouting v".len();
    let version: String = log[start..]
        .chars()
        .take_while(|c| !c.is_whitespace())
        .collect();
    (!version.is_empty()).then_some(version)
}

impl Router for Freerouting {
    fn capabilities(&self) -> RouterCapabilities {
        RouterCapabilities {
            router: "freerouting".into(),
            connect_nets: true,
            length_budget: false,
            matched_length: false,
            pathway_fill_ratio: false,
            pathway_segment_load: false,
            pathway_bundle_load: false,
        }
    }

    fn board_nets(&self, board: &Path) -> Result<BTreeSet<String>, RouteError> {
        specctra_board_nets(board)
    }

    fn read_result(
        &self,
        board: &Path,
        board_sha256: &str,
        session: &Path,
    ) -> Result<RouteResult, RouteError> {
        specctra_result(board, board_sha256, session)
    }

    fn route(
        &self,
        board: &Path,
        session_out: &Path,
        settings: &RouterSettings,
    ) -> Result<RouterRun, RouteError> {
        settings.validate()?;
        if !self.jar.is_file() {
            return Err(RouteError::Router(format!(
                "Freerouting jar not found at {}; CompuTwin does not bundle Freerouting, so install it and pass its path",
                self.jar.display()
            )));
        }
        let java = resolve_executable(&self.java)?;
        let java_version = capture(&java, &["-version"], Duration::from_secs(60)).ok();
        let router_executable = Some(identity(&self.jar)?);
        let java_identity = Some(identity(&java)?);
        let input = identity(board)?;
        if session_out.exists() {
            std::fs::remove_file(session_out)
                .map_err(|e| RouteError::Io(format!("{}: {e}", session_out.display())))?;
        }
        let stdout_log = session_out.with_extension("stdout.log");
        let stderr_log = session_out.with_extension("stderr.log");
        let stdout = std::fs::File::create(&stdout_log)
            .map_err(|e| RouteError::Io(format!("{}: {e}", stdout_log.display())))?;
        let stderr = std::fs::File::create(&stderr_log)
            .map_err(|e| RouteError::Io(format!("{}: {e}", stderr_log.display())))?;

        let started_unix_ms = unix_ms();
        let started = Instant::now();
        let mut child = Command::new(&java)
            .args(self.arguments(board, session_out, settings))
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .map_err(|e| RouteError::Router(format!("cannot start {}: {e}", java.display())))?;
        let mut timed_out = false;
        let status = loop {
            if let Some(status) = child
                .try_wait()
                .map_err(|e| RouteError::Router(e.to_string()))?
            {
                break Some(status);
            }
            if started.elapsed() > self.timeout {
                timed_out = true;
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        let finished_unix_ms = unix_ms();

        let log = format!(
            "{}\n{}",
            std::fs::read_to_string(&stdout_log).unwrap_or_default(),
            std::fs::read_to_string(&stderr_log).unwrap_or_default()
        );
        let succeeded = status.is_some_and(|s| s.success());
        let session = (succeeded && session_out.metadata().map(|m| m.len() > 0).unwrap_or(false))
            .then(|| session_out.to_path_buf());
        let output = match &session {
            Some(path) => Some(identity(path)?),
            None => None,
        };
        Ok(RouterRun {
            provenance: Provenance {
                router: "freerouting".into(),
                router_version: freerouting_version(&log),
                router_executable,
                java: java_identity,
                java_version,
                settings: settings.0.clone(),
                input,
                output,
                started_unix_ms,
                finished_unix_ms,
                exit_code: status.and_then(|s| s.code()),
                timed_out,
            },
            session,
            stdout_log,
            stderr_log,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_reject_design_and_harness_keys() {
        let mut s = RouterSettings::default();
        s.0.insert("router.autorouter.max_passes".into(), "6".into());
        s.validate().unwrap();
        s.0.insert("gui.enabled".into(), "true".into());
        assert!(s.validate().is_err());
        let mut s = RouterSettings::default();
        s.0.insert("-de".into(), "other.dsn".into());
        assert!(s.validate().is_err());
        let mut s = RouterSettings::default();
        s.0.insert("router.x".into(), "a b".into());
        assert!(s.validate().is_err());
    }

    #[test]
    fn arguments_put_settings_before_the_forced_headless_flags() {
        let fr = Freerouting {
            java: "java".into(),
            jar: "/opt/fr.jar".into(),
            java_options: vec!["-Xmx4g".into()],
            timeout: Duration::from_secs(1),
        };
        let mut s = RouterSettings::default();
        s.0.insert("router.autorouter.max_passes".into(), "2".into());
        let args = fr.arguments(Path::new("b.dsn"), Path::new("b.ses"), &s);
        assert_eq!(
            args,
            [
                "-Xmx4g",
                "-Djava.awt.headless=true",
                "-jar",
                "/opt/fr.jar",
                "-de",
                "b.dsn",
                "-do",
                "b.ses",
                "--router.autorouter.max_passes=2",
                "--gui.enabled=false"
            ]
        );
    }

    #[test]
    fn missing_jar_fails_clearly() {
        let fr = Freerouting {
            java: "java".into(),
            jar: "/nonexistent/freerouting.jar".into(),
            java_options: vec![],
            timeout: Duration::from_secs(1),
        };
        let err = fr
            .route(
                Path::new("b.dsn"),
                Path::new("/tmp/x.ses"),
                &RouterSettings::default(),
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("does not bundle Freerouting"), "{err}");
    }

    #[test]
    fn missing_java_fails_clearly() {
        let err = resolve_executable(Path::new("definitely-not-java-xyz"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("was not found"), "{err}");
    }

    #[test]
    fn version_is_read_from_the_log() {
        assert_eq!(
            freerouting_version("2026-11-06 INFO   Freerouting v2.5.0 (build-date: x)").as_deref(),
            Some("2.5.0")
        );
        assert_eq!(freerouting_version("nothing"), None);
    }
}
