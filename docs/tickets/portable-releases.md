# Omit development paths from release builds

Status: Closed

The desktop project and bundled libraries fall back to the build machine's
checkout. Tcl also embeds the native build directory in its configured paths
and source locations. The preview.4 binary contains all three paths.

- [x] Keep the checkout fallback for developer builds only.
- [x] Keep the native cache path out of the static Tcl archive.
- [x] Check release archives for build paths and verify installed libraries.
