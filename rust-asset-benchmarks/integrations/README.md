# Rust asset pipeline examples

Each program builds its own fixture and checks the result. Run these commands from this directory on a machine with stable Rust and Cargo.

| Example | What to reuse |
|---|---|
| [Bevy](examples/bevy.rs) | Read `Mesh::ATTRIBUTE_POSITION`, handle both `Indices` widths and install the simplified indices. The remaining vertex attributes stay in place. |
| [glTF](examples/gltf.rs) | Read a glTF 2.0 indexed triangle primitive with a separate buffer. Optimize the post-transform vertex cache without reordering positions. |
| [BC7 asset pipeline](examples/asset_pipeline.rs) | Encode a linear RGBA8 texture and its mip chain. Record byte offsets for GPU upload. |

```sh
cargo run --locked -p asset-recipes --example gltf
cargo run --locked -p asset-recipes --example asset_pipeline
cargo run --locked -p asset-recipes --features bevy --example bevy
```

Expect two glTF triangles, four BC7 levels totaling 112 bytes, and a Bevy mesh reduced from four triangles to two. The optional Bevy build uses `bevy_mesh` and `bevy_asset` 0.20.1 and runs headlessly.

To write the BC7 payload, append `-- path/to/new-file.bc7`. The command refuses to overwrite an existing file. This is a raw block stream with no container header. The box filter here assumes linear opaque input. Use color-space-aware filtering and a separate alpha coverage policy for cutouts.

The glTF example supplies one known buffer from memory. Real loaders should resolve each buffer independently and check the primitive mode. Use the [benchmark suite](../README.md) to compare performance on larger generated inputs.
