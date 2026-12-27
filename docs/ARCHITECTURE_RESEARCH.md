# Architecture research

Research snapshot: 2026-12-27. This is a design comparison, not a code audit of the upstream repositories. No upstream source has been copied into NewDay.

| Project | Useful engineering ideas | Limitations / license implications |
|---|---|---|
| darktable | Pixelpipe, per-module state, backwards ROI propagation, cumulative hashes, cache reuse, CPU/OpenCL paths | GPL-3.0; study concepts, do not transplant code without a deliberate GPL decision |
| RawTherapee | Deep RAW development controls, demosaic choices, camera-specific handling, high-quality processing | GPL-3.0; excellent quality reference, not a drop-in permissively licensed engine |
| ART | RawTherapee-derived RAW workflow with a simplified user experience | GPL-3.0; derivative lineage makes code reuse inappropriate for a permissive core |
| vkdt | General multi-input/multi-output DAG, Vulkan textures, GPU-oriented execution and full-window color management | Primarily BSD-2-Clause, but upstream explicitly marks some files GPL-3.0; file-by-file license review is mandatory |
| PhotoFlow | Non-destructive layer/filter workflow, float pixel formats, VIPS demand-driven/tiled processing and cache reuse | GPL-3.0-or-later code is present; VIPS and bundled dependencies have their own licenses. Do not copy implementation into the core |
| RapidRAW | Rust/Tauri, rawler, wgpu/WGSL, GPU-resident editing and sidecar workflow | AGPL-3.0; useful architectural reference, not a source-code dependency for NewDay without license review |

## Candidate components

| Component | Role | Decision |
|---|---|---|
| LibRaw | RAW container decoding, sensor samples, metadata, embedded previews | Primary decoder candidate behind an adapter; LGPL-2.1 or CDDL-1.0 options require packaging/legal review |
| rawler | Native Rust RAW decoder candidate, also used by vkdt as an optional input path | LGPL-2.1; project documentation says Windows is not officially supported and its Windows release is untested. Benchmark before selection |
| RawSpeed | Fast RAW decoding component used in established RAW workflows | Evaluate as a decoder component; inspect exact license and camera support for pinned revision |
| Little CMS (lcms2) | ICC color management transforms | Preferred ICC CMM candidate; MIT |
| wgpu / WGSL | Cross-vendor GPU abstraction and kernels | Preferred initial GPU API candidate; pin versions and test D3D12/Vulkan backends on Windows |
| CPU scalar/SIMD | Deterministic reference and fallback | Mandatory; must not silently change color or operation semantics |

## Verified license notes\n\n- RawTherapee and ART are GPL-3.0 projects; ART is a RawTherapee derivative.\n- RapidRAW is AGPL-3.0.\n- vkdt describes its main code as BSD-2-Clause but warns that selected files contain GPL-3.0 code.\n- PhotoFlow contains GPL-3.0-or-later source.\n- LibRaw offers LGPL-2.1 or CDDL-1.0 licensing choices.\n- rawler/dnglab is LGPL-2.1; the upstream project describes Windows support as unofficial/untested.\n- Little CMS is MIT.\n\nThese are repository-level research notes, not a substitute for a pinned dependency's full license and notice audit.\n\n## Architectural conclusions

1. Borrow the *ideas* of darktable's cache/ROI model and vkdt's GPU-resident DAG, not their source code.
2. Keep the RAW decoder replaceable. A decoder extracts sensor samples and metadata; it does not define the artistic rendering pipeline.
3. Separate camera characterization (DCP or matrix/forward matrix plus illuminant interpolation) from ICC display/output transforms.
4. Define working image data in scene-linear floating point and attach an explicit color context.
5. Require cache keys to include algorithm versions and profile identity, not merely slider values.
6. Treat CPU/GPU parity as a release criterion, not an optional optimization detail.

## Open research items

- Verify current upstream licenses and exact versions at dependency pin time.
- Compare rawler, LibRaw and RawSpeed on a licensed Nikon D850 14-bit NEF corpus, including lossless-compressed and uncompressed files.
- Compare demosaic/detail/noise behavior against RawTherapee, darktable and ART using matched color profiles and tone curves.
- Evaluate PhotoFlow's current maintenance and VIPS integration from its authoritative repository before selecting any component.
- Measure GPU memory residency and transfer costs on supported Windows hardware.
