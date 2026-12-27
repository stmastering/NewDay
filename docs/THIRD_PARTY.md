# Third-party components and model provenance

This file is the dependency decision register. A component listed as a candidate is
not yet integrated or redistributed by NewDay.

## Project policy

NewDay is currently intended to be non-commercial. This does not waive copyright or
license obligations. Before adding code, data, model weights or other assets, record:

- exact upstream project, version and immutable source revision;
- SPDX license identifier and the exact license text;
- whether the component is linked, dynamically loaded, modified or copied;
- source-offer, notice, attribution and redistribution obligations;
- model/data terms separately from the software license;
- Windows build status and transitive dependency licenses.

Do not infer model-weight terms from the source-code license. Do not copy assets with
unclear provenance. Keep upstream changes isolated behind narrow adapters.

## Evaluated candidates

| Component | Candidate version | License | Status / constraint |
|---|---:|---|---|
| rawler | 0.8.0 | LGPL-2.1 | Preferred first pure-Rust RAW-decoder candidate; requires Rust 1.89. DNG Lab's published camera matrix lists Nikon D850 12-bit and 14-bit as supported. Optional `rawler-decoder` feature now integrates the sensor-only API; verify real NEF variants and metadata semantics using fixtures. |
| LibRaw | To be pinned | LGPL-2.1 OR CDDL-1.0 | Alternative decoder/reference for differential testing; native build and packaging costs need evaluation. |
| Little CMS | To be pinned | MIT | Preferred ICC color-management engine behind a narrow adapter. |
| wgpu | To be pinned | MIT OR Apache-2.0 | Candidate GPU abstraction after CPU reference behavior and parity tests exist. |

## Model and profile assets

No external neural model, model weights, DCP camera profile, ICC profile or sample
photograph has been bundled yet. Each future asset needs its own provenance record,
including upstream URL, version/hash, license/terms and redistribution status.
Camera DCP profiles and monitor/output ICC profiles must not be conflated.

## Decision rule

Prefer correctness, reproducibility, supported camera coverage and maintainability
over minimizing dependency count. A copyleft dependency is acceptable for this
non-commercial project if its obligations can be met and documented.
