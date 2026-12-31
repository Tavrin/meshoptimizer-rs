//! Run with `cargo run --features intersection-guard --example reconstruct_scan`.
use meshoptimizer_rs::{
    analyze_mesh, close_scan_holes, reconstruct_fragmented_scan, reconstruct_scan,
    reconstruct_scan_preserving, reconstruct_scan_with_detail, AnalyzeOptions, Error,
    LodQualityOptions, Positions, ScanConstraints, ScanRepairOptions, Workspace,
};

fn main() -> Result<(), Error> {
    // Two octahedra meet at just one vertex. Their faces make two fans at
    // vertex zero. One top face also appears twice with the same winding.
    let points = [
        [0., 0., 0.],
        [0., 0., 2.],
        [1., 0., 1.],
        [0., 1., 1.],
        [-1., 0., 1.],
        [0., -1., 1.],
        [0., 0., -2.],
        [1., 0., -1.],
        [0., 1., -1.],
        [-1., 0., -1.],
        [0., -1., -1.],
    ];
    let input = [
        1, 2, 3, 1, 3, 4, 1, 4, 5, 1, 5, 2, 0, 3, 2, 0, 4, 3, 0, 5, 4, 0, 2, 5, 6, 8, 7, 6, 9, 8,
        6, 10, 9, 6, 7, 10, 0, 7, 8, 0, 8, 9, 0, 9, 10, 0, 10, 7, 1, 2, 3,
    ];
    let pos = Positions::from_packed(&points);
    let mut ws = Workspace::default();
    let policy = ScanRepairOptions {
        max_removed_faces: 9,
        max_passes: 1,
        max_isolated_triangles: 0,
        max_hole_edges: 4,
        max_relative_deviation: 0.,
    };
    let mesh = reconstruct_scan(&input, pos, policy, &mut ws)?;
    println!("Removed original faces {:?}", mesh.removed_faces);
    let surviving = input.len() / 3 - mesh.removed_faces.len();
    let caps = &mesh.indices[3 * surviving..];
    println!(
        "Filled {} loops with {} triangles",
        mesh.caps.len(),
        caps.len() / 3
    );
    assert_eq!(mesh.duplicate_faces, 1);
    assert_eq!(mesh.removed_faces, [4, 5, 6, 7, 12, 13, 14, 15, 16]);
    assert_eq!(mesh.caps.len(), 2);
    // Inspect the lost geometry. This deliberately truncates both tips.
    // Re-check with zero allowed openings and exactly the original positions.
    let checked = close_scan_holes(&mesh.indices, pos, 0, 0., &mut ws)?;
    assert_eq!(checked.indices, mesh.indices);
    // Recover one original tip. Keeping both would recreate the pinch.
    let mut sampling = LodQualityOptions::default();
    sampling.samples_per_unit_area = 32.;
    let fit = reconstruct_scan_with_detail(&input, pos, policy, &sampling, &mut ws)?;
    println!(
        "Restored {} source faces, RMS {:.5} -> {:.5}, sampled maximum {:.5}",
        fit.restored_faces,
        fit.baseline.symmetric.rms,
        fit.quality.symmetric.rms,
        fit.sampled_max()
    );
    assert_eq!(fit.restored_faces, 4);
    assert_eq!(fit.mesh.caps.len(), 1);
    let shape = analyze_mesh(&fit.mesh.indices, pos, AnalyzeOptions::EMPTY, &mut ws)?;
    println!(
        "Recovered surface has {} connected shells",
        shape.components
    );
    // Two shells are intentional here. A single-surface application
    // should reject this result even if the distance threshold passes.
    assert_eq!(shape.components, 2);
    assert!(fit.quality.symmetric.rms < fit.baseline.symmetric.rms);
    // If this scan should form one part, explicitly allow a short
    // bridge across the old pinch and keep the original outer tips.
    let constraints = ScanConstraints {
        directions: &[[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        required_vertices: &[1, 6],
        max_edge_length: 3.,
        ..Default::default()
    };
    let joined = reconstruct_scan_preserving(&input, pos, policy, &sampling, constraints, &mut ws)?;
    let checked = analyze_mesh(&joined.indices, pos, AnalyzeOptions::EMPTY, &mut ws)?;
    assert_eq!(checked.components, 1);
    assert_eq!(joined.bridges, 1);
    assert!(joined.indices.contains(&1) && joined.indices.contains(&6));
    println!(
        "Connected repair used {} bridge and kept both outer tips",
        joined.bridges
    );
    // A separate example. An isolated sample above a tetrahedron marks
    // the true height. Only allow attachment when the scan is one part.
    let points = [
        [0., 0., 0.],
        [1., 0., 0.],
        [0., 1., 0.],
        [0., 0., -1.],
        [0.25, 0.25, 0.25],
        [0.375, 0.25, 0.125],
        [0.25, 0.375, 0.125],
    ];
    let input = [0, 1, 2, 0, 3, 1, 0, 2, 3, 1, 3, 2, 4, 5, 6];
    let pos = Positions::from_packed(&points);
    let policy = ScanRepairOptions {
        max_passes: 1,
        max_isolated_triangles: 1,
        max_removed_faces: 2,
        ..Default::default()
    };
    let limits = ScanConstraints {
        max_edge_length: 1.,
        directions: &[[0., 0., 1.]],
        ..Default::default()
    };
    let part = reconstruct_fragmented_scan(&input, pos, policy, &sampling, limits, &mut ws)?;
    assert_eq!(part.landmarks, [3, 4]);
    assert_eq!(part.inserted_vertices, 1);
    assert_eq!(
        analyze_mesh(&part.indices, pos, AnalyzeOptions::EMPTY, &mut ws)?.components,
        1
    );
    println!(
        "Recovered the tip at z = {} using source vertex 4",
        points[4][2]
    );
    Ok(())
}
