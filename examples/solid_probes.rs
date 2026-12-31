//! Measure two thin ribs and the opening between them on a hollow square tube.
//! Run with `cargo run --features intersection-guard --example solid_probes`.
use meshoptimizer_rs::{
    measure_spans, repair_closed_intersections, simplify_solid_with_probes, suggest_span_probes,
    Error, Positions, SimplifySettings, SolidOptions, SpanKind, SpanProbe, Workspace,
};

fn tube() -> (Vec<[f32; 3]>, Vec<u32>) {
    let mut points = Vec::new();
    let mut indices = Vec::new();
    // Give the reducer spare rings outside the measured region.
    const SECTIONS: u32 = 8;
    for ring in 0..=SECTIONS {
        let z = ring as f32 / SECTIONS as f32;
        for r in [1., 0.96875] {
            points.extend([[-r, -r, z], [r, -r, z], [r, r, z], [-r, r, z]]);
        }
    }
    let mut quad = |a, b, c, d| indices.extend([a, b, c, a, c, d]);
    for i in 0..4 {
        let j = (i + 1) % 4;
        for layer in (0..SECTIONS * 8).step_by(8) {
            let (a, b) = (i + layer, j + layer);
            quad(a, b, b + 8, a + 8); // outside
            quad(b + 4, a + 4, a + 12, b + 12); // inside
        }
        quad(j, i, i + 4, j + 4); // base
        let top = 8 * SECTIONS;
        quad(top + i, top + j, top + j + 4, top + i + 4); // top
    }
    (points, indices)
}

fn main() -> Result<(), Error> {
    let (points, indices) = tube();
    let pos = Positions::from_packed(&points);
    let mut ws = Workspace::default();
    // With zero flips this checks the surface without modifying it.
    let audit = repair_closed_intersections(&indices, pos, 0, 0., &mut ws)?;
    assert_eq!(audit.original_pairs, 0);
    // Sample the shell first. Choose specific lines below for the
    // measurements that matter to this design.
    for (kind, limit) in [(SpanKind::Wall, 0.04), (SpanKind::Clearance, 2.)] {
        let found = suggest_span_probes(&indices, pos, kind, limit, 32, &mut ws)?;
        assert!(!found.is_empty());
        for measurement in measure_spans(&indices, pos, &found, &mut ws)? {
            assert_eq!(measurement.kind, kind);
            assert!(measurement.width() <= limit);
        }
        println!("{} suggested {kind:?} probes", found.len());
    }
    // Each probe measures the nearest surfaces on either side of its origin.
    let probes = [-0.984375, 0., 0.984375].map(|x| SpanProbe {
        origin: [x, 0.12, 0.37],
        axis: 0,
    });
    let before = measure_spans(&indices, pos, &probes, &mut ws)?;
    let settings = SimplifySettings {
        target_index_count: 48,
        target_error: 1.,
        options: Default::default(),
    };
    let options = SolidOptions {
        max_volume_change: Some(0.01),
        ..Default::default()
    };
    let result = simplify_solid_with_probes(&indices, pos, settings, options, &probes, &mut ws)?;
    assert!(result.report.collapses > 0);
    let after = measure_spans(&result.indices, pos, &probes, &mut ws)?;
    println!(
        "{} triangles retained ({:?})",
        result.indices.len() / 3,
        result.report.stop
    );
    for ((a, b), (kind, width)) in before.iter().zip(after).zip([
        (SpanKind::Wall, 0.03125),
        (SpanKind::Clearance, 1.9375),
        (SpanKind::Wall, 0.03125),
    ]) {
        assert_eq!((a.kind, b.kind), (kind, kind));
        assert!((a.width() - width).abs() < 1e-10);
        assert_eq!(a.distances, b.distances);
        println!("{kind:?} {:.5} -> {:.5}", a.width(), b.width());
    }
    Ok(())
}
