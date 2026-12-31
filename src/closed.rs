//! Indexed closed-surface simplification. This is a Rust extension, independent
//! of the upstream simplifier and its position-welded vertex classification.

use crate::budget::Budget;
use crate::sanitize::sort_work;
use crate::workspace::{topology, Work};
use crate::{Error, Positions, SimplifyOptions, SimplifySettings, Workspace};
use alloc::{borrow::Cow, vec::Vec};

#[cfg(feature = "intersection-guard")]
mod contact;
#[cfg(feature = "intersection-guard")]
pub use contact::repair::{
    repair_closed_intersections, repair_closed_with_relocation, IntersectionRepair,
    RelocatedRepair, RelocationOptions,
};
#[cfg(feature = "intersection-guard")]
pub(crate) use contact::{overlaps as scan_overlap, scan_contact_pairs, ScanSurface};
#[cfg(feature = "intersection-guard")]
mod solid;
#[cfg(feature = "intersection-guard")]
mod spans;
#[cfg(feature = "intersection-guard")]
pub use solid::SolidOptions;
#[cfg(feature = "intersection-guard")]
pub(crate) use spans::check_scan_spans;
#[cfg(feature = "intersection-guard")]
pub use spans::{
    measure_spans, simplify_solid_with_probes, suggest_span_probes, ScanSpan, SpanKind,
    SpanMeasurement, SpanProbe,
};

enum Protection<'a> {
    Topology,
    Kernel(&'a Point),
    #[cfg(feature = "intersection-guard")]
    Contacts(Option<SolidOptions<'a>>, &'a [SpanProbe]),
}

/// Reason why [`simplify_closed`] finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClosedStop {
    /// At most the requested number of indices remain.
    TargetReached,
    /// No more eligible collapses within the budget. At least one remaining
    /// direction was too expensive and was not checked for feasibility.
    ErrorLimit,
    /// Every remaining edge failed the link condition or both directions
    /// failed a geometric check or a solid constraint.
    TopologyOrGeometry,
}

/// Diagnostics for one [`simplify_closed`] call. Rejections count attempts,
/// so a surviving edge may be counted again in another pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClosedReport {
    /// Requested number of indices.
    pub target_index_count: usize,
    /// Achieved number of indices.
    pub index_count: usize,
    /// Accepted edge collapses. Each removes two triangles.
    pub collapses: usize,
    /// Edges rejected by the full link condition.
    pub rejected_topology: u64,
    /// Directions rejected by a normal, kernel, contact or surface-distance test.
    /// This also counts rejections due to pinned vertices, vertex travel
    /// limits or shell volume budgets when simplifying a solid.
    pub rejected_geometry: u64,
    /// Why the operation finished.
    pub stop: ClosedStop,
}

/// Simplified closed topology referring to the original positions.
#[derive(Debug, PartialEq)]
pub struct ClosedMesh {
    /// Surviving faces in original order, with collapsed indices replaced.
    pub indices: Vec<u32>,
    /// Maximum estimated linear quadric error of an accepted collapse.
    /// Relative to the longest axis of the supplied position bounds, or in
    /// position units with [`SimplifyOptions::ERROR_ABSOLUTE`]. This is not a
    /// bound on the distance between the two surfaces.
    pub error: f32,
    /// Achieved count, rejected attempts and termination reason.
    pub report: ClosedReport,
}

/// Simplify a closed, consistently oriented triangle manifold. Rust extension.
///
/// Connectivity is by index. Distinct indices are never welded by position.
/// In particular, split seams can make an otherwise closed mesh invalid.
/// Each accepted edge passes the full simplicial link condition on the
/// current mesh. This preserves connected components and their topology.
/// Each surviving triangle that changes must keep a nonzero normal whose
/// cosine with the previous normal exceeds 0.25. Distant faces can still
/// intersect. This operation neither repairs meshes nor certifies printability.
///
/// The only accepted options are [`SimplifyOptions::EMPTY`] and
/// [`SimplifyOptions::ERROR_ABSOLUTE`]. Each collapse replaces a vertex with
/// one existing neighbor according to area-weighted plane quadrics. It removes
/// six indices, so a reached target can be undershot by up to five. Passes
/// re-rank edges when the remaining candidates become relatively expensive.
/// On coarse levels a local distance test can also postpone a collapse.
/// Neither heuristic relaxes the requested quadric error limit. An
/// unreachable target is a successful result with a different [`ClosedStop`].
///
/// ```
/// use meshoptimizer_rs::{simplify_closed, ClosedStop, Positions, SimplifySettings, Workspace};
///
/// // An octahedron. Every surviving index still addresses the source data.
/// let p = [[1.,0.,0.], [0.,1.,0.], [-1.,0.,0.], [0.,-1.,0.], [0.,0.,1.], [0.,0.,-1.]];
/// let faces = [4,0,1, 4,1,2, 4,2,3, 4,3,0, 5,1,0, 5,2,1, 5,3,2, 5,0,3];
/// let settings = SimplifySettings {
///     target_index_count: 18, target_error: 1.0, options: Default::default(),
/// };
/// let lod = simplify_closed(&faces, Positions::from_packed(&p), settings, &mut Workspace::default())?;
/// assert_eq!(lod.report.stop, ClosedStop::TargetReached);
/// assert_eq!(lod.indices.len(), 18);
/// # Ok::<(), meshoptimizer_rs::Error>(())
/// ```
///
/// # Errors
/// Returns [`Error::InvalidTopology`] for an empty or incomplete triangle list,
/// open or non-manifold connectivity, inconsistent orientation, repeated faces
/// or zero-area faces. Out-of-range indices, non-finite positions, invalid
/// targets and unsupported options are errors. All passes share the workspace
/// limits. Allocation, size or work failures return no partial result.
///
/// Scratch is linear in the input vertex and index counts. Packed positions
/// are borrowed directly. An unchanged target still validates the entire mesh
/// but skips collapse storage. Each pass ranks a cheap prefix of the edges,
/// orders the tail only if necessary, and scans vertex fans. High valence and many
/// constrained passes can be expensive. The work limit charges selection,
/// partitioning and the sorted portions separately. A budget that previously
/// fit a single sort may be exhausted. See [`crate::Limits`].
pub fn simplify_closed(
    indices: &[u32],
    positions: Positions<'_>,
    settings: SimplifySettings,
    workspace: &mut Workspace,
) -> Result<ClosedMesh, Error> {
    simplify_impl(
        indices,
        positions,
        Protection::Topology,
        settings,
        workspace,
    )
}

