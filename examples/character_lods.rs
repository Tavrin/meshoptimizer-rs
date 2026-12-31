//! Generate a two-panel skinned patch with a UV seam and one sparse expression.
//! Run with `cargo run --example character_lods`. Uses the 0.2.20 public API.

use meshoptimizer_rs::{
    build_character_lod_chain, measure_lod_quality, optimize_vertex_fetch_remap,
    remap_index_buffer, Attributes, CharacterInputs, CharacterOptions, CharacterSkin, Error,
    LodChainAttributes, LodChainOptions, LodErrors, LodQualityMesh, LodQualityOptions, LodTargets,
    Positions, SimplifyOptions, VertexFlags, Workspace,
};

type Point = [f32; 3];
type Matrix = [[f32; 4]; 3];
const WIDTH: usize = 9;
const HEIGHT: usize = 13;
const PANEL: usize = WIDTH * HEIGHT;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Vertex {
    position: Point,
    uv: [f32; 2],
    material: usize,
    joints: [u32; 4],
    weights: [f32; 4],
}

#[derive(Default)]
struct Mesh {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    // Sorted (vertex ID, position delta) pairs. Absent IDs have zero delta.
    expression: Vec<(u32, Point)>,
}

fn patch() -> Mesh {
    let mut mesh = Mesh::default();
    for material in 0..2 {
        for row in 0..HEIGHT {
            for col in 0..WIDTH {
                let id = mesh.vertices.len() as u32;
                let u = col as f32 / (WIDTH - 1) as f32;
                let v = row as f32 / (HEIGHT - 1) as f32;
                let x = u + material as f32 - 1.;
                let influence = v * v * (3. - 2. * v);
                mesh.vertices.push(Vertex {
                    position: [x, v, 0.05 * x * x],
                    uv: [u, v],
                    material,
                    joints: [0, 1, 0, 0],
                    weights: [1. - influence, influence, 0., 0.],
                });
                let w = (1. - x.abs() * 1.5).max(0.) * (1. - (v - 0.5).abs() * 4.).max(0.);
                if w > 0. {
                    mesh.expression.push((id, [0., 0.04 * w * x * x, 0.08 * w]));
                }
                if row + 1 < HEIGHT && col + 1 < WIDTH {
                    let next = id + WIDTH as u32;
                    mesh.indices
                        .extend([id, id + 1, next, next, id + 1, next + 1]);
                }
            }
        }
    }
    mesh
}

fn pose(angle: f32) -> [Matrix; 2] {
    let (s, c) = angle.sin_cos();
    [
        [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]],
        [[1., 0., 0., 0.], [0., c, -s, 0.], [0., s, c, 0.]],
    ]
}

impl Mesh {
    // CharacterInputs borrows dense arrays. Limit caller-owned expansion
    // separately from the crate's Workspace limits.
    fn deltas(&self) -> Result<Vec<Point>, Error> {
        if self.vertices.len() > (1 << 20) / size_of::<Point>() {
            return Err(Error::LimitExceeded);
        }
        let mut result = vec![[0.; 3]; self.vertices.len()];
        for &(i, delta) in &self.expression {
            result[i as usize] = delta;
        }
        Ok(result)
    }

    fn deform(&self, matrices: &[Matrix; 2], expression: f32) -> Result<Vec<Point>, Error> {
        Ok(self
            .vertices
            .iter()
            .zip(self.deltas()?)
            .map(|(vertex, delta)| {
                // Apply the expression in bind space before linear blend skinning.
                let [x, y, z] = std::array::from_fn(|i| vertex.position[i] + expression * delta[i]);
                let mut out = [0.; 3];
                for (bone, weight) in vertex.joints.into_iter().zip(vertex.weights) {
                    for (value, [a, b, c, d]) in out.iter_mut().zip(matrices[bone as usize]) {
                        *value += weight * (x * a + y * b + z * c + d);
                    }
                }
                out
            })
            .collect())
    }

    fn compact(&self, indices: &[u32], ws: &mut Workspace) -> Result<(Mesh, Vec<u32>), Error> {
        // Use the same old-to-new map for every vertex attribute and morph ID.
        let map = optimize_vertex_fetch_remap(indices, self.vertices.len(), ws)?;
        let mut vertices = vec![Vertex::default(); map.vertex_count];
        for (&new, &vertex) in map.remap.iter().zip(&self.vertices) {
            if new != u32::MAX {
                vertices[new as usize] = vertex;
            }
        }
        let mut expression = Vec::new();
        for &(old, delta) in &self.expression {
            let new = map.remap[old as usize];
            if new != u32::MAX {
                expression.push((new, delta));
            }
        }
        expression.sort_unstable_by_key(|&(i, _)| i);
        let indices = remap_index_buffer(Some(indices), &map.remap, ws)?;
        Ok((
            Mesh {
                vertices,
                indices,
                expression,
            },
            map.remap,
        ))
    }
}

