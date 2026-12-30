use meshoptimizer_rs::{
    analyze_mesh, simplify_closed, simplify_closed_with_kernel, AnalyzeOptions, ClosedMesh,
    ClosedStop, Error, Limits, Positions, SimplifyOptions, SimplifySettings, Workspace,
};

const OCT: [[f32; 3]; 6] = [
    [1., 0., 0.],
    [0., 1., 0.],
    [-1., 0., 0.],
    [0., -1., 0.],
    [0., 0., 1.],
    [0., 0., -1.],
];
const FACES: [u32; 24] = [
    4, 0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 5, 1, 0, 5, 2, 1, 5, 3, 2, 5, 0, 3,
];
const TETRA: [u32; 12] = [4, 0, 1, 4, 1, 2, 4, 2, 0, 0, 2, 1];

fn settings(target_index_count: usize) -> SimplifySettings {
    SimplifySettings {
        target_index_count,
        target_error: 1.,
        options: SimplifyOptions::EMPTY,
    }
}

fn reduce(p: &[[f32; 3]], faces: &[u32], target: usize) -> Result<ClosedMesh, Error> {
    simplify_closed(
        faces,
        Positions::from_packed(p),
        settings(target),
        &mut Workspace::default(),
    )
}

// Independent topology oracle: sorted edges and union-find rather than
// directed vertex links. Check collapsed faces geometrically as well.
fn verify(p: &[[f32; 3]], faces: &[u32], euler: &[isize], cuts: &[u32]) {
    let partition = |id: u32| cuts.partition_point(|&cut| cut <= id);
    let mut groups = vec![Vec::new(); euler.len()];
    for &[a, b, c] in faces.as_chunks::<3>().0 {
        assert_eq!(partition(a), partition(b));
        assert_eq!(partition(a), partition(c));
        groups[partition(a)].extend_from_slice(&[a, b, c]);
        let [a, b, c] = [a, b, c].map(|i| p[i as usize].map(f64::from));
        let area = (0..3).any(|i| {
            let j = (i + 1) % 3;
            (b[i] - a[i]) * (c[j] - a[j]) != (c[i] - a[i]) * (b[j] - a[j])
        });
        assert!(area);
    }
    for (group, &chi) in groups.iter().zip(euler) {
        let m = analyze_mesh(
            group,
            Positions::from_packed(p),
            AnalyzeOptions::EMPTY,
            &mut Workspace::default(),
        )
        .unwrap();
        assert_eq!(m.components, 1);
        assert_eq!(m.triangles * 3, group.len());
        assert_eq!(m.duplicate + m.reversed_duplicate + m.coincident_corners, 0);
        assert_eq!(m.orientation_conflicts + m.boundary_edges, 0);
        assert_eq!(m.non_manifold_edges + m.non_manifold_vertices, 0);
        assert_eq!(
            m.vertices as isize - m.edges as isize + m.triangles as isize,
            chi
        );
    }
}

#[test]
fn tetrahedron_shares_a_link_edge_even_with_only_two_common_neighbors() {
    let result = reduce(&OCT, &TETRA, 0).unwrap();
    assert_eq!(result.indices, TETRA);
    assert_eq!(result.report.collapses, 0);
    assert_eq!(result.report.rejected_topology, 6);
    assert_eq!(result.report.stop, ClosedStop::TopologyOrGeometry);
}