/// Simplifies closed surfaces while rejecting triangle contacts outside
/// their shared indexed edges or vertices. Requires `intersection-guard`.
///
/// Unlike [`simplify_closed_with_kernel`], this does not need a common
/// interior point. Concave parts, through holes and disjoint components
/// are allowed. The input and each proposed replacement fan are checked
/// against the live triangles with adaptive orientation tests. Touching
/// at distinct indices, crossings and coplanar overlap are all refused.
/// The returned faces use existing vertices and may stop above target.
///
/// This checks discrete triangle positions. It does not check swept motion,
/// minimum wall thickness, tolerances, volume or printability. A nested
/// component can change containment without leaving a triangle contact.
///
/// # Errors
/// Same as [`simplify_closed`]. An initial intersection returns
/// [`Error::InvalidTopology`], even at the original face count. Candidate
/// intersections count toward [`ClosedReport::rejected_geometry`]. Extra
/// scratch is linear. Pathological overlapping bounds and high-valence
/// fans can require quadratic work per scan. Tree visits, fan pairs,
/// leaf records and updates all use the shared [`crate::Limits`].
#[cfg(feature = "intersection-guard")]
pub fn simplify_closed_guarded(
    indices: &[u32],
    positions: Positions<'_>,
    settings: SimplifySettings,
    workspace: &mut Workspace,
) -> Result<ClosedMesh, Error> {
    simplify_impl(
        indices,
        positions,
        Protection::Contacts(None, &[]),
        settings,
        workspace,
    )
}

/// Simplify a closed triangle manifold with optional wall, motion and
/// per-shell volume protection. Requires `intersection-guard`.
///
/// Uses [`simplify_closed_guarded`] contact tests. To keep existing
/// intersections without allowing new ones, enable
/// [`SolidOptions::freeze_intersections`]. Non-manifold topology remains
/// invalid. With a volume or displacement limit, both directions of each
/// edge are ranked using estimated volume change and accumulated travel
/// alongside quadric error. Each live candidate still has to meet every
/// limit. The reported error remains the quadric estimate alone.
/// Constraints can leave more triangles than requested. Inspect
/// [`ClosedMesh::report`] for the achieved count and rejection totals.
///
/// # Errors
///
/// As for [`simplify_closed_guarded`], plus [`Error::InvalidParameter`]
/// for negative or non-finite limits or out-of-range locked vertices.
#[cfg(feature = "intersection-guard")]
pub fn simplify_solid(
    indices: &[u32],
    positions: Positions<'_>,
    settings: SimplifySettings,
    options: SolidOptions<'_>,
    workspace: &mut Workspace,
) -> Result<ClosedMesh, Error> {
    simplify_impl(
        indices,
        positions,
        Protection::Contacts(Some(options), &[]),
        settings,
        workspace,
    )
}

/// Simplifies a star-shaped closed mesh while preserving visibility from
/// `kernel`, an interior point supplied in the same space as the positions.
///
/// Like [`simplify_closed`], with an additional signed volume test. Every
/// input triangle must see the point strictly on the same side of its
/// supporting plane. Either winding is accepted. Each proposed replacement
/// triangle must preserve that side, even after earlier edits in the pass.
/// This guards against local foldovers under radial projection. The point
/// need not be the centroid. A valid kernel can restrict reduction.
///
/// This does not detect intersections, certify a single radial sheet or
/// repair overlapping components. Start with a simple star-shaped shell
/// and check the result independently where intersections matter.
///
/// # Errors
/// In addition to [`simplify_closed`] errors, a nonfinite point, mixed
/// signs or an indeterminate input orientation returns
/// [`Error::InvalidParameter`], even for an unchanged target. An ambiguous
/// proposed orientation rejects just that candidate direction.
pub fn simplify_closed_with_kernel(
    indices: &[u32],
    positions: Positions<'_>,
    kernel: [f32; 3],
    settings: SimplifySettings,
    workspace: &mut Workspace,
) -> Result<ClosedMesh, Error> {
    simplify_impl(
        indices,
        positions,
        Protection::Kernel(&kernel),
        settings,
        workspace,
    )
}

fn simplify_impl(
    indices: &[u32],
    positions: Positions<'_>,
    protection: Protection<'_>,
    settings: SimplifySettings,
    workspace: &mut Workspace,
) -> Result<ClosedMesh, Error> {
    let mut work = workspace.begin();
    let result = run(
        indices,
        positions,
        protection,
        settings,
        &mut Budget::new(workspace),
        &mut work,
    );
    workspace.finish(&work);
    result
}

