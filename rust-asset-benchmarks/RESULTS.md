| Workload | Crate | Median ms | Min–max ms | Output count | Output checks |
|---|---|---:|---:|---:|---|
| terrain | meshoptimizer-rs | 10.752 | 7.289–13.485 | 4608 | rms 0.09727809, max 0.59372784 |
| terrain | meshopt | 11.409 | 8.720–12.770 | 4608 | rms 0.09727809, max 0.59372784 |
| rasterize | navmesh-rs | 3.400 | 2.547–4.359 | 16384 | width 128, height 128 |
| rasterize | rerecast | 3.403 | 2.699–4.388 | 16384 | width 128, height 128 |
| ascii_fbx | fbx-rs | 6.235 | 5.850–7.554 | 4608 | vertices 2401, bytes 97981 |
| ascii_fbx | ufbx | 0.639 | 0.590–0.797 | 4608 | vertices 2401, bytes 97981 |
| opaque_fast | texture-compressor | 1.907 | 1.752–2.235 | 16384 | rgba_rmse 2.37308, alpha_flips 0 |
| opaque_fast | intel_tex_2 | 10.814 | 9.060–13.497 | 16384 | rgba_rmse 2.23303, alpha_flips 0 |
| opaque_quality | texture-compressor | 36.139 | 31.588–44.884 | 16384 | rgba_rmse 2.17674, alpha_flips 0 |
| opaque_quality | intel_tex_2 | 132.778 | 118.835–154.746 | 16384 | rgba_rmse 2.13471, alpha_flips 0 |
| alpha_fast | texture-compressor | 17.337 | 16.292–20.241 | 16384 | rgba_rmse 4.96255, alpha_flips 155 |
| alpha_fast | intel_tex_2 | 23.654 | 17.117–30.494 | 16384 | rgba_rmse 4.98621, alpha_flips 108 |
| alpha_quality | texture-compressor | 52.511 | 43.641–70.984 | 16384 | rgba_rmse 4.89381, alpha_flips 212 |
| alpha_quality | intel_tex_2 | 187.420 | 149.707–215.263 | 16384 | rgba_rmse 4.85030, alpha_flips 192 |