#[test]
fn rejects_borders_bow_ties_duplicate_and_invalid_faces_before_any_reduction() {
    for faces in [
        &[][..],
        &[0, 1, 2, 2, 1, 3],
        &FACES[..23],
        &FACES[3..],
        &[0, 1, 2, 0, 2, 1],
    ] {
        assert_eq!(
            reduce(&OCT, faces, faces.len()),
            Err(Error::InvalidTopology)
        );
    }
    for extra in [[4, 0, 1], [4, 1, 0], [4, 4, 0], [0, 2, 4]] {
        let mut faces = FACES.to_vec();
        faces.extend_from_slice(&extra);
        assert_eq!(reduce(&OCT, &faces, 0), Err(Error::InvalidTopology));
    }
    let mut wrong = FACES;
    wrong.swap(0, 1);
    assert_eq!(reduce(&OCT, &wrong, 0), Err(Error::InvalidTopology));
    let p = [OCT, OCT].concat();
    let mut bow_tie = FACES.to_vec();
    bow_tie.extend(FACES.map(|i| if i == 0 { 0 } else { i + 6 }));
    assert_eq!(reduce(&p, &bow_tie, 0), Err(Error::InvalidTopology));
    let mut collinear = OCT;
    collinear[4] = [0.5, 0.5, 0.];
    assert_eq!(reduce(&collinear, &FACES, 0), Err(Error::InvalidTopology));
    collinear[4] = OCT[0];
    assert_eq!(reduce(&collinear, &FACES, 0), Err(Error::InvalidTopology));
}

#[test]
fn bad_settings_indices_or_numbers_have_typed_errors() {
    let call = |s| {
        simplify_closed(
            &FACES,
            Positions::from_packed(&OCT),
            s,
            &mut Workspace::default(),
        )
    };
    assert_eq!(
        call(settings(FACES.len() + 1)),
        Err(Error::InvalidParameter)
    );
    for target_error in [-1., f32::NAN, f32::INFINITY] {
        assert_eq!(
            call(SimplifySettings {
                target_error,
                ..settings(0)
            }),
            Err(Error::InvalidParameter)
        );
    }
    for options in [
        SimplifyOptions::PRUNE,
        SimplifyOptions::PERMISSIVE,
        SimplifyOptions::LOCK_BORDER | SimplifyOptions::ERROR_ABSOLUTE,
    ] {
        assert_eq!(
            call(SimplifySettings {
                options,
                ..settings(0)
            }),
            Err(Error::UnknownFlags)
        );
    }
    assert_eq!(reduce(&OCT[..5], &FACES, 0), Err(Error::IndexOutOfBounds));
    let mut p = OCT;
    p[4][1] = f32::NAN;
    assert_eq!(reduce(&p, &FACES, 0), Err(Error::InvalidParameter));
}

#[test]
fn coincident_disconnected_shells_do_not_weld_or_vanish() {
    let p = [OCT, OCT].concat();
    let faces = [FACES, FACES.map(|i| i + 6)].concat();
    let result = reduce(&p, &faces, 0).unwrap();
    assert!(result.report.collapses >= 2);
    assert_eq!(result.report.stop, ClosedStop::TopologyOrGeometry);
    verify(&p, &result.indices, &[2, 2], &[6]);
}

#[test]
fn geometry_blocks_every_collapse_if_opposite_vertices_coincide() {
    // All eight indexed faces span the same triangle with nonzero area.
    // Moving any corner onto a neighbor flattens a surviving face.
    let p = [OCT[0], OCT[1], OCT[0], OCT[1], OCT[4], OCT[4]];
    let result = reduce(&p, &FACES, 0).unwrap();
    assert_eq!(result.indices, FACES);
    assert_eq!(result.report.rejected_geometry, 24);
    assert_eq!(result.report.stop, ClosedStop::TopologyOrGeometry);
}

