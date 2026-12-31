#![cfg(feature = "intersection-guard")]

use meshoptimizer_rs::{
    measure_lod_quality, measure_spans, reconstruct_scan, reconstruct_scan_preserving,
    reconstruct_scan_with_detail, repair_closed_intersections, repair_closed_with_relocation,
    simplify_closed_guarded, simplify_solid_with_probes, suggest_span_probes, Error, Limits,
    LodQualityMesh, LodQualityOptions, Positions, PreservedScan, RelocationOptions,
    ScanConstraints, ScanRepairOptions, SimplifyOptions, SimplifySettings, SolidOptions, SpanKind,
    SpanProbe, Workspace,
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
    let allowed = RelocationOptions {
        max_flips: 1,
        max_moves: 1,
        max_displacement: 0.25,
        volume_budget: 0.34,
        ..Default::default()
    };
    let mixed = repair_closed_with_relocation(&ix, pos, allowed, &mut ws).unwrap();
    assert_eq!(mixed.positions, p);
    assert_eq!(mixed.repair.indices, fixed.indices);
    assert_eq!(mixed.repair.flips, 1);
    assert_eq!(mixed.attempted_moves, 0);
    assert!(mixed.moved_vertices.is_empty());
    assert_eq!(mixed.repair.remaining_pairs, 0);
    let pinned = repair_closed_with_relocation(
        &ix,
        pos,
        RelocationOptions {
            locked_vertices: &[4, 5, 6, 7],
            max_moves: 0,
            ..allowed
        },
        &mut ws,
    )
    .unwrap();
    assert_eq!(pinned.repair, audit);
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

// The lower tip penetrates the upper tetrahedron by 1/64 unit.
// Both tetrahedra already contain every possible edge.
fn add_tips(p: &mut Vec<[f32; 3]>, ix: &mut Vec<u32>, offset: f32) {
    for (z, tip) in [(0., 1.015625), (1., 2.)] {
        let start = p.len() as u32;
        p.extend([
            [offset - 1., -1., z],
            [offset + 1., -1., z],
            [offset, 2., z],
            [offset, 0., tip],
        ]);
        ix.extend([0, 2, 1, 0, 1, 3, 1, 2, 3, 2, 0, 3].map(|i| start + i));
    }
}

fn tip_limits() -> RelocationOptions<'static> {
    RelocationOptions {
        max_flips: 4,
        max_moves: 1,
        max_displacement: 0.125,
        volume_budget: 0.04,
        locked_vertices: &[0, 1, 2, 4, 5, 6, 7],
    }
}

#[test]
fn relocation_clears_a_contact_that_has_no_alternate_diagonal() {
    let (mut p, mut ix) = (vec![], vec![]);
    add_tips(&mut p, &mut ix, 0.);
    let mut ws = Workspace::default();
    for shift in [[0., 0., 0.], [2048., -16., 256.]] {
        for axis in 0..3 {
            let input = p
                .iter()
                .map(|&v| {
                    let mut v = [v[0] + shift[0], v[1] + shift[1], v[2] + shift[2]];
                    v.rotate_left(axis);
                    v
                })
                .collect::<Vec<_>>();
            let pos = Positions::from_packed(&input);
            let fixed = repair_closed_intersections(&ix, pos, 100, 1., &mut ws).unwrap();
            assert_eq!(fixed.flips, 0);
            assert_eq!(fixed.remaining_pairs, 3);
            let out = repair_closed_with_relocation(&ix, pos, tip_limits(), &mut ws).unwrap();
            assert_eq!(out.repair.original_pairs, 3);
            assert_eq!(out.repair.remaining_pairs, 0);
            assert_eq!(out.repair.indices, ix);
            assert_eq!(out.moved_vertices, [3]);
            assert_eq!(out.max_displacement, 0.03125);
            assert!(out.attempted_moves > 1);
            // Base area is 3. V = area * height / 3.
            assert!((0.03125..0.03125000001).contains(&out.repair.volume_change_bound));
            let mut expected = input.clone();
            expected[3][2 - axis] -= 0.03125;
            assert_eq!(out.positions, expected);
            let final_pos = Positions::from_packed(&out.positions);
            simplify_closed_guarded(&ix, final_pos, settings(ix.len()), &mut ws).unwrap();
            let clean =
                repair_closed_with_relocation(&ix, final_pos, tip_limits(), &mut ws).unwrap();
            assert_eq!(clean.positions, out.positions);
            assert_eq!(clean.attempted_moves, 0);
            assert_eq!(clean.repair.original_pairs, 0);

            let floats = input
                .iter()
                .flat_map(|&[x, y, z]| [11., x, y, z])
                .collect::<Vec<_>>();
            let layout = Positions::from_interleaved(&floats, input.len(), 4, 1).unwrap();
            assert_eq!(
                repair_closed_with_relocation(&ix, layout, tip_limits(), &mut ws).unwrap(),
                out
            );
        }
    }
}

#[test]
fn relocation_rejects_tangency_tight_budgets_and_invalid_inputs() {
    let (mut p, mut ix) = (vec![], vec![]);
    add_tips(&mut p, &mut ix, 0.);
    let pos = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    for limits in [
        RelocationOptions {
            max_displacement: 0.015625,
            ..tip_limits()
        },
        RelocationOptions {
            volume_budget: 0.015625,
            ..tip_limits()
        },
        RelocationOptions {
            max_moves: 0,
            ..tip_limits()
        },
        RelocationOptions {
            locked_vertices: &[0, 1, 2, 3, 4, 5, 6, 7],
            ..tip_limits()
        },
        RelocationOptions::default(),
    ] {
        let out = repair_closed_with_relocation(&ix, pos, limits, &mut ws).unwrap();
        assert_eq!(out.repair.remaining_pairs, 3);
        assert!(out.moved_vertices.is_empty());
        assert_eq!(out.max_displacement, 0.);
        assert_eq!(out.repair.volume_change_bound, 0.);
        assert_eq!(out.positions, p);
        assert_eq!(out.repair.indices, ix);
    }
    for limits in [
        RelocationOptions {
            max_displacement: -1.,
            ..tip_limits()
        },
        RelocationOptions {
            max_displacement: f64::INFINITY,
            ..tip_limits()
        },
        RelocationOptions {
            volume_budget: f64::NAN,
            ..tip_limits()
        },
        RelocationOptions {
            locked_vertices: &[8],
            ..tip_limits()
        },
    ] {
        assert_eq!(
            repair_closed_with_relocation(&ix, pos, limits, &mut ws),
            Err(Error::InvalidParameter)
        );
    }
    assert_eq!(
        repair_closed_with_relocation(&ix[..ix.len() - 3], pos, tip_limits(), &mut ws),
        Err(Error::InvalidTopology)
    );
}

