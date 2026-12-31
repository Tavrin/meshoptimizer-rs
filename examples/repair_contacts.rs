//! Run with `cargo run --features intersection-guard --example repair_contacts`.
use meshoptimizer_rs::{
    repair_closed_intersections, repair_closed_with_relocation, Error, Positions,
    RelocationOptions, Workspace,
};

fn main() -> Result<(), Error> {
    // All six edges of each tetrahedron are already present. The lower
    // tip sticks through the base of the second shell by 1/64 unit.
    let points = [
        [-1., -1., 0.],
        [1., -1., 0.],
        [0., 2., 0.],
        [0., 0., 1.015625],
        [-1., -1., 1.],
        [1., -1., 1.],
        [0., 2., 1.],
        [0., 0., 2.],
    ];
    let indices = [
        0, 2, 1, 0, 1, 3, 1, 2, 3, 2, 0, 3, 4, 6, 5, 4, 5, 7, 5, 6, 7, 6, 4, 7,
    ];
    let pos = Positions::from_packed(&points);
    let mut ws = Workspace::default();
    let fixed = repair_closed_intersections(&indices, pos, 8, 0.04, &mut ws)?;
    assert_eq!(fixed.remaining_pairs, 3);
    let limits = RelocationOptions {
        max_flips: 8,
        max_moves: 1,
        max_displacement: 0.125,
        volume_budget: 0.04,
        // Allow only the lower tip to move.
        locked_vertices: &[0, 1, 2, 4, 5, 6, 7],
    };
    let out = repair_closed_with_relocation(&indices, pos, limits, &mut ws)?;
    let report = &out.repair;
    println!(
        "Contact pairs {} -> {}, moved {:?}, distance {:.5}, swept volume <= {:.8e}",
        report.original_pairs,
        report.remaining_pairs,
        out.moved_vertices,
        out.max_displacement,
        report.volume_change_bound
    );
    // Consumers must use BOTH output buffers. Check the result independently.
    let final_pos = Positions::from_packed(&out.positions);
    let audit = repair_closed_intersections(&report.indices, final_pos, 0, 0., &mut ws)?;
    assert_eq!(audit.original_pairs, 0);
    assert_eq!(report.remaining_pairs, 0);
    assert_eq!(out.moved_vertices, [3]);
    Ok(())
}