#[test]
fn error_units_early_stops_and_nonmultiple_targets() {
    let run = |target_error, options| {
        simplify_closed(
            &FACES,
            Positions::from_packed(&OCT),
            SimplifySettings {
                target_error,
                options,
                ..settings(23)
            },
            &mut Workspace::default(),
        )
        .unwrap()
    };
    let relative = run(1., SimplifyOptions::EMPTY);
    let absolute = run(2., SimplifyOptions::ERROR_ABSOLUTE);
    assert_eq!(relative.report.stop, ClosedStop::TargetReached);
    assert_eq!(relative.report.target_index_count, 23);
    assert_eq!(relative.report.index_count, 18);
    assert_eq!(relative.report.collapses, 1);
    assert_eq!(relative.indices, absolute.indices);
    assert!(relative.error > 0. && relative.error <= 1.);
    assert_eq!(absolute.error, 2. * relative.error);
    for (error, options) in [
        (0., SimplifyOptions::EMPTY),
        (relative.error * 0.9, SimplifyOptions::EMPTY),
        (absolute.error * 0.9, SimplifyOptions::ERROR_ABSOLUTE),
    ] {
        let stopped = run(error, options);
        assert_eq!(stopped.report.stop, ClosedStop::ErrorLimit);
        assert_eq!(stopped.indices, FACES);
        assert_eq!(stopped.error, 0.);
    }
    assert_eq!(reduce(&OCT, &FACES, FACES.len()).unwrap().indices, FACES);
}

fn torus(n: u32, m: u32, mut seed: u32) -> (Vec<[f32; 3]>, Vec<u32>) {
    let mut points = Vec::new();
    let mut faces = Vec::new();
    let id = |i: u32, j: u32| (i % n) * m + j % m;
    for i in 0..n {
        for j in 0..m {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let u = std::f32::consts::TAU * (i as f32 / n as f32);
            let v = std::f32::consts::TAU * (j as f32 / m as f32);
            let r = 0.8 + (seed >> 24) as f32 * 0.001;
            let x = 3. + r * v.cos();
            points.push([x * u.cos(), x * u.sin(), r * v.sin()]);
            let [a, b, c, d] = [id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1)];
            if seed & 0x80000000 == 0 {
                faces.extend_from_slice(&[a, b, c, a, c, d]);
            } else {
                faces.extend_from_slice(&[a, b, d, b, c, d]);
            }
        }
    }
    (points, faces)
}

#[test]
fn randomized_tori_and_thin_folded_shells_keep_separate_euler_characteristics() {
    for seed in 0..24 {
        let (mut p, mut faces) = torus(10 + seed % 5, 6 + seed % 3, seed);
        let cut = p.len() as u32;
        let mut shell = OCT;
        shell[5] = [0., 0., 0.99999];
        p.extend(shell);
        faces.extend(FACES.map(|i| i + cut));
        let target = if seed % 2 == 0 { faces.len() / 2 } else { 0 };
        let result = reduce(&p, &faces, target).unwrap();
        assert!(result.indices.len() <= faces.len() / 2);
        assert_eq!(result.report.index_count, result.indices.len());
        assert_eq!(
            result.indices.len() + result.report.collapses * 6,
            faces.len()
        );
        verify(&p, &result.indices, &[0, 2], &[cut]);
        assert_eq!(result, reduce(&p, &faces, target).unwrap());
    }
}

#[test]
fn work_and_output_plus_scratch_are_charged_for_the_whole_call() {
    let (p, faces) = torus(18, 9, 83);
    let run =
        |ws: &mut Workspace| simplify_closed(&faces, Positions::from_packed(&p), settings(36), ws);
    let mut ws = Workspace::default();
    let result = run(&mut ws).unwrap();
    let usage = ws.usage();
    let exact = Limits {
        max_bytes: usage.bytes,
        max_work: usage.work,
    };
    assert!(usage.bytes > faces.len() * 4 && usage.work > faces.len() as u64);
    assert_eq!(run(&mut Workspace::new(exact)).unwrap(), result);
    for limits in [
        Limits {
            max_bytes: usage.bytes - 1,
            ..exact
        },
        Limits {
            max_work: usage.work - 1,
            ..exact
        },
        Limits {
            max_work: usage.work / 2,
            ..exact
        },
    ] {
        ws.set_limits(limits);
        assert_eq!(run(&mut ws), Err(Error::LimitExceeded));
        assert!(ws.usage().work <= limits.max_work && ws.usage().bytes <= limits.max_bytes);
        ws.set_limits(exact);
        assert_eq!(run(&mut ws).unwrap(), result);
    }
}

