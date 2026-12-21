//! Native viewer discovery and the loopback session handoff.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

/// Display and lifecycle options for `computwin view`.
#[derive(clap::Args, Clone, Debug, Default)]
pub struct ViewerLaunchOptions {
    /// Start only the loopback backend without opening the desktop app
    #[arg(long)]
    pub no_open: bool,
    /// Follow a VS Code session; the desktop owns and reloads its backend
    #[arg(long, conflicts_with = "no_open")]
    pub editor_session: Option<PathBuf>,
    /// Publish the bound API address for an app-owned backend
    #[arg(long, hide = true, requires = "no_open")]
    pub session_file: Option<PathBuf>,
    /// Stop an app-owned backend when its parent closes the stdin lifetime pipe.
    #[arg(long, hide = true, requires = "no_open")]
    pub exit_on_stdin_close: bool,
    /// Seconds without any request after which a `--no-open` backend stops; 0 never stops it
    #[arg(long, value_name = "SECONDS", default_value_t = DEFAULT_IDLE_TIMEOUT_SECONDS)]
    pub idle_timeout: u64,
}

/// Default for `--idle-timeout`: long enough for a person to step away.
pub const DEFAULT_IDLE_TIMEOUT_SECONDS: u64 = 1800;

impl ViewerLaunchOptions {
    /// The idle timeout in force: only a `--no-open` backend that no app owns.
    pub fn effective_idle_timeout(&self) -> Option<std::time::Duration> {
        (self.no_open && !self.exit_on_stdin_close && self.idle_timeout > 0)
            .then(|| std::time::Duration::from_secs(self.idle_timeout))
    }

    /// The launching process to outlive, when it was an automated caller:
    /// `--no-open`, not app-owned, no controlling terminal, and a real parent.
    pub fn launcher_to_watch(&self) -> Option<u32> {
        if !self.no_open || self.exit_on_stdin_close {
            return None;
        }
        watched_launcher(has_controlling_terminal(), parent_process_id())
    }
}

/// Watch the parent only without a terminal and with a parent other than init.
fn watched_launcher(has_terminal: bool, parent: Option<u32>) -> Option<u32> {
    parent.filter(|&pid| !has_terminal && pid > 1)
}

#[cfg(unix)]
fn parent_process_id() -> Option<u32> {
    Some(std::os::unix::process::parent_id())
}

#[cfg(not(unix))]
fn parent_process_id() -> Option<u32> {
    None
}