fn main() -> Result<(), Error> {
    let base = patch();
    let mut ws = Workspace::default();
    let rest: Vec<_> = base.vertices.iter().map(|v| v.position).collect();
    let joints: Vec<_> = base.vertices.iter().flat_map(|v| v.joints).collect();
    let weights: Vec<_> = base.vertices.iter().flat_map(|v| v.weights).collect();
    let uv: Vec<_> = base.vertices.iter().flat_map(|v| v.uv).collect();
    let lock: Vec<_> = rest
        .iter()
        .map(|p| {
            if p[0] == 0. {
                VertexFlags::LOCK
            } else {
                VertexFlags::EMPTY
            }
        })
        .collect();
    let delta = base.deltas()?;
    let bend = pose(0.35);
    let combined = base.deform(&bend, 0.8)?;
    let mut character = CharacterInputs::new();
    character.skin = Some(CharacterSkin::new(&joints, &weights, 4, &[1., 1.]));
    let shapes = [delta.as_slice()];
    let joint_poses = [bend.as_slice()];
    let samples = [combined.as_slice()];
    character.blend_shapes = &shapes;
    character.joint_poses = &joint_poses;
    character.sample_poses = &samples;

    let mut options = CharacterOptions::default();
    options.best_of = true;
    // UVs score the plain candidate. Both candidates lock the seam and border.
    let chain = LodChainOptions::new(LodTargets::Ratios(&[0.6, 0.35]), LodErrors::Uniform(1.0))
        .with_independent(true)
        .with_simplify_options(SimplifyOptions::LOCK_BORDER)
        .with_vertex_flags(&lock)
        .with_attributes(LodChainAttributes::new(
            Attributes::from_interleaved(&uv, rest.len(), 2, 2, 0)?,
            &[0.5, 0.5],
        ));
    let quality = LodQualityOptions::default();
    let lods = build_character_lod_chain(
        &base.indices,
        Positions::from_packed(&rest),
        &character,
        &options,
        &chain,
        &quality,
        &mut ws,
    )?;
    assert_eq!(lods.quality.len(), 4); // bind, full expression, joint-only, combined
    assert_eq!(lods.selections.len(), 2);

    let held_out = pose(-0.2);
    let source = base.deform(&held_out, 0.55)?;
    let mut accepted = Vec::new();
    for (i, (level, choice)) in lods.chain.levels.iter().zip(lods.selections).enumerate() {
        let training_max = lods
            .quality
            .iter()
            .map(|pose| pose[i].symmetric.max)
            .fold(0., f64::max);
        assert_eq!(training_max, choice.plain_max.min(choice.character_max));
        let (compact, remap) = base.compact(&level.indices, &mut ws)?;
        let posed = compact.deform(&held_out, 0.55)?;
        assert_eq!(compact.indices.len(), level.indices.len());
        assert!(!compact.expression.is_empty());
        assert!(compact
            .expression
            .windows(2)
            .all(|pair| pair[0].0 < pair[1].0));
        // Reconstruct every referenced source corner using only compact streams.
        for (&old, &new) in level.indices.iter().zip(&compact.indices) {
            assert_eq!(compact.vertices[new as usize], base.vertices[old as usize]);
            assert_eq!(posed[new as usize], source[old as usize]);
        }
        for row in 0..HEIGHT {
            let left = remap[row * WIDTH + WIDTH - 1];
            let right = remap[PANEL + row * WIDTH];
            assert_ne!(left, u32::MAX);
            assert_ne!(right, u32::MAX);
            assert_ne!(left, right);
            assert_eq!(posed[left as usize], posed[right as usize]);
            assert_ne!(
                compact.vertices[left as usize].uv,
                compact.vertices[right as usize].uv
            );
        }
        for triangle in compact.indices.as_chunks::<3>().0 {
            let [a, b, c] = triangle.map(|i| compact.vertices[i as usize].material);
            assert!(a == b && b == c);
        }
        let measured = measure_lod_quality(
            LodQualityMesh::new(&base.indices, Positions::from_packed(&source)),
            LodQualityMesh::new(&compact.indices, Positions::from_packed(&posed)),
            &quality,
            &mut ws,
        )?;
        let maximum = measured.symmetric.max;
        // An example policy for this generated patch, in model-space units.
        let keep = training_max.max(maximum) <= 0.05
            && compact.indices.len() * 4 <= base.indices.len() * 3
            && compact.vertices.len() < base.vertices.len();
        println!(
            "{:?} (plain {:.5}, character {:.5}): {} triangles, {} vertices, {} deltas, held-out max {:.5}, keep {}",
            choice.method, choice.plain_max, choice.character_max, level.triangle_count,
            compact.vertices.len(), compact.expression.len(), maximum, keep
        );
        if keep {
            accepted.push(compact);
        }
    }
    assert!(!accepted.is_empty());
    assert_eq!(base.vertices.len(), 2 * PANEL); // immutable level zero remains available
    println!("{} compact levels plus the source mesh", accepted.len());
    Ok(())
}