#[test]
fn reprice_before_eroding_an_expensive_disjoint_shell() {
    // At most 32 disjoint pairs fit in a pass on the 64-vertex torus.
    // Request 34 contractions. Exhausting the sorted list in the first
    // pass forces a collapse on the large shell despite the cheap next
    // pass available on the torus.
    let (mut p, mut faces) = torus(8, 8, 7);
    let cut = p.len() as u32;
    p.extend(OCT.map(|[x, y, z]| [1000. * x + 3000., 1000. * y, 1000. * z]));
    let shell = FACES.map(|i| i + cut);
    faces.extend(shell);
    let target = faces.len() - 34 * 6;
    let mut ws = Workspace::default();
    let run = |ws: &mut Workspace| {
        simplify_closed(
            &faces,
            Positions::from_packed(&p),
            SimplifySettings {
                target_error: 5000.,
                options: SimplifyOptions::ERROR_ABSOLUTE,
                ..settings(target)
            },
            ws,
        )
    };
    let result = run(&mut ws).unwrap();
    assert_eq!(result.report.stop, ClosedStop::TargetReached);
    assert_eq!(result.report.collapses, 34);
    assert!(result.indices.ends_with(&shell));
    assert!(result.error < 10.);
    verify(&p, &result.indices, &[0, 2], &[cut]);
    let usage = ws.usage();
    let mut limits = Limits {
        max_bytes: usage.bytes,
        max_work: usage.work,
    };
    assert_eq!(run(&mut Workspace::new(limits)).unwrap(), result);
    limits.max_work -= 1;
    assert_eq!(run(&mut Workspace::new(limits)), Err(Error::LimitExceeded));
}

#[test]
fn borrow_packed_positions_and_avoid_collapsing_scratch_at_unchanged_target() {
    let (p, faces) = torus(12, 9, 83);
    let records: Vec<_> = p.iter().flat_map(|&[x, y, z]| [7., x, y, z]).collect();
    let interleaved = Positions::from_interleaved(&records, p.len(), 4, 1).unwrap();
    let packed = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    let run = |view, count, ws: &mut Workspace| simplify_closed(&faces, view, settings(count), ws);
    let reference = run(packed, 36, &mut ws).unwrap();
    let packed_bytes = ws.usage().bytes;
    assert_eq!(run(interleaved, 36, &mut ws).unwrap(), reference);
    assert_eq!(
        ws.usage().bytes - packed_bytes,
        std::mem::size_of_val(p.as_slice())
    );
    let unchanged = run(packed, faces.len(), &mut ws).unwrap();
    assert_eq!(unchanged.indices, faces);
    assert_eq!(unchanged.error, 0.);
    assert_eq!(unchanged.report.collapses, 0);
    let small = Limits {
        max_bytes: ws.usage().bytes,
        ..Limits::default()
    };
    assert!(small.max_bytes < packed_bytes);
    ws.set_limits(small);
    assert_eq!(run(packed, 36, &mut ws), Err(Error::LimitExceeded));
    assert_eq!(run(packed, faces.len(), &mut ws).unwrap(), unchanged);
}

#[test]
fn validate_unordered_high_valence_rings_with_one_corner_word_each() {
    // A shuffled closed bipyramid with high-degree pole fans. Sorted
    // incident corner numbers do not form the link's cyclic order.
    let degree = 257;
    let mut p = vec![[0., 0., 1.], [0., 0., -1.]];
    let mut faces = Vec::new();
    for i in 0..degree {
        let azimuth = std::f32::consts::TAU * (i as f32 / degree as f32);
        p.push([azimuth.cos(), azimuth.sin(), 0.]);
        let j = (17 * i) % degree;
        let (a, b) = (2 + j, 2 + (j + 1) % degree);
        faces.extend_from_slice(&[0, a, b, 1, b, a]);
    }
    let mut ws = Workspace::default();
    let result = simplify_closed(
        &faces,
        Positions::from_packed(&p),
        settings(faces.len()),
        &mut ws,
    )
    .unwrap();
    assert_eq!(result.indices, faces);
    // Output + incident corners + CSR offsets + link successor table.
    assert_eq!(ws.usage().bytes, 4 * (2 * faces.len() + 2 * p.len() + 1));
    let reduced = reduce(&p, &faces, faces.len() / 2).unwrap();
    assert_eq!(reduced.report.stop, ClosedStop::TargetReached);
    verify(&p, &reduced.indices, &[2], &[]);
    faces.swap(1, 2);
    assert_eq!(reduce(&p, &faces, 0), Err(Error::InvalidTopology));
}

