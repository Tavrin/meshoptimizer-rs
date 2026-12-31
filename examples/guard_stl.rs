//! Measure contact protection on a trusted binary or ASCII STL part.
//! cargo run --release --example guard_stl --features intersection-guard -- part.stl
use meshoptimizer_rs::{
    simplify_closed, simplify_closed_guarded, simplify_solid, Positions, SimplifySettings,
    SolidOptions, Workspace,
};
use std::{collections::BTreeMap, error::Error, path::Path, time::Instant};

type Indexed = (Vec<[f32; 3]>, Vec<u32>);

// Minimal fixture reader. Match exact coordinates after normalizing signed zero.
// Skip STL normals and attribute fields. Keep source triangle winding.
fn read(path: &Path) -> Result<Indexed, Box<dyn Error>> {
    let data = std::fs::read(path)?;
    let (mut points, mut indices) = (Vec::new(), Vec::new());
    let mut ids = BTreeMap::new();
    let mut vertex = |p: [f32; 3]| -> Result<(), Box<dyn Error>> {
        if !p.iter().all(|v| v.is_finite()) {
            return Err("Non-finite STL point".into());
        }
        let k = p.map(|v| if v == 0. { 0 } else { v.to_bits() });
        let next = u32::try_from(points.len())?;
        let i = ids.entry(k).or_insert_with(|| {
            points.push(p);
            next
        });
        indices.push(*i);
        Ok(())
    };
    let binary = data
        .get(80..84)
        .and_then(|b| b.try_into().ok())
        .is_some_and(|b| 84 + 50 * u64::from(u32::from_le_bytes(b)) == data.len() as u64);
    if binary {
        for face in data[84..].as_chunks::<50>().0 {
            for bytes in face[12..48].as_chunks::<12>().0 {
                let (xyz, _) = bytes.as_chunks::<4>();
                vertex([0, 1, 2].map(|i| f32::from_le_bytes(xyz[i])))?;
            }
        }
    } else {
        for line in std::str::from_utf8(&data)?.lines() {
            let mut fields = line.split_ascii_whitespace();
            if fields.next() == Some("vertex") {
                let mut next = || -> Result<f32, Box<dyn Error>> {
                    Ok(fields.next().ok_or("Missing coordinate")?.parse()?)
                };
                vertex([next()?, next()?, next()?])?;
            }
        }
    }
    if indices.len() < 12 || !indices.len().is_multiple_of(3) {
        return Err("Expected at least four triangles".into());
    }
    Ok((points, indices))
}

fn main() -> Result<(), Box<dyn Error>> {
    let paths = std::env::args_os().skip(1);
    if paths.len() == 0 {
        return Err("Usage: guard_stl part.stl [more.stl ...]".into());
    }
    println!("part,input_faces,target_percent,method,trial,status,output_faces,elapsed_ns,workspace_bytes,work");
    for path in paths {
        let path = Path::new(&path);
        let (p, ix) = read(path)?;
        let name = path
            .file_name()
            .ok_or("Missing file name")?
            .to_string_lossy()
            .replace('"', "\"\"");
        let pos = Positions::from_packed(&p);
        let count = ix.len() / 3;
        for percent in [100, 50, 10] {
            let settings = SimplifySettings {
                target_index_count: 3 * (count.checked_mul(percent).ok_or("Too many faces")? / 100),
                target_error: 1.,
                options: Default::default(),
            };
            for trial in 0..6 {
                // Rotate which method runs first. No file I/O or indexing is timed.
                let mut order = ["topology", "guarded", "freeze"];
                order.rotate_left(trial % 3);
                for method in order {
                    let mut ws = Workspace::default();
                    let start = Instant::now();
                    let result = match method {
                        "topology" => simplify_closed(&ix, pos, settings, &mut ws),
                        "guarded" => simplify_closed_guarded(&ix, pos, settings, &mut ws),
                        _ => simplify_solid(
                            &ix,
                            pos,
                            settings,
                            SolidOptions {
                                freeze_intersections: true,
                                ..Default::default()
                            },
                            &mut ws,
                        ),
                    };
                    let ns = start.elapsed().as_nanos();
                    let (status, faces) = match result {
                        Ok(out) => (format!("{:?}", out.report.stop), out.indices.len() / 3),
                        Err(e) => (format!("{e:?}"), 0),
                    };
                    let usage = ws.usage();
                    println!(
                        "\"{name}\",{count},{percent},{method},{trial},{status},{faces},{ns},{},{}",
                        usage.bytes, usage.work
                    );
                }
            }
        }
    }
    Ok(())
}
