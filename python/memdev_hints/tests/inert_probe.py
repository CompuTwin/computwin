"""Test subprocess: allow ordinary module reads, reject other external effects."""
import _thread
import os
import sys
import threading


def forbidden(*_args, **_kwargs):
    raise AssertionError("helper attempted execution, scheduling or thread creation")


_thread.start_new_thread = forbidden
threading.Thread.start = forbidden
for name in ["nice", "setpriority", "sched_setaffinity", "sched_setscheduler", "sched_setparam"]:
    if hasattr(os, name):
        setattr(os, name, forbidden)


def audit(event, args):
    if event.startswith(("socket.", "subprocess.", "ctypes.")) or event in {
        "os.system", "os.fork", "os.posix_spawn", "os.mkdir", "os.remove", "os.rmdir",
        "os.rename", "os.chmod", "os.chdir", "os.link", "os.symlink", "os.truncate",
        "os.utime", "os.putenv", "os.unsetenv",
    }:
        raise AssertionError(f"helper caused external effect: {event}")
    if event == "open":
        path, _mode, flags = args
        if flags & (os.O_WRONLY | os.O_RDWR | os.O_CREAT | os.O_TRUNC | os.O_APPEND):
            raise AssertionError("helper attempted a file write")
        if not isinstance(path, str) or not path.endswith((".py", ".pyc", ".so", ".dylib")):
            raise AssertionError(f"helper read a non-module file: {path!r}")


sys.addaudithook(audit)
# Deliberate negative controls verify that the observation guard actually fires.
if sys.argv[1:] == ["--attempt-write"]:
    open("forbidden-write", "w").close()
elif sys.argv[1:] == ["--attempt-socket"]:
    import socket
    socket.socket()
elif sys.argv[1:]:
    raise AssertionError("unknown probe argument")
from memdev_hints import PreferMemory, get_workloads, workload


def function(value):
    return value + 1


assert workload(target="machine.yaml", access="random")(function) is function
assert PreferMemory("memdev.json").role == "memdev.json"
assert len(get_workloads(function)) == 1
assert function(2) == 3
print("inert helpers verified")
