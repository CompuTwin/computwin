#![cfg(any(target_os = "linux", target_os = "macos"))]

//! Native-worker startup protection after loss of its owning server process.

use std::{
    io,
    mem::MaybeUninit,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

static ARMED: AtomicBool = AtomicBool::new(false);

/// Arm a small guardian process and return its PID for lifecycle diagnostics.
///
/// Call exactly once at native-worker startup, before loading models, allocating
/// large state or spawning descendants. The worker must lead its own process
/// group and stdin must be the owning server's pipe. The server retains that
/// pipe's writer until process cleanup; ordinary request framing does not close
/// it. The guardian observes hangup without consuming any request bytes.
///
/// Loss of the pipe, a monitoring error, or exit of the native worker kills the
/// guardian's own process group, including the guardian. Loss of the pipe kills
/// at once here; [`arm_worker_parent_guard_with_grace`] first gives the worker
/// time to stop by itself. It is separate from
/// the worker's threads and therefore still operates if the worker is stopped.
/// Normal completion/cancellation remains the server supervisor's responsibility.
/// The worker and descendants must retain their credentials and process group.
/// This is trusted-worker lifecycle containment, not an arbitrary-code sandbox.
///
/// The post-fork guardian uses only async-signal-safe operations and never
/// returns to Rust cleanup. Its stdout/stderr are closed so it cannot keep a
/// completed response open or emit native diagnostics into MCP output. The OS
/// reaps an orphaned guardian; this API is not a caller-owned `Child` handle.
pub fn arm_worker_parent_guard() -> std::io::Result<u32> {
    arm_worker_parent_guard_with_grace(Duration::ZERO)
}

/// [`arm_worker_parent_guard`] for a worker that stops by itself when its
/// stdin reaches end of file. After the pipe hangs up, the guardian waits up
/// to `grace` for the worker to exit, so it can remove its temporary files,
/// and only then kills the process group. A stopped or hung worker is still
/// killed once the grace elapses. Exit of the worker and monitoring errors
/// still kill at once.
pub fn arm_worker_parent_guard_with_grace(grace: Duration) -> std::io::Result<u32> {
    if ARMED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err(io::Error::other(
            "native worker parent guard is already armed",
        ));
    }
    let result = arm(grace_ticks(grace));
    if result.is_err() {
        ARMED.store(false, Ordering::Release);
    }
    result
}

/// Guardian poll interval, in milliseconds.
const TICK_MS: u64 = 100;

/// Number of guardian ticks covering `grace`, computed before fork so the
/// guardian does no arithmetic on Rust types.
fn grace_ticks(grace: Duration) -> u64 {
    let millis = u64::try_from(grace.as_millis()).unwrap_or(u64::MAX);
    millis.div_ceil(TICK_MS)
}

fn arm(grace_ticks: u64) -> io::Result<u32> {
    let worker = unsafe { libc::getpid() };
    if worker <= 1 || unsafe { libc::getpgrp() } != worker {
        return Err(io::Error::other("native worker must own its process group"));
    }
    let mut metadata = MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(libc::STDIN_FILENO, metadata.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let metadata = unsafe { metadata.assume_init() };
    if metadata.st_mode & libc::S_IFMT != libc::S_IFIFO {
        return Err(io::Error::other(
            "native worker stdin must be its owner's pipe",
        ));
    }
    // Block inherited handlers across fork. Only this calling thread's mask is
    // changed, and its original mask is restored in the worker immediately.
    let mut all = MaybeUninit::<libc::sigset_t>::uninit();
    if unsafe { libc::sigfillset(all.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let all = unsafe { all.assume_init() };
    let mut previous = MaybeUninit::<libc::sigset_t>::uninit();
    let blocked = unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, &all, previous.as_mut_ptr()) };
    if blocked != 0 {
        return Err(io::Error::from_raw_os_error(blocked));
    }
    let previous = unsafe { previous.assume_init() };
    let guardian = unsafe { libc::fork() };
    if guardian == 0 {
        // No allocations, locks, formatting, destructors or Rust unwinding in
        // this branch, even when the caller already has other native threads.
        unsafe { guardian_loop(worker, grace_ticks) }
    }
    let failed_fork = (guardian < 0).then(io::Error::last_os_error);
    let restored =
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, &previous, std::ptr::null_mut()) };
    if restored != 0 {
        if guardian > 0 {
            unsafe {
                libc::kill(guardian, libc::SIGKILL);
            }
            while unsafe { libc::waitpid(guardian, std::ptr::null_mut(), 0) } == -1 {
                if io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                    break;
                }
            }
        }
        return Err(io::Error::from_raw_os_error(restored));
    }
    if let Some(error) = failed_fork {
        return Err(error);
    }
    Ok(guardian as u32)
}

unsafe fn guardian_loop(worker: libc::pid_t, grace_ticks: u64) -> ! {
    unsafe {
        libc::close(libc::STDOUT_FILENO);
        libc::close(libc::STDERR_FILENO);
        let mut pipe = libc::pollfd {
            fd: libc::STDIN_FILENO,
            // Darwin does not reliably report pipe hangup with events == 0
            // while unread bytes are buffered. Request read readiness as well.
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            let result = libc::poll(&mut pipe, 1, TICK_MS as libc::c_int);
            if result < 0 || libc::getppid() != worker {
                break;
            }
            if pipe.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
                // The owner is gone. Give the worker its grace to exit by
                // itself, timed by poll alone (async-signal-safe), then kill.
                let mut tick = 0;
                while tick < grace_ticks && libc::getppid() == worker {
                    if libc::poll(std::ptr::null_mut(), 0, TICK_MS as libc::c_int) < 0 {
                        break;
                    }
                    tick += 1;
                }
                break;
            }
            // Observe without consuming the worker's request. Readable bytes
            // can remain buffered while native work runs or the worker is
            // stopped. Bound the polling rate rather than spinning on POLLIN.
            if result > 0 && libc::poll(std::ptr::null_mut(), 0, 100) < 0 {
                break;
            }
        }
        // Signal our own live group: no saved PID can have been reused here.
        libc::kill(0, libc::SIGKILL);
        libc::_exit(125);
    }
}
