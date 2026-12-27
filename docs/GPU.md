# GPU backend

## Current contract layer

The core crate defines a backend-neutral `gpu` module with adapter identity, negotiated capabilities, validated storage-buffer limits, explicit float pixel formats and row strides, allocation descriptors, immutable readback ownership, and a `GpuBackend` execution boundary.

This layer does not create a device, select an adapter, compile shaders, or move data implicitly. A concrete backend owns native resources and reports device-loss and submission failures through `GpuError`.

## Resource and transfer policy

- GPU allocations have backend-owned IDs and are associated with one adapter.
- Storage allocations must satisfy both the maximum buffer size and maximum storage-buffer binding size.
- Row padding is explicit in the allocation layout. Readback payloads are tightly packed at the graph boundary and validated against dimensions and format.
- CPU readback is explicit. Graph execution should keep intermediates GPU-resident until a CPU consumer, export, or validation boundary requires transfer.
- Device loss invalidates backend resources. The graph must discard stale handles and resubmit work to CPU or a replacement device.

## Planned wgpu implementation

The next implementation stage is a concrete wgpu adapter: enumerate adapters, request a device with negotiated limits, allocate storage buffers, upload and read back tile payloads, and run a minimal compute kernel. Adapter selection and device creation remain fallible so systems without a suitable GPU retain the CPU path.

## CPU/GPU parity

CPU remains the reference implementation. Compute kernels should use defined input/output layouts and deterministic per-pixel operations where possible. Parity tests compare representative finite scene-linear values with operation-specific tolerances, including values below zero and above one to detect accidental clipping. Tests should use a software adapter when CI supports one and skip only hardware execution when no compatible adapter exists. Layout, limit validation, and byte-accounting tests remain hardware-independent.
