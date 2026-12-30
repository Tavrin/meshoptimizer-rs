# Rust asset pipeline benchmarks

Compare four pairs of published crates on generated data, or start with a runnable [Bevy mesh](integrations/examples/bevy.rs), [glTF primitive](integrations/examples/gltf.rs) or [BC7 mip chain](integrations/examples/asset_pipeline.rs). See the [example commands](integrations/README.md).

[Measured results](RESULTS.md) · [126 raw observations](samples.csv) · [Rust source](src/main.rs) · [Pinned dependencies](Cargo.toml)

## What the sample shows

- Both terrain simplifiers produced 4,608 triangles and the same sampled errors to eight decimal places. Their timing ranges overlap. The two heightfield rasterizers also finished close together.
- For the 97,981-byte ASCII scene, `ufbx` took 0.639 ms at the median and `fbx-rs` took 6.235 ms. Both returned the expected mesh, vertex and face counts.
- On opaque blocks at the fast settings, `texture-compressor` took 1.907 ms versus 10.814 ms for `intel_tex_2`. The latter had lower decoded error. On varying alpha, the fastest settings changed 155 and 108 threshold decisions respectively. Check both speed and fidelity when choosing an encoder.

## Reproduce the comparison

Run from this directory. The sample used Linux x86-64 on an AMD Ryzen 9 7945HX, Rust 1.100.0, Cargo's release profile, one compiler job and one Rayon worker. Other work shared the host. Use a native C/C++ toolchain for the bindings and a target supported by the packaged ISPC kernels.

```sh
cargo fetch --locked
CARGO_BUILD_JOBS=1 RAYON_NUM_THREADS=1 cargo run --locked --offline --release -p rust-asset-benchmarks > local.csv
python3 summarize.py < local.csv
```

The driver generates inputs in memory. Each pair has an untimed warm-up followed by nine observations per crate with alternating order. Each timing covers one call through return, including allocations inside the call. Input generation and input layout conversion, output inspection, decoding and freeing the returned object happen outside the timer. The two sides use their normal public APIs. Results include all observations. The Python script rejects incomplete runs and changes in the reported output metrics. To regenerate the checked-in table, run `python3 summarize.py < samples.csv`.

## How to read each workload

| Workload | Packages and operation | Output checks |
|---|---|---|
| Terrain | [meshoptimizer-rs 0.2.20](https://crates.io/crates/meshoptimizer-rs/0.2.20) and [meshopt 0.7.0](https://crates.io/crates/meshopt/0.7.0) simplify the same 96 × 96 quad grid with default flags and relative error 1.0. The target is 25% of the input triangles. | Triangle count and symmetric sampled nearest-surface RMS and maximum in grid units, using the same `measure_lod_quality` defaults. The sampled maximum can miss the true maximum. |
| Rasterization | [navmesh-rs 0.2.6](https://crates.io/crates/navmesh-rs/0.2.6) and [rerecast 1.0.0](https://crates.io/crates/rerecast/1.0.0) allocate a 128 × 128 heightfield and rasterize 8,192 walkable triangles. Cell size 0.5, height 0.125, merge threshold 1. | Walkable spans for the former and occupied span records for the latter. All input triangles are walkable. This isolates one stage of navigation baking. Route latency and path validity need separate tests. |
| ASCII FBX | [fbx-rs 0.1.4](https://crates.io/crates/fbx-rs/0.1.4) and [ufbx 0.11.5](https://crates.io/crates/ufbx/0.11.5) load the same generated FBX 7.4 mesh from memory with default options. | Face count, vertex count and input bytes. Both produce a single mesh. Defaults can perform different amounts of conversion work. This scene has no materials, animation or skinning. |
| BC7 | [texture-compressor 0.2.4](https://crates.io/crates/texture-compressor/0.2.4) Fast and Quality, paired with [intel_tex_2 0.5.0](https://crates.io/crates/intel_tex_2/0.5.0) opaque or alpha Fast and Slow. Each encodes a procedural 128 × 128 RGBA8 image. | Bytes, decoded RGBA RMSE in 0–255 units and texels crossing alpha 128 in either direction. [bcdec_rs 0.2.1](https://crates.io/crates/bcdec_rs/0.2.1) decodes both. Presets differ in search effort. The alpha count is per texel before filtering. |

These small fixtures are useful for reproducing a specific result. They do not establish format parity or speed on a particular game or production asset. The dependency lock targets published versions throughout, including when run from a newer checkout.