#[test]
fn absolute_error_cap_scales_with_the_positions_on_deep_reductions() {
    let (p, faces) = torus(14, 12, 91);
    let run = |factor: f32| {
        let points: Vec<_> = p.iter().map(|xyz| xyz.map(|x| x * factor)).collect();
        let limit = 0.125 * factor;
        let result = simplify_closed(
            &faces,
            Positions::from_packed(&points),
            SimplifySettings {
                target_error: limit,
                options: SimplifyOptions::ERROR_ABSOLUTE,
                ..settings(0)
            },
            &mut Workspace::default(),
        )
        .unwrap();
        assert_eq!(result.report.stop, ClosedStop::ErrorLimit);
        assert!(result.report.collapses > 0);
        assert!(result.error > 0. && result.error <= limit);
        verify(&points, &result.indices, &[0], &[]);
        (result.indices, result.report, result.error / factor)
    };
    let reference = run(1.);
    for factor in [2f32.powi(-64), 2f32.powi(64)] {
        assert_eq!(run(factor), reference);
    }
}

#[test]
fn reprice_as_soon_as_quota_is_met_inside_the_expensive_tail() {
    // All 36 edges of the tiny tetrahedra are cheaper than the first
    // requested 34 contractions, but none can collapse. The cheap prefix
    // cannot satisfy the pass quota. With at most 32 disjoint torus pairs,
    // exhausting the tail instead of stopping at quota damages the large
    // octahedron on the very first pass.
    let (mut p, mut faces) = torus(8, 8, 7);
    let mut cuts = Vec::new();
    for _ in 0..6 {
        let start = p.len() as u32;
        cuts.push(start);
        p.extend(OCT.map(|v| v.map(|c| c * 1e-5)));
        faces.extend(TETRA.map(|i| i + start));
    }
    let cut = p.len() as u32;
    cuts.push(cut);
    p.extend(OCT.map(|[x, y, z]| [1000. * x + 3000., 1000. * y, 1000. * z]));
    let shell = FACES.map(|i| i + cut);
    faces.extend(shell);
    let result = reduce(&p, &faces, faces.len() - 34 * 6).unwrap();
    assert_eq!(result.report.collapses, 34);
    assert!(result.report.rejected_topology >= 36);
    assert!(result.indices.ends_with(&shell));
    verify(&p, &result.indices, &[0, 2, 2, 2, 2, 2, 2, 2], &cuts);
}

#[test]
fn coarse_reduction_is_repeatable_with_exact_limits_and_after_exhaustion() {
    let (p, faces) = torus(36, 24, 7);
    let mut ws = Workspace::default();
    let run = |ws: &mut Workspace| {
        simplify_closed(&faces, Positions::from_packed(&p), settings(36 * 3), ws)
    };
    let result = run(&mut ws).unwrap();
    assert_eq!(result.report.stop, ClosedStop::TargetReached);
    assert_eq!(result.report.index_count, 108);
    verify(&p, &result.indices, &[0], &[]);
    let usage = ws.usage();
    let exact = Limits {
        max_bytes: usage.bytes,
        max_work: usage.work,
    };
    ws.set_limits(Limits {
        max_work: usage.work - 1,
        ..exact
    });
    assert_eq!(run(&mut ws), Err(Error::LimitExceeded));
    assert!(ws.usage().work < usage.work);
    ws.set_limits(exact);
    assert_eq!(run(&mut ws).unwrap(), result);
    assert_eq!(ws.usage(), usage);
}