/// A person at a terminal (even with output redirected by `nohup`) has a
/// controlling terminal; an agent's tool call, CI or cron does not.
fn has_controlling_terminal() -> bool {
    #[cfg(unix)]
    {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .is_ok()
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// A packaged viewer executable or a Godot development runtime and project.
#[derive(Clone, Debug)]
pub struct DesktopLaunch {
    pub executable: PathBuf,
    pub project: Option<PathBuf>,
}

impl DesktopLaunch {
    /// Honor explicit runtime configuration, then discover an installed app or Godot.
    pub fn discover() -> Result<Self> {
        if let Some(path) = std::env::var_os("COMPUTWIN_DESKTOP_BIN") {
            return Self::executable(PathBuf::from(path), None);
        }
        if std::env::var_os("COMPUTWIN_GODOT").is_none()
            && std::env::var_os("COMPUTWIN_DESKTOP_PROJECT").is_none()
        {
            if let Ok(binary) = std::env::current_exe() {
                for directory in binary.ancestors().skip(1).take(5) {
                    for relative in [
                        "computwin-viewer",
                        "bin/computwin-viewer",
                        "MacOS/CompuTwin",
                        "CompuTwin.app/Contents/MacOS/CompuTwin",
                    ] {
                        let candidate = directory.join(relative);
                        if candidate.is_file() && candidate != binary {
                            return Self::executable(candidate, None);
                        }
                    }
                }
            }
            let paths = std::env::var_os("PATH").unwrap_or_default();
            let installed: Vec<PathBuf> = std::env::split_paths(&paths)
                .map(|path| path.join("computwin-viewer"))
                .collect();
            #[cfg(target_os = "macos")]
            let installed = {
                let mut installed = installed;
                if let Some(home) = std::env::var_os("HOME") {
                    installed.push(
                        PathBuf::from(home)
                            .join("Applications/CompuTwin.app/Contents/MacOS/CompuTwin"),
                    );
                }
                installed.push(PathBuf::from(
                    "/Applications/CompuTwin.app/Contents/MacOS/CompuTwin",
                ));
                installed
            };
            if let Some(candidate) = installed.into_iter().find(|path| path.is_file()) {
                return Self::executable(candidate, None);
            }
        }
        let project = std::env::var_os("COMPUTWIN_DESKTOP_PROJECT")
            .map(PathBuf::from)
            .or_else(|| {
                option_env!("COMPUTWIN_RELEASE_VERSION")
                    .is_none()
                    .then(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop"))
            });
        let runtime = std::env::var_os("COMPUTWIN_GODOT")
            .map(PathBuf::from)
            .or_else(|| {
                let paths = std::env::var_os("PATH").unwrap_or_default();
                std::env::split_paths(&paths)
                    .flat_map(|path| {
                        [
                            path.join("godot"),
                            path.join("godot4"),
                            path.join("godot.exe"),
                        ]
                    })
                    .chain([PathBuf::from(
                        "/Applications/Godot.app/Contents/MacOS/Godot",
                    )])
                    .find(|path| path.is_file())
            });
        if let (Some(runtime), Some(project)) = (runtime, project) {
            return Self::executable(runtime, Some(project));
        }
        bail!("CompuTwin desktop runtime was not found. Install the CompuTwin desktop app or set COMPUTWIN_DESKTOP_BIN. Developers can set COMPUTWIN_GODOT and COMPUTWIN_DESKTOP_PROJECT. Use --no-open for the local API only.")
    }

    fn executable(executable: PathBuf, project: Option<PathBuf>) -> Result<Self> {
        if !executable.is_file() {
            bail!("Desktop runtime does not exist: {}", executable.display());
        }
        if let Some(project) = &project {
            if !project.join("project.godot").is_file() {
                bail!("Godot viewer project is missing: {}", project.display());
            }
        }
        Ok(Self {
            executable,
            project,
        })
    }

    /// Import a source project before its first run and after source changes.
    /// Packaged apps already contain imported resources and need no editor pass.
    pub async fn prepare(&self) -> Result<()> {
        let Some(project) = &self.project else {
            return Ok(());
        };
        tracing::info!("Preparing native viewer assets");
        let mut command = tokio::process::Command::new(&self.executable);
        command
            .args(["--headless", "--editor", "--path"])
            .arg(project)
            .args(["--import", "--quit"])
            .kill_on_drop(true);
        let output = tokio::time::timeout(std::time::Duration::from_secs(180), command.output())
            .await
            .context("Godot asset import timed out")?
            .context("Could not start Godot to import viewer assets")?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        // Godot can return exit zero after reporting a script or resource error.
        if !output.status.success() || stdout.contains("ERROR:") || stderr.contains("ERROR:") {
            bail!("Godot viewer import failed:\n{stdout}\n{stderr}");
        }
        Ok(())
    }

    /// Run an editor-owned desktop; it stops its backend before closing.
    pub fn run_editor_session(&self, path: &Path, arguments: &[String]) -> Result<()> {
        tokio::runtime::Runtime::new()?.block_on(async {
            self.prepare().await?;
            let status = self
                .editor_command(path)
                .env("COMPUTWIN_VIEWER_ARGS", serde_json::to_string(arguments)?)
                .status()
                .await
                .context("Failed to start editor machine viewer")?;
            anyhow::ensure!(
                status.success(),
                "Editor machine viewer exited with {status}"
            );
            Ok(())
        })
    }

    /// Open a desktop that follows passive editor state and owns its backend.
    pub fn editor_command(&self, session: &Path) -> tokio::process::Command {
        let mut editor = tokio::process::Command::new(&self.executable);
        if let Ok(binary) = std::env::current_exe() {
            editor.env("COMPUTWIN_BIN", binary);
        }
        if let Some(project) = &self.project {
            editor.arg("--path").arg(project);
        }
        editor.arg("--").arg("--editor-session").arg(session);
        editor.kill_on_drop(true);
        editor
    }

    /// Construct a shell-free command; paths and the bound URL remain separate arguments.
    pub fn command(&self, api_url: &str) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(&self.executable);
        // Opening another design from a CLI-launched app must work even when
        // this matching backend is not installed on the user's PATH.
        if let Ok(backend) = std::env::current_exe() {
            command.env("COMPUTWIN_BIN", backend);
        }
        if let Some(project) = &self.project {
            command.arg("--path").arg(project);
        }
        command.arg("--").arg("--api").arg(api_url);
        command.kill_on_drop(true);
        command
    }
}

/// Atomically publish readiness only after the listener has successfully bound.
pub fn write_session(path: &Path, api_url: &str, input: Option<&Path>) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("Cannot create desktop session in {}", parent.display()))?;
    serde_json::to_writer(
        &mut temporary,
        &serde_json::json!({
            "version": 1,
            "api_url": api_url,
            "input": input,
        }),
    )?;
    temporary
        .persist(path)
        .with_context(|| format!("Cannot publish desktop session {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_is_watched_only_for_terminal_less_callers_with_a_real_parent() {
        assert_eq!(watched_launcher(false, Some(4242)), Some(4242));
        assert_eq!(watched_launcher(true, Some(4242)), None);
        assert_eq!(watched_launcher(false, Some(1)), None);
        assert_eq!(watched_launcher(false, None), None);
    }

    #[test]
    fn automatic_stops_apply_only_to_unowned_no_open_backends() {
        let options = |no_open, owned, idle| ViewerLaunchOptions {
            no_open,
            exit_on_stdin_close: owned,
            idle_timeout: idle,
            ..Default::default()
        };
        let secs = std::time::Duration::from_secs;
        assert_eq!(
            options(true, false, 7).effective_idle_timeout(),
            Some(secs(7))
        );
        assert_eq!(options(true, false, 0).effective_idle_timeout(), None);
        assert_eq!(options(false, false, 7).effective_idle_timeout(), None);
        assert_eq!(options(true, true, 7).effective_idle_timeout(), None);
        assert_eq!(options(false, false, 7).launcher_to_watch(), None);
        assert_eq!(options(true, true, 7).launcher_to_watch(), None);
    }

    #[test]
    fn development_launch_preserves_paths_and_actual_port_as_arguments() {
        let launch = DesktopLaunch {
            executable: PathBuf::from("/tools/Godot Engine"),
            project: Some(PathBuf::from("/designs/Rack Twin")),
        };
        let command = launch.command("http://127.0.0.1:49152");
        let args: Vec<_> = command
            .as_std()
            .get_args()
            .map(|s| s.to_string_lossy())
            .collect();
        assert_eq!(
            args,
            [
                "--path",
                "/designs/Rack Twin",
                "--",
                "--api",
                "http://127.0.0.1:49152"
            ]
        );
        let backend = command
            .as_std()
            .get_envs()
            .find(|(key, _)| *key == "COMPUTWIN_BIN")
            .and_then(|(_, value)| value);
        assert_eq!(backend, Some(std::env::current_exe().unwrap().as_os_str()));
    }

    #[test]
    fn packaged_launch_does_not_require_a_source_checkout() {
        let launch = DesktopLaunch {
            executable: PathBuf::from("CompuTwin"),
            project: None,
        };
        let command = launch.command("http://127.0.0.1:49153");
        let args: Vec<_> = command
            .as_std()
            .get_args()
            .map(|s| s.to_string_lossy())
            .collect();
        assert_eq!(args, ["--", "--api", "http://127.0.0.1:49153"]);
    }

    #[test]
    fn session_handoff_is_complete_and_replaces_stale_content() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("session.json");
        std::fs::write(&path, "stale session").unwrap();
        write_session(&path, "http://127.0.0.1:49154", Some(Path::new("design.v"))).unwrap();
        let session: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(session["version"], 1);
        assert_eq!(session["api_url"], "http://127.0.0.1:49154");
        assert_eq!(session["input"], "design.v");
    }
}
