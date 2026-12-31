//! Axis-aligned thickness and clearance measurements in mesh coordinates.
use super::{
    simplify_impl, topology, Budget, ClosedMesh, Error, Links, Point, Positions, Protection,
    SimplifySettings, SolidOptions, Surface, Vec, Work, Workspace,
};
use robust::{orient2d, orient3d, Coord, Coord3D};

/// A line through a point inside a wall or an air gap, in input coordinates.
/// Place the point away from surface edges and tangencies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpanProbe {
    /// Point strictly between the surfaces to measure.
    pub origin: [f32; 3],
    /// Axis of the line, 0 for X, 1 for Y or 2 for Z.
    pub axis: usize,
}

/// Interpretation of two crossings for a consistently outward-wound solid.
/// Reversing all face windings reverses this interpretation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanKind {
    /// The line enters material then exits it.
    Wall,
    /// The line exits one surface then enters another.
    Clearance,
}

/// Nearest crossings in both directions. Distances are in input units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpanMeasurement {
    /// What the surface winding indicates at this probe.
    pub kind: SpanKind,
    /// Positive distances from the origin towards negative and positive coordinates.
    pub distances: [f64; 2],
    /// Zero-based face numbers for those crossings in this index buffer.
    pub faces: [usize; 2],
}

impl SpanMeasurement {
    /// Total span between the sampled surfaces.
    pub fn width(&self) -> f64 {
        self.distances[0] + self.distances[1]
    }
}

enum Hit {
    Miss,
    Parallel(f64, f64),
    // Signed distance, direction of travel, and projected edge contact.
    Crossing(f64, bool, bool),
}

impl SpanProbe {
    fn hit(self, [a, b, c]: [Point; 3]) -> Hit {
        let k = self.axis;
        let u = (k + 1) % 3;
        let v = (k + 2) % 3;
        let q = self.origin;
        for i in [u, v] {
            if q[i] < a[i].min(b[i]).min(c[i]) || q[i] > a[i].max(b[i]).max(c[i]) {
                return Hit::Miss;
            }
        }
        let project = |p: Point| Coord { x: p[u], y: p[v] };
        let [x, y, z, point] = [a, b, c, q].map(project);
        let weights = [
            orient2d(y, z, point),
            orient2d(z, x, point),
            orient2d(x, y, point),
        ];
        if weights.iter().any(|&w| w < 0.) && weights.iter().any(|&w| w > 0.) {
            return Hit::Miss;
        }
        let axis = |p: Point| f64::from(p[k]) - f64::from(q[k]);
        let area = orient2d(x, y, z);
        if area == 0. {
            let [l, m, n] = [a, b, c].map(axis);
            return Hit::Parallel(l.min(m).min(n), l.max(m).max(n));
        }
        let [a, b, c, d] = [a, b, c, q].map(|[x, y, z]| Coord3D { x, y, z });
        Hit::Crossing(
            orient3d(a, b, c, d) / area,
            area > 0.,
            weights.contains(&0.),
        )
    }
}

pub(super) struct Fence {
    probe: SpanProbe,
    pub(super) endpoints: [[u32; 3]; 2],
    measurement: SpanMeasurement,
}

impl Fence {
    pub(super) fn new(
        probe: SpanProbe,
        points: &[Point],
        indices: &[u32],
        work: &mut Work,
    ) -> Result<Self, Error> {
        if probe.axis > 2 || !probe.origin.iter().all(|v| v.is_finite()) {
            return Err(Error::InvalidParameter);
        }
        let triangles = indices.as_chunks::<3>().0;
        let mut distances = [f64::INFINITY; 2];
        let mut faces = [0; 2];
        let mut signs = [false; 2];
        let mut ambiguous = [false; 2];
        let mut parallel = [f64::INFINITY; 2];
        work.add(triangles.len())?;
        for (i, face) in triangles.iter().enumerate() {
            match probe.hit(face.map(|v| points[v as usize])) {
                Hit::Miss => {}
                Hit::Parallel(lo, hi) => {
                    if lo <= 0. && hi >= 0. {
                        return Err(Error::InvalidParameter);
                    }
                    if hi < 0. {
                        parallel[0] = parallel[0].min(-hi);
                    } else {
                        parallel[1] = parallel[1].min(lo);
                    }
                }
                Hit::Crossing(d, sign, _) => {
                    if d == 0. || !d.is_finite() {
                        return Err(Error::InvalidParameter);
                    }
                    let side = usize::from(d > 0.);
                    if d.abs() < distances[side] {
                        distances[side] = d.abs();
                        faces[side] = i;
                        signs[side] = sign;
                        ambiguous[side] = false;
                    } else if d.abs() == distances[side] && signs[side] != sign {
                        ambiguous[side] = true;
                    }
                }
            }
        }
        if signs[0] == signs[1] || (0..2).any(|s| ambiguous[s] || parallel[s] <= distances[s]) {
            return Err(Error::InvalidParameter);
        }
        let kind = if signs[1] {
            SpanKind::Wall
        } else {
            SpanKind::Clearance
        };
        Ok(Self {
            probe,
            endpoints: faces.map(|i| triangles[i]),
            measurement: SpanMeasurement {
                kind,
                distances,
                faces,
            },
        })
    }

