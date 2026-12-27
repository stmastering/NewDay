# Performance engineering

## Rendering tiers

Thumbnail, preview, interactive, viewport, full-resolution and export are separate quality/size requests. A parameter drag should schedule the newest interactive generation and cancel or discard stale generations.

## Graph and cache

Cache keys must include source fingerprint, node identity, canonical parameters, algorithm version, upstream fingerprint, ROI, scale, quality and color context. A parameter change invalidates only downstream dependents. Independent branches can share upstream results.

## Memory and GPU

Prefer GPU-resident intermediate textures when a GPU backend is active. Transfers are explicit graph boundaries, not incidental behavior. The CPU path remains a correctness reference and fallback. Resource lifetime, device loss, VRAM budgets, tile sizes and eviction need explicit policies.

## Measurement protocol

No performance claims are made yet. Once representative hardware and images are available, record open/decode/first-preview/interactive-update/full-render/export latency, peak RAM/VRAM, CPU/GPU utilization, cache hit rate and cancellation latency. Include 40–60 MP sources and cold/warm cache runs.