#[test]
fn relocation_caps_are_cumulative_and_workspace_limits_are_enforced() {
    let (mut p, mut ix) = (vec![], vec![]);
    add_tips(&mut p, &mut ix, 0.);
    add_tips(&mut p, &mut ix, 4.);
    let pos = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    let options = RelocationOptions {
        locked_vertices: &[0, 1, 2, 4, 5, 6, 7, 8, 9, 10, 12, 13, 14, 15],
        max_moves: usize::MAX,
        volume_budget: 0.1,
        ..tip_limits()
    };
    for limited in [
        RelocationOptions {
            max_moves: 1,
            ..options
        },
        RelocationOptions {
            volume_budget: 0.05,
            ..options
        },
    ] {
        let out = repair_closed_with_relocation(&ix, pos, limited, &mut ws).unwrap();
        assert_eq!(out.moved_vertices, [3]);
        assert_eq!(out.repair.original_pairs, 6);
        assert_eq!(out.repair.remaining_pairs, 3);
        let audit = repair_closed_intersections(
            &ix,
            Positions::from_packed(&out.positions),
            0,
            0.,
            &mut ws,
        )
        .unwrap();
        assert_eq!(audit.original_pairs, out.repair.remaining_pairs);
    }
    let out = repair_closed_with_relocation(&ix, pos, options, &mut ws).unwrap();
    assert_eq!(out.moved_vertices, [3, 11]);
    assert_eq!(out.repair.remaining_pairs, 0);
    assert!((0.0625..0.06250000001).contains(&out.repair.volume_change_bound));
    let usage = ws.usage();
    let exact = Limits {
        max_bytes: usage.bytes,
        max_work: usage.work,
    };
    assert_eq!(
        repair_closed_with_relocation(&ix, pos, options, &mut Workspace::new(exact)).unwrap(),
        out
    );
    for limits in [
        Limits {
            max_bytes: usage.bytes - 1,
            ..exact
        },
        Limits {
            max_work: usage.work - 1,
            ..exact
        },
    ] {
        assert_eq!(
            repair_closed_with_relocation(&ix, pos, options, &mut Workspace::new(limits)),
            Err(Error::LimitExceeded)
        );
    }
}

#[test]
fn automatic_probes_on_two_shells_survive_guarded_reduction() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 0.015625);
    slab(&mut p, &mut ix, 0.046875, 0.0625);
    let mut ws = Workspace::default();
    for axis in 0..3 {
        for point in &mut p {
            point.rotate_right(1);
        }
        let pos = Positions::from_packed(&p);
        let mut selected = Vec::new();
        for (kind, width, count) in [
            (SpanKind::Wall, 0.015625, 4),
            (SpanKind::Clearance, 0.03125, 2),
        ] {
            let probes = suggest_span_probes(&ix, pos, kind, width, usize::MAX, &mut ws).unwrap();
            assert_eq!(probes.len(), count);
            assert!(probes.iter().all(|probe| probe.axis == axis));
            assert_eq!(
                probes,
                suggest_span_probes(&ix, pos, kind, width, ix.len() / 3, &mut ws).unwrap()
            );
            assert!(
                suggest_span_probes(&ix, pos, kind, width * 0.99, ix.len(), &mut ws)
                    .unwrap()
                    .is_empty()
            );
            let measurements = measure_spans(&ix, pos, &probes, &mut ws).unwrap();
            for (i, m) in measurements.iter().enumerate() {
                assert_eq!((m.kind, m.width()), (kind, width));
                assert!(!measurements[..i].iter().any(|other| other.faces == m.faces));
            }
            // One line per feature leaves some faces available to simplify.
            selected.extend(probes.into_iter().step_by(2));
        }
        let before = measure_spans(&ix, pos, &selected, &mut ws).unwrap();
        let reduced = simplify_solid_with_probes(
            &ix,
            pos,
            settings(24),
            SolidOptions::default(),
            &selected,
            &mut ws,
        )
        .unwrap();
        assert!(reduced.report.collapses > 0);
        let after = measure_spans(&reduced.indices, pos, &selected, &mut ws).unwrap();
        for (a, b) in before.iter().zip(&after) {
            assert_eq!(a.kind, b.kind);
            assert_eq!(a.distances, b.distances);
        }
        simplify_closed_guarded(
            &reduced.indices,
            pos,
            settings(reduced.indices.len()),
            &mut ws,
        )
        .unwrap();
    }
}

#[test]
fn probe_search_skips_unrepresentable_midpoints_and_rejects_bad_inputs() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 1., 1f32.next_up());
    let pos = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    let kind = SpanKind::Wall;
    assert!(suggest_span_probes(&ix, pos, kind, 0.25, 256, &mut ws)
        .unwrap()
        .is_empty());
    assert!(suggest_span_probes(&ix, pos, kind, 2., 0, &mut ws)
        .unwrap()
        .is_empty());
    for w in [0., -1., f64::INFINITY, f64::NAN] {
        assert_eq!(
            suggest_span_probes(&ix, pos, kind, w, 1, &mut ws),
            Err(Error::InvalidParameter)
        );
    }
    assert_eq!(
        suggest_span_probes(&ix[3..], pos, kind, 1., 1, &mut ws),
        Err(Error::InvalidTopology)
    );
    assert_eq!(
        suggest_span_probes(
            &ix,
            pos,
            kind,
            1.,
            1,
            &mut Workspace::new(Limits {
                max_work: 0,
                ..Default::default()
            })
        ),
        Err(Error::LimitExceeded)
    );
    let (mut p, mut ix) = (vec![], vec![]);
    add_tips(&mut p, &mut ix, 0.);
    assert_eq!(
        suggest_span_probes(&ix, Positions::from_packed(&p), kind, 1., 1, &mut ws),
        Err(Error::InvalidTopology)
    );
}