    pub(super) fn blocks(&self, face: [Point; 3]) -> bool {
        let [a, b] = self.measurement.distances;
        match self.probe.hit(face) {
            Hit::Miss => false,
            Hit::Parallel(lo, hi) => hi >= -a && lo <= b,
            Hit::Crossing(t, sign, _) => {
                if !t.is_finite() || (t > -a && t < b) {
                    return true;
                }
                let exit = self.measurement.kind == SpanKind::Wall;
                (t == b && sign != exit) || (t == -a && sign == exit)
            }
        }
    }
}

/// Acceptable wall thickness or clearance at a specific site in a scan.
/// Used by [crate::reconstruct_scan_preserving]. Widths are inclusive and
/// measured in position units. Use outward-facing triangles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScanSpan {
    /// Probe with an origin inside the wall or gap to be measured.
    pub probe: SpanProbe,
    /// Expected material or air between the crossings.
    pub kind: SpanKind,
    /// Smallest acceptable width. Must be finite and nonnegative.
    pub min_width: f64,
    /// Largest acceptable width. Must be finite and at least `min_width`.
    pub max_width: f64,
}

// The closed scan has already passed topology and contact validation.
// Use exactly the same crossings as measure_spans, keeping the caller's
// live output allocation and work charged throughout the check.
pub(crate) fn check_scan_spans(
    indices: &[u32],
    positions: Positions<'_>,
    spans: &[ScanSpan],
    budget: &mut Budget<'_>,
    work: &mut Work,
) -> Result<(), Error> {
    if spans.is_empty() {
        return Ok(());
    }
    let (surface, _) = Surface::new(indices, positions, false, budget, work)?;
    for s in spans {
        work.add(1)?;
        let m = match Fence::new(s.probe, &surface.points, indices, work) {
            Err(Error::InvalidParameter) => return Err(Error::InvalidTopology),
            result => result?.measurement,
        };
        if s.kind != m.kind || !(s.min_width..=s.max_width).contains(&m.width()) {
            return Err(Error::InvalidTopology);
        }
    }
    Ok(())
}

/// Measure the nearest opposing faces on each probe line. Works on a closed
/// oriented manifold. Each probe scans the triangles once. This samples local
/// distances, with no global minimum or self-intersection guarantee.
///
/// # Errors
/// Invalid mesh data, exhausted workspace limits, a non-finite origin, invalid
/// axis or an unbracketed, tangential or ambiguous measurement returns an error.
pub fn measure_spans(
    indices: &[u32],
    positions: Positions<'_>,
    probes: &[SpanProbe],
    workspace: &mut Workspace,
) -> Result<Vec<SpanMeasurement>, Error> {
    let mut work = workspace.begin();
    let result = (|| {
        let mut budget = Budget::new(workspace);
        let n = positions.len();
        topology(indices, n, &mut work)?;
        if indices.is_empty() {
            return Err(Error::InvalidTopology);
        }
        let (surface, _) = Surface::new(indices, positions, false, &mut budget, &mut work)?;
        Links::new(n, indices.len(), &mut budget, &mut work)?.rebuild(indices, &mut work)?;
        work.add(probes.len())?;
        let mut result = budget.reserved(probes.len())?;
        for &probe in probes {
            result.push(Fence::new(probe, &surface.points, indices, &mut work)?.measurement);
        }
        Ok(result)
    })();
    workspace.finish(&work);
    result
}

