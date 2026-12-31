//! Render a standalone offline comparison of real, checked Rust outputs.
//! cargo run --release --features intersection-guard --example manufacturing_playground > bushing.html
use meshoptimizer_rs::{
    measure_spans, repair_closed_intersections, simplify_solid_with_probes, Error, Positions,
    SimplifySettings, SolidOptions, SpanKind, SpanProbe, Workspace,
};

type Point = [f32; 3];
const SECTION_Y: f32 = -1.87;
const SECTION_Z: f32 = 10.63;
const PROBES: [SpanProbe; 2] = [
    SpanProbe {
        origin: [10.5, SECTION_Y, SECTION_Z],
        axis: 0,
    },
    SpanProbe {
        origin: [0., SECTION_Y, SECTION_Z],
        axis: 0,
    },
];

fn bushing() -> (Vec<Point>, Vec<u32>) {
    // Radial cross-section in millimetres. Revolve the profile, including
    // the groove, bevels, flange and bore, to make a single closed shell.
    let profile = [
        [9., 0.4],
        [9.4, 0.],
        [15., 0.],
        [16., 0.7],
        [16., 3.2],
        [15.2, 4.],
        [12.75, 4.],
        [12., 4.75],
        [12., 7.],
        [11.3, 7.25],
        [11.3, 8.5],
        [12., 8.75],
        [12., 13.4],
        [11.4, 14.],
        [9.4, 14.],
        [9., 13.6],
    ];
    let sides = 48;
    let mut p = Vec::new();
    let mut ix = Vec::new();
    for i in 0..sides {
        let angle = std::f64::consts::TAU * i as f64 / sides as f64;
        let (s, c) = angle.sin_cos();
        for (j, &[radius, height]) in profile.iter().enumerate() {
            p.push([(radius * c) as f32, (radius * s) as f32, height as f32]);
            let id = |u: usize, v: usize| ((u % sides) * profile.len() + v % profile.len()) as u32;
            let (a, b, c, d) = (id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1));
            ix.extend([a, b, c, a, c, d]);
        }
    }
    (p, ix)
}

// Independent measurement of net enclosed volume. The simplifier's
// constraint is stricter, as it sums absolute changes at each collapse.
fn volume(points: &[Point], ix: &[u32]) -> f64 {
    ix.as_chunks::<3>()
        .0
        .iter()
        .map(|face| {
            let [[a, b, c], [d, e, f], [g, h, i]] = face.map(|v| points[v as usize].map(f64::from));
            a * (e * i - f * h) + b * (f * g - d * i) + c * (d * h - e * g)
        })
        .sum::<f64>()
        / 6.
}

fn section(
    ix: &[u32],
    pos: Positions<'_>,
    workspace: &mut Workspace,
) -> Result<[Option<[f64; 2]>; 2], Error> {
    let mut spans = [None; 2];
    for (i, probe) in PROBES.iter().enumerate() {
        let expected = [SpanKind::Wall, SpanKind::Clearance][i];
        let hit = match measure_spans(ix, pos, &[*probe], workspace) {
            Ok(values) => values[0],
            // A coarse output can lose a measurement. Show this explicitly.
            Err(Error::InvalidParameter) => continue,
            Err(error) => return Err(error),
        };
        if hit.kind == expected {
            let x = f64::from(probe.origin[0]);
            spans[i] = Some([x - hit.distances[0], x + hit.distances[1]]);
        }
    }
    Ok(spans)
}

fn spans(values: [Option<[f64; 2]>; 2]) -> String {
    let [wall, gap] = values.map(|s| s.map_or_else(|| "null".into(), |v| format!("{v:?}")));
    format!("[{wall},{gap}]")
}

fn main() -> Result<(), Error> {
    let (p, ix) = bushing();
    let pos = Positions::from_packed(&p);
    let mut ws = Workspace::default();
    let original = section(&ix, pos, &mut ws)?;
    assert!(original.iter().all(Option::is_some));
    let initial = volume(&p, &ix);
    assert!(initial > 0.);
    let mut data = format!(
        "{{points:{p:?},y:{SECTION_Y},z:{SECTION_Z},source:{{ix:{ix:?},volume:{initial},spans:{}}},runs:[",
        spans(original)
    );
    for target in [10, 20, 40] {
        let settings = SimplifySettings {
            target_index_count: 3 * (ix.len() / 3 * target / 100),
            target_error: 1.,
            options: Default::default(),
        };
        for budget in [0.1, 1., 0.] {
            let options = SolidOptions {
                max_volume_change: (budget > 0.).then_some(budget / 100.),
                ..Default::default()
            };
            for mask in 0..4 {
                let mut probes = Vec::new();
                for (i, probe) in PROBES.iter().enumerate() {
                    if mask & (1 << i) != 0 {
                        probes.push(*probe);
                    }
                }
                let out =
                    simplify_solid_with_probes(&ix, pos, settings, options, &probes, &mut ws)?;
                let checked = repair_closed_intersections(&out.indices, pos, 0, 0., &mut ws)?;
                assert_eq!(checked.original_pairs, 0);
                let measured = section(&out.indices, pos, &mut ws)?;
                for i in 0..2 {
                    if mask & (1 << i) != 0 {
                        assert_eq!(measured[i], original[i]);
                    }
                }
                let current = volume(&p, &out.indices);
                assert!(current > 0.);
                if let Some(cap) = options.max_volume_change {
                    assert!((current / initial - 1.).abs() <= cap + 1e-10);
                }
                eprintln!(
                    "target={target} budget_pct={budget} mask={mask} faces={} volume={current:.6} spans={}",
                    out.indices.len() / 3, spans(measured)
                );
                data.push_str(&format!(
                    "{{target:{target},budget:{budget},mask:{mask},stop:'{:?}',ix:{:?},volume:{current},spans:{}}},",
                    out.report.stop, out.indices, spans(measured)
                ));
            }
        }
    }
    data.push_str("]}");
    println!(
        "{}",
        include_str!("manufacturing_playground.html").replace("/*DATA*/", &data)
    );
    Ok(())
}
