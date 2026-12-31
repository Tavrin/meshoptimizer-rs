#![cfg(feature = "intersection-guard")]

use meshoptimizer_rs::{
    close_scan_holes, reconstruct_fragmented_scan, reconstruct_scan_preserving, Error, Limits,
    LodQualityOptions, Positions, PreservedScan, ScanConstraints, ScanRepairOptions, Workspace,
};

// An outward-wound tetrahedron and a detached triangle above its top face.
const POINTS: [[f32; 3]; 7] = [
    [0., 0., 0.],
    [1., 0., 0.],
    [0., 1., 0.],
    [0., 0., -1.],
    [0.25, 0.25, 0.25],
    [0.375, 0.25, 0.125],
    [0.25, 0.375, 0.125],
];
const INDICES: [u32; 15] = [0, 1, 2, 0, 3, 1, 0, 2, 3, 1, 3, 2, 4, 5, 6];

fn options() -> ScanRepairOptions {
    ScanRepairOptions {
        max_passes: 1,
        max_removed_faces: 2,
        max_isolated_triangles: 1,
        ..Default::default()
    }
}

fn bounds() -> ScanConstraints<'static> {
    ScanConstraints {
        directions: &[[0., 0., 1.]],
        max_edge_length: 1.,
        ..Default::default()
    }
}

fn repair(
    indices: &[u32],
    points: &[[f32; 3]],
    options: ScanRepairOptions,
    bounds: ScanConstraints<'_>,
    ws: &mut Workspace,
) -> Result<PreservedScan, Error> {
    reconstruct_fragmented_scan(
        indices,
        Positions::from_packed(points),
        options,
        &LodQualityOptions::default(),
        bounds,
        ws,
    )
}

#[test]
fn isolated_support_needs_explicit_fragment_mode_and_respects_budgets() {
    let mut ws = Workspace::default();
    let positions = Positions::from_packed(&POINTS);
    assert_eq!(
        reconstruct_scan_preserving(
            &INDICES,
            positions,
            options(),
            &LodQualityOptions::default(),
            bounds(),
            &mut ws,
        ),
        Err(Error::InvalidTopology)
    );
    let run = |ws: &mut Workspace| repair(&INDICES, &POINTS, options(), bounds(), ws);
    let out = run(&mut ws).unwrap();
    let usage = ws.usage();
    assert_eq!(out.landmarks, [3, 4]);
    assert_eq!(out.removed_faces, [0, 4]);
    assert_eq!(out.inserted_vertices, 1);
    assert_eq!(&out.indices[..9], &INDICES[3..12]);
    assert_eq!(&out.indices[9..], &[0, 1, 4, 1, 2, 4, 2, 0, 4]);
    assert_eq!(
        close_scan_holes(&out.indices, positions, 0, 0., &mut ws)
            .unwrap()
            .indices,
        out.indices
    );
    let tight = Limits {
        max_work: usage.work,
        max_bytes: usage.bytes,
    };
    assert_eq!(run(&mut Workspace::new(tight)).unwrap(), out);
    for short in [
        Limits {
            max_bytes: usage.bytes - 1,
            ..tight
        },
        Limits {
            max_work: usage.work - 1,
            ..tight
        },
    ] {
        assert_eq!(run(&mut Workspace::new(short)), Err(Error::LimitExceeded));
    }
    let no_requests = ScanConstraints {
        directions: &[],
        ..bounds()
    };
    let unmodified = repair(&INDICES, &POINTS, options(), no_requests, &mut ws).unwrap();
    assert_eq!(unmodified.indices, INDICES[..12]);
    assert_eq!(unmodified.removed_faces, [4]);
    assert_eq!(unmodified.inserted_vertices, 0);
    let pin = ScanConstraints {
        required_vertices: &[4, 4],
        ..no_requests
    };
    let pinned = repair(&INDICES, &POINTS, options(), pin, &mut ws).unwrap();
    assert_eq!(pinned.indices, out.indices);
    assert_eq!(pinned.landmarks, [4]);
}

#[test]
fn isolated_support_requires_a_local_unambiguous_outward_patch() {
    let mut ws = Workspace::default();
    for denied in [
        ScanRepairOptions {
            max_removed_faces: 1,
            ..options()
        },
        ScanRepairOptions {
            max_isolated_triangles: 0,
            ..options()
        },
    ] {
        assert_eq!(
            repair(&INDICES, &POINTS, denied, bounds(), &mut ws),
            Err(Error::InvalidTopology)
        );
    }
    for denied in [
        ScanConstraints {
            max_edge_length: 0.5,
            ..bounds()
        },
        ScanConstraints {
            max_sampled_distance: Some(0.),
            ..bounds()
        },
    ] {
        assert_eq!(
            repair(&INDICES, &POINTS, options(), denied, &mut ws),
            Err(Error::InvalidTopology)
        );
    }
    let mut long = POINTS;
    long[5][0] = 2.;
    assert_eq!(
        repair(&INDICES, &long, options(), bounds(), &mut ws),
        Err(Error::InvalidTopology)
    );
    let pin = ScanConstraints {
        required_vertices: &[4],
        directions: &[],
        ..bounds()
    };
    let mut inside = POINTS;
    for p in &mut inside[4..] {
        p[2] = -p[2];
    }
    assert_eq!(
        repair(&INDICES, &inside, options(), pin, &mut ws),
        Err(Error::InvalidTopology)
    );
    // Two nearby solids, both within range of the requested landmark.
    let mut p = POINTS.to_vec();
    p.extend([
        [0., 0., 0.625],
        [0., 1., 0.625],
        [1., 0., 0.625],
        [0., 0., 1.625],
    ]);
    let mut ix = INDICES.to_vec();
    ix.extend(INDICES[..12].iter().map(|&v| v + 7));
    assert_eq!(
        repair(&ix, &p, options(), pin, &mut ws),
        Err(Error::InvalidTopology)
    );
}

#[test]
fn restored_island_tip_cannot_authorize_another_point_on_the_same_fragment() {
    let mut points = POINTS;
    points[5] = [0.375, 0.25, -0.125];
    let mut ws = Workspace::default();
    let pin = |vertices: &[u32], ws: &mut Workspace| {
        repair(
            &INDICES,
            &points,
            options(),
            ScanConstraints {
                directions: &[],
                required_vertices: vertices,
                ..bounds()
            },
            ws,
        )
    };
    assert_eq!(pin(&[4, 4], &mut ws).unwrap().inserted_vertices, 1);
    for ids in [&[5][..], &[4, 5], &[5, 4]] {
        assert_eq!(pin(ids, &mut ws), Err(Error::InvalidTopology));
    }
}

#[test]
fn detached_landmark_near_a_broad_panel_is_ambiguous_even_with_distant_corners() {
    let mut points = POINTS.to_vec();
    points.extend([
        [-5., -5., 0.375],
        [-5., 6., 0.375],
        [6., -5., 0.375],
        [-5., -5., 2.],
    ]);
    let mut input = INDICES.to_vec();
    input.extend(INDICES[..12].iter().map(|&v| v + 7));
    let limits = ScanConstraints {
        directions: &[],
        required_vertices: &[4],
        ..bounds()
    };
    let mut ws = Workspace::default();
    assert_eq!(
        repair(&input, &points, options(), limits, &mut ws),
        Err(Error::InvalidTopology)
    );
    for v in &mut points[7..] {
        v[2] += 2.;
    }
    assert!(repair(&input, &points, options(), limits, &mut ws).is_ok());
}