#[test]
fn relocation_cannot_trade_the_original_contact_for_a_new_one() {
    let (mut p, mut ix) = (vec![], vec![]);
    add_tips(&mut p, &mut ix, 0.);
    // The usual 1/32 displacement would put the lower tip through a
    // previously clear inner shell. The candidate must be rolled back.
    p.extend([
        [-0.002, -0.002, 0.95],
        [0.002, -0.002, 0.95],
        [0., 0.004, 0.95],
        [0., 0., 0.99],
    ]);
    ix.extend([8, 10, 9, 8, 9, 11, 9, 10, 11, 10, 8, 11]);
    let mut ws = Workspace::default();
    let mut bad = p.clone();
    bad[3][2] = 0.984375;
    let audit =
        repair_closed_intersections(&ix, Positions::from_packed(&bad), 0, 0., &mut ws).unwrap();
    assert!(audit.original_pairs > 0);
    let out = repair_closed_with_relocation(&ix, Positions::from_packed(&p), tip_limits(), &mut ws)
        .unwrap();
    assert_eq!(out.repair.original_pairs, 3);
    assert_eq!(out.repair.remaining_pairs, 3);
    assert!(out.attempted_moves > 0);
    assert!(out.moved_vertices.is_empty());
    assert_eq!(out.positions, p);
}

#[test]
fn scan_closure_preserves_indices_and_requires_a_complete_solid() {
    use meshoptimizer_rs::{close_scan_holes, fill_holes};
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    ix.drain(6..12);
    p[6][2] += 0.04;
    let pos = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    let strict = fill_holes(&ix, pos, 4, &mut ws).unwrap();
    assert_eq!(strict.report.ambiguous.len(), 1);
    for (limit, tolerance) in [(3, 0.1), (4, 0.001)] {
        assert_eq!(
            close_scan_holes(&ix, pos, limit, tolerance, &mut ws),
            Err(Error::InvalidTopology)
        );
    }
    for value in [f64::NAN, f64::INFINITY, -0.01, 1.1] {
        assert_eq!(
            close_scan_holes(&ix, pos, 4, value, &mut ws),
            Err(Error::InvalidParameter)
        );
    }
    let out = close_scan_holes(&ix, pos, 4, 0.05, &mut ws).unwrap();
    let usage = ws.usage();
    assert_eq!(&out.indices[..ix.len()], ix);
    assert_eq!(out.indices.len(), 36);
    assert_eq!(out.report.filled.len(), 1);
    let same = close_scan_holes(&out.indices, pos, 0, 0., &mut ws).unwrap();
    assert_eq!(out.indices, same.indices);
    assert!(same.report.filled.is_empty());
    let limits = Limits {
        max_bytes: usage.bytes,
        max_work: usage.work,
    };
    assert_eq!(
        close_scan_holes(&ix, pos, 4, 0.05, &mut Workspace::new(limits)).unwrap(),
        out
    );
    for short in [
        Limits {
            max_bytes: usage.bytes - 1,
            ..limits
        },
        Limits {
            max_work: usage.work - 1,
            ..limits
        },
    ] {
        assert!(close_scan_holes(&ix, pos, 4, 0.05, &mut Workspace::new(short)).is_err());
    }
}

#[test]
fn scan_closure_rejects_a_cap_pierced_by_an_independent_shell() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    ix.drain(6..12);
    slab(&mut p, &mut ix, 0.5, 1.5);
    for point in &mut p[8..] {
        point[0] = 0.25 + point[0] * 0.5;
        point[1] = 0.25 + point[1] * 0.5;
    }
    let pos = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    let raw = meshoptimizer_rs::fill_holes(&ix, pos, 4, &mut ws).unwrap();
    assert_eq!(raw.report.filled.len(), 1);
    assert_eq!(
        meshoptimizer_rs::close_scan_holes(&ix, pos, 4, 0.1, &mut ws),
        Err(Error::InvalidTopology)
    );
}

#[test]
fn scan_zero_tolerance_survives_cancellation_in_both_directions() {
    use meshoptimizer_rs::close_scan_holes;

    let n = (1_u32 << 20) as f32;
    let mut ws = Workspace::default();
    // In exact arithmetic the missing face is planar. Dotting the second
    // vertex with its area normal in f64 rounds -(n³ + 1) to -n³,
    // leaving a spurious residual of 1.
    let tetra = [[0., 0., 0.], [n, n + 1., 1.], [n - 1., n, n], [1., 0., 0.]];
    let sides = [0, 1, 3, 1, 2, 3, 2, 0, 3];
    let out = close_scan_holes(&sides, Positions::from_packed(&tetra), 3, 0., &mut ws).unwrap();
    assert_eq!(out.indices.len(), 12);
    assert_eq!(out.report.filled.len(), 1);

    // Conversely, the area normal of this loop is (-n²,-1,n²-n+1).
    // Corners 1 and 3 have a true dot product of -1 that rounds to zero.
    let warped = [
        [0., 0., 0.],
        [2. * n, 3., 2. * n + 2.],
        [n - 1., n, n],
        [n, 2., n + 1.],
        [0., 1.75, n + 2.],
    ];
    let sides = [0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4];
    let pos = Positions::from_packed(&warped);
    assert_eq!(
        close_scan_holes(&sides, pos, 4, 0., &mut ws),
        Err(Error::InvalidTopology)
    );
    let out = close_scan_holes(&sides, pos, 4, 1e-6, &mut ws).unwrap();
    assert_eq!(out.report.filled.len(), 1);
}

#[test]
fn scan_exact_plane_search_skips_collinear_leading_vertices() {
    use meshoptimizer_rs::close_scan_holes;

    let mut p = [
        [0., 0., 0.],
        [1., 0., 0.],
        [2., 0., 0.],
        [2., 2., 0.],
        [0., 2., 0.],
        [1., 1., -1.],
    ];
    let sides = [0, 1, 5, 1, 2, 5, 2, 3, 5, 3, 4, 5, 4, 0, 5];
    let mut ws = Workspace::default();
    let out = close_scan_holes(&sides, Positions::from_packed(&p), 5, 0., &mut ws).unwrap();
    assert_eq!(out.indices.len(), 24);
    p[4][2] = f32::from_bits(1);
    assert_eq!(
        close_scan_holes(&sides, Positions::from_packed(&p), 5, 0., &mut ws),
        Err(Error::InvalidTopology)
    );
}

