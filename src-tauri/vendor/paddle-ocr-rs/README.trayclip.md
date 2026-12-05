# Dependency Compatibility Patch

Source: paddle-ocr-rs 0.6.1 from crates.io.
Upstream: https://github.com/mg-chao/paddle-ocr-rs
License: Apache-2.0, retained in LICENSE.

Cargo configuration disables image/default directly and via imageproc/default,
retaining imageproc/rayon. TrayClip selects its supported decoders explicitly.
ort is pinned to 2.0.0-rc.15 and ndarray is aligned to 0.17.

Source changes are limited to ort API compatibility: base_net.rs shares one
explicit environment (with telemetry disabled), converts recoverable builder
errors and uses input accessors; crnn_net.rs adapts metadata lookup to Option.
Preprocessing, model selection and recognition parameters remain upstream code.

This local patch can be removed when upstream exposes equivalent feature
control and supports the pinned ort API. Do not change OCR implementation here
for application behavior.

The runtime update belongs to the new trayclip-ocr 0.1.1 engine release, not a
replacement of published 0.1.0 assets. Run Release OCR Engine, review all four
platform archives and manifests, and publish the ocr-v0.1.1 prerelease first.
Only then update config/ocr-engine.json with the published version, tag and
actual manifest hashes. The next TrayClip application release can embed that
pin; existing applications keep using their pinned engine and models.
Until the new pin is ready, the application release guard intentionally rejects
the mismatch between the helper source version and the old pin.

Release readiness is not yet verified: ort-sys rc.15's prebuilt distribution
table has no Intel macOS target, and the default x86_64 binaries require AVX2.
The license collector still references the old ONNX Runtime/DirectML versions
and must be reconciled with the actual libraries before packaging for release.