type Point = [f32; 3];
type Vector = [f64; 3];

fn delta(a: Point, b: Point) -> Vector {
    [
        a[0] as f64 - b[0] as f64,
        a[1] as f64 - b[1] as f64,
        a[2] as f64 - b[2] as f64,
    ]
}

fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normal(a: Point, b: Point, c: Point) -> Vector {
    let u = delta(b, a);
    let v = delta(c, a);
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

// Use the same sqrt(double area) weights, directed endpoint ranking and
// normal threshold as the upstream position simplifier. Keep quadrics local
// to their endpoint in f64 so short edges on dense meshes do not disappear
// in the subtraction of large, nearly equal world-space terms.
#[derive(Clone, Copy, Default)]
struct Quadric {
    diagonal: Vector,
    off: Vector,
    linear: Vector,
    constant: f64,
    weight: f64,
}

impl Quadric {
    fn plane(n: Vector) -> Result<Self, Error> {
        let area = libm::sqrt(dot(n, n));
        if area == 0.0 {
            return Err(Error::InvalidTopology);
        }
        let weight = libm::sqrt(area);
        let [x, y, z] = n.map(|v| v / area);
        Ok(Self {
            diagonal: [x * x * weight, y * y * weight, z * z * weight],
            off: [x * y * weight, y * z * weight, z * x * weight],
            weight,
            ..Self::default()
        })
    }

    fn mul(&self, [x, y, z]: Vector) -> Vector {
        let [xx, yy, zz] = self.diagonal;
        let [xy, yz, zx] = self.off;
        [
            xx * x + xy * y + zx * z,
            xy * x + yy * y + yz * z,
            zx * x + yz * y + zz * z,
        ]
    }

    fn eval(&self, d: Vector) -> f64 {
        (dot(d, self.mul(d)) + 2.0 * dot(d, self.linear) + self.constant).abs()
    }

    fn add(&mut self, q: Self) {
        for i in 0..3 {
            self.diagonal[i] += q.diagonal[i];
            self.off[i] += q.off[i];
            self.linear[i] += q.linear[i];
        }
        self.constant += q.constant;
        self.weight += q.weight;
    }

    // Expand Q(x+d) at the retained endpoint before adding its coefficients.
    fn translated(mut self, d: Vector) -> Self {
        self.constant = self.eval(d);
        let shift = self.mul(d);
        for (v, s) in self.linear.iter_mut().zip(shift) {
            *v += s;
        }
        self
    }
}

// Guard the sign of det(a-k, b-k, c-k). Each triple product has
// three subtractions and two multiplications, then at most three
// additions combine the six products. The sum of their magnitudes
// bounds cancellation. 32 epsilons also cover rounding that sum.
// Finite f32 inputs keep all nonzero products in the normal f64 range.
fn facing(point: Point, triangle: [Point; 3]) -> i8 {
    let [a, b, c] = triangle.map(|v| delta(v, point));
    let positive = [b[1] * c[2], b[2] * c[0], b[0] * c[1]];
    let negative = [b[2] * c[1], b[0] * c[2], b[1] * c[0]];
    let mut determinant = 0.;
    let mut magnitude = 0.;
    for i in 0..3 {
        determinant += a[i] * (positive[i] - negative[i]);
        magnitude += a[i].abs() * (positive[i].abs() + negative[i].abs());
    }
    let bound = 32. * f64::EPSILON * magnitude;
    if determinant > bound {
        1
    } else if determinant < -bound {
        -1
    } else {
        0
    }
}

#[derive(Clone, Copy)]
struct Kernel {
    point: Point,
    sign: i8,
}

impl Kernel {
    fn check(point: Point, p: &[Point], faces: &[u32], work: &mut Work) -> Result<Self, Error> {
        if !point.iter().all(|v| v.is_finite()) {
            return Err(Error::InvalidParameter);
        }
        let mut sign = 0;
        work.add(faces.len() / 3)?;
        for &face in faces.as_chunks::<3>().0 {
            let side = facing(point, face.map(|i| p[i as usize]));
            if side == 0 || (sign != 0 && side != sign) {
                return Err(Error::InvalidParameter);
            }
            sign = side;
        }
        Ok(Self { point, sign })
    }
}

const NONE: u32 = u32::MAX;

// A triangle (a, x, y) contributes the directed edge x -> y to the link
// at a. Valid links are cycles so storing each neighbor once suffices.
// During construction this same buffer holds incident corner indices.
struct Links {
    offsets: Vec<u32>,
    neighbors: Vec<u32>,
    successor: Vec<u32>,
    kernel: Option<Kernel>,
    #[cfg(feature = "intersection-guard")]
    guard: Option<contact::Guard>,
}

fn ring<'a>(offsets: &[u32], neighbors: &'a [u32], v: u32) -> &'a [u32] {
    let i = v as usize;
    &neighbors[offsets[i] as usize..offsets[i + 1] as usize]
}

fn pairs(neighbors: &[u32]) -> impl Iterator<Item = [u32; 2]> + '_ {
    let mut previous = neighbors.last().copied().unwrap_or(NONE);
    neighbors
        .iter()
        .map(move |&next| [core::mem::replace(&mut previous, next), next])
}

