# GPU backend

## Current contract layer

The core crate defines a backend-neutral `gpu` module. It describes adapter identity and capabilities, checked storage-buffer sizes, explicit float pixel formats and row strides, allocation descriptors, immutable readback ownership, and a `GpuBackend` execution boundary.

This layer deliberately does not create a device, select an adapter, compile shaders, or silently move data between CPU and GPU. A concrete backend must implement those operations and report device loss and submission failures through `GpuError`.

## Resource and transfer policy

- GPU allocations are identified by backend-owned `GpuBufferId` values and carry an adapter identity.
- Storage allocations must satisfy both the maximum buffer size and maximum storage-buffer binding size.
- Row padding is explicit in the allocation layout. Readback payloads are tightly packed at the graph boundary and validated against the declared dimensions and format.
- CPU readback is an explicit operation. Graph execution should keep intermediates GPU-resident until a CPU consumer, export, or validation boundary requires transfer.
- Device loss invalidates backend resources. The scheduler/graph layer must discard stale handles and resubmit work to CPU or a replacement device.

## Planned wgpu implementation

The next implementation stage is a concrete wgpu adapter: enumerate adapters, request a device with negotiated limits, allocate storage buffers, upload and read back tile payloads, and run a minimal compute kernel. Adapter selection and device creation must remain fallible so systems without a suitable GPU keep the CPU path.

## CPU/GPU parity

CPU remains the reference implementation. Compute kernels should use defined input/output layouts and deterministic per-pixel operations where possible. Parity tests compare representative finite scene-linear values with operation-specific tolerances; they must include values below zero and above one to detect accidental clipping. Tests should run against a software adapter when CI supports one, and skip only the hardware execution layer when no compatible adapter is available. Layout, limit validation, and byte-accounting tests remain hardware-independent.