/// Suggest axis-aligned probe lines across thin walls or nearby openings.
///
/// Samples at most `max_samples` faces, evenly spaced in input order. For each
/// sampled face, choose its dominant normal axis and search from an interior
/// point toward material ([`SpanKind::Wall`]) or air ([`SpanKind::Clearance`]).
/// Assumes outward winding. Every returned probe passes [`measure_spans`] with
/// the requested kind and width at most `max_width` in input units. At most
/// one probe is returned per pair of witness faces.
///
/// This is a deterministic sampling heuristic. Thin features can be missed,
/// especially on sloped walls or where the midpoint is unrepresentable in f32.
/// Supply additional probes at critical sites. Each sample scans the triangles
/// up to twice. Bound the sample count on large inputs.
///
/// # Errors
/// Returns an error for a nonpositive or nonfinite width, invalid mesh data,
/// intersections, open or non-manifold input, or exhausted workspace limits.
/// Tangential and ambiguous samples are skipped.
pub fn suggest_span_probes(
    indices: &[u32],
    positions: Positions<'_>,
    kind: SpanKind,
    max_width: f64,
    max_samples: usize,
    workspace: &mut Workspace,
) -> Result<Vec<SpanProbe>, Error> {
    let mut work = workspace.begin();
    let result = (|| {
        if max_width <= 0. || !max_width.is_finite() {
            return Err(Error::InvalidParameter);
        }
        let mut budget = Budget::new(workspace);
        let n = positions.len();
        topology(indices, n, &mut work)?;
        if indices.is_empty() {
            return Err(Error::InvalidTopology);
        }
        let (surface, _) = Surface::new(indices, positions, false, &mut budget, &mut work)?;
        Links::new(n, indices.len(), &mut budget, &mut work)?.rebuild(indices, &mut work)?;
        let faces = indices.len() / 3;
        let mut guard = super::contact::Guard::new(faces, &mut budget, &mut work)?;
        guard.prepare(indices, &surface.points, true, &mut work)?;
        let samples = max_samples.min(faces);
        let mut result = budget.reserved(samples)?;
        work.add(faces)?;
        let mut paired = budget.filled(faces, usize::MAX)?;
        work.add(samples)?;
        for i in 0..samples {
            // The validated corner count fits u32, so this product fits u64.
            let source = ((i as u64 * faces as u64) / samples as u64) as usize;
            if let Some((probe, other)) =
                sample(source, &surface.points, indices, kind, max_width, &mut work)?
            {
                if paired[other] != source {
                    paired[source] = other;
                    result.push(probe);
                }
            }
        }
        Ok(result)
    })();
    workspace.finish(&work);
    result
}

fn sample(
    source: usize,
    points: &[Point],
    indices: &[u32],
    kind: SpanKind,
    max_width: f64,
    work: &mut Work,
) -> Result<Option<(SpanProbe, usize)>, Error> {
    let triangles = indices.as_chunks::<3>().0;
    let [a, b, c] = triangles[source].map(|i| points[i as usize]);
    let n = super::normal(a, b, c);
    let axis = (1..3).fold(0, |i, j| if n[i].abs() >= n[j].abs() { i } else { j });
    // Asymmetric weights avoid regular-grid diagonals. Reject even a
    // rounded barycenter that touches an edge of the source projection.
    let origin = core::array::from_fn(|i| {
        ((2. * f64::from(a[i]) + f64::from(b[i]) + 5. * f64::from(c[i])) / 8.) as f32
    });
    let mut probe = SpanProbe { origin, axis };
    let Hit::Crossing(start, exit, false) = probe.hit([a, b, c]) else {
        return Ok(None);
    };
    let forward = exit == (kind == SpanKind::Clearance);
    let direction = if forward { 1. } else { -1. };
    let mut width = f64::INFINITY;
    let mut other = None;
    work.add(triangles.len())?;
    for (i, face) in triangles.iter().enumerate() {
        if i == source {
            continue;
        }
        // The final fence also excludes parallel faces in the interval.
        if let Hit::Crossing(d, sign, edge) = probe.hit(face.map(|v| points[v as usize])) {
            let span = direction * (d - start);
            if span > 0. && span < width {
                width = span;
                other = (!edge && sign != exit).then_some(i);
            } else if span == width {
                other = None;
            }
        }
    }
    let Some(other) = other.filter(|_| width <= max_width) else {
        return Ok(None);
    };
    probe.origin[axis] = (f64::from(origin[axis]) + start + direction * width * 0.5) as f32;
    // Rounding the new origin can put it on a surface or change the
    // nearest face pair. Verify with the same code used by simplification.
    let measurement = match Fence::new(probe, points, indices, work) {
        Ok(fence) => fence.measurement,
        Err(Error::InvalidParameter) => return Ok(None),
        Err(error) => return Err(error),
    };
    let expected = if forward {
        [source, other]
    } else {
        [other, source]
    };
    Ok((measurement.faces == expected
        && measurement.kind == kind
        && measurement.width() <= max_width)
        .then_some((probe, other)))
}

/// As [`super::simplify_solid`], preserving the sampled walls and gaps. Pins
/// the two witness faces per probe and checks replacement triangles for
/// intrusion. Coordinates and probe axes are in the input frame. Only the
/// specified lines are protected. Cost increases with the number of probes.
///
/// # Errors
/// Returns the errors of [`measure_spans`] and [`super::simplify_solid`].
pub fn simplify_solid_with_probes(
    indices: &[u32],
    positions: Positions<'_>,
    settings: SimplifySettings,
    options: SolidOptions<'_>,
    probes: &[SpanProbe],
    workspace: &mut Workspace,
) -> Result<ClosedMesh, Error> {
    simplify_impl(
        indices,
        positions,
        Protection::Contacts(Some(options), probes),
        settings,
        workspace,
    )
}