#[test]
fn scan_budget_releases_boundary_scratch_but_keeps_output_live() {
    use meshoptimizer_rs::{close_scan_holes, fill_holes, HoleLoop};

    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    ix.drain(6..12);
    // Spare vertex slots grow the closed-surface link arrays, making
    // validation the peak even on platforms with small pointer widths.
    p.extend([[0.; 3]; 256]);
    let pos = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    // Independently measure both stages using the same positive tolerance.
    let cap = fill_holes(&ix, pos, 4, &mut ws).unwrap();
    let fill = ws.usage();
    simplify_closed_guarded(&cap.indices, pos, settings(cap.indices.len()), &mut ws).unwrap();
    let guard = ws.usage();
    let r = &cap.report;
    let reports = r.filled.capacity()
        + r.too_large.capacity()
        + r.non_simple.capacity()
        + r.ambiguous.capacity();
    let live = cap.indices.capacity() * size_of::<u32>() + reports * size_of::<HoleLoop>();
    assert!(live + guard.bytes > fill.bytes);
    let limits = Limits {
        max_bytes: live + guard.bytes,
        max_work: fill.work + guard.work,
    };
    let mut limited = Workspace::new(limits);
    assert_eq!(
        close_scan_holes(&ix, pos, 4, 1e-6, &mut limited).unwrap(),
        cap
    );
    assert_eq!(limited.usage().bytes, limits.max_bytes);
    assert_eq!(limited.usage().work, limits.max_work);
    let mut short = Workspace::new(Limits {
        max_bytes: limits.max_bytes - 1,
        ..limits
    });
    assert_eq!(
        close_scan_holes(&ix, pos, 4, 1e-6, &mut short),
        Err(Error::LimitExceeded)
    );
}

#[test]
fn scan_cancellation_is_ordered_and_cannot_erase_a_component() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    let original = ix.clone();
    ix.extend([1, 0, 2, 1, 2, 0, 7, 4, 6]);
    let opt = ScanRepairOptions {
        max_removed_faces: 3,
        ..Default::default()
    };
    let mut ws = Workspace::default();
    let pos = Positions::from_packed(&p);
    assert_eq!(
        reconstruct_scan(&ix, pos, Default::default(), &mut ws),
        Err(Error::InvalidTopology)
    );
    let out = reconstruct_scan(&ix, pos, opt, &mut ws).unwrap();
    assert_eq!(out.indices, original);
    assert_eq!(out.removed_faces, [12, 13, 14]);
    assert_eq!(out.duplicate_faces, 3);
    assert_eq!(out.passes, 0);
    assert!(out.caps.is_empty());
    p.extend([[2., 0., 0.], [3., 0., 0.], [3., 1., 0.]]);
    ix.extend([8, 9, 10, 9, 8, 10]);
    assert_eq!(
        reconstruct_scan(
            &ix,
            Positions::from_packed(&p),
            ScanRepairOptions {
                max_removed_faces: 5,
                ..opt
            },
            &mut ws
        ),
        Err(Error::InvalidTopology)
    );
}

fn touching_tips() -> (Vec<[f32; 3]>, Vec<u32>, ScanRepairOptions) {
    let mut p = vec![[0., 0., 0.]];
    let mut ix = Vec::new();
    for z in [1., -1.] {
        let n = p.len() as u32;
        p.extend([
            [0., 0., 2. * z],
            [1., 0., z],
            [0., 1., z],
            [-1., 0., z],
            [0., -1., z],
        ]);
        for i in 0..4 {
            let (mut a, mut b) = (n + 1 + i, n + 1 + (i + 1) % 4);
            if z < 0. {
                core::mem::swap(&mut a, &mut b);
            }
            ix.extend([0, b, a, n, a, b]);
        }
    }
    let opt = ScanRepairOptions {
        max_removed_faces: 8,
        max_passes: 1,
        max_isolated_triangles: 0,
        max_hole_edges: 4,
        max_relative_deviation: 0.,
    };
    (p, ix, opt)
}

#[test]
fn scan_trims_two_disconnected_fans_at_a_shared_tip() {
    let (p, ix, opt) = touching_tips();
    let pos = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    for limit in [
        ScanRepairOptions {
            max_removed_faces: 7,
            ..opt
        },
        ScanRepairOptions {
            max_passes: 0,
            ..opt
        },
        ScanRepairOptions {
            max_hole_edges: 3,
            ..opt
        },
    ] {
        assert_eq!(
            reconstruct_scan(&ix, pos, limit, &mut ws),
            Err(Error::InvalidTopology)
        );
    }
    let out = reconstruct_scan(&ix, pos, opt, &mut ws).unwrap();
    assert_eq!(out.removed_faces, [0, 2, 4, 6, 8, 10, 12, 14]);
    assert_eq!(out.passes, 1);
    assert_eq!(out.duplicate_faces, 0);
    assert_eq!(out.caps.len(), 2);
    assert_eq!(out.indices.len(), 36);
    assert_eq!(
        reconstruct_scan(&out.indices, pos, Default::default(), &mut ws)
            .unwrap()
            .indices,
        out.indices
    );
}

#[test]
fn scan_discards_extra_sheet_at_nonmanifold_edge() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    p.push([0., -1., 1.]);
    ix.extend([4, 5, 8]);
    let opt = ScanRepairOptions {
        max_removed_faces: 8,
        max_passes: 1,
        max_isolated_triangles: 0,
        max_hole_edges: 8,
        max_relative_deviation: 1.,
    };
    let out = reconstruct_scan(
        &ix,
        Positions::from_packed(&p),
        opt,
        &mut Workspace::default(),
    )
    .unwrap();
    assert_eq!(out.removed_faces, [2, 3, 4, 5, 7, 10, 11, 12]);
    assert_eq!(out.caps.len(), 1);
    assert_eq!(out.passes, 1);
    assert!(out.indices.iter().all(|i| ![4, 5, 8].contains(i)));
}

