#![cfg(feature = "intersection-guard")]

use meshoptimizer_rs::{
    measure_spans, repair_closed_intersections, simplify_closed_guarded,
    simplify_solid_with_probes, Error, Limits, Positions, SimplifyOptions, SimplifySettings,
    SolidOptions, SpanKind, SpanProbe, Workspace,
};

fn slab(p: &mut Vec<[f32; 3]>, ix: &mut Vec<u32>, bottom: f32, top: f32) {
    let n = p.len() as u32;
    for z in [bottom, top] {
        p.extend([[0., 0., z], [1., 0., z], [1., 1., z], [0., 1., z]]);
    }
    ix.extend(
        [
            0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7,
            6, 3, 0, 4, 3, 4, 7,
        ]
        .map(|i| i + n),
    );
}

fn settings(n: usize) -> SimplifySettings {
    SimplifySettings {
        target_index_count: n,
        target_error: 2.,
        options: SimplifyOptions::EMPTY,
    }
}

#[test]
fn thin_walls_and_air_gap_are_measured_before_and_after_reduction() {
    for axis in 0..3 {
        let (mut p, mut ix) = (vec![], vec![]);
        slab(&mut p, &mut ix, 0., 0.015625);
        slab(&mut p, &mut ix, 0.046875, 0.0625);
        // Cyclic coordinate permutations keep the orientation.
        for point in &mut p {
            point.rotate_right((axis + 1) % 3);
        }
        let probes = [0.0078125, 0.02734375, 0.0546875].map(|z| {
            let mut origin = [0.27, 0.58, z];
            origin.rotate_right((axis + 1) % 3);
            SpanProbe { origin, axis }
        });
        let mut ws = Workspace::default();
        let pos = Positions::from_packed(&p);
        let before = measure_spans(&ix, pos, &probes, &mut ws).unwrap();
        assert_eq!(before[0].kind, SpanKind::Wall);
        assert_eq!(before[1].kind, SpanKind::Clearance);
        assert_eq!(before[2].kind, SpanKind::Wall);
        assert_eq!(before[0].width(), 0.015625);
        assert_eq!(before[1].width(), 0.03125);
        assert_eq!(before[2].width(), 0.015625);
        let out = simplify_solid_with_probes(
            &ix,
            pos,
            settings(24),
            SolidOptions::default(),
            &probes,
            &mut ws,
        )
        .unwrap();
        assert!(out.report.collapses > 0);
        let after = measure_spans(&out.indices, pos, &probes, &mut ws).unwrap();
        for (old, new) in before.iter().zip(after.iter()) {
            assert_eq!(old.kind, new.kind);
            assert_eq!(old.distances, new.distances);
        }
        simplify_closed_guarded(&out.indices, pos, settings(out.indices.len()), &mut ws).unwrap();
    }
}

#[test]
fn open_rays_tangencies_nonfinite_points_and_zero_budgets_are_refused() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    let pos = Positions::from_packed(&p);
    for (axis, origin) in [
        (3, [0.5; 3]),
        (2, [1., 0.5, 0.5]),
        (2, [0.5, 0.5, 0.]),
        (2, [0.5, 0.5, 2.]),
        (1, [f32::NAN; 3]),
    ] {
        let probes = [SpanProbe { axis, origin }];
        let mut ws = Workspace::default();
        assert_eq!(
            measure_spans(&ix, pos, &probes, &mut ws),
            Err(Error::InvalidParameter)
        );
        assert_eq!(
            simplify_solid_with_probes(
                &ix,
                pos,
                settings(12),
                SolidOptions::default(),
                &probes,
                &mut ws
            ),
            Err(Error::InvalidParameter)
        );
    }
    for limits in [
        Limits {
            max_work: 0,
            ..Limits::default()
        },
        Limits {
            max_bytes: 0,
            ..Limits::default()
        },
    ] {
        let mut ws = Workspace::new(limits);
        assert_eq!(
            measure_spans(&ix, pos, &[], &mut ws),
            Err(Error::LimitExceeded)
        );
        assert_eq!(
            repair_closed_intersections(&ix, pos, 3, 1., &mut ws),
            Err(Error::LimitExceeded)
        );
    }
}

#[test]
fn a_crossed_ridge_can_change_diagonal_without_moving_vertices() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    p[4][2] = 2.;
    p[6][2] = 2.;
    // A small tetrahedron straddles the high diagonal. The alternate
    // triangulation puts the entire top patch below this tetrahedron.
    p.extend([
        [0.44, 0.46, 1.8],
        [0.55, 0.45, 1.8],
        [0.5, 0.56, 1.8],
        [0.5, 0.5, 2.2],
    ]);
    ix.extend([8, 10, 9, 8, 9, 11, 9, 10, 11, 10, 8, 11]);
    let pos = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    let audit = repair_closed_intersections(&ix, pos, 0, 0., &mut ws).unwrap();
    assert!(audit.original_pairs > 0);
    assert_eq!(audit.remaining_pairs, audit.original_pairs);
    assert_eq!(audit.indices, ix);
    let stopped = repair_closed_intersections(&ix, pos, 1, 0., &mut ws).unwrap();
    assert_eq!(stopped, audit);
    let fixed = repair_closed_intersections(&ix, pos, 1, 0.34, &mut ws).unwrap();
    assert_eq!(fixed.flips, 1);
    assert_eq!(fixed.remaining_pairs, 0);
    assert_eq!(fixed.indices.len(), ix.len());
    assert!((fixed.volume_change_bound - 1. / 3.).abs() < 1e-10);
    simplify_closed_guarded(&fixed.indices, pos, settings(ix.len()), &mut ws).unwrap();
    let clean = repair_closed_intersections(&fixed.indices, pos, 4, 2., &mut ws).unwrap();
    assert_eq!(clean.original_pairs, 0);
    assert_eq!(clean.indices, fixed.indices);
    assert_eq!(
        repair_closed_intersections(&ix, pos, 1, f64::NAN, &mut ws),
        Err(Error::InvalidParameter)
    );
    assert_eq!(
        repair_closed_intersections(&ix[..ix.len() - 3], pos, 1, 1., &mut ws),
        Err(Error::InvalidTopology)
    );
}

#[test]
fn intersecting_tetrahedra_cannot_create_an_existing_diagonal() {
    let p = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    let mut points = p.to_vec();
    points.extend(p.map(|v| v.map(|c| c + 0.125)));
    let ix = [0, 2, 1, 0, 1, 3, 1, 2, 3, 2, 0, 3];
    let mut faces = ix.to_vec();
    faces.extend(ix.map(|i| i + 4));
    let out = repair_closed_intersections(
        &faces,
        Positions::from_packed(&points),
        100,
        1.,
        &mut Workspace::default(),
    )
    .unwrap();
    assert!(out.remaining_pairs > 0);
    assert_eq!(out.indices, faces);
    assert_eq!(out.flips, 0);
}
