//! Simplify an indexed Bevy Mesh before extraction. No window or GPU required.
use bevy_asset::RenderAssetUsages;
use bevy_mesh::{Indices, Mesh, PrimitiveTopology, VertexAttributeValues};
use meshoptimizer_rs::{simplify, Positions, SimplifySettings, Workspace};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![
            [0.0_f32, 0., 0.],
            [1., 0., 0.],
            [1., 1., 0.],
            [0., 1., 0.],
            [0.5, 0.5, 0.],
        ],
    );
    mesh.insert_indices(Indices::U16(vec![0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4]));

    let Some(VertexAttributeValues::Float32x3(xyz)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return Err("expected Float32x3 positions".into());
    };
    let indices = match mesh.indices() {
        Some(Indices::U16(v)) => v.iter().copied().map(u32::from).collect::<Vec<_>>(),
        Some(Indices::U32(v)) => v.clone(),
        _ => return Err("expected indexed geometry".into()),
    };
    let settings = SimplifySettings {
        target_index_count: 6,
        target_error: 0.01,
        options: Default::default(),
    };
    let lod = simplify(
        &indices,
        Positions::from_packed(xyz),
        settings,
        &mut Workspace::default(),
    )?;
    // The returned indices address the same vertex attributes.
    assert_eq!(lod.indices.len(), 6);
    mesh.insert_indices(Indices::U32(lod.indices));
    println!(
        "Bevy mesh: {} triangles, {} source vertices",
        mesh.indices().ok_or("missing indices")?.len() / 3,
        mesh.count_vertices()
    );
    Ok(())
}