#[test]
fn scan_cap_avoids_existing_diagonal_and_charges_both_attempts() {
    // Projected ear clipping would re-use 1--3 and duplicate the first face.
    let p = [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.125], [0., 1., 0.]];
    let ix = [0, 1, 3, 1, 2, 3];
    let pos = Positions::from_packed(&p);
    let opt = ScanRepairOptions {
        max_hole_edges: 4,
        max_relative_deviation: 0.2,
        ..Default::default()
    };
    let mut ws = Workspace::default();
    assert_eq!(
        reconstruct_scan(
            &ix,
            pos,
            ScanRepairOptions {
                max_relative_deviation: 0.,
                ..opt
            },
            &mut ws
        ),
        Err(Error::InvalidTopology)
    );
    let out = reconstruct_scan(&ix, pos, opt, &mut ws).unwrap();
    assert_eq!(&out.indices[..6], ix);
    assert_eq!(out.indices.len(), 12);
    assert!(out.indices[6..]
        .as_chunks::<3>()
        .0
        .iter()
        .all(|t| t.contains(&0) && t.contains(&2)));
    let usage = ws.usage();
    let limits = Limits {
        max_bytes: usage.bytes,
        max_work: usage.work,
    };
    assert_eq!(
        reconstruct_scan(&ix, pos, opt, &mut Workspace::new(limits)).unwrap(),
        out
    );
    for short in [
        Limits {
            max_bytes: usage.bytes - 1,
            ..limits
        },
        Limits {
            max_work: usage.work - 1,
            ..limits
        },
    ] {
        assert!(reconstruct_scan(&ix, pos, opt, &mut Workspace::new(short)).is_err());
    }
}

#[test]
fn scan_reconstruction_validates_before_trimming() {
    let mut p = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
    let mut ws = Workspace::default();
    let pos = Positions::from_packed(&p);
    let opt = ScanRepairOptions {
        max_removed_faces: 10,
        max_passes: 5,
        max_isolated_triangles: 0,
        max_hole_edges: 4,
        max_relative_deviation: 1.,
    };
    assert_eq!(
        reconstruct_scan(
            &[0, 1, 2],
            pos,
            ScanRepairOptions {
                max_relative_deviation: f64::NAN,
                ..opt
            },
            &mut ws
        ),
        Err(Error::InvalidParameter)
    );
    assert_eq!(
        reconstruct_scan(&[0, 1, 3], pos, opt, &mut ws),
        Err(Error::IndexOutOfBounds)
    );
    for indices in [
        &[][..],
        &[0, 1],
        &[0, 0, 2],
        &[0, 1, 2],
        &[0, 1, 2, 2, 1, 0],
    ] {
        assert_eq!(
            reconstruct_scan(indices, pos, opt, &mut ws),
            Err(Error::InvalidTopology)
        );
    }
    p[0][0] = f32::NAN;
    assert_eq!(
        reconstruct_scan(
            &[0, 1, 2, 2, 1, 0],
            Positions::from_packed(&p),
            opt,
            &mut ws
        ),
        Err(Error::NumericalFailure)
    );
}

#[test]
fn scan_stranded_face_needs_a_spare_pass_and_removal_budget() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    // The first pass removes the overused edge 4--5 and its incident fan.
    // The triangle at the end of the strip then has no remaining neighbors.
    p.extend([[0., -1., 1.], [1., -1., 1.], [0., -2., 1.]]);
    ix.extend([4, 5, 8, 4, 8, 9, 8, 10, 9]);
    let opt = ScanRepairOptions {
        max_removed_faces: 10,
        max_passes: 2,
        max_isolated_triangles: 0,
        max_hole_edges: 8,
        max_relative_deviation: 1.,
    };
    let pos = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    for short in [
        ScanRepairOptions {
            max_passes: 1,
            ..opt
        },
        ScanRepairOptions {
            max_removed_faces: 9,
            ..opt
        },
    ] {
        assert_eq!(
            reconstruct_scan(&ix, pos, short, &mut ws),
            Err(Error::InvalidTopology)
        );
    }
    let out = reconstruct_scan(&ix, pos, opt, &mut ws).unwrap();
    assert_eq!(out.removed_faces, [2, 3, 4, 5, 7, 10, 11, 12, 13, 14]);
    assert_eq!(out.passes, 2);
    assert_eq!(out.caps.len(), 1);
    // Make the last triangle an original independent component instead.
    ix.drain(39..42);
    p.push([1., -2., 1.]);
    let n = ix.len();
    ix[n - 3] = 11;
    assert_eq!(
        reconstruct_scan(&ix, Positions::from_packed(&p), opt, &mut ws),
        Err(Error::InvalidTopology)
    );
}

#[test]
fn scan_original_singleton_requires_explicit_permission_and_never_waives_a_pair() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    let original = ix.clone();
    p.extend([[2., 0., 0.], [3., 0., 0.], [3., 1., 0.]]);
    ix.extend([8, 9, 10]);
    let pos = Positions::from_packed(&p);
    let opt = ScanRepairOptions {
        max_passes: 1,
        max_removed_faces: 2,
        max_isolated_triangles: 1,
        ..Default::default()
    };
    let mut ws = Workspace::default();
    for denied in [
        ScanRepairOptions {
            max_isolated_triangles: 0,
            ..opt
        },
        ScanRepairOptions {
            max_removed_faces: 0,
            ..opt
        },
        ScanRepairOptions {
            max_passes: 0,
            ..opt
        },
    ] {
        assert_eq!(
            reconstruct_scan(&ix, pos, denied, &mut ws),
            Err(Error::InvalidTopology)
        );
    }
    let result = reconstruct_scan(&ix, pos, opt, &mut ws).unwrap();
    assert_eq!(result.removed_faces, [12]);
    assert_eq!(result.isolated_triangles, 1);
    assert_eq!(result.indices, original);
    ix.extend([8, 10, 9]);
    assert_eq!(
        reconstruct_scan(
            &ix,
            pos,
            ScanRepairOptions {
                max_isolated_triangles: 2,
                ..opt
            },
            &mut ws
        ),
        Err(Error::InvalidTopology)
    );
}

#[test]
fn scan_folded_flap_is_trimmed_before_caps_are_added() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    ix.drain(6..12);
    // A flap attached at 4--5 lies inside the wall. Both endpoints
    // have a single fan, but the overlap goes beyond the shared edge.
    p.push([0.25, 0., 0.75]);
    ix.extend([4, 5, 8]);
    let pos = Positions::from_packed(&p);
    let opt = ScanRepairOptions {
        max_passes: 1,
        max_removed_faces: 6,
        max_hole_edges: 8,
        max_relative_deviation: 1.,
        ..Default::default()
    };
    let mut ws = Workspace::default();
    for denied in [
        ScanRepairOptions {
            max_passes: 0,
            ..opt
        },
        ScanRepairOptions {
            max_removed_faces: 5,
            ..opt
        },
    ] {
        assert_eq!(
            reconstruct_scan(&ix, pos, denied, &mut ws),
            Err(Error::InvalidTopology)
        );
    }
    let out = reconstruct_scan(&ix, pos, opt, &mut ws).unwrap();
    assert_eq!(out.passes, 1);
    assert_eq!(out.removed_faces, [2, 3, 5, 8, 9, 10]);
    assert_eq!(out.caps.len(), 1);
    assert!(out.indices.iter().all(|i| ![4, 5, 8].contains(i)));
}

