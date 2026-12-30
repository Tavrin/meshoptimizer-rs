//! Compare one in-memory fixture under four load configurations.
#[path = "../src/fixture.rs"]
mod fixture;
use std::{hint::black_box, time::Instant};

// Match the engine profile and materialize the triangles that fbx-rs
// makes during load. The two scene layouts still differ.
fn converted(b: &[u8]) -> Result<(ufbx::SceneRoot, Vec<Vec<u32>>), ufbx::Error> {
    let axes = ufbx::axes_right_handed_y_up();
    let opts = ufbx::LoadOpts {
        generate_missing_normals: true,
        normalize_normals: true,
        target_axes: axes,
        target_camera_axes: axes,
        target_light_axes: axes,
        target_unit_meters: 1.,
        file_format: ufbx::FileFormat::Fbx,
        space_conversion: ufbx::SpaceConversion::ModifyGeometry,
        geometry_transform_handling: ufbx::GeometryTransformHandling::ModifyGeometry,
        inherit_mode_handling: ufbx::InheritModeHandling::Compensate,
        handedness_conversion_axis: ufbx::MirrorAxis::Z,
        ..Default::default()
    };
    let s = ufbx::load_memory(b, opts)?;
    let indices = s
        .meshes
        .iter()
        .map(|m| {
            let mut dst = vec![0; 3 * m.num_triangles];
            let mut offset = 0;
            for &face in m.faces.iter().filter(|f| f.num_indices >= 3) {
                offset += 3 * m.triangulate_face(&mut dst[offset..], face) as usize;
            }
            assert_eq!(offset, dst.len());
            dst
        })
        .collect();
    Ok((s, indices))
}

fn verify(bytes: &[u8]) {
    let simple = ufbx::load_memory(bytes, Default::default()).unwrap();
    assert!(!simple.meshes[0].vertex_normal.exists);
    let rust = fbx_rs::load(bytes, &Default::default()).unwrap();
    let (reference, triangles) = converted(bytes).unwrap();
    let m = &rust.meshes()[0];
    let other = &reference.meshes[0];
    assert!(m.generated_normals());
    assert!(other.generated_normals);
    assert_eq!(m.triangles(), triangles[0].as_slice());
    let ns = m.normals().unwrap();
    assert_eq!(ns.indices(), other.vertex_normal.indices.as_ref());
    assert_eq!(ns.values().len(), other.vertex_normal.values.len());
    let mut delta = 0f64;
    for (r, c) in ns.values().iter().zip(other.vertex_normal.values.iter()) {
        for (x, y) in r.iter().zip([c.x, c.y, c.z]) {
            assert!(x.is_finite() && y.is_finite());
            delta = delta.max((x - y).abs());
        }
    }
    assert!(delta <= 1e-12);

    assert_eq!(m.triangles().len(), 13_824);
    assert_eq!(m.num_vertices(), 2401);
    eprintln!(
        "Verified {} normals, max component difference {delta:.3e}",
        ns.values().len()
    );
}

fn timed<T>(f: impl FnOnce() -> T) -> u128 {
    let start = Instant::now();
    let value = black_box(f());
    let elapsed = start.elapsed().as_nanos();
    drop(value);
    elapsed
}

fn main() {
    let data = fixture::fbx();
    let bytes = data.as_bytes();
    verify(bytes);
    let names = ["fbx_rs", "ufbx", "ufbx_normals", "ufbx_converted"];
    println!("case,round,order,ns");
    let mut timings = [[0u128; 8]; 4];
    for round in 0..=8 {
        for slot in 0..4 {
            let b = black_box(bytes);
            let i = (round + slot) % 4;
            let ns = match i {
                0 => timed(|| fbx_rs::load(b, &Default::default()).unwrap()),
                1 => timed(|| ufbx::load_memory(b, Default::default()).unwrap()),
                2 => timed(|| {
                    ufbx::load_memory(
                        b,
                        ufbx::LoadOpts {
                            generate_missing_normals: true,
                            ..Default::default()
                        },
                    )
                    .unwrap()
                }),
                _ => timed(|| converted(b).unwrap()),
            };
            if round > 0 {
                println!("{},{round},{slot},{ns}", names[i]);
                timings[i][round - 1] = ns;
            }
        }
    }
    for (name, mut t) in names.into_iter().zip(timings) {
        t.sort_unstable();
        eprintln!("{} median {:.3} ms", name, (t[3] + t[4]) as f64 / 2e6);
    }
}
