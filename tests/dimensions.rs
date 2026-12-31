#![cfg(feature = "intersection-guard")]

use meshoptimizer_rs::{
    simplify_solid, ClosedStop, Positions, SimplifyOptions, SimplifySettings, SolidOptions,
    Workspace,
};

// Tetrahedron with one adjustable interior vertex on the bottom face.
const FACES: [u32; 18] = [0, 2, 4, 2, 1, 4, 1, 0, 4, 0, 1, 3, 1, 2, 3, 2, 0, 3];
const POINTS: [[f32; 3]; 5] = [
    [0., 0., 0.],
    [4., 0., 0.],
    [0., 4., 0.],
    [0., 0., 1.],
    [0.25, 2.5, 0.],
];

#[test]
fn zero_quadric_cap_still_permits_a_ranked_flat_move() {
    let run = |limit| {
        simplify_solid(
            &FACES,
            Positions::from_packed(&POINTS),
            SimplifySettings {
                target_index_count: 12,
                target_error: 0.,
                options: Default::default(),
            },
            SolidOptions {
                max_displacement: Some(limit),
                max_volume_change: Some(0.),
                locked_vertices: &[0, 1, 2, 3],
                ..Default::default()
            },
            &mut Workspace::default(),
        )
        .unwrap()
    };
    // All three directions have zero quadric error and volume cost.
    // The shortest is 4 -> 2, leaving the last split face in place.
    let result = run(5.);
    assert_eq!(&result.indices[..3], &[1, 0, 2]);
    assert_eq!(&result.indices[3..], &FACES[9..]);
    assert_eq!(result.error, 0.);
    // Even the shortest distance is greater than 1.5.
    assert_eq!(run(1.5).indices, FACES);
}

#[test]
fn prefer_the_shell_with_more_volume_headroom_for_equal_quadric_errors() {
    let mut points = POINTS.to_vec();
    points[4] = [1., 1., -0.25];
    points.extend_from_within(..);
    for p in &mut points[5..] {
        p[0] += 8.;
    }
    points[8][2] = 16.;
    let mut faces = FACES.to_vec();
    faces.extend(FACES.map(|i| i + 5));
    let run = |target_error| {
        simplify_solid(
            &faces,
            Positions::from_packed(&points),
            SimplifySettings {
                target_index_count: 30,
                target_error,
                options: SimplifyOptions::ERROR_ABSOLUTE,
            },
            SolidOptions {
                locked_vertices: &[0, 1, 2, 3, 5, 6, 7, 8],
                max_volume_change: Some(0.25),
                ..Default::default()
            },
            &mut Workspace::default(),
        )
        .unwrap()
    };
    // Both protrusions have identical shape, absolute volume and
    // error. The second spends a smaller share of its shell's budget.
    let result = run(1.);
    assert_eq!(result.report.collapses, 1);
    assert_eq!(&result.indices[..FACES.len()], &FACES);
    assert!(!result.indices.contains(&9));
    assert!(result.error > 0. && result.error < 1.);
    let refused = run(result.error * 0.5);
    assert_eq!(refused.indices, faces);
    assert_eq!(refused.report.stop, ClosedStop::ErrorLimit);
}

#[test]
fn tiny_volume_headroom_must_not_appear_as_an_error_cap() {
    let mut points = POINTS;
    points[4] = [1., 1., -0.25];
    for fraction in [0., f64::from_bits(1)] {
        let result = simplify_solid(
            &FACES,
            Positions::from_packed(&points),
            SimplifySettings {
                target_index_count: 12,
                target_error: 10.,
                options: Default::default(),
            },
            SolidOptions {
                locked_vertices: &[0, 1, 2, 3],
                max_volume_change: Some(fraction),
                ..Default::default()
            },
            &mut Workspace::default(),
        )
        .unwrap();
        assert_eq!(result.indices, FACES);
        assert_eq!(result.report.stop, ClosedStop::TopologyOrGeometry);
        assert!(result.report.rejected_geometry > 0);
    }
}

#[test]
fn unconstrained_solid_reproduces_plain_guard() {
    let positions = Positions::from_packed(&POINTS);
    let settings = SimplifySettings {
        target_index_count: 12,
        target_error: 1.,
        options: Default::default(),
    };
    let mut workspace = Workspace::default();
    let expected =
        meshoptimizer_rs::simplify_closed_guarded(&FACES, positions, settings, &mut workspace)
            .unwrap();
    let usage = workspace.usage();
    let actual = simplify_solid(
        &FACES,
        positions,
        settings,
        SolidOptions::default(),
        &mut workspace,
    )
    .unwrap();
    assert_eq!(actual, expected);
    assert_eq!(workspace.usage(), usage);
}
