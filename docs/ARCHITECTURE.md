# NewDay architecture

## Current state

The repository started empty on 2026-12-27. The Rust core crate contains explicit color types, RAW sensor contracts, an optional Rawler decoder adapter, an optional Little CMS ICC adapter and a deterministic processing-graph model. The default build stays lightweight; `rawler-decoder`, `icc-lcms2` and `raster-image` are separate opt-in features. It is not yet a complete photo editor.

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

## Reuse and upstream component strategy

NewDay follows a reuse-first integration policy. Established open-source photo engines are evaluated as suppliers of bounded algorithms, reference implementations and design patterns; their entire application architectures are not copied wholesale.

| Upstream | Candidate components | Integration direction |
| --- | --- | --- |
| darktable | Pixelpipe/IOP concepts, tiling, scene-referred operations and established color modules | Map suitable operations onto NewDay graph nodes; retain independent scheduler, document model and color-context contracts. |
| RawTherapee | Bayer/X-Trans demosaic, RAW corrections, denoise/sharpen and camera-specific processing | Prefer standalone algorithms with narrow buffer/metadata adapters. |
| ART | Selected RawTherapee-derived operations and simpler parameter workflows | Evaluate as a second source of mature algorithms; preserve original attribution and license provenance. |
| vkdt | Vulkan compute graph, GPU scheduling patterns and shader implementations | Use as an implementation reference for a later wgpu backend; define CPU/GPU parity tests first. |
| PhotoFlow | Modular image operations, high-precision pipeline and non-destructive processing patterns | Reuse selected standalone algorithms where source and dependencies are compatible. |
| RapidRAW | Desktop editor workflow, preview/history interactions and application UX | Use as an application-level reference, not as the RAW engine or numerical reference. |

### Integration rules

1. Prefer maintained, standalone libraries or individual source modules over importing an entire application.
2. Before copying or linking code, record exact upstream repository, commit/tag, file/module, author attribution, SPDX license, dependencies and any additional notices. A repository-level license is not automatically proof that every vendored file has the same terms.
3. Isolate C/C++/GLSL/Vulkan modules behind a small adapter. Do not spread foreign types, global state, GUI/toolkit dependencies or threading assumptions into the Rust core.
4. Keep NewDay's internal contracts authoritative: sensor-domain RAW metadata, float scene-linear buffers, explicit color context, DAG/ROI, cancellation and cache identity.
5. Validation focuses on integration boundaries and representative golden fixtures: dimensions/stride, channel order, CFA phase, numeric precision, color space, threading, deterministic results and failure semantics. Do not re-implement an upstream algorithm merely to retest it from first principles.
6. If license obligations conflict with the intended NewDay distribution, do not copy source code. First consider using the upstream application as an optional external process or selecting a permissively licensed alternative, subject to dependency review.

### License planning

Current top-level licenses for darktable, RawTherapee and ART are GPL-family; Rawler is already integrated as an optional LGPL-2.1 decoder dependency. GPL-derived modules may impose distribution and source-availability obligations on a combined work. Keep an auditable software bill of materials and get a deliberate distribution decision before adding GPL source or linking GPL libraries. vkdt, PhotoFlow and RapidRAW are not assumed permissive: verify the exact license and file-level notices at the pinned revision before importing code.

### Current implementation priority

1. Stabilize the MHC/Bilinear CPU demosaic contract and RAW sensor fixtures.
2. Add raster import/export and explicit orientation handling.
3. Integrate mature camera/DCP and ICC transforms through a maintained library, rather than inventing color management.
4. Integrate high-quality noise reduction, sharpening and other photographic operations as graph nodes.
5. Add a GPU backend by porting validated node kernels; do not make GPU the only execution path.
6. Build the Windows shell, history and preview/export workflow over the existing graph/scheduler contracts.


## Desktop application host boundary

The workspace currently has only `newday-core` and `newday-rcd`; there is no desktop shell, event loop or application runtime. GPU recovery is currently a set of library contracts: typed device-loss reporting, one-shot CPU fallback, generation-safe lifecycle ownership and async wgpu replacement creation. A future Windows application crate must own these contracts and serialize recovery tasks. It must keep the UI thread non-blocking, ignore stale async completions by request generation, use CPU fallback while GPU is unavailable, and construct a fresh generation-bound cache/executor after successful device replacement. Do not move UI/event-loop dependencies into `newday-core`.
