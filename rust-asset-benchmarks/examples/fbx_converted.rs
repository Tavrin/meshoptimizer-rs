//! Compare the generated grid or a local FBX under four load configurations.
#[path = "../src/fixture.rs"]
mod fixture;
use std::{hint::black_box, time::Instant};

// Match the engine profile and materialize the triangles that fbx-rs
// makes during load. The two scene layouts still differ.
type Converted = (ufbx::SceneRoot, Vec<Vec<u32>>);

fn converted(b: &[u8]) -> Result<Converted, ufbx::Error> {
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

fn verify_scene(bytes: &[u8]) -> Result<(), String> {
    let rust = fbx_rs::load(bytes, &Default::default())
        .map_err(|e| format!("fbx-rs could not load this file: {e:?}"))?;
    let (other, triangles) =
        converted(bytes).map_err(|e| format!("ufbx could not load this file: {e:?}"))?;
    let counts = [
        rust.meshes().len(),
        rust.meshes().iter().map(|m| m.triangles().len()).sum(),
        rust.skin_clusters().len(),
        rust.animation_stacks().len(),
        rust.animation_curves().len(),
    ];
    let reference = [
        other.meshes.len(),
        triangles.iter().map(Vec::len).sum(),
        other.skin_clusters.len(),
        other.anim_stacks.len(),
        other.anim_curves.len(),
    ];
    eprintln!(
        "{} bytes. Counts are meshes, triangle indices, skin clusters, stacks, curves.",
        bytes.len()
    );
    eprintln!("fbx-rs {counts:?}, converted ufbx {reference:?}");
    if counts != reference {
        return Err("Output counts differ. Inspect the scenes before comparing speed.".into());
    }
    Ok(())
}

fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let data = if let Some(path) = args.next() {
        if args.next().is_some() {
            return Err("Pass one FBX file per run.".into());
        }
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        verify_scene(&bytes)?;
        bytes
    } else {
        let bytes = fixture::fbx().into_bytes();
        verify(&bytes);
        bytes
    };
    let bytes = data.as_slice();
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
    Ok(())
}
