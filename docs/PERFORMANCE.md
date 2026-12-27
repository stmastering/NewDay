# Performance engineering

## Rendering tiers

Thumbnail, preview, interactive, viewport, full-resolution and export are separate quality/size requests. A parameter drag should schedule the newest interactive generation and cancel or discard stale generations.

## Graph and cache

Cache keys must include source fingerprint, node identity, canonical parameters, algorithm version, upstream fingerprint, ROI, scale, quality and color context. A parameter change invalidates only downstream dependents. Independent branches can share upstream results.

## Memory and GPU

Prefer GPU-resident intermediate textures when a GPU backend is active. Transfers are explicit graph boundaries, not incidental behavior. The CPU path remains a correctness reference and fallback. Resource lifetime, device loss, VRAM budgets, tile sizes and eviction need explicit policies.

## Measurement protocol

No performance claims are made yet. Once representative hardware and images are available, record open/decode/first-preview/interactive-update/full-render/export latency, peak RAM/VRAM, CPU/GPU utilization, cache hit rate and cancellation latency. Include 40–60 MP sources and cold/warm cache runs.


## CPU scheduler

The core scheduler uses a fixed worker pool and orders queued work by Preview, Interactive, Export, then Background priority; tasks of equal priority are FIFO. Cancellation is cooperative: queued tasks are skipped, and running operations must check their token between bounded units of work. A task closure owns its captured buffers/handles until it exits, so cancelling a running task cannot free resources still in use. Dropping the scheduler requests cancellation for both queued and active tasks, then joins workers; a non-cooperative running task can therefore delay shutdown. Panics are contained at the task boundary and reported to the job handle instead of terminating the worker.

The scheduler does not yet impose a global memory budget, deduplicate equivalent in-flight graph nodes, or preempt a running CPU kernel. Tile operations should therefore use bounded allocations and check cancellation at tile/row boundaries. Interactive generation IDs and graph/cache integration remain application-level work.