#[test]
fn scan_trims_interior_folds_on_a_mesh_without_open_edges() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    ix.drain(6..12);
    // Dent the roof until its tip lies on the front wall. Every edge
    // still has a mate. The first roof triangle folds back over the wall.
    p.push([0.25, 0., 0.75]);
    ix.extend([4, 5, 8, 5, 6, 8, 6, 7, 8, 7, 4, 8]);
    let pos = Positions::from_packed(&p);
    let opt = ScanRepairOptions {
        max_passes: 1,
        max_removed_faces: 8,
        max_hole_edges: 6,
        max_relative_deviation: 1.,
        ..Default::default()
    };
    let mut ws = Workspace::default();
    for denied in [
        ScanRepairOptions {
            max_passes: 0,
            ..opt
        },
        ScanRepairOptions {
            max_removed_faces: 7,
            ..opt
        },
    ] {
        assert_eq!(
            reconstruct_scan(&ix, pos, denied, &mut ws),
            Err(Error::InvalidTopology)
        );
    }
    let out = reconstruct_scan(&ix, pos, opt, &mut ws).unwrap();
    assert_eq!(out.passes, 1);
    assert_eq!(out.removed_faces, [2, 3, 5, 8, 9, 10, 11, 13]);
    assert_eq!(out.caps.len(), 1);
    assert_eq!(
        reconstruct_scan(&out.indices, pos, Default::default(), &mut ws)
            .unwrap()
            .indices,
        out.indices
    );
}

#[test]
fn detailed_scan_recovers_one_tip_without_welding_the_two_shells() {
    let (mut p, mut ix, mut opt) = touching_tips();
    // Only the first copy may be restored. An isolated source face
    // must not be reattached to an unrelated hole or escape its budget.
    ix.extend_from_within(..3);
    p.extend([[3., 0., 0.], [4., 0., 0.], [3., 1., 0.]]);
    ix.extend([11, 12, 13]);
    opt.max_removed_faces += 2;
    let pos = Positions::from_packed(&p);
    let mut samples = LodQualityOptions::default();
    samples.samples_per_unit_area = 32.;
    let mut ws = Workspace::default();
    assert_eq!(
        reconstruct_scan_with_detail(&ix, pos, opt, &samples, &mut ws),
        Err(Error::InvalidTopology)
    );
    // Trimming the pinch takes the first pass. Clearing the detached
    // triangle requires its own pass as well as removal permission.
    opt.max_isolated_triangles = 1;
    assert_eq!(
        reconstruct_scan_with_detail(&ix, pos, opt, &samples, &mut ws),
        Err(Error::InvalidTopology)
    );
    opt.max_passes = 2;
    assert_eq!(
        reconstruct_scan_with_detail(
            &ix,
            pos,
            ScanRepairOptions {
                max_isolated_triangles: 0,
                ..opt
            },
            &samples,
            &mut ws
        ),
        Err(Error::InvalidTopology)
    );
    let base = reconstruct_scan(&ix, pos, opt, &mut ws).unwrap();
    let result = reconstruct_scan_with_detail(&ix, pos, opt, &samples, &mut ws).unwrap();
    let mesh = &result.mesh;
    assert_eq!(result.restored_faces, 4);
    assert_eq!(mesh.caps.len(), 1);
    assert_eq!(mesh.caps[0].edges, 4);
    assert_eq!(mesh.removed_faces.len(), 6);
    assert_eq!(&mesh.removed_faces[4..], &[16, 17]);
    assert_eq!((mesh.duplicate_faces, mesh.isolated_triangles), (1, 1));
    let mut kept = Vec::new();
    for (i, t) in ix.as_chunks::<3>().0.iter().enumerate() {
        if !mesh.removed_faces.contains(&(i as u32)) {
            kept.extend_from_slice(t);
        }
    }
    assert_eq!(mesh.indices.len(), kept.len() + 6);
    assert_eq!(mesh.indices[..kept.len()], kept);
    assert_eq!(mesh.indices.iter().filter(|&&i| i == 0).count(), 4);
    assert_eq!(
        reconstruct_scan(&mesh.indices, pos, Default::default(), &mut ws)
            .unwrap()
            .indices,
        mesh.indices
    );
    let source = LodQualityMesh::new(&ix, pos);
    for (out, stats) in [
        (&base.indices, result.baseline),
        (&mesh.indices, result.quality),
    ] {
        assert_eq!(
            stats,
            measure_lod_quality(source, LodQualityMesh::new(out, pos), &samples, &mut ws).unwrap()
        );
    }
    assert!(result.quality.symmetric.rms < result.baseline.symmetric.rms);
    assert!(result.quality.level_to_source.max <= result.baseline.level_to_source.max);
    assert!(result.quality.source_to_level.max <= result.baseline.source_to_level.max);
}

#[test]
fn scan_detail_shares_one_budget_and_checks_all_limits_before_recovery() {
    let (p, ix, opt) = touching_tips();
    let pos = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    let samples = LodQualityOptions::default();
    let run = |ws: &mut Workspace| reconstruct_scan_with_detail(&ix, pos, opt, &samples, ws);
    let fitted = run(&mut ws).unwrap();
    assert_eq!(fitted.restored_faces, 4);
    let usage = ws.usage();
    let limits = Limits {
        max_bytes: usage.bytes,
        max_work: usage.work,
    };
    assert_eq!(run(&mut Workspace::new(limits)).unwrap(), fitted);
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
        assert_eq!(run(&mut Workspace::new(short)), Err(Error::LimitExceeded));
    }
    let short = ScanRepairOptions {
        max_removed_faces: 7,
        ..opt
    };
    assert_eq!(
        reconstruct_scan_with_detail(&ix, pos, short, &samples, &mut ws),
        Err(Error::InvalidTopology)
    );
    for n in [-1., f64::INFINITY, f64::NAN] {
        let mut bad = samples;
        bad.samples_per_unit_area = n;
        assert_eq!(
            reconstruct_scan_with_detail(&ix, pos, opt, &bad, &mut ws),
            Err(Error::InvalidParameter)
        );
    }
}

