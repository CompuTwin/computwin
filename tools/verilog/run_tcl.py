"""tclsh-compatible script entry using the bundled native Tcl interpreter."""
import sys
import tkinter
if len(sys.argv)<2:
    raise SystemExit("a Tcl script file is required")
interp=tkinter.Tcl()
interp.call("set","argv0",sys.argv[1])
interp.call("set","argc",len(sys.argv)-2)
interp.call("set","argv",tuple(sys.argv[2:]))
try:
    interp.call("source",sys.argv[1])
except tkinter.TclError:
    print(interp.call("set","errorInfo"),file=sys.stderr)
    raise SystemExit(1)
