//! Paired comparisons against published versions only. Print raw CSV on stdout.
use std::{fmt::Write, hint::black_box, time::Instant};

const PAIRS: usize = 9;

fn time<T>(f: &impl Fn() -> T) -> (u128, T) {
    let start = Instant::now();
    let value = black_box(f());
    (start.elapsed().as_nanos(), value)
}

// Measure creation through return. Inspect results and free allocations outside
// the interval. Alternate first runner and keep every sample, including outliers.
fn compare<A, B>(
    case: &str,
    names: [&str; 2],
    left: impl Fn() -> A,
    right: impl Fn() -> B,
    check_left: impl Fn(&A) -> String,
    check_right: impl Fn(&B) -> String,
) {
    let expected = [check_left(&left()), check_right(&right())];
    for pair in 0..PAIRS {
        for slot in 0..2 {
            let side = (slot + pair) % 2;
            let (ns, metrics) = if side == 0 {
                let (ns, value) = time(&left);
                (ns, check_left(&value))
            } else {
                let (ns, value) = time(&right);
                (ns, check_right(&value))
            };
            assert_eq!(metrics, expected[side]);
            println!("{case},{},{pair},{slot},{ns},{metrics}", names[side]);
        }
    }
}

fn grid(n: u32) -> (Vec<[f32; 3]>, Vec<u32>) {
    let mut p = Vec::new();
    let mut ix = Vec::new();
    for z in 0..=n {
        for x in 0..=n {
            let h = ((x * 13 + z * 7 + x * z) % 23) as f32 / 32.;
            p.push([x as f32, h, z as f32]);
            if x < n && z < n {
                let a = z * (n + 1) + x;
                let b = a + n + 1;
                ix.extend([a, b, a + 1, a + 1, b, b + 1]);
            }
        }
    }
    (p, ix)
}

fn mesh() {
    use meshoptimizer_rs::{
        measure_lod_quality, simplify, LodQualityMesh, Positions, SimplifySettings, Workspace,
    };
    let (p, ix) = grid(96);
    let pos = Positions::from_packed(&p);
    let data = meshopt::VertexDataAdapter::new(meshopt::typed_to_bytes(&p), 12, 0).unwrap();
    let target = ix.len() / 4;
    let settings = SimplifySettings {
        target_index_count: target,
        target_error: 1.,
        options: Default::default(),
    };
    let quality = |out: &Vec<u32>| {
        assert!(!out.is_empty() && out.len() % 3 == 0);
        let q = measure_lod_quality(
            LodQualityMesh::new(&ix, pos),
            LodQualityMesh::new(out, pos),
            &Default::default(),
            &mut Workspace::default(),
        )
        .unwrap()
        .symmetric;
        format!("{},rms,{:.8},max,{:.8}", out.len() / 3, q.rms, q.max)
    };
    compare(
        "terrain",
        ["meshoptimizer-rs", "meshopt"],
        || {
            simplify(&ix, pos, settings, &mut Workspace::default())
                .unwrap()
                .indices
        },
        || {
            meshopt::simplify(
                &ix,
                &data,
                target,
                1.,
                meshopt::SimplifyOptions::empty(),
                None,
            )
        },
        quality,
        quality,
    );
}

fn heightfield() {
    use navmesh_rs::{recast::Heightfield, Workspace};
    use rerecast::{Aabb3d, AreaType, HeightfieldBuilder, TriMesh};
    let (p, ix) = grid(64);
    let min = [0., -1., 0.];
    let max = [64., 3., 64.];
    let indices: Vec<_> = ix.iter().map(|&x| x as i32).collect();
    let areas = vec![63; ix.len() / 3];
    let input = TriMesh {
        vertices: p.iter().copied().map(Into::into).collect(),
        indices: ix
            .chunks_exact(3)
            .map(|v| [v[0], v[1], v[2]].into())
            .collect(),
        area_types: vec![AreaType::DEFAULT_WALKABLE; areas.len()],
    };
    let counts = |n: usize| {
        assert!(n >= 128 * 128);
        format!("{n},width,128,height,128")
    };
    compare(
        "rasterize",
        ["navmesh-rs", "rerecast"],
        || {
            let mut ws = Workspace::new();
            let mut field = Heightfield::new(&mut ws, 128, 128, min, max, 0.5, 0.125).unwrap();
            field
                .rasterize_triangles(&mut ws, p.as_flattened(), &indices, &areas, 1)
                .unwrap();
            field
        },
        || {
            let mut field = HeightfieldBuilder {
                aabb: Aabb3d {
                    min: min.into(),
                    max: max.into(),
                },
                cell_size: 0.5,
                cell_height: 0.125,
            }
            .build()
            .unwrap();
            field.rasterize_triangles(&input, 1).unwrap();
            field
        },
        |field| counts(field.walkable_span_count()),
        |field| counts(field.allocated_spans.len()),
    );
}