#[test]
fn scan_detail_keeps_a_clean_surface_and_reports_both_directions_on_caps() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    let pos = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    let mut samples = LodQualityOptions::default();
    samples.samples_per_unit_area = 64.;
    let clean =
        reconstruct_scan_with_detail(&ix, pos, Default::default(), &samples, &mut ws).unwrap();
    assert_eq!(clean.mesh.indices, ix);
    assert_eq!(clean.baseline, clean.quality);
    assert_eq!(clean.restored_faces, 0);
    ix.drain(6..12);
    let opt = ScanRepairOptions {
        max_hole_edges: 4,
        ..Default::default()
    };
    let open = reconstruct_scan_with_detail(&ix, pos, opt, &samples, &mut ws).unwrap();
    assert_eq!(open.mesh.caps.len(), 1);
    assert_eq!(open.restored_faces, 0);
    assert!(open.quality.source_to_level.max < 1e-12);
    assert!(open.quality.level_to_source.max > 0.3);
}

#[test]
fn scan_detail_checks_the_middle_of_a_cap_even_at_zero_density() {
    // The new face joins the three unit axes. Its vertices all have
    // distance zero from the original mesh, but its center is 1/3 away.
    let p = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    let input = [0, 2, 1, 0, 1, 3, 2, 0, 3];
    let mut samples = LodQualityOptions::default();
    for density in [0., f64::from_bits(1), 1.] {
        samples.samples_per_unit_area = density;
        let result = reconstruct_scan_with_detail(
            &input,
            Positions::from_packed(&p),
            ScanRepairOptions {
                max_hole_edges: 3,
                ..Default::default()
            },
            &samples,
            &mut Workspace::default(),
        )
        .unwrap();
        assert!((result.sampled_max() - 1. / 3.).abs() < 1e-12);
        assert_eq!(result.centroid_max, result.baseline_centroid_max);
        if density == 0. {
            assert_eq!(result.quality.symmetric.max, 0.);
        }
    }
}

fn preserving(
    ix: &[u32],
    p: &[[f32; 3]],
    opt: ScanRepairOptions,
    bounds: ScanConstraints<'_>,
    ws: &mut Workspace,
) -> Result<PreservedScan, Error> {
    reconstruct_scan_preserving(
        ix,
        Positions::from_packed(p),
        opt,
        &LodQualityOptions::default(),
        bounds,
        ws,
    )
}

#[test]
fn preserving_connects_only_trimmed_rims_and_shares_workspace_limits() {
    let (mut p, mut ix, opt) = touching_tips();
    // A genuine second component, even within the stitch distance.
    slab(&mut p, &mut ix, 2.25, 2.5);
    let mut ws = Workspace::default();
    let bounds = ScanConstraints {
        directions: &[[0., 0., 1.], [1., 1., 0.]],
        required_vertices: &[0, 6],
        max_edge_length: 3.,
        ..Default::default()
    };
    let run = |ws: &mut Workspace| preserving(&ix, &p, opt, bounds, ws);
    let result = run(&mut ws).unwrap();
    let usage = ws.usage();
    assert_eq!((result.bridges, result.inserted_vertices), (1, 0));
    assert!(result.indices.contains(&0));
    assert!(result.indices.contains(&6));
    let pos = Positions::from_packed(&p);
    let shape = meshoptimizer_rs::analyze_mesh(
        &result.indices,
        pos,
        meshoptimizer_rs::AnalyzeOptions::EMPTY,
        &mut ws,
    )
    .unwrap();
    assert_eq!(shape.components, 2);
    assert_eq!(
        meshoptimizer_rs::close_scan_holes(&result.indices, pos, 0, 0., &mut ws)
            .unwrap()
            .indices,
        result.indices
    );
    let original = ix
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
        .filter(|(i, _)| !result.removed_faces.contains(&(*i as u32)))
        .flat_map(|(_, t)| t.iter().copied())
        .collect::<Vec<_>>();
    assert_eq!(original, &result.indices[..original.len()]);
    let quality = measure_lod_quality(
        LodQualityMesh::new(&ix, pos),
        LodQualityMesh::new(&result.indices, pos),
        &LodQualityOptions::default(),
        &mut ws,
    )
    .unwrap();
    assert_eq!(result.quality, quality);
    let limits = Limits {
        max_bytes: usage.bytes,
        max_work: usage.work,
    };
    assert_eq!(run(&mut Workspace::new(limits)).unwrap(), result);
    for short in [
        Limits {
            max_bytes: usage.bytes - 1,
            ..limits
        },
        Limits {
            max_work: usage.work - 1,
            ..limits
        },
    ] {
        assert_eq!(run(&mut Workspace::new(short)), Err(Error::LimitExceeded));
    }
    for denied in [
        ScanConstraints::default(),
        ScanConstraints {
            max_edge_length: 0.1,
            ..bounds
        },
        ScanConstraints {
            max_sampled_distance: Some(0.),
            ..bounds
        },
    ] {
        assert_eq!(
            preserving(&ix, &p, opt, denied, &mut ws),
            Err(Error::InvalidTopology)
        );
    }
    assert_eq!(run(&mut ws).unwrap(), result);
}

#[test]
fn preserving_canceled_triangles_do_not_join_independent_shells() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    slab(&mut p, &mut ix, 2., 3.);
    let original = ix.clone();
    ix.extend([4, 5, 8, 4, 8, 5]);
    let policy = ScanRepairOptions {
        max_removed_faces: 8,
        ..Default::default()
    };
    for max_edge_length in [0., 100.] {
        let repair = preserving(
            &ix,
            &p,
            policy,
            ScanConstraints {
                max_edge_length,
                ..Default::default()
            },
            &mut Workspace::default(),
        )
        .unwrap();
        assert_eq!(repair.bridges, 0);
        assert_eq!(repair.indices, original);
        assert_eq!(repair.removed_faces, [24, 25]);
    }
}

