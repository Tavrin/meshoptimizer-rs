# Changelog

[0.2.21]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.20...v0.2.21
[0.2.20]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.19...v0.2.20
[0.2.19]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.18...v0.2.19
[0.2.18]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.17...v0.2.18
[0.2.17]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.16...v0.2.17
[0.2.16]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.15...v0.2.16
[0.2.15]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.14...v0.2.15

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.21] - 2026-12-31

### Added

- Simplify closed, consistently wound indexed meshes with `simplify_closed`.
  It keeps existing endpoints, checks vertex links and local orientation,
  and reports the achieved count and stop reason. Use
  `simplify_closed_with_kernel` with a known interior point for star-shaped
  shells. Existing render simplification calls keep their behavior.
- Enable the optional `intersection-guard` feature for
  `simplify_closed_guarded`, which checks triangle contacts on the input
  and during reduction. Use `simplify_solid` for per-shell volume budgets,
  vertex travel limits, feature locks and freezing existing contacts.
- Measure walls and clearances with `suggest_span_probes` and `measure_spans`.
  Use `simplify_solid_with_probes` to enforce selected width ranges.
- Audit intersections using `repair_closed_intersections` with zero flips.
  Try bounded diagonal flips or opt into vertex motion with
  `repair_closed_with_relocation`. Check the remaining pair count.
- Close uneven boundaries with `close_scan_holes`. Rebuild non-manifold
  scans with `reconstruct_scan` and explicit removal and opening limits.
  Use `reconstruct_scan_with_detail` to recover source faces and measure
  deviation. Keep landmarks, extents and component connectivity with
  `reconstruct_scan_preserving`. For fragments of one known object,
  `reconstruct_fragmented_scan` can join open rims and recover missing tips.
- Run the `solid_probes`, `repair_contacts`, `reconstruct_scan`, `guard_stl`
  and `manufacturing_playground` examples. The last generates an offline
  browser comparison. The README includes glTF, render LOD and topology
  examples.

### Performance

