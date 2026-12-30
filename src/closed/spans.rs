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
    Crossing(f64, bool),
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
        Hit::Crossing(orient3d(a, b, c, d) / area, area > 0.)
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
                Hit::Crossing(d, sign) => {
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
            Hit::Crossing(t, sign) => {
                if !t.is_finite() || (t > -a && t < b) {
                    return true;
                }
                let exit = self.measurement.kind == SpanKind::Wall;
                (t == b && sign != exit) || (t == -a && sign == exit)
            }
        }
    }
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
