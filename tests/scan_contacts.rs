#![cfg(feature = "intersection-guard")]

use meshoptimizer_rs::{
    close_scan_holes, reconstruct_fragmented_scan, reconstruct_scan_preserving, Error, Limits,
    LodQualityOptions, Positions, PreservedScan, ScanConstraints, ScanRepairOptions, Workspace,
};

// Oppositely wound, open ends of a triangular prism. Neither singleton
// can close on its own and the caller did not authorize discarding debris.
const POINTS: [[f32; 3]; 6] = [
    [0., 0., 0.],
    [1., 0., 0.],
    [0., 1., 0.],
    [0., 0., 1.],
    [1., 0., 1.],
    [0., 1., 1.],
];
const INDICES: [u32; 6] = [0, 2, 1, 3, 4, 5];

fn options() -> ScanRepairOptions {
    ScanRepairOptions {
        max_passes: 1,
        max_hole_edges: 6,
        max_relative_deviation: 1.,
        ..Default::default()
    }
}

fn bounds() -> ScanConstraints<'static> {
    ScanConstraints {
        directions: &[[0., 0., 1.]],
        max_edge_length: 2.,
        ..Default::default()
    }
}

fn run(
    opt: ScanRepairOptions,
    limits: ScanConstraints<'_>,
    ws: &mut Workspace,
) -> Result<PreservedScan, Error> {
    reconstruct_fragmented_scan(
        &INDICES,
        Positions::from_packed(&POINTS),
        opt,
        &LodQualityOptions::default(),
        limits,
        ws,
    )
}

#[test]
fn joins_open_prism_only_with_permission_and_retains_source_faces() {
    let mut ws = Workspace::default();
    let pos = Positions::from_packed(&POINTS);
    assert_eq!(
        reconstruct_scan_preserving(
            &INDICES,
            pos,
            options(),
            &LodQualityOptions::default(),
            bounds(),
            &mut ws
        ),
        Err(Error::InvalidTopology)
    );
    let result = run(options(), bounds(), &mut ws).unwrap();
    assert!(result.removed_faces.is_empty());
    assert_eq!(&result.indices[..INDICES.len()], &INDICES);
    assert_eq!(result.indices.len(), 24);
    assert_eq!(result.landmarks.len(), 2);
    assert_eq!(
        close_scan_holes(&result.indices, pos, 0, 0., &mut ws)
            .unwrap()
            .indices,
        result.indices
    );
}

#[test]
fn fragments_enforce_edge_pass_hole_deviation_and_distance_limits() {
    let mut ws = Workspace::default();
    for opt in [
        ScanRepairOptions {
            max_passes: 0,
            ..options()
        },
        ScanRepairOptions {
            max_hole_edges: 2,
            ..options()
        },
        ScanRepairOptions {
            max_relative_deviation: 0.,
            ..options()
        },
    ] {
        assert_eq!(run(opt, bounds(), &mut ws), Err(Error::InvalidTopology));
    }
    for limits in [
        ScanConstraints {
            max_edge_length: 1.,
            ..bounds()
        },
        ScanConstraints {
            max_sampled_distance: Some(0.),
            ..bounds()
        },
    ] {
        assert_eq!(run(options(), limits, &mut ws), Err(Error::InvalidTopology));
    }
}

#[test]
fn fragment_budget_covers_initial_failure_seams_and_final_checks() {
    let mut ws = Workspace::default();
    let result = run(options(), bounds(), &mut ws).unwrap();
    let limits = Limits {
        max_bytes: ws.usage().bytes,
        max_work: ws.usage().work,
    };
    assert_eq!(
        run(options(), bounds(), &mut Workspace::new(limits)).unwrap(),
        result
    );
    for short in [
        Limits {
            max_bytes: limits.max_bytes - 1,
            ..limits
        },
        Limits {
            max_work: limits.max_work - 1,
            ..limits
        },
    ] {
        assert!(run(options(), bounds(), &mut Workspace::new(short)).is_err());
    }
}

#[test]
fn crossing_fragments_consume_both_explicit_removal_limits() {
    let mut p = POINTS.to_vec();
    p.extend_from_slice(&[
        [0.1, 0.1, 0.5],
        [0.6, 0.1, 0.5],
        [0.1, 0.6, 0.5],
        [0.2, 0.2, 0.25],
        [0.2, 0.2, 0.75],
        [0.4, 0.2, 0.25],
    ]);
    let mut ix = INDICES.to_vec();
    ix.extend_from_slice(&[6, 7, 8, 9, 10, 11]);
    let solve = |removed, isolated| {
        reconstruct_fragmented_scan(
            &ix,
            Positions::from_packed(&p),
            ScanRepairOptions {
                max_removed_faces: removed,
                max_isolated_triangles: isolated,
                ..options()
            },
            &LodQualityOptions::default(),
            bounds(),
            &mut Workspace::default(),
        )
    };
    assert_eq!(solve(1, 2), Err(Error::InvalidTopology));
    assert_eq!(solve(2, 1), Err(Error::InvalidTopology));
    let out = solve(2, 2).unwrap();
    assert_eq!(out.removed_faces, [2, 3]);
    assert!(out.indices.starts_with(&INDICES));
    assert!(out.indices.iter().all(|&v| v < 6));
}

#[test]
fn bounded_seam_extension_keeps_the_opening_limit() {
    let mesh = run(
        ScanRepairOptions {
            max_hole_edges: 4,
            ..options()
        },
        bounds(),
        &mut Workspace::default(),
    )
    .unwrap();
    assert_eq!(mesh.indices.len(), 24);
    assert!(mesh.indices.starts_with(&INDICES));
    assert_eq!(
        close_scan_holes(
            &mesh.indices,
            Positions::from_packed(&POINTS),
            0,
            0.,
            &mut Workspace::default()
        )
        .unwrap()
        .indices,
        mesh.indices
    );
}