- On [24 manufacturing parts](docs/PERFORMANCE.md#paired-runs-on-24-manufacturing-parts),
  the final contact tree used 14.1–14.6% less CPU time for guarded reduction
  and 43.8% less for audits than the preceding development build. Work
  counts can change at fixed workspace limits.

## [0.2.20] - 2026-11-21

### Added

- Add instance root-cut helpers and MDAG 2 reader page priority bounds. A
  runtime can select the root cut from resident metadata without testing
  individual groups, and conservatively rule out pages using bounds that
  cover every group on the page.

### Changed

- Sample step deviation independently in MDAG 2 builds. Regular steps keep
  the quadric estimate as a floor. Sloppy steps rely on sampling because the
  grid estimate can saturate coarse ancestors. The original-source error
  pass and monotone inheritance are retained.
  `v2::build` keeps partial steps that miss `simplify_threshold` while strictly
  removing triangles; these can repeat to release boundary locks through
  repartitioning. Remaining geometry is pinned at the format depth limit.
  Builder revision 10 invalidates cook keys and omits the legacy sloppy-error
  multiplier and edge-error cap from measured build keys.
  Parent partitions grow to accommodate two largest replacement regions,
  allowing partial regions to merge and release shared boundary locks instead
  of becoming isolated pinned groups.
- Add `clusterlod::v2::health` and `health_from_reader`: a structural cooker
  report over a built DAG or an opened MDAG 2 with per-depth group, triangle,
  pinned, sloppy and partial counts and error min/median/max, linked
  equal-error chains and pinned groups with their reasons, and a documented
  pass/fail rule (`docs/DAG_FORMAT.md`, "Structural build health gate").
  `build_with_diagnostics` collects group error terms and acceptance reasons
  for `health_with_diagnostics`. The chain test accounts for all distinct child
  groups and the container's quantization displacement. Root inference checks
  topology, and unsupported chain lengths return `InvalidParameter`.
  `GroupDiagnostics::error_measured` marks stored errors that an unfloored
  original-source geometric sample reaches, or that a measured child passes up
  unchanged; the step deviation, quadric floor, normal-loss price and additive
  margin never mark it. With diagnostics, a chain whose coarsest group is
  measured is reported with `EqualErrorChain::measured` and does not fail;
  `health_with_diagnostics` returns `InvalidTopology` for a measured group
  whose stored error is none of its own step, source or inherited terms.
  Reports without diagnostics, including container reports, fail every chain.
  A container cannot reproduce the exemption, so the cook gate runs on
  `health_with_diagnostics` at build time and the cooker stores the verdict and
  report with the cache entry; a cache hit reuses it. Builder output is
  unchanged.

- Price sampled interpolated-normal loss in MDAG 2 original-source group errors,
  using a local-edge normal-chord displacement and monotone inheritance. The new
  `BuildMesh::normal_error_weight` defaults to 0; zero disables it and absent
  normals leave geometry unchanged. Builder revision 8 binds the weight in cook
  keys. Legacy builders and container layouts are unchanged.
- Calibrate MDAG 2 sampled maxima above error floors already retained by the caller,
  preserving all samples and output bytes while avoiding queries that cannot raise stored errors.
- Add `clusterlod::v2::suggested_limits` with checked empirical storage/work budgets,
  calibrated on five meshes through 871,414 source triangles. This is a starting
  budget, not a triangle-count guarantee.
- The MDAG 2 builder partitions whole replacement regions using their cluster counts as
  weights, preserving sibling ownership without moving clusters after partitioning. Builder
  revision 6 invalidates cook keys; the container layout and legacy builder stay compatible.
  The sampled original-source, single-step and inherited error floors are retained. Qualification
  results and remaining performance limits are recorded in `parity/vg-bench/RESULTS.md`.

## [0.2.19] - 2026-11-06

Offline support for streamed, Nanite-style cluster rendering. Everything here is additive: the
existing `clusterlod` API and the MDAG 1 format produce the same output as 0.2.18.

### Added

- `clusterlod::v2::build` (not in C++ meshoptimizer) builds a cluster DAG for streaming. Each group's
  error bounds the sampled deviation from the original source geometry it replaces, so a pixel
  threshold means what it says: measured over claimed error had a median of 0.91 to 1.00 on the five
  benchmark meshes. It keeps material slots apart, takes normals as attributes, and can pin groups
  whose alpha coverage would change (`AlphaCoverage`). Output is identical at any thread count.
- `clusterlod::dag_format::v2` (not in C++ meshoptimizer) is MDAG 2, a chunked container for streaming cluster-LOD runtimes, specified in the MDAG 2 section of `docs/DAG_FORMAT.md`. MDAG 1 is unchanged. `v2::write` (`clusterlod` feature) stores groups coarse-first, packs clusters into quantised pages of `clusterlod::page` (capacity counts the memory form; a group that fits a page is not split), pins every parentless group plus coarse pages within a root budget, records per-page dependencies (always smaller page indices), builds the culling hierarchy, grows group spheres to contain decoded vertices, applies `cut::enforce_monotonic` and adds the grid's `max_displacement` to group errors; `WriteReport` gives the pinned bytes and the stuck-group count. Page capacity, clusters per page and the per-cluster vertex and triangle limits are writer parameters recorded in the header (`Reader::page_limits`); the resident prefix and each page's disk form are at most 128 MiB (`MAX_BUFFER_VIEW_BYTES`); group and node spheres and errors and a per-cluster culling sphere (`CSPH`, `Reader::cluster_sphere`) are resident, so culling works while pages are absent. Each cluster's refined group is resident too (`CREF`, `Reader::cluster_refined`), so `v2::Reader::open` recomputes and checks every parent count and page dependency list and the monotonicity of every parent link without reading pages: any page set it accepts that holds the pinned pages and is closed under dependencies is a valid residency set. `v2::resident_len` reads the resident length from the 64-byte header, `v2::Reader::open` validates the resident prefix without reading pages (work `O(n log n)` in the prefix length), `Reader::transcode_page` validates one page against it (work linear in the page size), and `Reader::read_all` validates a whole file (scratch linear in the file length). Unknown optional chunks are skipped (tags `NAAB`, `FARF` and `SRCI` are reserved); unknown required chunks are `Unsupported`. `v2::xxh64`/`v2::Xxh64` implement XXH64 in the crate for page and resident hashes (the resident hash, `v2::prefix_hash`, covers the header too), and `v2::build_key` hashes `BUILDER_REVISION`, the builder configuration, the writer settings, the input mesh, vertex flags, attributes, attribute weights and the protect mask so a cooker can test its cache before building.
- Cut refinement now clamps each group's threshold decision by all parent decisions, preventing floating-point perspective rounding from drawing two generations of one region. `select_cut`, `select_error_cut` and `refine_sequential` use the same ancestor clamp; GPU traversal requirements and a far-camera MDAG 2 regression are documented. No format or builder-output changes.
- `clusterlod::cut` (not in C++ meshoptimizer, `clusterlod` feature) is a reference for choosing clusters from the flat group and cluster tables: `select_cut` draws the clusters for a camera, a pixel threshold (or `Threshold::Finest`) and an optional resident-group set; `refine_sequential` reaches the same set by refining from the parentless groups and returns `CutError::Incomplete` when the resident set is not closed under parents; `select_error_cut` is the camera-independent cut at a fixed group error; `projected_error` is the pixel formula (perspective and orthographic, with an instance scale) and `max_scale` a conservative largest singular value of a 3x3 transform. `check_monotonic` reports the first parent whose error is below a child's or whose sphere does not contain the child's (evaluated in upward-rounded `f64`, so a one-ulp miss is caught); `enforce_monotonic` raises parent errors and grows radii so a DAG built with `simplify_error_merge_previous` below one passes. `group_parents` lists each group's parent groups. Builder output is unchanged. The rules are in the new runtime section of `docs/DAG_FORMAT.md`.
- `clusterlod::page` (not in C++ meshoptimizer, no Cargo feature) defines quantised cluster pages for streaming runtimes, specified in `docs/PAGE_FORMAT.md`. `QuantGrid` is a power-of-two position grid (`new`, `from_bounds`, `from_max_error`); `QuantGrid::snap_positions` snaps a mesh before the DAG build so shared positions decode to identical bits, and `max_displacement` is the error to add to every group error. `encode_page` writes the memory form: 32-bit words with a 64-byte descriptor per cluster, bit-packed grid-relative positions, byte-packed triangles, a tight sphere containing every decoded vertex and a normal cone. `PageView` validates a page and decodes positions, grid coordinates and triangles. `encode_disk_page` writes the disk form (`DiskCodec::None`, or `DiskCodec::Compressed` with positions through the vertex codec and triangles through the meshlet codec), and `transcode_page` validates a disk page and writes its memory form into a caller buffer without heap allocation. `docs/page_decode.wgsl` is a reference WebGPU decoder that uses only 32-bit operations, with byte-exact test vectors in `docs/page_vectors.txt`.
- `clusterlod::attributes` defines per-vertex attribute channels for pages (octahedral normals and
  tangents, ranged UVs, half floats, unorm colours, raw floats), each with a stated decode error bound,
  plus per-cluster material ranges. `docs/page_decode.wgsl` is a reference GPU decoder using 32-bit
  operations only, so it does not need 64-bit atomics on WebGPU. It has been validated, not yet run on a GPU.
- Optional `FARF` record: when an impostor replaces the coarsest level, using the same test as clusters.
  Coarsest-level fallback extraction reports its quality with `measure_lod_quality`.

Benchmark against a reference meshlet builder, including goals not yet met, is in
`parity/0219-qualify/REPORT.md`.


## [0.2.18] - 2026-11-04

### Added



- `trim_alpha_cards` and `trim_alpha_cards_generic` (not in C++ meshoptimizer, no Cargo feature) replace each alpha-tested card with a convex polygon of at most `CardTrimOptions::max_vertices` vertices (3 to 16) that contains every texel with alpha at or above the threshold, padded for bilinear sampling by default, and stays inside the card. Planar cards with attributes linear in UV become one fan; other cards are clipped per source triangle with watertight shared edges. Cards without visible texels are removed. `AlphaMask` reads packed or strided 8-bit alpha with clamp or repeat wrapping, and `CardTrimReport` gives card counts and texture-space area before and after. On four CC0 Poly Haven plants, quad cards lost 2-16% of their transparent area at budget 4, 27-50% at 6 and 31-55% at 8.
- `bake_impostor` and `bake_impostor_generic` (not in C++ meshoptimizer, no Cargo feature) bake an octahedral impostor atlas on the CPU: `N x N` orthographic views over the hemisphere or the full sphere (`ImpostorGrid`, `ImpostorLayout`), each with RGBA8 albedo and conservative coverage alpha plus RGBA8 normal and depth. Input is a triangle mesh with optional normals and white, per-vertex or texture-callback colour; alpha-tested fragments below `alpha_cutoff` are discarded. `ImpostorLayout::encode`/`decode`, `ImpostorGrid::blend` (three views and barycentric weights for a direction) and `ImpostorGrid::view_frame` give the runtime mapping. `impostor_switch_distance` recommends the distance beyond which texel and view-blend errors project below a pixel tolerance. Output is bit-identical across platforms. On three CC0 Poly Haven plants (2k-157k triangles), a bake on one CPU core took 0.10-0.40 s at 8 x 8 views of 128 px (a 1024² atlas, 8 MiB) and 0.99-1.98 s at 12 x 12 views of 256 px (3072², 72 MiB). Novel views reconstructed from three blended views matched direct renders with a mask IoU of 0.57-0.74 at 8 x 8 and 0.69-0.84 at 12 x 12 for the fern and the fir.

- `ImpostorAtlas::reconstruct_texel` and `reconstruct_view`, with `ImpostorReconstruct` (not in C++ meshoptimizer, no Cargo feature), are a CPU reference for the impostor shader: each of the three blended views is sampled at a parallax-corrected point, found by sliding the ray's card point to the depth the view stores, as in Brucks' octahedral impostors, and the taps are blended with `ImpostorGrid::blend` weights in alpha-premultiplied form. `reconstruct_view` writes into a caller buffer without allocating. Against direct renders at 8 x 8 views, mask IoU on three CC0 plants rose from 0.74 / 0.60 / 0.45 (plain blend) to 0.83 / 0.73 / 0.67 with the default three steps, and at 12 x 12 from 0.84 / 0.72 / 0.55 to 0.90 / 0.81 / 0.74.
- `CardTrimOptions::vertex_cost` (default 0, unchanged output) stops adding polygon vertices that remove less transparent area than the given cost in mask texels² per vertex: a card takes the vertex count minimizing polygon area plus cost times count. `TrimmedCards::card_vertices` (also on `TrimmedCardsGeneric`) reports the vertex count per card. On quad cards at budget 8, a cost of 100 texels² kept 90% of the removed area of a 49k-card fir with 37% fewer triangles, and a cost of 300 kept 99% on a shrub with 17% fewer.

## [0.2.17] - 2026-11-03

### Added

All items except the last are opt-in and not in C++ meshoptimizer.

- `measure_lod_quality` and `measure_lod_chain_quality` measure sampled surface distance and shading-normal angle between a source mesh and simplified levels. `LodCamera::switch_distance` converts a deviation into the minimum camera depth for a pixel tolerance. Maxima are sampled estimates. `simplify` and `build_lod_chain` are unchanged.
- `remove_hidden_triangles` and its `_into` and `_generic` forms drop triangles that no tested view sees, with exact-duplicate removal, a report of removed counts, and `Limits` metering. Views are 26 orthographic directions by default, caller camera points, or a bounding box. Finite samples do not prove continuous invisibility.
- `clusterlod::dag_format` (no Cargo feature): `write` serializes the prefixes returned by `build_dag_into` into MDAG 1 files with independently decodable geometry pages (default 128 KiB). `Reader::read` validates tables, refinement links and geometry, and `decode_page` decodes one fetched page. The layout is in `docs/DAG_FORMAT.md`.
- `simplify_character` and `build_character_lod_chain` simplify skinned and morphed meshes with exact bone-weight importance channels, full blend-target position metrics, and LOD quality reports in bind, blend-target and supplied linear-skinning poses. Rigs and morph sets above 32 channels are retained within workspace limits. `no_std` is supported without new features.
- `CharacterOptions::best_of` builds the plain and the character candidate for each chain level and keeps the one with the lower worst sampled pose deviation, then fewer triangles, then plain. `CharacterLodChain::selections` records both scores and the winner per level. `CharacterInputs::sample_poses` adds pre-evaluated poses for authored animation comparisons.
- `_generic` functions and width-aware methods accept `u16` or `u32` indices through the sealed `Index` trait (143 entry points). Narrowing is checked and returns `Error::IndexOverflow`. Width-aware input and result types have a `Generic` suffix; existing names keep their u32 signatures.
- `process_mesh` runs sanitation, full-record welding, optional repair, static or skinned LODs, cache, overdraw and fetch optimization, LOD quality measurement, and optional meshlets, cluster LOD and codecs in one call with stage errors and a combined report.
- `codec::VertexBufferDecoder` and `codec::IndexBufferDecoder` decode vertex buffers and triangle indices from chunked input into chunked output with fixed storage. The header and trailer, or the codes and codebook, are supplied first. Errors are sticky and identical to the one-shot decoders, and `finish` validates the end of the stream. `Status` and `Progress` are shared with `IndexSequenceDecoder`.
- `split_non_manifold_vertices` copies full records for disconnected face fans. `stitch_cracks` merges boundary pairs and subdivides T-junctions, with counts of refused candidates. Both have u32 and `_generic` forms and optional `process_mesh` stages.
- `parallel::encode_vertex_buffer_parallel`, `parallel::decode_vertex_buffer_parallel` and `parallel::build_meshlets_spatial_parallel` (`_generic` for u16/u32) run one large vertex buffer or one spatial meshlet build on the current Rayon pool (`parallel` feature). Output is byte-identical to the serial functions for any pool size. Decoding stays serial below four workers or 48 MiB of output (32 MiB for strides of 8 or less). The scan and flex meshlet builders and the index codecs stay serial.
- Vertex decoding selects an AVX-512 VBMI/VBMI2 kernel at run time on x86-64 CPUs that report AVX-512 F, BW, VL, VBMI and VBMI2 (`simd` feature). A differential run of 318,608 cases across the Scalar, SSE2, SSSE3, SSE4.1, AVX2 and AVX-512 levels found no difference from C++ 1.3 on successful decodes. wasm32 simd128 vertex decoding now selects a constant-width kernel from each header code.

### Performance

Instruction counts on three real meshes, geometric mean of per-mesh ratios (0.2.17 / comparison), median of three samples per case. Scalar and default builds are each compared with the matching C++ 1.3 build. "Scalar and default" means both builds have the listed ratios. Corpus ratios are in `docs/PERFORMANCE.md`.

- `optimize_vertex_cache` and its variants (scalar and default): 0.566× vs 0.2.16; 0.706× vs C++ 1.3. A per-position live mask skips exhausted cache entries and a fixed-width match mask merges the cache. Output and `Usage` are unchanged.
- `simplify` (scalar and default): 0.964× vs 0.2.16; 1.174× vs C++ 1.3.
- `simplify_with_attributes` (scalar and default): 0.976× vs 0.2.16; 1.118× vs C++ 1.3.
- `simplify_with_update` (scalar and default): 0.969× vs 0.2.16; 1.238× vs C++ 1.3. Collapse picking and quadric updates are charged once per pass when the pass's budget is already covered, instead of once per visited corner or vertex. Limits, errors, outputs and `Usage` are unchanged.
- `decode_vertex_buffer` (scalar): 0.934× vs 0.2.16; 1.128× vs scalar C++ 1.3.
- `decode_vertex_buffer` (default): 0.849× vs 0.2.16; 0.979× vs default C++ 1.3. The default build selects its kernel at run time; the measurement host reports AVX-512 VBMI/VBMI2.
- `decode_vertex_buffer` on wasm32 (Node, 8 inputs, wall time): geometric mean 0.92× vs 0.2.16, worst case 0.97×.
- `build_meshlets_spatial` (scalar): 0.982× vs 0.2.16; 0.955× vs scalar C++ 1.3.
- `build_meshlets_spatial` (default): 0.991× vs 0.2.16; 1.062× vs default C++ 1.3.
- `encode_vertex_buffer` (scalar and default): 0.992× vs 0.2.16; 0.545× vs C++ 1.3.
- `decode_index_buffer` (default): 0.999× vs 0.2.16; 1.024× vs default C++ 1.3.

All other functions in the release table are 1.000× vs 0.2.16 on the real meshes in both builds: `simplify_sloppy`, `simplify_prune`, `simplify_points`, `optimize_overdraw`, `optimize_vertex_fetch`, `build_meshlets`, `build_meshlets_flex`, cluster LOD, `encode_index_buffer`, `decode_index_buffer` (scalar), `remap_vertex_buffer`, `remap_index_buffer`, `compute_cluster_bounds` and `compute_meshlet_bounds`. No case is more than 1% above 0.2.16 (largest case ratio 1.0038, `encode_vertex_buffer`). Instruction counts do not establish wall-time speedups. Aarch64 timing was not measured.

### Deliberate differences from C++

- Failed vertex decoding can leave different destination prefixes from C++; successful decoded bytes and error status match the recorded x86 C++ comparisons.

Output, errors and existing APIs are unchanged; MSRV 1.88.

## [0.2.16] - 2026-10-30

### Added

- `weld_vertices`, `orient_faces` and `fill_holes` provide opt-in mesh repair with change reports and caller-buffer variants.
- `clusterlod::build_parallel` and `build_parallel_with_output` use the current Rayon pool for groups within one mesh (`parallel` + `clusterlod`). Outputs, callback order and logical usage match the serial builder; finite budgets and border dilation use serial execution.
- `codec::IndexSequenceDecoder` decodes arriving index-sequence bytes into caller buffers. Output is provisional until `finish()` validates EOF.
- Full NEON vertex decoding on AArch64 with the `simd` feature.

### Performance

Instruction-count ratios on three real meshes (0.2.16 / comparison).
Scalar vs scalar C++ 1.3 and default vs default C++ 1.3 use matching builds.
For entries marked scalar and default, both builds have the listed ratios.

- `remap_vertex_buffer` (scalar and default): 0.779× vs 0.2.15; 1.087× vs C++ 1.3.
- `remap_index_buffer` (scalar and default): 0.885× vs 0.2.15; 1.437× vs C++ 1.3.
- `simplify_with_update` (scalar and default): 0.940× vs 0.2.15; 1.203× vs C++ 1.3.
- `build_meshlets_spatial` (default): 0.937× vs 0.2.15; 1.083× vs default C++ 1.3.
- `compute_cluster_bounds` (default): 0.932× vs 0.2.15; 1.081× vs default C++ 1.3.
- `compute_meshlet_bounds` (default): 0.933× vs 0.2.15; 1.104× vs default C++ 1.3.
- `decode_vertex_buffer` (default): 0.911× vs 0.2.15; 1.145× vs default C++ 1.3.

### Deliberate differences from C++

- Failed vertex decoding can leave different destination prefixes from C++; successful decoded bytes and error status match the recorded x86 C++ comparisons.
- Rust NEON follows Rust scalar and C++ scalar on the recorded arm64 CI inputs; C++ NEON ISA divergences are disclosed in the qualification report.
- Streaming index-sequence decoding reports header errors immediately and charges work per consumed byte, so malformed-input errors can precede the one-shot decoder's length or work-limit errors.

Output, errors and existing APIs are unchanged; MSRV 1.88.

See [docs/PERFORMANCE.md](docs/PERFORMANCE.md) for both builds, corpus ratios, parallel wall times, method and host.

## [0.2.15] - 2026-10-29

### Added

- `sanitize` and `sanitize_into` remove invalid, repeated-index and duplicate triangles and report counts by reason.
- `analyze_mesh` reports topology, invalid triangles and duplicate faces without changing the mesh.
- `VertexScoreTable` and `optimize_vertex_cache_with_table` accept caller-defined vertex-cache scores.
- Typed vertex layouts build position and attribute views from initialized Rust struct fields.
- `build_lod_chain` builds successive or independent simplification levels with whole-call limits and per-level errors.

### Performance

Instruction-count ratios on three real meshes, scalar vs scalar (0.2.15 / comparison):

- `simplify`: 0.919× vs 0.2.14; 1.137× vs scalar C++ 1.3.
- `simplify_with_attributes`: 0.787× vs 0.2.14; 1.095× vs scalar C++ 1.3.
- `simplify_sloppy`: 0.845× vs 0.2.14; 1.275× vs scalar C++ 1.3.
- `simplify_with_update`: 0.936× vs 0.2.14; 1.280× vs scalar C++ 1.3.
- `simplify_prune`: 0.620× vs 0.2.14; 0.995× vs scalar C++ 1.3.
- `simplify_points`: 0.601× vs 0.2.14; 1.014× vs scalar C++ 1.3.
- `optimize_vertex_cache`: 0.955× vs 0.2.14; 1.254× vs scalar C++ 1.3.
- `optimize_overdraw`: 0.753× vs 0.2.14; 1.090× vs scalar C++ 1.3.
- `optimize_vertex_fetch`: 1.000× vs 0.2.14; 0.952× vs scalar C++ 1.3.
- `build_meshlets`: 0.826× vs 0.2.14; 1.001× vs scalar C++ 1.3.
- `build_meshlets_flex`: 0.826× vs 0.2.14; 1.002× vs scalar C++ 1.3.
- `build_meshlets_spatial`: 0.876× vs 0.2.14; 0.965× vs scalar C++ 1.3.
- cluster LOD: 0.909× vs 0.2.14; 1.189× vs scalar C++ 1.3.
- `encode_vertex_buffer`: 1.000× vs 0.2.14; 0.554× vs scalar C++ 1.3.
- `decode_vertex_buffer`: 1.000× vs 0.2.14; 1.061× vs scalar C++ 1.3.
- `encode_index_buffer`: 1.000× vs 0.2.14; 0.771× vs scalar C++ 1.3.
- `decode_index_buffer`: 1.000× vs 0.2.14; 0.994× vs scalar C++ 1.3.
- `remap_vertex_buffer`: 0.465× vs 0.2.14; 1.394× vs scalar C++ 1.3.
- `remap_index_buffer`: 0.772× vs 0.2.14; 1.625× vs scalar C++ 1.3.

Output, errors and existing APIs are unchanged; MSRV 1.88.

See [docs/PERFORMANCE.md](docs/PERFORMANCE.md) for corpus ratios, comparisons and method.

## [0.2.14] - 2026-10-28

- `simplify`, `simplify_with_update` and `simplify_with_attributes` skip a
  positional-quadric finite check after input validation. On three production
  LOD-chain meshes, they use 0.93×, 0.94× and 0.96× the instructions of
  0.2.13, respectively, and 1.24×, 1.37× and 1.39× those of scalar C++ 1.3.
  The respective ranges versus 0.2.13 / scalar C++ 1.3 are
  0.91–0.94× / 1.22–1.26×, 0.93–0.95× / 1.34–1.43× and
  0.95–0.97× / 1.36–1.45×.
  Across the benchmark corpus, instruction ratios versus 0.2.13 / scalar C++ 1.3
  are `simplify` 0.98× / 1.06×, `simplify_with_attributes` 0.99× / 1.12×,
  `simplify_with_update` 0.99× / 1.10×, `simplify_sloppy` 1.00× / 1.38×,
  `simplify_prune` 1.00× / 1.51× and `simplify_points` 1.00× / 1.55×.
- `build_meshlets` and `build_meshlets_flex` charge a precomputed KD-tree
  search work bound in one step when it fits the remaining budget. On three
  production LOD-chain meshes, both use 0.87× the instructions of 0.2.13
  and 1.21× those of scalar C++ 1.3. Both ranges are
  0.86–0.87× versus 0.2.13 and 1.21–1.22× versus scalar C++ 1.3.
- `clusterlod::build_with_output` uses hardware square root for finite non-negative
  operands with `std`; `no_std` keeps the portable square root. On three
  production LOD-chain meshes, it uses 0.92× the instructions of 0.2.13
  and 1.31× those of scalar C++ 1.3.

Lower instruction ratios are better. All performance numbers are instruction counts.

Output, errors and existing APIs are unchanged; MSRV 1.88.

See [docs/PERFORMANCE.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.14/docs/PERFORMANCE.md) for method.

## [0.2.13] - 2026-10-27

- `simplify` uses 0.86–0.88× the instructions of 0.2.12 and 1.28–1.35×
  those of scalar C++ 1.3 on three production LOD-chain meshes.
  Across the benchmark corpus, instruction ratios versus 0.2.12 / scalar C++ 1.3
  are `simplify` 0.97× / 1.08×, `simplify_with_attributes` 0.99× / 1.13×,
  `simplify_with_update` 0.97× / 1.11×, `simplify_sloppy` 1.00× / 1.38×,
  `simplify_prune` 1.00× / 1.50× and `simplify_points` 1.00× / 1.55×.
  Lower is better.

All performance numbers are instruction counts.

Output, errors and existing APIs are unchanged; MSRV 1.88.

See [docs/PERFORMANCE.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.13/docs/PERFORMANCE.md) for method.

## [0.2.12] - 2026-10-27

- `simplify` uses 0.81–0.84× the instructions of 0.2.11 and 1.46–1.58×
  those of scalar C++ 1.3 on three production LOD-chain meshes.
  Across the benchmark corpus, instruction ratios versus 0.2.11 / scalar C++ 1.3
  are `simplify` 0.92× / 1.12×, `simplify_with_attributes` 0.94× / 1.14×,
  `simplify_with_update` 0.90× / 1.14×, `simplify_sloppy` 0.94× / 1.38×,
  `simplify_prune` 1.00× / 1.50× and `simplify_points` 1.00× / 1.55×.
  Lower is better.

All performance numbers are instruction counts.

Output, errors and existing APIs are unchanged; MSRV 1.88.

See [docs/PERFORMANCE.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.12/docs/PERFORMANCE.md) for method.

## [0.2.11] - 2026-10-26

- Add the `guide` module from docs/USING.md with task recipes, doctests and a
  Gotchas list.
- Add `# Errors` sections to every public fallible function.
- Add the `lod_chain`, `untrusted_input` and `meshlets` examples.
- Add README badges.
- Add llms.txt at the repository root; it is not included in the crate package.
- Remove internal phase labels from the crate documentation.

Output, errors and existing APIs are unchanged; MSRV 1.88.

See [docs/PERFORMANCE.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.11/docs/PERFORMANCE.md) for method.

## [0.2.10] - 2026-10-26

- `simplify_scale` on 64-byte little-endian byte views uses 0.52× the
  instructions of 0.2.9 and 1.07× those of C++ 1.3.
- `optimize_overdraw` uses 0.93× the instructions of 0.2.9 and 1.58× those
  of C++ 1.3 across the benchmark corpus and real meshes.
- `optimize_vertex_cache` uses 0.91× the instructions of 0.2.9 and 1.26×
  those of C++ 1.3 across the benchmark corpus and three real-mesh LOD chains.
  `optimize_vertex_cache_fifo` is unchanged.

No wall timing was taken because the host was loaded.

Output, errors and existing APIs are unchanged; MSRV 1.88.

See [docs/PERFORMANCE.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.10/docs/PERFORMANCE.md) for method.

## [0.2.9] - 2026-10-26

- `simplify_scale` on little-endian byte views with 64-byte records uses
  0.74× the instructions of 0.2.8 on three real-mesh LOD chains, and
  2.08× the instructions of C++ 1.3. Packed and other layouts are unchanged.
  No wall timing was taken because the host was loaded.
- Replace references to private design documents and an internal profile name
  in the documentation with plain descriptions.

Output, errors and existing APIs are unchanged; MSRV 1.88.

See [docs/PERFORMANCE.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.9/docs/PERFORMANCE.md) for method.

## [0.2.8] - 2026-10-26

- `build_meshlets_scan`, `build_meshlets`, `build_meshlets_flex`,
  `spatial_sort_triangles`, `partition_clusters` and `build_meshlets_spatial`
  take 0.80×, 0.93×, 0.93×, 0.93×, 0.99× and 0.99× the time of 0.2.7,
  respectively. Against C++ 1.3, they take 1.07×, 1.02×, 1.01×, 1.03×,
  1.45× and 1.12× the time. A full cluster-LOD build over a 41-mesh
  benchmark set takes 1.040× the time of C++ 1.3, compared with 1.05–1.07× in
  0.2.7.
- `simplify_scale` (packed positions), `optimize_vertex_cache`,
  `optimize_vertex_cache_fifo` and `optimize_overdraw` take 0.70×, 0.96×,
  0.97× and 0.98× the time of 0.2.7, respectively. Against C++ 1.3, they
  take 0.94×, 1.18×, 1.28× and 1.11× the time. On three real-mesh chains,
  instruction counts for `optimize_vertex_cache` and `optimize_overdraw`
  are 0.92–0.93× and 0.96–0.97× those of 0.2.7, respectively.
- Add [docs/MIGRATING_FROM_MESHOPT.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.8/docs/MIGRATING_FROM_MESHOPT.md), a migration guide for users of the `meshopt` crate.
- CI now runs `cargo-semver-checks` on every pull request, so a change that
  breaks compatibility with the latest release fails before it ships.

Timings were measured on a shared host; regression checks used instruction counts.

Output, errors and existing APIs are unchanged; MSRV 1.88.

See [docs/PERFORMANCE.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.8/docs/PERFORMANCE.md) for method.

## [0.2.7] - 2026-10-26

- Vertex fetch, adjacency, index remapping and one-triangle meshlet optimization
  take 0.75×, 0.76×, 0.83× and 0.89× the time of 0.2.6, respectively.
  Against optimesh 1.1.0, they take 0.96×, 1.01×, 1.04× and 1.08× the time.
- `quantize_half` takes 0.95× the time of 0.2.6 (95% geometric-mean interval
  [0.925, 0.984]); all 2^32 inputs produce the same output as 0.2.6.
- `optimize_overdraw` takes 0.85× the time of 0.2.6 on synthetic meshes and
  0.83× on three real meshes; against optimesh 1.1.0, it takes 1.12× and
  1.22× the time, respectively. Against C++ 1.3, the real meshes 214e, b6fd
  and a082 take 1.24×, 1.42× and 1.16× the time, down from 1.54×, 1.60×
  and 1.47×.
- Add opt-in `Workspace::set_retention(Retention::Lean)`. It releases scratch
  between algorithm families and after simplify. On the largest real-mesh LOD
  chain in the benchmark set (214e), peak RSS is 2.20 GiB instead of 2.85 GiB,
  and simplify chains take up to 1.20× the time. The default `Reuse` policy is unchanged;
  instruction counts are 1.000× those of 0.2.6.

Output, errors and existing APIs are unchanged; MSRV 1.88.

See [docs/PERFORMANCE.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.7/docs/PERFORMANCE.md) for method.

## [0.2.6] - 2026-10-26

- Add `BoundsPositions`, `compute_cluster_bounds_with_positions` and
  `compute_meshlet_bounds_with_positions` for repeated bounds queries over the
  same positions. The new API takes 1.24× (meshlet) and 0.99× (cluster) the time
  of C++ 1.3. Existing bounds API instruction counts are 1.00× those of 0.2.4.
- Native scalar vertex decode takes 0.91× the time of 0.2.5. Scalar Oct/Quat
  filters do less work. Output and errors are byte-identical to 0.2.5 across
  6,249,496 native cases and 3,740 wasm32 cases in each of debug and release.

Output, errors and existing APIs are unchanged; MSRV 1.88.

See [docs/PERFORMANCE.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.6/docs/PERFORMANCE.md) for method.

## [0.2.5] - 2026-10-26

- Add `clusterlod::build_dag_into`, caller-owned `DagBuffers` and
  `parallel::build_dags_batch_into`. Output matches the C++ reference build
  byte for byte on 41/41 meshes. Across both mesh sets and consumer
  profiles, the Rust code takes 1.05–1.07× the time of scalar C++
  meshoptimizer 1.3 in aggregate, and at most 1.20× on any single mesh.
  Fuzzing ran for 4.6 CPU-hours with zero crashes.
- Add `FetchIndices`, `optimize_vertex_fetch_remap_with_indices` and
  `optimize_vertex_fetch_remap_with_indices_into`. In the thin-LTO scalar
  profile, the new API takes 0.62× the time of meshopt 0.7.0 (C++ 1.3),
  as a geometric mean, excluding handle construction. The existing
  fetch-remap API now takes 0.57× its 0.2.4 time. Output matches byte for
  byte.

Output, errors and existing APIs are unchanged. The minimum supported Rust
version remains 1.88.

See [docs/PERFORMANCE.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.5/docs/PERFORMANCE.md) for method.

## [0.2.4] - 2026-10-25

Faster simplification and overdraw optimization. Output, errors, limits,
counted work and public APIs are unchanged. The minimum supported Rust
version is still 1.88.

Median simplify time as a ratio of Rust to C++ 1.3 (scalar) on the three real
meshes measured, 0.2.3 → 0.2.4. Lower is faster; 1.00 is equal.

| Mesh | 0.2.3 | 0.2.4 |
|---|---:|---:|
| 214e | 1.380 | 0.963 |
| b6fd | 1.298 | 0.947 |
| a082 | 1.052 | 0.941 |

See the [r2 measurements](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.4/parity/SIMPLIFY_LARGE_MESH_R2_PERFORMANCE.md).

Overdraw optimization remains a known exception: about 1.47–1.60× C++ 1.3
(scalar) on the largest real meshes measured.

0.2.4 shows no family regression against 0.2.3 on the frozen benchmark matrix.
See the [v2 release-check report](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.4/parity/release-check-v2/REPORT.md) for method and intervals.

## [0.2.3] - 2026-10-24

Memory-limit fix. There are no API changes. Output is byte-identical to 0.2.2
and to pinned meshoptimizer 1.3. The minimum supported Rust version is still
1.88.

A reused `Workspace` could fail a call with `LimitExceeded` that a fresh
`Workspace` would accept, because scratch kept from earlier calls counted
against `max_bytes`. For example, after simplifying a 7.2-million-vertex mesh,
`optimize_vertex_cache_in_place` on the same workspace failed under the
default 1 GiB limit. Now, when a reservation would exceed `max_bytes`, the
workspace first releases retained scratch the current call does not use, then
shrinks the buffers the call reuses to the size it needs. Storage in use is
still counted in full, and a call that does not fit on its own still fails.
Scratch is still reused without reallocation when it fits.

Simplification now frees its position hash table once position remapping is
done, as upstream does.

## [0.2.2] - 2026-10-24

Performance-only release. There are no API changes. Encoded output is
byte-identical to 0.2.1 and to pinned meshoptimizer 1.3. The minimum supported
Rust version is still 1.88.

### Changed

- Changes to the allocating encoders:
  - Index encoding skips the vertex FIFO search when the index is larger than
    every index seen since the last reset.
  - Index sequence encoding writes one-byte values directly.
  - Quaternion encoding handles runs where one component is clearly the
    largest in blocks of four records.
  - Separate Exp encoding rounds mantissas with exact integer arithmetic for
    the common stride-16 layout and precisions 1 to 22.
- Encoding of 32 or fewer Oct or Quat records is unchanged.
  Limits, work accounting and error order are unchanged.

### Performance

Geometric mean of Rust time / C++ meshoptimizer 1.3 time per encoder family,
allocating API, 0.2.1 → 0.2.2. Lower is faster; 1.00 is equal.

| Encoder | Cargo defaults | Thin-LTO profile |
|---|---:|---:|
| vertex | 0.666 → 0.667 | 0.660 → 0.657 |
| index | 1.019 → 0.773 | 1.016 → 0.764 |
| sequence | 0.931 → 0.924 | 0.986 → 0.940 |
| oct | 0.591 → 0.585 | 0.565 → 0.563 |
| quat | 1.055 → 0.700 | 0.681 → 0.669 |
| exp | 0.609 → 0.621 | 0.588 → 0.590 |

- Cargo defaults is a dependent's default release build: no LTO, 16 codegen
  units. The thin-LTO profile uses thin LTO and one codegen unit.
- In both profiles every family mean is at or below 1.25 and every one of the
  111 cases has a 95% upper bound at or below 1.50.
- Against the meshopt 0.6.2 crate, meshoptimizer-rs is faster on all seven
  shared encoder families (vertex, index, sequence, Oct, Quat, Exp, Color) in
  both profiles.
- Output is byte-identical: 17,264 exact comparisons against scalar and SIMD
  meshoptimizer 1.3 in each profile, with zero mismatches.

Intervals, per-case results and method:
[parity/P03_ENCODER_PERFORMANCE.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.2/parity/P03_ENCODER_PERFORMANCE.md).

## [0.2.1] - 2026-10-07

Performance-only release. There are no API changes. Encoded output is
byte-identical to 0.2.0 and to pinned meshoptimizer 1.3.

### Changed

- Faster encoders. Common vertex, Oct and Exp encoder layouts are specialized.
  Vertex group measurements are compacted, exact quaternion swizzles are
  batched, and sequence encoding uses constant varint offsets and packed
  directed edge comparisons. Calls on 32 or fewer Oct or Quat records use
  specialized checked paths with less fixed setup cost.
- Large owned stride-four vertex decodes are staged in initialized blocks.
  Resource limits and malformed-tail checks are unchanged.

### Performance

Geometric mean of Rust time / C++ meshoptimizer 1.3 time per encoder family,
allocating API. Lower is faster; 1.00 is equal.

| Encoder | Before | After |
|---|---:|---:|
| vertex | 0.904 | 0.658 |
| index | 1.027 | 0.920 |
| sequence | 1.228 | 0.967 |
| oct | 1.107 | 0.622¹ |
| quat | 0.787 | 0.789¹ |
| exp | 0.949 | 0.607 |

- Hardware and profile: native AMD Ryzen 9 7945HX, pinned to CPU 26,
  performance governor, boost enabled. Rust release build with fat LTO, one
  codegen unit and a generic CPU target. C++ 1.3 built with GCC 13.3.0 at -O3,
  with its normal runtime SIMD dispatch. Before and after use the same frozen
  inputs and the same benchmark consumer on a shared host.
- ¹ Oct and Quat show the released code, measured in a separate confirmation
  stream after the change for tiny Oct and Quat calls (the first round measured
  0.539 and 0.673 before that change).
  In that stream the Quat mean moved from 0.747 to 0.789: a measured slowdown
  of the family mean, still inside the 1.25 bar.
- The tiny Oct and Quat maxima are now certified at or below 1.5× C++ time.
  The largest 95% upper bound over the four tiny rows is 1.461.
- Output is byte-identical: 17,264 exact parity comparisons against scalar and
  SIMD meshoptimizer 1.3 cover vertex levels 0–9, both stream versions, both
  APIs, varied layouts and filter precisions.
- The 0.2.0 known exception `vertex-v1-streaming-s4` with the allocating API
  now measures 0.958× C++ time (95% CI 0.797–1.140) in this profile. The
  matched baseline without the staging change also passed in this measurement,
  at 0.952×. This does not show that the historical 1.529–2.118× gap is fixed.
  That gap was recorded in other consumer profiles, which were not rerun.
- Cargo-default and thin-LTO consumer profiles were not rerun for 0.2.1, and
  neither was the 0.2.0 comparison with the meshopt crate.

Full rows, caller-buffer results and evidence:
[parity/P03_ENCODER_PERFORMANCE.md](https://github.com/Tavrin/meshoptimizer-rs/blob/v0.2.1/parity/P03_ENCODER_PERFORMANCE.md).

### Known exceptions

The 0.2.0 known exceptions still apply, apart from the new
`vertex-v1-streaming-s4` measurement above:

- Allocating index streaming maxima: `index-2-v0-streaming-s4` 1.508–3.625 and
  `index-2-v1-streaming-s4` 2.189–2.465. Filtered view `view-1-streaming-s4`
  1.343–1.636.
- Allocating `varied-view-3-streaming-s32` is unresolved, interval 1.619–2.590.
- Older allocating fetch failure, inconclusive overdraw and sloppy
  simplification maxima, and Cargo-default `partition_clusters` mean / max of
  1.450 / 1.778.
- A malformed meshlet tail accepted by upstream scalar and rejected by upstream
  SSE remains a strict-sweep discrepancy; Rust follows the scalar output.

## [0.2.0] - 2026-10-06

### Added

- Scalar APIs for stripification, vertex-cache/fetch and raster analysis,
  opacity micromaps and tangent generation. Normal generation and remeshing
  require `experimental`. These APIs also have checked limits and caller-buffer
  forms.
- Optional `parallel` feature using Rayon and `std`: ordered batches for LOD
  chains, vertex/index encoding, EXT view decoding and all four meshlet builders.
  With `clusterlod`, batches also build cluster-LOD DAGs and hierarchy forests.
  Successful output matches sequential calls; per-item errors and limits are
  checked with private worker workspaces.
- Default `simd` feature: audited vertex, filter and meshlet decoding for x86
  SSE2/SSSE3/SSE4.1, AArch64 NEON and wasm simd128. Runtime x86 dispatch uses
  `std`; scalar fallback remains the canonical reference. Disable defaults for
  an unsafe-free build, optionally adding `std`.

### Changed

- Cluster LOD reuses validated attributes and boundary flags, compacts sparse
  groups and invalidates the cached position range after dilation. The frozen
  cluster-LOD recovery corpus records aggregate Rust/scalar-C++ ratios of 1.196
  with thin LTO and 1.090 with Cargo defaults; 15 supported layouts and 90
  codec comparisons match byte for byte.
- P05's final selected compact/coverage/raster-overdraw scope passes its bars.
  Opacity-map compact family means are 0.557 / 0.578× scalar C++ time under
  thin-LTO / default consumer profiles. The full matrix was not refreshed.
- Current native SIMD family means and caller-buffer families pass the
  registered 0.2 rule; allocating index, vertex and filtered-view maxima fail.
  Symmetric JavaScript WASM adapters pass that rule, without qualifying the
  Vec-returning Rust WASM API. Unresolved A/A rows retain their interval widths.
- Small hierarchy batches run sequentially to avoid Rayon dispatch overhead;
  recorded caller-side pool overhead can still make batches slower.
- README now records the meshopt 0.6.2 comparison. meshopt is faster at
  allocating vertex decode and Oct/Quat/Exp encoding (Exp about 3.4×).
  meshoptimizer-rs has lower five-case mean times for matched-v1 vertex encoding, Color
  encoding, Exp/Color decoding and scan meshlets. These are shared-host
  measurements on a Ryzen 9 7945HX, not universal speed claims.
- MSRV remains **Rust 1.88**, edition 2021. Crate version is 0.2.0; internal
  development phase numbers do not name published releases.

### Known exceptions

- Owner-approved allocating `vertex-v1-streaming-s4` exception: 1.529–2.118×
  C++ time; use the caller-buffer API (owner records about 1.04×). The fix is
  planned for 0.2.1. The later complete report also records resolved allocating index
  maxima of 1.508–3.625 and 2.189–2.465, and filtered-view 1.343–1.636.
- Allocating varied filtered-view stride-32 streaming remains unresolved,
  interval 1.619–2.590; A/A upper bounds are 1.284 / 1.026. The roadmap names
  the filtered-view maximum near 1.64 and a small S3 case; the latest S3 report
  records caller-buffer `varied-filter-3-resident-s32` at 1.026–1.124× scalar Rust.
- Older allocating fetch failure, inconclusive overdraw/sloppy maxima and
  default partitioning 1.450 / 1.778 mean / max remain in their original scope.
  Stricter SIMD amendment targets continue in 0.3, with encoder performance
  first among 0.3 priorities.
- The malformed meshlet tail accepted by upstream scalar and rejected by SSE
  remains a strict-sweep discrepancy; Rust follows canonical scalar output.
  Two stride-32 cluster-LOD test layouts are invalid because of their protect masks.
- AVX2, AVX-512 and 32-bit ARM SIMD are absent. Compile-only checks and short
  fuzz runs do not establish full per-target runtime or release fuzz budgets.

See [README.md](README.md) for workarounds and links to the qualification records.

## [0.1.0] - 2026-10-04

First public release. Ports meshoptimizer 1.3 (commit
`4c203430ca565cb59a468a91922c76c208169536`, `src` identical to tag v1.3) with
byte-identical output to scalar C++ on every recorded fixture, sweep case and
wasm32 run.

### Added

- Foundation: checked borrowed views (`Positions`, `Attributes`, their mutable
  forms), `VertexFlags`, a typed `Error`, a reusable `Workspace` with fallible
  allocation and per-call memory and work `Limits`, and `no_std` with `alloc`.
- Vertex processing: vertex cache (standard, strip, FIFO), overdraw and vertex
  fetch optimization; vertex remap generation (single, multi-stream, custom),
  remap of vertex and index buffers, index filtering, shadow, adjacency,
  tessellation and provoking index buffers, and position remap.
- Quantization: `quantize_unorm`, `quantize_snorm`, `quantize_half`,
  `quantize_float`, `dequantize_half` and `compute_position_exponent`.
- Simplification: `simplify`, `simplify_with_attributes`,
  `simplify_with_update`, `simplify_sloppy`, `simplify_prune`,
  `simplify_points` and `simplify_scale`, with the LockBorder, Sparse,
  ErrorAbsolute, Prune, Regularize, RegularizeLight and Permissive options,
  and LOCK/PROTECT/PRIORITY vertex flags. PreserveFolds and ErrorClamped are
  behind the `experimental` feature.
- Meshlets: scan, standard, flex and spatial builders and their bound; cluster,
  meshlet and sphere bounds; meshlet optimization (all levels); meshlet index
  extraction; cluster partitioning; spatial sorting and point clustering.
- `clusterlod` feature: the cluster-LOD builder from upstream's
  `demo/clusterlod.h`, exact against the pinned demo.
- `codec` module: vertex buffer, index buffer and index sequence encoding and
  decoding (versions 0 and 1, vertex levels 0–9); Oct, Quat, Exp and Color
  filter encoding and decoding; meshlet encoding and decoding; and checked
  `EXT_meshopt_compression` buffer-view decoding.
- Allocating, caller-buffer (`_into`) and, where upstream works in place,
  `_in_place` forms of each operation.
- Parity harness (not published): C++ differential runs, seeded sweeps,
  wasm32 identity, fuzzing, cross-platform output replay in CI and paired
  benchmarks under thin-LTO and Cargo-default consumer profiles.

### Changed (relative to the C++ API)

- Codec format versions and levels are per-call values (`VertexEncoding`,
  `IndexEncoding`) instead of global setters.
- `meshopt_setAllocator` is replaced by `Workspace` and `Limits`.
- Invalid input, overflow, non-finite geometry and exhausted limits return
  `Error` instead of asserting or invoking undefined behaviour.

### Known limitations

- Not yet ported: analyzers, opacity maps, tangents, normals and remeshing.
- Five million-vertex cases stay above the 1.5× per-case bar after the
  second-stage retest (see the README's performance section). Allocating
  `optimize_vertex_fetch` on a sparse mesh fails it (95% interval about
  1.55–2.09× of C++ time). Allocating `optimize_overdraw` and two
  `simplify_sloppy` cases on disconnected meshes are inconclusive, with
  intervals that reach 1.51–1.58×.
- `partition_clusters` under Cargo defaults: family mean 1.45×, worst case
  1.78× of C++ time.
- The `clusterlod` build path is not yet competitive with C++.
- Codecs are scalar; upstream's SIMD decoders are faster.

[0.2.14]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.13...v0.2.14
[0.2.13]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.12...v0.2.13
[0.2.12]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.11...v0.2.12
[0.2.11]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.10...v0.2.11
[0.2.10]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.9...v0.2.10
[0.2.9]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.8...v0.2.9
[0.2.8]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.7...v0.2.8
[0.2.7]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.6...v0.2.7
[0.2.6]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.5...v0.2.6
[0.2.5]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.4...v0.2.5
[0.2.4]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.3...v0.2.4
[0.2.3]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/Tavrin/meshoptimizer-rs/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/Tavrin/meshoptimizer-rs/releases/tag/v0.1.0
