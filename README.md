# NewDay

NewDay is a native Windows-first, non-destructive photo editor. The initial engineering priority is a trustworthy image pipeline: RAW sensor decoding, explicit color management, and an incremental processing graph.

## Engineering status

This repository is being bootstrapped. An optional rawler 0.8.0 sensor decoder is integrated, but camera fixture validation, demosaic, camera-profile processing, GPU rendering, desktop UI, and export are not production-ready. The current foundation defines contracts and testable CPU-side primitives before integrating platform-sensitive dependencies.

## Architecture direction

- **Rust workspace** for the image engine and application core.
- **RAW boundary** separates sensor decoding and metadata from demosaic/develop operations.
- **Linear-light scene-referred working data** with explicit color-space and transfer-function boundaries.
- **Typed processing DAG** with deterministic node fingerprints, dependency invalidation, ROI-aware cache identity, and render quality tiers.
- **GPU backend** behind a capability-driven interface; CPU reference behavior remains authoritative for correctness.
- **ICC transforms** are delegated to Little CMS at the integration boundary; no implicit gamma or profile conversion is permitted.

See [Architecture](docs/ARCHITECTURE.md), [Research](docs/ARCHITECTURE_RESEARCH.md), [RAW pipeline](docs/RAW_PIPELINE.md), and [Color management](docs/COLOR_MANAGEMENT.md).

## Build

Requires Rust 1.89 or newer. The optional rawler decoder is LGPL-2.1; see [third-party notices](docs/THIRD_PARTY.md).

```sh
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

The Windows desktop shell and installer are intentionally deferred until the image-engine contracts are established and tested.
