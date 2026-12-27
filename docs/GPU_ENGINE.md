# GPU engine design

## Direction

The first GPU backend candidate is wgpu with WGSL kernels. It offers a single Rust-facing API with Windows D3D12 and Vulkan backend options. This is a target decision, not an implemented renderer.

## Execution model

- Keep graph scheduling and resource lifetime in Rust.
- Represent large image intermediates as GPU textures or storage buffers, not UI-owned pixel arrays.
- Upload source tiles once per generation where possible; keep intermediate nodes resident until their last consumer completes.
- Make readback explicit and limited to display, analysis and export boundaries.
- Allow fan-out: preview, histogram and secondary outputs may consume the same upstream result.
- Track device limits, texture formats, allocation budget and device-loss state.
- Use tile/ROI execution for operations that cannot fit a full-resolution working set.

## CPU parity

CPU scalar processing is the reference implementation. A GPU kernel must pass shared test vectors for numerical behavior, clipping, alpha handling and color context. Unsupported GPU formats or device loss must fall back explicitly; the selected backend is observable in diagnostics.

## Deferred

No wgpu dependency, shader, VRAM allocator or GPU scheduler has been added yet. Before integration, benchmark D3D12 and Vulkan on Windows, validate f16/f32 storage support, and define precision tolerances for each operation.