fn fbx() {
    let (p, ix) = grid(48);
    let mut data=String::from("; FBX 7.4.0 project file\nFBXHeaderExtension: {\n FBXHeaderVersion: 1003\n FBXVersion: 7400\n}\nObjects: {\n Geometry: 11, \"Geometry::Terrain\", \"Mesh\" {\n");
    writeln!(data, "  Vertices: *{} {{", p.len() * 3).unwrap();
    data.push_str("   a: ");
    for (i, v) in p.as_flattened().iter().enumerate() {
        if i != 0 {
            data.push(',');
        }
        write!(data, "{v}").unwrap();
    }
    writeln!(data, "\n  }}\n  PolygonVertexIndex: *{} {{", ix.len()).unwrap();
    data.push_str("   a: ");
    for (i, &idx) in ix.iter().enumerate() {
        if i != 0 {
            data.push(',');
        }
        let v = idx as i32;
        write!(data, "{}", if i % 3 == 2 { !v } else { v }).unwrap();
    }
    data.push_str("\n  }\n }\n Model: 12, \"Model::Terrain\", \"Mesh\" {\n  Version: 232\n }\n}\nConnections: {\n C: \"OO\",11,12\n C: \"OO\",12,0\n}\n");
    let counts = |n: usize, v: usize, f: usize| {
        assert_eq!((n, v, f), (1, p.len(), ix.len() / 3));
        format!("{f},vertices,{v},bytes,{}", data.len())
    };
    compare(
        "ascii_fbx",
        ["fbx-rs", "ufbx"],
        || fbx_rs::load(data.as_bytes(), &Default::default()).unwrap(),
        || ufbx::load_memory(data.as_bytes(), Default::default()).unwrap(),
        |s| {
            counts(
                s.meshes().len(),
                s.meshes()[0].num_vertices(),
                s.meshes()[0].faces().len(),
            )
        },
        |s| {
            counts(
                s.meshes.len(),
                s.meshes[0].num_vertices,
                s.meshes[0].num_faces,
            )
        },
    );
}

fn bc7(masked: bool, slow: bool) {
    use intel_tex_2::bc7;
    use texture_compressor::{encode, Effort, Format, ImageView, Settings};
    const N: usize = 128;
    let mut rgba = Vec::new();
    for y in 0..N {
        for x in 0..N {
            let a = if masked {
                ((x * 9 + y * 3 + (x ^ y) * 5) % 256) as u8
            } else {
                255
            };
            rgba.extend([(2 * x) as u8, (2 * y) as u8, ((x * y) % 251) as u8, a]);
        }
    }
    let view = ImageView::rgba8(&rgba, N as u32, N as u32, N * 4).unwrap();
    let surface = intel_tex_2::RgbaSurface {
        data: &rgba,
        width: N as u32,
        height: N as u32,
        stride: N as u32 * 4,
    };
    let (name, preset) = match (masked, slow) {
        (false, false) => ("opaque_fast", bc7::opaque_fast_settings()),
        (true, false) => ("alpha_fast", bc7::alpha_fast_settings()),
        (false, true) => ("opaque_quality", bc7::opaque_slow_settings()),
        (true, true) => ("alpha_quality", bc7::alpha_slow_settings()),
    };
    let settings = Settings::new(
        Format::Bc7,
        if slow { Effort::Quality } else { Effort::Fast },
    );
    let inspect = |bytes: &Vec<u8>| {
        assert_eq!(bytes.len(), N * N);
        let (mut sse, mut flips) = (0i64, 0);
        for (i, block) in bytes.chunks_exact(16).enumerate() {
            let mut decoded = [0; 64];
            bcdec_rs::bc7(block, &mut decoded, 16);
            for (j, pixel) in decoded.chunks_exact(4).enumerate() {
                let k = ((i / (N / 4) * 4 + j / 4) * N + i % (N / 4) * 4 + j % 4) * 4;
                for c in 0..4 {
                    sse += (i64::from(pixel[c]) - i64::from(rgba[k + c])).pow(2);
                }
                flips += usize::from((pixel[3] >= 128) != (rgba[k + 3] >= 128));
            }
        }
        format!(
            "{},rgba_rmse,{:.5},alpha_flips,{flips}",
            bytes.len(),
            (sse as f64 / rgba.len() as f64).sqrt()
        )
    };
    compare(
        name,
        ["texture-compressor", "intel_tex_2"],
        || encode(view, &settings).unwrap(),
        || bc7::compress_blocks(&preset, &surface),
        inspect,
        inspect,
    );
}

fn main() {
    println!("case,crate,pair,order,ns,count,metric_1,value_1,metric_2,value_2");
    mesh();
    heightfield();
    fbx();
    for slow in [false, true] {
        for alpha in [false, true] {
            bc7(alpha, slow);
        }
    }
}
