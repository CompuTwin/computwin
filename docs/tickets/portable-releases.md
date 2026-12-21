# Omit development paths from release builds

Status: Open

The desktop project and bundled libraries fall back to the build machine's
checkout. The preview.4 binary contains both absolute paths.

- [ ] Keep the checkout fallback for developer builds only.
- [ ] Check release archives for build paths and verify installed libraries.
