# NewDay architecture

## Current state

The repository started empty on 2026-12-27. The Rust core crate contains explicit color types, RAW sensor contracts, an optional rawler decoder adapter and a deterministic processing-graph model. The default build stays lightweight; enabling the decoder feature brings in LGPL-2.1 rawler. It is not yet a complete photo editor.

## Target module boundaries

```text
Desktop shell (later: native Windows host)
  -> Application Core (documents, history, tasks, persistence)
    -> Render Scheduler (priority, cancellation, quality tiers)
      -> Processing Graph (DAG, ROI propagation, cache identity)
        -> Image Operations (linear-light CPU reference / GPU kernels)
          -> Color Management (ICC transforms, working-space policy)
        -> RAW Develop
          -> RAW Decoder adapter (LibRaw / rawler evaluated independently)
        -> Raster IO (JPEG / PNG / TIFF / WebP)
```

The graph consumes a common internal image contract; RAW decode is not an image adjustment node. Sensor unpacking, CFA metadata and sensor levels are kept separate from demosaic, white balance, camera characterization and creative edits.

## Decisions

- Rust workspace; no UI framework is selected until the engine boundary is stable.
- Float working buffers and explicitly tagged color contexts; no unlabelled RGB arrays across subsystem boundaries.
- Scene-linear processing for exposure and physically meaningful operations. Display encoding is an explicit terminal transform.
- DAG nodes are pure with respect to declared inputs and parameters. Side effects (file IO, device submission) live in adapters.
- Cache identity includes source identity, operation/version, 256-bit parameter and upstream digests, ROI, quality and color context. Digests are computed from canonical serialization; the compact FNV helper is not used for cache identity.
- CPU reference operations define correctness. GPU implementations must pass the same numerical fixtures within documented tolerances.
- Render requests carry a generation/cancellation token; newest interactive work supersedes stale work.
- Full-resolution export is an independent graph evaluation and cannot mutate interactive document state.

## Incremental rendering contract

A parameter edit changes the fingerprint of its node. Only that node and its transitive dependents become invalid. Independent branches (for example a thumbnail branch or an unrelated analysis output) remain reusable. ROI is propagated backwards through operation-specific geometry requirements, then execution proceeds forward in topological order.

A production scheduler must additionally bound memory, pin in-flight resources, cancel obsolete generations and avoid blocking the UI thread.

## Deferred decisions

- Native UI framework and packaging technology.
- GPU backend details and shader ABI.
- Persistent cache format and eviction policy.
- RAW decoder selection after Nikon D850 fixture coverage.
- Full ICC/DCP profile pipeline and camera profile licensing.

These are deliberately not represented as implemented features.