#[test]
fn kernel_prevents_new_tangencies_that_pass_the_normal_test() {
    // Whichever axis vertex disappears, its two surviving faces would
    // span a coordinate plane through the center of this octahedron.
    assert_eq!(reduce(&OCT, &FACES, 18).unwrap().report.collapses, 1);
    let mut ws = Workspace::default();
    let run = |kernel, ws: &mut Workspace| {
        simplify_closed_with_kernel(
            &FACES,
            Positions::from_packed(&OCT),
            kernel,
            settings(18),
            ws,
        )
    };
    let kept = run([0.; 3], &mut ws).unwrap();
    assert_eq!(kept.indices, FACES);
    assert_eq!(kept.report.stop, ClosedStop::TopologyOrGeometry);
    assert_eq!(kept.report.rejected_geometry, 24);

    // From x < 0 a contraction removing the +x point is still allowed.
    let point = [-0.25, 0., 0.];
    let reduced = run(point, &mut ws).unwrap();
    assert_eq!(reduced.report.stop, ClosedStop::TargetReached);
    assert!(!reduced.indices.contains(&0));
    verify(&OCT, &reduced.indices, &[2], &[]);
    let usage = ws.usage();
    ws.set_limits(Limits {
        max_work: usage.work - 1,
        max_bytes: usage.bytes,
    });
    assert_eq!(run(point, &mut ws), Err(Error::LimitExceeded));
    ws.set_limits(Limits {
        max_work: usage.work,
        max_bytes: usage.bytes,
    });
    assert_eq!(run(point, &mut ws).unwrap(), reduced);
}

#[test]
fn kernel_checks_all_input_faces_and_accepts_reversed_translated_shells() {
    let mut faces = FACES;
    for face in faces.as_chunks_mut::<3>().0 {
        face.swap(0, 1);
    }
    let p = OCT.map(|[x, y, z]| [x + 3., y - 1., z / 2.]);
    let run = |point, target| {
        simplify_closed_with_kernel(
            &faces,
            Positions::from_packed(&p),
            point,
            settings(target),
            &mut Workspace::default(),
        )
    };
    let reduced = run([2.75, -1., 0.], 18).unwrap();
    assert_eq!(reduced.report.index_count, 18);
    assert!(!reduced.indices.contains(&0));
    verify(&p, &reduced.indices, &[2], &[]);
    for point in [[3., -1., -0.5], [3., -1., -1.], [f32::NAN, 0., 0.]] {
        assert_eq!(run(point, faces.len()), Err(Error::InvalidParameter));
    }
}

#[cfg(feature = "intersection-guard")]
mod protected {
    use super::*;
    use meshoptimizer_rs::simplify_closed_guarded;

    #[test]
    fn disjoint_inner_tetrahedron_blocks_all_through_center_collapses() {
        let mut p = OCT.to_vec();
        p.extend([
            [0.1, 0.1, 0.1],
            [-0.1, -0.1, 0.1],
            [0.1, -0.1, -0.1],
            [-0.1, 0.1, -0.1],
        ]);
        let mut faces = FACES.to_vec();
        faces.extend(TETRA.map(|v| 6 + if v == 4 { 3 } else { v }));
        let target = faces.len() - 6;
        let ordinary = reduce(&p, &faces, target).unwrap();
        assert_eq!(ordinary.report.collapses, 1);
        let mut ws = Workspace::default();
        let test = |ix: &[u32]| {
            simplify_closed_guarded(
                ix,
                Positions::from_packed(&p),
                settings(target),
                &mut Workspace::default(),
            )
        };
        // The chord through the center intersects an edge of the inner shell.
        assert_eq!(test(&ordinary.indices), Err(Error::InvalidTopology));
        let safe = simplify_closed_guarded(
            &faces,
            Positions::from_packed(&p),
            settings(target),
            &mut ws,
        )
        .unwrap();
        assert_eq!(safe.indices, faces);
        assert!(safe.report.rejected_geometry > 0);
        assert_eq!(safe.report.stop, ClosedStop::TopologyOrGeometry);
    }