impl Links {
    fn new(
        vertices: usize,
        corners: usize,
        budget: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<Self, Error> {
        let length = vertices.checked_add(1).ok_or(Error::SizeOverflow)?;
        work.add(length)?;
        work.add(corners)?;
        work.add(vertices)?;
        Ok(Self {
            offsets: budget.filled(length, 0)?,
            neighbors: budget.filled(corners, 0)?,
            successor: budget.filled(vertices, NONE)?,
            kernel: None,
            #[cfg(feature = "intersection-guard")]
            guard: None,
        })
    }

    fn rebuild(&mut self, faces: &[u32], work: &mut Work) -> Result<(), Error> {
        // topology() validated both the vertex indices and the u32 bound on
        // total corners. All subsequent passes only remove corners.
        work.add(self.offsets.len())?;
        self.offsets.fill(0);
        work.add(faces.len())?;
        for &v in faces {
            self.offsets[v as usize] += 1;
        }
        work.add(self.offsets.len())?;
        let mut end = 0;
        for offset in &mut self.offsets {
            end += *offset;
            *offset = end;
        }
        work.add(faces.len())?;
        for (corner, &vertex) in faces.iter().enumerate() {
            let cursor = &mut self.offsets[vertex as usize];
            *cursor -= 1;
            self.neighbors[*cursor as usize] = corner as u32;
        }
        #[cfg(feature = "intersection-guard")]
        if let Some(guard) = &mut self.guard {
            guard.record_incidence(&self.neighbors[..faces.len()], work)?;
        }
        self.validate(faces, work)
    }

    // A single directed cycle of length >= 3 at each referenced vertex
    // implies two oppositely oriented faces per edge, no duplicate faces
    // (including reversed pairs), and no disconnected fans. This specialized
    // linear-time check reuses the links needed to contract edges. Tests use
    // the independent sort/union-find analyze_mesh implementation as an oracle.
    fn validate(&mut self, faces: &[u32], work: &mut Work) -> Result<(), Error> {
        work.add(self.offsets.len())?;
        let triangles = faces.as_chunks::<3>().0;
        for range in self.offsets.windows(2) {
            let row = &mut self.neighbors[range[0] as usize..range[1] as usize];
            if row.is_empty() {
                continue;
            }
            if row.len() < 3 {
                return Err(Error::InvalidTopology);
            }
            work.add(row.len())?;
            let mut start = NONE;
            for &corner in row.iter() {
                let [a, b, c] = triangles[corner as usize / 3];
                let (x, y) = match corner % 3 {
                    0 => (b, c),
                    1 => (c, a),
                    _ => (a, b),
                };
                if self.successor[x as usize] != NONE {
                    return Err(Error::InvalidTopology);
                }
                self.successor[x as usize] = y;
                start = x;
            }
            work.add(row.len())?;
            let mut cursor = start;
            for neighbor in row {
                *neighbor = cursor;
                let next = core::mem::replace(&mut self.successor[cursor as usize], NONE);
                if next == NONE {
                    return Err(Error::InvalidTopology);
                }
                cursor = next;
            }
            if cursor != start {
                return Err(Error::InvalidTopology);
            }
        }
        Ok(())
    }

    // Endpoints are locked after a collapse. An unlocked vertex cannot have
    // acquired faces since the pass began. Its *current* link is exactly its
    // old link with remapped corners and vanished (x == y) edges removed.
    // Thus even overlapping neighborhoods see every previous collapse.
    fn contractible(
        &mut self,
        a: u32,
        b: u32,
        remap: &[u32],
        work: &mut Work,
    ) -> Result<bool, Error> {
        let left = ring(&self.offsets, &self.neighbors, a);
        let right = ring(&self.offsets, &self.neighbors, b);
        work.add(left.len())?;
        for [u, v] in pairs(left) {
            let [x, y] = [remap[u as usize], remap[v as usize]];
            if x != y {
                self.successor[x as usize] = y;
            }
        }
        work.add(right.len())?;
        let mut shared = 0;
        let mut common_edge = false;
        for [u, v] in pairs(right) {
            let [x, y] = [remap[u as usize], remap[v as usize]];
            if x != y {
                let next = self.successor[x as usize];
                shared += usize::from(next != NONE);
                common_edge |= next == y || self.successor[y as usize] == x;
            }
        }
        work.add(left.len())?;
        for &u in left {
            self.successor[remap[u as usize] as usize] = NONE;
        }
        // The two incident faces already supply two common vertices.
        // An edge common to both links would create a duplicate face, even
        // with only those two common vertices (the tetrahedron case).
        Ok(shared == 2 && !common_edge)
    }

    fn rejects_geometry(
        &self,
        a: u32,
        b: u32,
        remap: &[u32],
        p: &[Point],
        witness2: Option<f64>,
        work: &mut Work,
    ) -> Result<bool, Error> {
        let neighbors = ring(&self.offsets, &self.neighbors, a);
        // Reuse the live flip walk. Bound the additional nearest-point work
        // per candidate even on a hub with thousands of incident triangles.
        // Never skip the full link and normal checks.
        let mut pending = witness2.filter(|_| neighbors.len() <= 24);
        // The two live faces that disappear at AB can certify that a
        // coplanar replacement stays on the old surface. Collect their
        // opposite vertices here, after applying earlier contractions.
        #[cfg(feature = "intersection-guard")]
        let mut wings = [NONE; 2];
        for [u, v] in pairs(neighbors) {
            work.add(1)?;
            let [x, y] = [remap[u as usize], remap[v as usize]];
            if x == y {
                continue;
            }
            if x == b || y == b {
                #[cfg(feature = "intersection-guard")]
                if x == b {
                    wings[0] = y;
                } else {
                    wings[1] = x;
                }
                continue;
            }
            let old = normal(p[x as usize], p[y as usize], p[a as usize]);
            let new = normal(p[x as usize], p[y as usize], p[b as usize]);
            let nn = dot(new, new);
            if dot(old, new) <= 0.25 * libm::sqrt(dot(old, old)) * libm::sqrt(nn) {
                return Ok(true);
            }
            if let Some(kernel) = self.kernel {
                work.add(1)?;
                let triangle = [x, y, b].map(|i| p[i as usize]);
                if facing(kernel.point, triangle) != kernel.sign {
                    return Ok(true);
                }
            }
            if let Some(bound) = pending {
                // Quadric error measures the destination against old planes.
                // Also ask whether the disappearing vertex is close to at
                // least one of the proposed triangles. The supporting plane
                // gives a cheap lower bound before the exact distance test.
                let h = dot(delta(p[a as usize], p[b as usize]), new);
                if h * h <= bound * nn {
                    work.add(1)?;
                    let triangle = [x, y, b].map(|i| p[i as usize].map(f64::from));
                    let source = p[a as usize].map(f64::from);
                    if crate::lod_quality::closest(triangle, source).0 <= bound {
                        pending = None;
                    }
                }
            }
        }
        #[cfg(feature = "intersection-guard")]
        if let (None, Some(guard)) = (pending, &self.guard) {
            return guard.rejects(
                [a, b].map(|v| incident_range(&self.offsets, v)),
                a,
                b,
                wings,
                p,
                work,
            );
        }
        Ok(pending.is_some())
    }
}

#[cfg(feature = "intersection-guard")]
fn incident_range(offsets: &[u32], v: u32) -> core::ops::Range<usize> {
    offsets[v as usize] as usize..offsets[v as usize + 1] as usize
}

#[derive(Clone, Copy)]
struct Candidate {
    cost: f64,
    from: u32,
    to: u32,
}

fn compare(a: &Candidate, b: &Candidate) -> core::cmp::Ordering {
    a.cost
        .total_cmp(&b.cost)
        .then_with(|| a.from.cmp(&b.from))
        .then_with(|| a.to.cmp(&b.to))
}

// Select the exact order statistic, then include every edge tied at the
// ceiling in the cheaper partition. Sorting the two partitions separately
// gives the same total order as a full sort. Most passes entirely skip the
// second sort. The in-place selection is metered like the BVH in hidden.rs.
fn partition(
    candidates: &mut [Candidate],
    goal: usize,
    peak: f64,
    work: &mut Work,
) -> Result<(usize, f64), Error> {
    // A closed surface has three edges per six indices. Even the
    // zero-target goal uses at most one third of the candidates.
    work.add(sort_work(candidates.len())?)?;
    let (_, pivot, rest) = candidates.select_nth_unstable_by(goal - 1, compare);
    let ceiling = (1.5 * pivot.cost).max(peak);
    work.add(rest.len())?;
    let mut extra = 0;
    for i in 0..rest.len() {
        if rest[i].cost <= ceiling {
            rest.swap(extra, i);
            extra += 1;
        }
    }
    Ok((goal + extra, ceiling))
}

struct Surface<'a> {
    points: Cow<'a, [Point]>,
    quadrics: Vec<Quadric>,
    faces: Vec<u32>,
}

