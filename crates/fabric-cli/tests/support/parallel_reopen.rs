//! Bounded source-free CLI checks. Each worker drains and reaps its own child.
use std::io;
use std::process::{Command, Output};

pub(super) fn run_commands(commands: [Command; 3]) -> [io::Result<Output>; 3] {
    std::thread::scope(|scope| {
        let workers = commands.map(|mut command| scope.spawn(move || command.output()));
        // Join every worker before propagating even a worker panic. In particular,
        // a failed spawn or exit must not leave siblings using the test directory.
        let joined = workers.map(|worker| worker.join());
        joined.map(|result| result.expect("source-free CLI worker panicked"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "racktwin-reopen-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn child(directory: &Directory, index: usize, exit: i32, barrier: bool) -> Command {
        let mut command = Command::new("python3");
        command.arg("-c").arg(r#"
import pathlib, sys, time
root, index, code, barrier = pathlib.Path(sys.argv[1]), sys.argv[2], int(sys.argv[3]), sys.argv[4] == 'true'
(root / ('ready-' + index)).touch()
if barrier:
    deadline = time.monotonic() + 10
    while not all((root / ('ready-' + str(i))).exists() for i in range(3)):
        if time.monotonic() >= deadline:
            raise SystemExit('all three commands must start before any waits for completion')
        time.sleep(.01)
sys.stdout.write(index * 131072)
sys.stderr.write('error-' + index)
(root / ('done-' + index)).touch()
raise SystemExit(code)
"#).arg(&directory.0).arg(index.to_string()).arg(exit.to_string()).arg(barrier.to_string());
        command
    }

    #[test]
    fn all_children_overlap_and_outputs_remain_associated() {
        let directory = Directory::new();
        let results = run_commands(std::array::from_fn(|i| child(&directory, i, 0, true)));
        for (i, result) in results.into_iter().enumerate() {
            let output = result.unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(output.stdout, i.to_string().repeat(131072).into_bytes());
            assert_eq!(output.stderr, format!("error-{i}").into_bytes());
            assert!(directory.0.join(format!("done-{i}")).is_file());
        }
    }

    #[test]
    fn failed_child_does_not_discard_or_outlive_siblings() {
        let directory = Directory::new();
        let results = run_commands(std::array::from_fn(|i| {
            child(&directory, i, if i == 0 { 7 } else { 0 }, true)
        }));
        for (i, result) in results.into_iter().enumerate() {
            assert_eq!(
                result.unwrap().status.code(),
                Some(if i == 0 { 7 } else { 0 })
            );
            assert!(directory.0.join(format!("done-{i}")).is_file());
        }
    }

    #[test]
    fn spawn_error_is_retained_after_other_children_are_reaped() {
        let directory = Directory::new();
        let missing = Command::new(directory.0.join("missing-executable"));
        let [missing, second, third] = run_commands([
            missing,
            child(&directory, 1, 0, false),
            child(&directory, 2, 0, false),
        ]);
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(second.unwrap().status.success());
        assert!(third.unwrap().status.success());
        for i in [1, 2] {
            assert!(directory.0.join(format!("done-{i}")).is_file());
        }
    }
}