    #[test]
    fn distinct_indices_do_not_excuse_tangency_crossing_or_duplicates() {
        let mut faces = FACES.to_vec();
        faces.extend(FACES.map(|i| i + 6));
        for offset in [0., 1., 2., f32::from_bits(2f32.to_bits() + 1)] {
            let mut p = OCT.to_vec();
            p.extend(OCT.map(|[x, y, z]| [x + offset, y, z]));
            let check = simplify_closed_guarded(
                &faces,
                Positions::from_packed(&p),
                settings(faces.len()),
                &mut Workspace::default(),
            );
            if offset > 2. {
                assert_eq!(check.unwrap().indices, faces);
            } else {
                assert_eq!(check, Err(Error::InvalidTopology));
            }
        }
    }

    #[test]
    fn through_hole_survives_repeated_passes_and_exact_budgets() {
        let (p, faces) = torus(16, 12, 17);
        let mut ws = Workspace::default();
        let run = |ws: &mut Workspace| {
            simplify_closed_guarded(&faces, Positions::from_packed(&p), settings(72 * 3), ws)
        };
        let reduced = run(&mut ws).unwrap();
        assert_eq!(reduced.report.stop, ClosedStop::TargetReached);
        verify(&p, &reduced.indices, &[0], &[]);
        let usage = ws.usage();
        let exact = Limits {
            max_bytes: usage.bytes,
            max_work: usage.work,
        };
        for small in [
            Limits {
                max_work: usage.work - 1,
                ..exact
            },
            Limits {
                max_bytes: usage.bytes - 1,
                ..exact
            },
        ] {
            ws.set_limits(small);
            assert_eq!(run(&mut ws), Err(Error::LimitExceeded));
        }
        ws.set_limits(exact);
        assert_eq!(run(&mut ws).unwrap(), reduced);
        assert_eq!(ws.usage(), usage);
        let count = reduced.indices.len();
        let final_check = simplify_closed_guarded(
            &reduced.indices,
            Positions::from_packed(&p),
            settings(count),
            &mut Workspace::default(),
        )
        .unwrap();
        assert_eq!(final_check.indices, reduced.indices);
    }
}

