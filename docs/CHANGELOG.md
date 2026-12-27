# Changelog

## Unreleased — 2026-12-27

- Bootstrapped an empty repository as a Rust workspace.
- Added CPU-side contracts for RAW sensor frames and decoder adapters.
- Added explicit linear-sRGB / encoded-sRGB types and transfer functions.
- Added deterministic processing DAG ordering, descendant invalidation and cache-key fields.
- Documented architecture, upstream research, RAW pipeline, color management, performance and GPU direction.
- Added a Windows GitHub Actions workflow for formatting, tests and clippy.

No RAW file decoding, demosaicing, ICC profile conversion, GPU execution, desktop UI or MSI installer is implemented in this initial package.