impl<'a> Surface<'a> {
    fn new(
        indices: &[u32],
        positions: Positions<'a>,
        reducing: bool,
        budget: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<(Self, f64), Error> {
        let n = positions.len();
        let mut points = match positions.packed_values() {
            Some(data) => Cow::Borrowed(data),
            None => Cow::Owned(budget.reserved(n)?),
        };
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        work.add(n)?;
        for i in 0..n {
            let p = positions.get(i).ok_or(Error::InvalidLayout)?;
            for axis in 0..3 {
                if !p[axis].is_finite() {
                    return Err(Error::InvalidParameter);
                }
                lo[axis] = lo[axis].min(p[axis]);
                hi[axis] = hi[axis].max(p[axis]);
            }
            if let Cow::Owned(dst) = &mut points {
                dst.push(p);
            }
        }
        let extent = delta(hi, lo).into_iter().fold(0., f64::max);
        let quadrics_len = if reducing { n } else { 0 };
        work.add(quadrics_len)?;
        let mut quadrics = budget.filled(quadrics_len, Quadric::default())?;
        work.add(indices.len())?;
        for &[a, b, c] in indices.as_chunks::<3>().0 {
            let ids = [a as usize, b as usize, c as usize];
            let [x, y, z] = ids.map(|i| points[i]);
            let plane = Quadric::plane(normal(x, y, z))?;
            if reducing {
                for i in ids {
                    quadrics[i].add(plane);
                }
            }
        }
        work.add(indices.len())?;
        Ok((
            Self {
                points,
                quadrics,
                faces: budget.copied(indices)?,
            },
            extent,
        ))
    }

    fn cost(&self, from: u32, to: u32, _links: &Links, _limit2: f64) -> Result<f64, Error> {
        let q = &self.quadrics[from as usize];
        let d = delta(self.points[to as usize], self.points[from as usize]);
        let error = q.eval(d) / q.weight;
        if !error.is_finite() {
            return Err(Error::NumericalFailure);
        }
        #[cfg(feature = "intersection-guard")]
        if let Some(constraints) = _links
            .guard
            .as_ref()
            .and_then(|g| g.constraints.as_ref())
            .filter(|c| c.ranked())
        {
            // Check the actual error before adding any dimensional penalties.
            // Treat a failed direction as more expensive than every viable
            // rank, even if its unadjusted cost is lower.
            return Ok(if error > _limit2 {
                f64::INFINITY
            } else {
                constraints.rank(from, d, error)
            });
        }
        Ok(error)
    }

    fn score(
        &self,
        candidates: &mut Vec<Candidate>,
        links: &Links,
        limit2: f64,
        work: &mut Work,
    ) -> Result<(), Error> {
        // Exactly one increasing occurrence per edge in the validated mesh.
        candidates.clear();
        work.add(self.faces.len())?;
        for &[a, b, c] in self.faces.as_chunks::<3>().0 {
            for (u, v) in [(a, b), (b, c), (c, a)] {
                if u < v {
                    let forward = self.cost(u, v, links, limit2)?;
                    let backward = self.cost(v, u, links, limit2)?;
                    let (cost, from, to) = if forward <= backward {
                        (forward, u, v)
                    } else {
                        (backward, v, u)
                    };
                    if candidates.len() >= self.faces.len() / 2 {
                        return Err(Error::InvalidTopology);
                    }
                    candidates.push(Candidate { cost, from, to });
                }
            }
        }
        Ok(())
    }

    fn collapse(
        &mut self,
        Candidate { from, to, .. }: Candidate,
        remap: &mut [u32],
        locked: &mut [bool],
        report: &mut ClosedReport,
        peak: &mut f64,
    ) -> Result<(), Error> {
        // Neither endpoint may be reused until we have rebuilt links.
        // Costs for all other unlocked pairs are therefore still current.
        let (a, b) = (from as usize, to as usize);
        let d = delta(self.points[b], self.points[a]);
        let source = self.quadrics[a].translated(d);
        self.quadrics[b].add(source);
        remap[a] = to;
        locked[a] = true;
        locked[b] = true;
        // The translated constant is the original quadric at the new
        // endpoint. Report its error without any ordering penalties.
        *peak = (*peak).max(source.constant / source.weight);
        report.collapses += 1;
        report.index_count = report
            .index_count
            .checked_sub(6)
            .ok_or(Error::InvalidTopology)?;
        Ok(())
    }

    fn compact(&mut self, remap: &[u32], count: usize, work: &mut Work) -> Result<(), Error> {
        work.add(self.faces.len())?;
        let mut end = 0;
        for i in (0..self.faces.len()).step_by(3) {
            let a = remap[self.faces[i] as usize];
            let b = remap[self.faces[i + 1] as usize];
            let c = remap[self.faces[i + 2] as usize];
            if a != b && b != c && c != a {
                self.faces[end..end + 3].copy_from_slice(&[a, b, c]);
                end += 3;
            }
        }
        if end != count || end == 0 {
            return Err(Error::InvalidTopology);
        }
        self.faces.truncate(end);
        Ok(())
    }
}

#[cfg(feature = "intersection-guard")]
pub(crate) fn check_scan(
    indices: &[u32],
    positions: Positions<'_>,
    budget: &mut Budget<'_>,
    work: &mut Work,
) -> Result<(), Error> {
    // Use the ordinary no-reduction path so topology, orientation,
    // degeneracy and contact policy stay identical to simplification.
    let settings = SimplifySettings {
        target_index_count: indices.len(),
        target_error: 0.,
        options: Default::default(),
    };
    run(
        indices,
        positions,
        Protection::Contacts(None, &[]),
        settings,
        budget,
        work,
    )
    .map(|_| ())
}

fn run(
    indices: &[u32],
    positions: Positions<'_>,
    protection: Protection<'_>,
    settings: SimplifySettings,
    budget: &mut Budget<'_>,
    work: &mut Work,
) -> Result<ClosedMesh, Error> {
    let n = positions.len();
    topology(indices, n, work)?;
    if indices.is_empty() {
        return Err(Error::InvalidTopology);
    }
    let target = settings.target_index_count;
    if target > indices.len() || !settings.target_error.is_finite() || settings.target_error < 0. {
        return Err(Error::InvalidParameter);
    }
    if settings.options.bits() & !SimplifyOptions::ERROR_ABSOLUTE.bits() != 0 {
        return Err(Error::UnknownFlags);
    }

    let reducing = indices.len() > target;
    let (mut surface, extent) = Surface::new(indices, positions, reducing, budget, work)?;
    let mut links = Links::new(n, indices.len(), budget, work)?;
    #[cfg(feature = "intersection-guard")]
    if let Protection::Contacts(options, probes) = protection {
        let mut guard = contact::Guard::new(indices.len() / 3, budget, work)?;
        if let Some(opts) = options {
            let mut constraints =
                solid::Constraints::new(opts, &surface.points, indices, budget, work)?;
            constraints.protect(probes, &surface.points, indices, budget, work)?;
            guard.constraints = Some(constraints);
        }
        links.guard = Some(guard);
    }
    links.rebuild(indices, work)?;
    #[cfg(feature = "intersection-guard")]
    if let Some(guard) = &mut links.guard {
        guard.prepare(indices, &surface.points, true, work)?;
    }
    if let Protection::Kernel(point) = protection {
        links.kernel = Some(Kernel::check(*point, &surface.points, indices, work)?);
    }

    let units = if settings.options.contains(SimplifyOptions::ERROR_ABSOLUTE) {
        1.
    } else {
        extent
    };
    let limit = settings.target_error as f64 * units;
    let limit2 = limit * limit;
    let mut report = ClosedReport {
        target_index_count: target,
        index_count: indices.len(),
        collapses: 0,
        rejected_topology: 0,
        rejected_geometry: 0,
        stop: ClosedStop::TargetReached,
    };
    if !reducing {
        return Ok(ClosedMesh {
            indices: surface.faces,
            error: 0.,
            report,
        });
    }
    let mut peak = 0f64;
    let mut candidates = budget.reserved(indices.len() / 2)?;
    work.add(n)?;
    let mut locked = budget.filled(n, false)?;
    work.add(n)?;
    let mut remap = budget.filled(n, NONE)?;

    while report.index_count > target {
        let rank_limit = limit2;
        #[cfg(feature = "intersection-guard")]
        let rank_limit = if let Some(c) = links
            .guard
            .as_mut()
            .and_then(|g| g.constraints.as_mut())
            .filter(|c| c.ranked())
        {
            c.prepare(&surface.points, &surface.faces, budget, work)?;
            // Only over-limit quadric errors have infinite rank.
            f64::MAX
        } else {
            rank_limit
        };
        surface.score(&mut candidates, &links, limit2, work)?;
        work.add(n)?;
        locked.fill(false);
        work.add(n)?;
        for (i, dst) in remap.iter_mut().enumerate() {
            *dst = i as u32;
        }

        // Endpoint locks make a cheap part of the mesh temporarily ineligible.
        // Scanning all the way to the end then spends error on expensive edges
        // before considering newly available cheap ones. As in simplify::perform,
        // allow 1.5x the squared cost near the desired collapse rank (about
        // 22% slack in linear units), but only shorten a pass after a sixth
        // of the goal. The quota amortizes rebuilds on constrained meshes.
        // This is a soft scheduling threshold, never the caller's error cap.
        let goal = (surface.faces.len() - target).div_ceil(6);
        let (prefix, ceiling) = partition(&mut candidates, goal, peak, work)?;
        let quota = goal.div_ceil(6);
        let before = report.collapses;
        let mut deferred: Option<Candidate> = None;
        let mut over_limit = false;
        let (cheap, expensive) = candidates.split_at_mut(prefix);
        'parts: for part in [cheap, expensive] {
            if report.collapses - before >= quota {
                break;
            }
            work.add(sort_work(part.len())?)?;
            part.sort_unstable_by(compare);
            for &Candidate {
                mut cost,
                mut from,
                mut to,
            } in part.iter()
            {
                work.add(1)?;
                if cost > rank_limit {
                    over_limit = true;
                    break 'parts;
                }
                // The cheap prefix can be mostly inadmissible. If the quota
                // is reached *within* the expensive tail, stop there too.
                if cost > ceiling && report.collapses - before >= quota {
                    break 'parts;
                }
                // No collapse has happened since a deferred reverse was checked.
                // It is now cheaper than all remaining forward candidates.
                if report.collapses == before && deferred.is_some_and(|c| c.cost <= cost) {
                    break 'parts;
                }
                if locked[from as usize] || locked[to as usize] {
                    continue;
                }
                if !links.contractible(from, to, &remap, work)? {
                    report.rejected_topology += 1;
                    continue;
                }
                // After a 16-fold reduction a surviving face represents
                // many source triangles. Gate only beyond the progress
                // quota, so the distance heuristic cannot stall a pass.
                let witness2 = (surface.faces.len() <= indices.len() / 16
                    && report.collapses - before >= quota)
                    .then_some(ceiling);
                if links.rejects_geometry(from, to, &remap, &surface.points, witness2, work)? {
                    report.rejected_geometry += 1;
                    core::mem::swap(&mut from, &mut to);
                    work.add(1)?;
                    cost = surface.cost(from, to, &links, limit2)?;
                    if cost > rank_limit {
                        over_limit = true;
                        continue;
                    }
                    if links.rejects_geometry(from, to, &remap, &surface.points, witness2, work)? {
                        report.rejected_geometry += 1;
                        continue;
                    }
                    // Costs are sorted only in the cheaper direction. Never let
                    // an expensive reverse jump the queue. Retain one feasible
                    // alternative on the stack to avoid a false early stop.
                    if cost > ceiling {
                        if report.collapses == before && deferred.is_none_or(|c| cost < c.cost) {
                            deferred = Some(Candidate { from, to, cost });
                        }
                        continue;
                    }
                }

                #[cfg(feature = "intersection-guard")]
                if let Some(guard) = &mut links.guard {
                    guard.accept(
                        incident_range(&links.offsets, from),
                        from,
                        to,
                        &surface.points,
                        work,
                    )?;
                }
                surface.collapse(
                    Candidate { from, to, cost },
                    &mut remap,
                    &mut locked,
                    &mut report,
                    &mut peak,
                )?;
                if report.index_count <= target {
                    break 'parts;
                }
            }
        }
        // A previously accepted pair could change this link. Only use the
        // deferred alternative if the pass left every link unchanged.
        if let Some(candidate) = deferred.filter(|_| report.collapses == before) {
            work.add(1)?;
            #[cfg(feature = "intersection-guard")]
            if let Some(guard) = &mut links.guard {
                guard.accept(
                    incident_range(&links.offsets, candidate.from),
                    candidate.from,
                    candidate.to,
                    &surface.points,
                    work,
                )?;
            }
            surface.collapse(candidate, &mut remap, &mut locked, &mut report, &mut peak)?;
        }
        if report.index_count == surface.faces.len() {
            report.stop = if over_limit {
                ClosedStop::ErrorLimit
            } else {
                ClosedStop::TopologyOrGeometry
            };
            break;
        }
        surface.compact(&remap, report.index_count, work)?;
        links.rebuild(&surface.faces, work)?;
        #[cfg(feature = "intersection-guard")]
        if report.index_count > target {
            if let Some(guard) = &mut links.guard {
                guard.prepare(&surface.faces, &surface.points, false, work)?;
            }
        }
    }
    let error = (libm::sqrt(peak) / units) as f32;
    if !error.is_finite() {
        return Err(Error::NumericalFailure);
    }
    Ok(ClosedMesh {
        indices: surface.faces,
        error,
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partition_work_is_charged_beyond_the_old_full_sort_budget() {
        let mut entries = [Candidate {
            cost: 1.,
            from: 0,
            to: 1,
        }; 12];
        let selection = sort_work(entries.len()).unwrap() as u64;
        let mut limited = Workspace::new(crate::Limits {
            max_work: selection + 1,
            ..crate::Limits::default()
        });
        let mut work = limited.begin();
        assert_eq!(
            partition(&mut entries, 1, 0., &mut work),
            Err(Error::LimitExceeded)
        );
        limited.finish(&work);
        assert_eq!(limited.usage().work, selection);
    }

    #[test]
    fn lazy_ranking_matches_a_full_sort_including_ties() {
        let mut ws = Workspace::default();
        let mut work = ws.begin();
        let input: Vec<_> = (0..100u32)
            .map(|id| Candidate {
                cost: ((id * 17) % 13) as f64,
                from: 100 - id,
                to: id,
            })
            .collect();
        let mut expected = input.clone();
        expected.sort_unstable_by(compare);
        for goal in [1, 8, 24, 33] {
            for peak in [0., 1., 5., 100.] {
                let mut actual = input.clone();
                let (prefix, ceiling) = partition(&mut actual, goal, peak, &mut work).unwrap();
                assert_eq!(ceiling, (1.5 * expected[goal - 1].cost).max(peak));
                let (cheap, expensive) = actual.split_at_mut(prefix);
                assert!(cheap.iter().all(|c| c.cost <= ceiling));
                assert!(expensive.iter().all(|c| c.cost > ceiling));
                cheap.sort_unstable_by(compare);
                expensive.sort_unstable_by(compare);
                assert!(actual
                    .iter()
                    .zip(&expected)
                    .all(|(a, b)| compare(a, b).is_eq()));
            }
        }
    }

    #[test]
    fn passing_normals_can_still_leave_the_removed_vertex_far_from_the_new_fan() {
        let points = [
            [1., 0., 0.],
            [0., 1., 0.],
            [-1., 0., 0.],
            [0., -1., 0.],
            [0., 0., 1.],
            [0., 0., -1.],
        ];
        let faces = [
            4, 0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 5, 1, 0, 5, 2, 1, 5, 3, 2, 5, 0, 3,
        ];
        let mut ws = Workspace::default();
        let mut work = ws.begin();
        let mut links = Links::new(6, faces.len(), &mut Budget::new(&mut ws), &mut work).unwrap();
        links.rebuild(&faces, &mut work).unwrap();
        // 0 -> 1 moves the two surviving triangles into x=0.
        // They are exactly one unit from the original point (1,0,0).
        let mut rejects = |bound| {
            links
                .rejects_geometry(0, 1, &[0, 1, 2, 3, 4, 5], &points, bound, &mut work)
                .unwrap()
        };
        assert!(!rejects(None));
        assert!(rejects(Some(0.99)));
        assert!(!rejects(Some(1.0)));

        // Four normal visits fit. One actual distance evaluation exceeds
        // this allowance, and the same workspace can immediately retry.
        let mut limited = Workspace::new(crate::Limits {
            max_work: 4,
            ..crate::Limits::default()
        });
        let trial = |ws: &mut Workspace, bound| {
            let mut work = ws.begin();
            let result =
                links.rejects_geometry(0, 1, &[0, 1, 2, 3, 4, 5], &points, bound, &mut work);
            ws.finish(&work);
            result
        };
        assert_eq!(trial(&mut limited, Some(1.)), Err(Error::LimitExceeded));
        assert_eq!(trial(&mut limited, None), Ok(false));
        assert_eq!(limited.usage().work, 4);
    }

    #[test]
    fn current_links_reject_an_initially_valid_disjoint_pair() {
        let faces = [
            4, 0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 5, 1, 0, 5, 2, 1, 5, 3, 2, 5, 0, 3,
        ];
        let mut workspace = Workspace::default();
        let mut work = workspace.begin();
        let mut links =
            Links::new(6, faces.len(), &mut Budget::new(&mut workspace), &mut work).unwrap();
        links.rebuild(&faces, &mut work).unwrap();
        let mut remap = [0, 1, 2, 3, 4, 5];
        assert!(links.contractible(0, 1, &remap, &mut work).unwrap());
        assert!(links.contractible(2, 3, &remap, &mut work).unwrap());
        // After 0 -> 1, the untouched edge (2,3) now shares a third
        // neighbor (1). A test on the pass's original links misses this.
        remap[0] = 1;
        assert!(!links.contractible(2, 3, &remap, &mut work).unwrap());
    }
}