#[cfg(feature = "intersection-guard")]
mod solid {
    use super::*;
    use meshoptimizer_rs::{simplify_solid, SolidOptions};
    fn run(p: &[[f32; 3]], ix: &[u32], opts: SolidOptions<'_>) -> Result<ClosedMesh, Error> {
        simplify_solid(
            ix,
            Positions::from_packed(p),
            settings(12),
            opts,
            &mut Workspace::default(),
        )
    }
    #[test]
    fn each_disconnected_shell_has_its_own_volume_budget() {
        let mut p = OCT.to_vec();
        p.extend(OCT.map(|[x, y, z]| [1_000_000. + x * 100., y * 100., z * 100.]));
        let mut ix = FACES.to_vec();
        ix.extend(FACES.map(|i| i + 6));
        // An edge contraction leaves a square pyramid (four of the eight equal tetrahedra).
        for limit in [0., 0.49] {
            let r = run(
                &p,
                &ix,
                SolidOptions {
                    max_volume_change: Some(limit),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(r.indices, ix);
        }
        let r = run(
            &p,
            &ix,
            SolidOptions {
                max_volume_change: Some(0.50),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(r.report.collapses, 2);
        verify(&p, &r.indices, &[2, 2], &[6]);
    }
    #[test]
    fn skewed_unit_determinant_does_not_hide_half_volume_loss() {
        let n = 1048576.;
        let u = [n + 1., n + 1., 2. * n + 3.];
        let v = [n, 1., n + 1.];
        let w = [0., n, n + 1.];
        let p = [u, v, u.map(|x| -x), v.map(|x| -x), w, w.map(|x| -x)];
        let try_budget = |max| {
            run(
                &p,
                &FACES,
                SolidOptions {
                    max_volume_change: Some(max),
                    locked_vertices: &[1, 2, 3, 4, 5],
                    ..Default::default()
                },
            )
            .unwrap()
        };
        assert_eq!(try_budget(0.).indices, FACES);
        assert_eq!(try_budget(0.4999).indices, FACES);
        assert_eq!(try_budget(0.5).report.collapses, 1);
    }
    #[test]
    fn old_intersections_freeze_both_partners_and_leave_other_shells_editable() {
        let mut p = OCT.to_vec();
        p.extend(OCT);
        p.extend(OCT.map(|[x, y, z]| [x + 5., y, z]));
        let mut ix = FACES.to_vec();
        ix.extend(FACES.map(|v| v + 6));
        ix.extend(FACES.map(|v| v + 12));
        assert_eq!(
            run(&p, &ix, Default::default()),
            Err(Error::InvalidTopology)
        );
        let r = run(
            &p,
            &ix,
            SolidOptions {
                freeze_intersections: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(&r.indices[..48], &ix[..48]);
        assert_eq!(r.indices.len(), 60);
        assert!(run(
            &p,
            &ix[3..],
            SolidOptions {
                freeze_intersections: true,
                ..Default::default()
            }
        )
        .is_err());
    }
    #[test]
    fn motion_and_wall_constraints_do_not_round_or_move_pinned_corners() {
        let r = run(
            &OCT,
            &FACES,
            SolidOptions {
                max_displacement: Some(1.4),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(r.indices, FACES);
        let r = run(
            &OCT,
            &FACES,
            SolidOptions {
                locked_vertices: &[4, 0, 1],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(r.indices.len() < 24);
        assert_eq!(r.indices[..3], FACES[..3]);
        for opts in [
            SolidOptions {
                locked_vertices: &[6],
                ..Default::default()
            },
            SolidOptions {
                max_volume_change: Some(-1.),
                ..Default::default()
            },
            SolidOptions {
                max_displacement: Some(f64::NAN),
                ..Default::default()
            },
        ] {
            assert_eq!(run(&OCT, &FACES, opts), Err(Error::InvalidParameter));
        }
    }
    #[test]
    fn opposing_plate_faces_and_exact_scratch_limits_survive_retries() {
        let mut p = vec![[0., 0., 0.], [8., 0., 0.], [8., 8., 0.], [0., 8., 0.]];
        p.extend_from_within(0..4);
        for x in &mut p[4..] {
            x[2] = 0.05;
        }
        let mut ix = vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7];
        for i in 0..4 {
            let j = (i + 1) % 4;
            ix.extend([i, j, j + 4, i, j + 4, i + 4]);
        }
        p.extend(OCT.map(|[x, y, z]| [x + 15., y, z]));
        ix.extend(FACES.map(|v| v + 8));
        let opts = SolidOptions {
            max_volume_change: Some(0.5),
            max_displacement: Some(1.5),
            locked_vertices: &ix[..12],
            freeze_intersections: true,
        };
        let run = |ws: &mut Workspace| {
            simplify_solid(&ix, Positions::from_packed(&p), settings(12), opts, ws)
        };
        let mut ws = Workspace::default();
        let result = run(&mut ws).unwrap();
        assert_eq!(&result.indices[..36], &ix[..36]);
        assert_eq!(result.report.collapses, 1);
        let usage = ws.usage();
        let limits = Limits {
            max_bytes: usage.bytes,
            max_work: usage.work,
        };
        for small in [
            Limits {
                max_bytes: usage.bytes - 1,
                ..limits
            },
            Limits {
                max_work: usage.work - 1,
                ..limits
            },
        ] {
            ws.set_limits(small);
            assert_eq!(run(&mut ws), Err(Error::LimitExceeded));
        }
        ws.set_limits(limits);
        assert_eq!(run(&mut ws).unwrap(), result);
    }
}