#[test]
fn preserving_support_recovers_a_canceled_point_only_on_explicit_request() {
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 1.);
    p.push([0.75, 0.25, 1.25]);
    p.push([1., 1., 100.]); // Unreferenced by the scan.
    ix.extend([4, 5, 8, 5, 4, 8]);
    let opt = ScanRepairOptions {
        max_removed_faces: 3,
        ..Default::default()
    };
    let mut ws = Workspace::default();
    let bounds = ScanConstraints {
        max_edge_length: 1.5,
        directions: &[[0., 0., -1.]],
        allow_canceled_points: true,
        ..Default::default()
    };
    let out = preserving(&ix, &p, opt, bounds, &mut ws).unwrap();
    assert_eq!(out.inserted_vertices, 1);
    assert_eq!(out.indices.iter().filter(|&&v| v == 8).count(), 3);
    assert!(!out.indices.contains(&9));
    assert_eq!(out.removed_faces, [2, 12, 13]);
    let pin = ScanConstraints {
        directions: &[],
        required_vertices: &[8, 8],
        ..bounds
    };
    let pinned = preserving(&ix, &p, opt, pin, &mut ws).unwrap();
    assert_eq!(pinned.indices, out.indices);
    assert_eq!(pinned.landmarks, [8]);
    assert_eq!(out.landmarks.len(), 2);
    assert_eq!(out.landmarks[1], 8);
    let reduced = meshoptimizer_rs::simplify_solid(
        &out.indices,
        Positions::from_packed(&p),
        settings(12),
        SolidOptions {
            locked_vertices: &out.landmarks,
            ..Default::default()
        },
        &mut ws,
    )
    .unwrap();
    assert!(reduced.indices.len() < out.indices.len());
    assert!(out.landmarks.iter().all(|id| reduced.indices.contains(id)));
    assert_eq!(
        preserving(
            &ix,
            &p,
            ScanRepairOptions {
                max_removed_faces: 2,
                ..opt
            },
            bounds,
            &mut ws
        ),
        Err(Error::InvalidTopology)
    );
    for denied in [
        ScanConstraints {
            allow_canceled_points: false,
            ..bounds
        },
        ScanConstraints {
            required_vertices: &[9],
            ..bounds
        },
        ScanConstraints {
            max_edge_length: 0.5,
            ..pin
        },
    ] {
        assert_eq!(
            preserving(&ix, &p, opt, denied, &mut ws),
            Err(Error::InvalidTopology)
        );
    }
    assert_eq!(
        preserving(
            &ix,
            &p,
            opt,
            ScanConstraints {
                required_vertices: &[10],
                ..pin
            },
            &mut ws
        ),
        Err(Error::IndexOutOfBounds)
    );
    for invalid in [
        ScanConstraints {
            max_edge_length: -1.,
            ..bounds
        },
        ScanConstraints {
            max_edge_length: f64::INFINITY,
            ..bounds
        },
        ScanConstraints {
            max_sampled_distance: Some(f64::NAN),
            ..bounds
        },
        ScanConstraints {
            directions: &[[0.; 3]],
            ..bounds
        },
        ScanConstraints {
            directions: &[[f32::NAN, 0., 0.]],
            ..bounds
        },
    ] {
        assert_eq!(
            preserving(&ix, &p, opt, invalid, &mut ws),
            Err(Error::InvalidParameter)
        );
    }
}

#[test]
fn preserving_directional_order_survives_cancellation_and_does_not_absorb_islands() {
    let p = [
        [0., 0., 0.],
        [-1., 0., 0.],
        [0., -1., 0.],
        [0., 0., -1.],
        [1., 1., -1.],
        [1., 0., -1.],
        [2., 0., -2.],
    ];
    let ix = [0, 1, 2, 0, 3, 1, 0, 2, 3, 1, 3, 2, 4, 5, 6];
    let opt = ScanRepairOptions {
        max_passes: 1,
        max_removed_faces: 3,
        max_isolated_triangles: 1,
        ..Default::default()
    };
    let mut ws = Workspace::default();
    let out = preserving(&ix, &p, opt, ScanConstraints::default(), &mut ws).unwrap();
    assert_eq!(out.removed_faces, [4]);
    let large = (1u64 << 60) as f32;
    let bounds = ScanConstraints {
        max_edge_length: 10.,
        directions: &[[large, 1., large]],
        allow_canceled_points: true,
        ..Default::default()
    };
    // The true maximum +1 is reached only by the missing isolated triangle.
    // Summing a rounded dot product instead would spuriously accept 0.
    assert_eq!(
        preserving(&ix, &p, opt, bounds, &mut ws),
        Err(Error::InvalidTopology)
    );
}

#[test]
fn preserving_requires_the_intended_wall_and_clearance_in_the_rebuilt_solid() {
    use meshoptimizer_rs::ScanSpan;
    let (mut p, mut ix) = (vec![], vec![]);
    slab(&mut p, &mut ix, 0., 0.125);
    slab(&mut p, &mut ix, 0.25, 0.375);
    ix.drain(6..12);
    let opt = ScanRepairOptions {
        max_hole_edges: 4,
        ..Default::default()
    };
    let wall = ScanSpan {
        probe: SpanProbe {
            origin: [0.2, 0.4, 0.0625],
            axis: 2,
        },
        kind: SpanKind::Wall,
        min_width: 0.125,
        max_width: 0.125,
    };
    let gap = ScanSpan {
        probe: SpanProbe {
            origin: [0.2, 0.4, 0.1875],
            axis: 2,
        },
        kind: SpanKind::Clearance,
        ..wall
    };
    let run = |spans: &[ScanSpan]| {
        preserving(
            &ix,
            &p,
            opt,
            ScanConstraints {
                spans,
                ..Default::default()
            },
            &mut Workspace::default(),
        )
    };
    let out = run(&[wall, gap]).unwrap();
    assert_eq!(out.indices.len(), 72);
    for deny in [
        ScanSpan {
            kind: SpanKind::Wall,
            ..gap
        },
        ScanSpan {
            min_width: 0.13,
            max_width: 0.15,
            ..wall
        },
        ScanSpan {
            min_width: 0.,
            max_width: 0.12,
            ..gap
        },
        ScanSpan {
            probe: SpanProbe {
                origin: [2., 2., 2.],
                axis: 2,
            },
            ..wall
        },
    ] {
        assert_eq!(run(&[deny]), Err(Error::InvalidTopology));
    }
    for invalid in [
        ScanSpan {
            min_width: 0.2,
            ..wall
        },
        ScanSpan {
            max_width: f64::INFINITY,
            ..wall
        },
        ScanSpan {
            probe: SpanProbe {
                axis: 3,
                ..wall.probe
            },
            ..wall
        },
    ] {
        assert_eq!(run(&[invalid]), Err(Error::InvalidParameter));
    }
}
