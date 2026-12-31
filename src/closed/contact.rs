//! Conservative broad phase with live, per-collapse triangle updates.
//! Input coordinates are finite f32 values, promoted to f64 by the adaptive
//! orientation predicates. No angle or distance tolerance determines incidence.

use super::{Budget, Error, Point, Vec, Work, NONE};
use robust::{orient2d, orient3d, Coord, Coord3D};

pub(super) mod repair;

type Face = [u32; 3];
type Triangle = [Point; 3];

fn side(t @ [a, b, c]: Triangle, p: Point) -> f64 {
    // A common coordinate proves coplanarity exactly, including for
    // axis-aligned edges that do not span a plane. Avoid adaptive expansion.
    if (0..3).any(|k| a[k] == b[k] && a[k] == c[k] && a[k] == p[k]) {
        return 0.;
    }
    orient(t, p)
}

fn orient([a, b, c]: Triangle, p: Point) -> f64 {
    let v = |[x, y, z]: Point| Coord3D { x, y, z };
    orient3d(v(a), v(b), v(c), v(p))
}

fn turn(a: Point, b: Point, c: Point, axis: usize) -> f64 {
    let v = |p: Point| Coord {
        x: p[(axis + 1) % 3],
        y: p[(axis + 2) % 3],
    };
    orient2d(v(a), v(b), v(c))
}

// A coordinate plane needs no adaptive 3D tests. The cyclic projection
// supplies the normal's sign, including a zero for degenerate triangles.
fn plane_sides(t @ [a, b, c]: Triangle, points: Triangle) -> [f64; 3] {
    if let Some(k) = (0..3).find(|&k| a[k] == b[k] && a[k] == c[k]) {
        let offsets = points.map(|p| f64::from(a[k]) - f64::from(p[k]));
        if offsets == [0.; 3] {
            return offsets;
        }
        let area = turn(a, b, c, k);
        if area > 0. {
            return offsets;
        }
        if area < 0. {
            return offsets.map(|d| -d);
        }
        return [0.; 3];
    }
    // Extrusions often have an axis-parallel edge on an oblique wall.
    // Rotating the triangle cyclically does not change its orientation.
    // If b-a = h e_k, orient3d(a,b,c,p) = -h orient2d(a,c,p) in
    // cyclic projection along k. Only signs enter the cut intervals.
    for [u, v, w] in [[a, b, c], [b, c, a], [c, a, b]] {
        let mask = u32::from(u[0] != v[0])
            | (u32::from(u[1] != v[1]) << 1)
            | (u32::from(u[2] != v[2]) << 2);
        if mask.is_power_of_two() {
            let k = mask.trailing_zeros() as usize;
            let sign = if u[k] < v[k] { -1. } else { 1. };
            return points.map(|q| sign * turn(u, w, q, k));
        }
    }
    points.map(|v| orient(t, v))
}

fn together(s: [f64; 3]) -> bool {
    s.iter().all(|&x| x >= 0.) || s.iter().all(|&x| x <= 0.)
}

fn same_side(a: f64, b: f64) -> bool {
    (a > 0. && b > 0.) || (a < 0. && b < 0.)
}

fn coplanar_edge([a, b]: [Point; 2], t: Triangle) -> bool {
    // The target face must have a nondegenerate projection. If none
    // exists, refuse the geometry instead of certifying separation.
    let Some(axis) = (0..3).find(|&k| turn(t[0], t[1], t[2], k) != 0.) else {
        return true;
    };
    let d = |x, y, z| turn(x, y, z, axis);
    // Separating axes of the projected segment and triangle. Equality
    // counts as contact. No extra collinear interval test is needed:
    // the other two triangle edges bound the shared support line.
    let [x, y, z] = t.map(|p| d(a, b, p));
    if same_side(x, y) && same_side(y, z) {
        return false;
    }
    for i in 0..3 {
        let [u, v, w] = [t[i], t[(i + 1) % 3], t[(i + 2) % 3]];
        let (p, q) = (d(u, v, a), d(u, v, b));
        if same_side(p, q) && !same_side(p, d(u, v, w)) {
            return false;
        }
    }
    true
}

fn pierces([a, b]: [Point; 2], da: f64, db: f64, [p, q, r]: Triangle) -> bool {
    if same_side(da, db) {
        return false;
    }
    if da == 0. && db == 0. {
        return coplanar_edge([a, b], [p, q, r]);
    }
    together([side([a, b, p], q), side([a, b, q], r), side([a, b, r], p)])
}

// Find the directed edges passing through zero in decreasing and
// increasing order. An endpoint exactly on the cut can be chosen twice.
// A whole edge on the cut contributes its ends via the other two edges.
fn cuts(d: [f64; 3]) -> Option<[usize; 2]> {
    let (mut down, mut up) = (None, None);
    for i in 0..3 {
        let (a, b) = (d[i], d[(i + 1) % 3]);
        if a == 0. && b == 0. {
            continue;
        }
        if a >= 0. && b <= 0. {
            down = Some(i);
        }
        if a <= 0. && b >= 0. {
            up = Some(i);
        }
    }
    Some([down?, up?])
}

fn edge_contacts(x: Triangle, y: Triangle, dx: [f64; 3], dy: [f64; 3]) -> bool {
    (0..3).any(|i| {
        let j = (i + 1) % 3;
        pierces([x[i], x[j]], dx[i], dx[j], y) || pierces([y[i], y[j]], dy[i], dy[j], x)
    })
}

// Intersect each triangle with the line D = normal(x) cross normal(y).
// For x the decreasing edge starts its interval along D, the increasing
// edge ends it. For y the order reverses. Compare like-directed cuts to
// test each lower endpoint against the opposite upper endpoint.
//
// For edges a->b and c->d crossing at P and Q, write P-Q = t D.
// orient3d(a,b,c,d) = t * dot(normal(y), b-a) * dot(normal(x), d-c).
// The last two factors have the same nonzero sign on matched edges.
// This uses only exact signs, including equality for closed intervals.
fn intervals_overlap(x: Triangle, y: Triangle, dx: [f64; 3], dy: [f64; 3]) -> bool {
    let (Some([x_lo, x_hi]), Some([y_hi, y_lo])) = (cuts(dx), cuts(dy)) else {
        // No proper cut (e.g. a degenerate triangle). Keep the edge tests.
        return edge_contacts(x, y, dx, dy);
    };
    let compare = |i: usize, j: usize| side([x[i], x[(i + 1) % 3], y[j]], y[(j + 1) % 3]);
    compare(x_lo, y_hi) <= 0. && compare(x_hi, y_lo) >= 0.
}

pub(crate) fn overlaps(a: Face, b: Face, p: &[Point]) -> bool {
    projected_overlaps(a, b, p, None)
}

fn projected_overlaps(a: Face, b: Face, p: &[Point], projection: Option<&Projection>) -> bool {
    classify(a, b, p, projection, 0)
}

fn classify(
    a: Face,
    b: Face,
    p: &[Point],
    projection: Option<&Projection>,
    certified: u32,
) -> bool {
    let Some(i) = a.iter().position(|v| b.contains(v)) else {
        let y = b.map(|i| p[i as usize]);
        if projection.is_some_and(|s| s.separates(y, None)) {
            return false;
        }
        let x = a.map(|i| p[i as usize]);
        let dx = plane_sides(y, x);
        if same_side(dx[0], dx[1]) && same_side(dx[0], dx[2]) {
            return false;
        }
        if dx == [0.; 3] {
            // On one plane, either triangle's three edge normals can
            // separate the pair. Keep boundary contact inclusive.
            if let Some(k) = (0..3).find(|&k| turn(y[0], y[1], y[2], k) != 0.) {
                let separated = |t: Triangle, q: Triangle| {
                    let area = turn(t[0], t[1], t[2], k);
                    (0..3).any(|i| {
                        q.iter()
                            .all(|&v| same_side(-area, turn(t[i], t[(i + 1) % 3], v, k)))
                    })
                };
                return !(separated(x, y) || separated(y, x));
            }
            return true;
        }
        let dy = plane_sides(x, y);
        if same_side(dy[0], dy[1]) && same_side(dy[0], dy[2]) {
            return false;
        }
        return intervals_overlap(x, y, dx, dy);
    };
    if certified & (1 << i) != 0 {
        return false;
    }
    // Pivot the indices before loading coordinates. A cyclic permutation
    // preserves the orientation used by the projection and lets both
    // triangles share a single load of the common corner.
    let origin = a[i];
    let (u, v) = match i {
        0 => (a[1], a[2]),
        1 => (a[2], a[0]),
        _ => (a[0], a[1]),
    };
    let (r, s) = if b[0] == origin {
        (b[1], b[2])
    } else if b[1] == origin {
        (b[2], b[0])
    } else {
        (b[0], b[1])
    };
    let o = p[origin as usize];
    let mut x = [o, p[u as usize], p[v as usize]];
    let mut y = [o, p[r as usize], p[s as usize]];
    let first = (r == u) | (s == u);
    if first | (r == v) | (s == v) {
        // Two faces sharing an edge can only overlap beyond it when
        // coplanar with their opposite vertices on the same side.
        // Align the edge, keeping both opposite vertices last.
        if !first {
            x.swap(1, 2);
        }
        let edge = if first { u } else { v };
        if r != edge {
            y.swap(1, 2);
        }
        // Strictly opposite projected half-planes already separate
        // the faces. Only a same-side result needs a 3D predicate.
        for k in 0..3 {
            let s = turn(x[0], x[1], x[2], k);
            if s != 0. {
                let t = turn(x[0], x[1], y[2], k);
                return !same_side(s, -t) && side(x, y[2]) == 0.;
            }
        }
        return true;
    }
    // If a coordinate plane through the only common vertex strictly
    // separates one opposite edge from the other face, no ray is shared.
    for k in 0..3 {
        let z = x[0][k];
        let (a, b, c, d) = (x[1][k], x[2][k], y[1][k], y[2][k]);
        let opposite = ((a >= z) & (b >= z) & (c <= z) & (d <= z))
            | ((a <= z) & (b <= z) & (c >= z) & (d >= z));
        let strict = ((a != z) & (b != z)) | ((c != z) & (d != z));
        if opposite & strict {
            return false;
        }
    }
    if projection.is_some_and(|s| s.separates(y, Some(i))) {
        return false;
    }
    common_corner(x, y)
}

// With the shared corner as origin, a nonzero common ray is equivalent
// to overlap beyond it. For rank three the four rays u, v, r, s have a
// unique linear dependence up to scale. Its signed minors give
//   b u - a v = c r - d s
// so the two cones meet exactly when b, -a, c, -d share a weak sign.
// Only signs are used. Adaptive determinants need not give magnitudes.
fn common_corner(x @ [o, u, v]: Triangle, y @ [_, r, s]: Triangle) -> bool {
    let (a, b) = (side(y, u), side(y, v));
    if same_side(a, b) {
        return false;
    }
    if a == 0. && b == 0. {
        // Coplanar nondegenerate triangles project to closed 2D wedges.
        // They overlap iff a boundary ray of one lies inside the other.
        for k in 0..3 {
            let sx = turn(o, u, v, k);
            if sx == 0. {
                continue;
            }
            let sy = turn(o, r, s, k);
            if sy == 0. {
                continue;
            }
            let ur = turn(o, u, r, k);
            let us = turn(o, u, s, k);
            let vr = turn(o, v, r, k);
            let vs = turn(o, v, s, k);
            let inside =
                |area: f64, first, second| !same_side(-area, first) && !same_side(area, second);
            return inside(sx, ur, vr)
                || inside(sx, us, vs)
                || inside(sy, -ur, -us)
                || inside(sy, -vr, -vs);
        }
        // Retain the edge tests for degenerate triangles.
        return corner_edges(x, y, a, b, side(x, r), side(x, s));
    }
    let sign = if a == 0. { b } else { -a };
    let c = side(x, r);
    if same_side(-sign, c) {
        return false;
    }
    let d = side(x, s);
    if c == 0. && d == 0. {
        return corner_edges(x, y, a, b, c, d);
    }
    !same_side(sign, d)
}

fn corner_edges(x: Triangle, y: Triangle, a: f64, b: f64, c: f64, d: f64) -> bool {
    !same_side(c, d) && (pierces([x[1], x[2]], a, b, y) || pierces([y[1], y[2]], c, d, x))
}

#[derive(Clone, Copy)]
struct Bounds {
    lo: Point,
    hi: Point,
}

impl Bounds {
    const EMPTY: Self = Self {
        lo: [f32::INFINITY; 3],
        hi: [f32::NEG_INFINITY; 3],
    };

    // Validated points are finite. Empty refit nodes use infinities, so
    // ordinary comparisons suffice and the union of two empties stays empty.
    fn union(&mut self, other: Self) {
        for k in 0..3 {
            let (lo, hi) = (other.lo[k], other.hi[k]);
            self.lo[k] = if lo < self.lo[k] { lo } else { self.lo[k] };
            self.hi[k] = if hi > self.hi[k] { hi } else { self.hi[k] };
        }
    }

    fn new(t: Face, p: &[Point]) -> Self {
        let [a, b, c] = t.map(|i| p[i as usize]);
        let mut bounds = Self { lo: a, hi: a };
        bounds.include(b);
        bounds.include(c);
        bounds
    }

    fn include(&mut self, v: Point) {
        self.union(Self { lo: v, hi: v });
    }

    fn contains(self, point: Point) -> bool {
        let axis = |k: usize| (self.lo[k] <= point[k]) & (self.hi[k] >= point[k]);
        axis(0) & axis(1) & axis(2)
    }

    fn touches(self, other: Self) -> bool {
        // Test the three slabs as a single mask. Short-circuiting each
        // scalar comparison branches unpredictably near leaf boundaries.
        let axis = |k: usize| (self.lo[k] <= other.hi[k]) & (self.hi[k] >= other.lo[k]);
        axis(0) & axis(1) & axis(2)
    }
}

struct Node {
    bounds: Bounds,
    parent: u32,
    // A leaf stores a range that can become empty after refitting.
    // For inner nodes, left and right are the two child indices.
    left: u32,
    right: u32,
    leaf: bool,
}

pub(super) struct Guard {
    pub(super) constraints: Option<super::solid::Constraints>,
    live: Vec<Face>,
    boxes: Vec<Bounds>,
    incident: Vec<u32>,
    order: Vec<u32>,
    owner: Vec<u32>,
    nodes: Vec<Node>,
    built_for: usize,
}

fn moved(t: Face, from: u32, to: u32) -> Face {
    t.map(|x| if x == from { to } else { x })
}

pub(super) fn gone([a, b, c]: Face) -> bool {
    a == b || b == c || c == a
}

// Oriented projected edge. A positive value of u*x + v*y + bias
// means outside. Only a strictly positive lower bound can prune a pair.
#[derive(Clone, Copy, Default)]
struct HalfPlane {
    u: f64,
    v: f64,
    required: f64,
}

impl HalfPlane {
    // All coordinates are finite f32 promoted to f64. The two products
    // forming the bias have at most 48 significant bits and are exact.
    // Each coefficient therefore has at most one rounding and each
    // variable term at most two. Even the smallest nonzero product
    // (2^-298) and its error bound are normal in f64.
    //
    // With unit roundoff h = EPSILON/2, computing the terms and summing
    // costs < 4h times the sum of absolute terms. Include the roundings
    // of both sides of the comparison and use 16h. This is a one-way
    // filter. Uncertain signs go to the full contact classifier.
    const MARGIN: f64 = 8. * f64::EPSILON;

    fn new([x, y]: [f64; 2], [a, b]: [f64; 2]) -> Self {
        let bias = x * b - y * a;
        Self {
            u: y - b,
            v: a - x,
            required: Self::MARGIN * bias.abs() - bias,
        }
    }

    fn outside(self, [x, y]: [f64; 2]) -> bool {
        let a = self.u * x;
        let b = self.v * y;
        a + b - Self::MARGIN * (a.abs() + b.abs()) > self.required
    }
}

// Choose a plane with a large area, then orient all three lines using
// the exact area sign. A zero area disables this filter.
#[derive(Clone, Copy, Default)]
struct Projection {
    u: usize,
    v: usize,
    edges: [HalfPlane; 3],
}

impl Projection {
    fn new(face: Face, points: &[Point]) -> Self {
        let t @ [a, b, c] = face.map(|id| points[id as usize]);
        let n = super::normal(a, b, c);
        let axis = (1..3).fold(0, |i, j| if n[i].abs() >= n[j].abs() { i } else { j });
        let area = turn(a, b, c, axis);
        if area == 0. {
            return Self::default();
        }
        let u = (axis + 1) % 3;
        let v = (axis + 2) % 3;
        let pts = t.map(|p| [f64::from(p[u]), f64::from(p[v])]);
        let edges = [0, 1, 2].map(|i| {
            let (j, k) = if area > 0. {
                ((i + 1) % 3, i)
            } else {
                (i, (i + 1) % 3)
            };
            HalfPlane::new(pts[j], pts[k])
        });
        Self { u, v, edges }
    }

    fn separates(&self, y: Triangle, pivot: Option<usize>) -> bool {
        let outside = |i: usize| {
            let at = |p: Point| self.edges[i].outside([f64::from(p[self.u]), f64::from(p[self.v])]);
            (at(y[1]) & at(y[2])) && (pivot.is_some() || at(y[0]))
        };
        // At a shared vertex only the two incident edges can separate
        // the rays. The pivot is the original index within the probe.
        match pivot {
            None => outside(0) || outside(2) || outside(1),
            Some(i) => outside(i) || outside((i + 2) % 3),
        }
    }
}

#[derive(Clone, Copy)]
struct Probe<'a> {
    projection: Projection,
    face: Face,
    bounds: Bounds,
    points: &'a [Point],
    excluded: [u32; 2],
    ignore: u32,
}

// The old face OUV moves to TUV. Each front W certifies that triangle
// OTW belongs to the old source fan. Initially these are the two deleted
// faces. Require exact coplanarity and positive orientation of OUV in
// TUV's plane. If O lies inside TUV we need both OTU and OTV. If O is
// beyond TV, diagonal UO crosses TV. The union of OUV and OTU
// contains both TUV and OTV. Thus U's certificate advances to V.
// The symmetric case advances V to U. The same proof includes O on a
// diagonal, where one of the swept triangles reduces to a segment.
//
// Every external face can meet this clean old fan only at its indexed
// boundary. Every boundary edge and vertex of the old fan is retained
// by some replacement. A contact there beyond the new face's indices
// would therefore also be a fold or unindexed contact between two
// replacements. Always check those pairs or certify their merged star.
// In freeze mode all vertices on a dirty input face were pinned, so a
// removable source still has a clean fan after every accepted edit.
fn extend_cover(old: Face, from: u32, to: u32, fronts: &mut [u32; 2], p: &[Point]) -> bool {
    let [a, b, c] = old;
    let (u, v) = if a == from {
        (b, c)
    } else if b == from {
        (c, a)
    } else {
        (a, b)
    };
    let tu = fronts.contains(&u);
    let tv = fronts.contains(&v);
    if !tu && !tv {
        return false;
    }
    let [o, t, x, y] = [from, to, u, v].map(|i| p[i as usize]);
    if side([o, x, y], t) != 0. {
        return false;
    }
    for k in 0..3 {
        let area = turn(t, x, y, k);
        if area == 0. {
            continue;
        }
        // Signs of the barycentric coordinates of O in TUV. With O
        // inside, all three subtriangles are needed. Across TV, the
        // two triangles OUV and TUO cover TUV (and similarly for TU).
        if !same_side(area, turn(o, x, y, k)) {
            return false;
        }
        let need_tu = same_side(area, turn(t, x, o, k));
        let need_tv = same_side(area, turn(t, o, y, k));
        if !(need_tu || need_tv) || (need_tu && !tu) || (need_tv && !tv) {
            return false;
        }
        if tu != tv {
            let (old, new) = if tu { (u, v) } else { (v, u) };
            let i = usize::from(fronts[0] != old);
            fronts[i] = new;
        }
        return true;
    }
    false
}

// Incidence order need not follow the link. Advancing a front can cover
// an earlier pending probe. Only the next face on the path through the
// source link can use that front. Already queried batches stay queried.
// Slots only hold face IDs until the batch is flushed, so swapping a
// candidate never transfers stale bounds or projection data.
fn retry_covered(
    probes: &mut [Probe<'_>],
    from: u32,
    to: u32,
    mut before: [u32; 2],
    fronts: &mut [u32; 2],
    work: &mut Work,
) -> Result<usize, Error> {
    let mut count = probes.len();
    while count > 0 && before != *fronts {
        let next = fronts[usize::from(before[0] == fronts[0])];
        let mut i = 0;
        while i < count {
            work.add(1)?;
            if probes[i].face.contains(&next) {
                break;
            }
            i += 1;
        }
        if i == count {
            break;
        }
        before = *fronts;
        let old = moved(probes[i].face, to, from);
        if !extend_cover(old, from, to, fronts, probes[i].points) {
            break;
        }
        count -= 1;
        probes[i].face = probes[count].face;
    }
    Ok(count)
}

// A projected star with a single winding and strictly consistent orientation
// is a disk. Every projected triangle owns one angular sector of width < pi.
// Sectors meet only at consecutive, indexed spokes or at their center. Since
// each triangle projects injectively, neither its interior nor an unindexed
// boundary point can meet another face of the star in 3D.
//
// Links::validate or the live link condition must already have established
// a single directed cycle. Input order is irrelevant to counting crossings. Only a
// strictly positive turn can cross the positive horizontal ray upwards, and
// only a strictly negative turn can cross it downwards. Use a half-open test
// at endpoints so a spoke lying on the ray is counted once.
fn single_turn(edges: impl Iterator<Item = [Point; 2]>, center: Point, n: super::Vector) -> bool {
    // An approximate sum of area normals merely chooses a diagonal view.
    // It works on right-angle creases where dropping an axis would flatten
    // some faces. Certify the choice exclusively with exact signs.
    let sx = if (n[0] < 0.) == (n[2] < 0.) { -1. } else { 1. };
    let sy = if (n[1] < 0.) == (n[2] < 0.) { -1. } else { 1. };
    let project = |point: Point| {
        let [a, b, z] = point.map(f64::from);
        let (u, v) = (sx * z, sy * z);
        let (x, y) = (a + u, b + v);
        // For each sum, subtracting its larger-magnitude operand recovers
        // the smaller one iff the sum is exact (FastTwoSum). Test both
        // orders so a lost low bit at any scale disables the shortcut.
        ((x - a == u) & (x - u == a) & (y - b == v) & (y - v == b)).then_some(Coord { x, y })
    };
    let Some(o) = project(center) else {
        return false;
    };
    let mut positive = false;
    let mut crossings = 0;
    for (i, [u, v]) in edges.enumerate() {
        let (Some(a), Some(b)) = (project(u), project(v)) else {
            return false;
        };
        let area = orient2d(o, a, b);
        if i == 0 {
            positive = area > 0.;
        }
        if area == 0. || (area > 0.) != positive {
            return false;
        }
        crossings += usize::from(if positive {
            a.y <= o.y && b.y > o.y
        } else {
            b.y <= o.y && a.y > o.y
        });
    }
    crossings == 1
}

fn opposite(corner: u32, triangles: &[Face], p: &[Point]) -> [Point; 2] {
    let [a, b, c] = triangles[corner as usize / 3];
    let (u, v) = match corner % 3 {
        0 => (b, c),
        1 => (c, a),
        _ => (a, b),
    };
    [p[u as usize], p[v as usize]]
}

// At most (2^32-1)/3 faces. At depth 28 a median subtree therefore
// contains at most six faces, below the eight-face leaf threshold.
// The tree has at most 2^29-1 nodes. During initial validation only,
// the upper three owner bits certify the three corners of that face.
const OWNER_BITS: u32 = 29;
const LEAF_MASK: u32 = (1 << OWNER_BITS) - 1;

fn scan_points<'a>(
    positions: crate::Positions<'a>,
    budget: &mut Budget<'_>,
    work: &mut Work,
) -> Result<super::Cow<'a, [Point]>, Error> {
    if let Some(p) = positions.packed_values() {
        return Ok(super::Cow::Borrowed(p));
    }
    work.add(positions.len())?;
    let mut points = budget.reserved(positions.len())?;
    for i in 0..positions.len() {
        points.push(positions.get(i).ok_or(Error::InvalidLayout)?);
    }
    Ok(super::Cow::Owned(points))
}

// The retained faces and seams stay fixed while triangulating the
// openings. Index them once for the many candidate triangle queries.
// No star shortcuts apply to the unvalidated open surface.
pub(crate) struct ScanSurface<'a> {
    tree: Guard,
    points: super::Cow<'a, [Point]>,
}

impl<'a> ScanSurface<'a> {
    pub(crate) fn new(
        indices: &[u32],
        positions: crate::Positions<'a>,
        budget: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<Self, Error> {
        super::topology(indices, positions.len(), work)?;
        if indices.is_empty() {
            return Err(Error::InvalidTopology);
        }
        let points = scan_points(positions, budget, work)?;
        let mut tree = Guard::allocate(indices.len() / 3, 0, budget, work)?;
        tree.prepare(indices, &points, false, work)?;
        Ok(Self { tree, points })
    }

    pub(crate) fn overlaps(&self, face: Face, work: &mut Work) -> Result<bool, Error> {
        let q = Probe {
            projection: Projection::new(face, &self.points),
            face,
            bounds: Bounds::new(face, &self.points),
            points: &self.points,
            excluded: [NONE; 2],
            ignore: NONE,
        };
        self.tree.visit(0, &q, work)
    }
}

// Enumerate contacts on an open, possibly disconnected scan. The caller
// already checked referenced points for finiteness. No incidence list or
// star certificates are valid here. Preserve source numbering across cuts.
pub(crate) fn scan_contact_pairs(
    indices: &[u32],
    positions: crate::Positions<'_>,
    keep: &[bool],
    budget: &mut Budget<'_>,
    work: &mut Work,
    mut each: impl FnMut(usize, usize),
) -> Result<(), Error> {
    super::topology(indices, positions.len(), work)?;
    if keep.len() != indices.len() / 3 {
        return Err(Error::InvalidTopology);
    }
    let held = budget.bytes();
    let mut scratch = Budget::with_bytes(budget.ws, held);
    work.add(keep.len())?;
    let count = keep.iter().filter(|&&live| live).count();
    if count < 2 {
        return Ok(());
    }
    let p = scan_points(positions, &mut scratch, work)?;
    let mut guard = Guard::allocate(count, count, &mut scratch, work)?;
    work.add(keep.len())?;
    for (id, &face) in indices.as_chunks::<3>().0.iter().enumerate() {
        if keep[id] {
            // Use the idle incidence buffer for compact-to-source mapping.
            guard.incident.push(id as u32);
            guard.order.push(guard.live.len() as u32);
            guard.live.push(face);
            guard.boxes.push(Bounds::new(face, &p));
        }
    }
    guard.build(0, count, NONE, work)?;
    guard.initial_contact(0, 0, &p, work, &mut |a, b| {
        each(guard.incident[a] as usize, guard.incident[b] as usize);
        false
    })?;
    Ok(())
}

impl Guard {
    pub(super) fn new(
        count: usize,
        budget: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<Self, Error> {
        let incidence = count.checked_mul(3).ok_or(Error::SizeOverflow)?;
        Self::allocate(count, incidence, budget, work)
    }

    fn allocate(
        count: usize,
        incidence: usize,
        budget: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<Self, Error> {
        work.add(count)?;
        Ok(Self {
            boxes: budget.reserved(count)?,
            constraints: None,
            live: budget.reserved(count)?,
            incident: budget.reserved(incidence)?,
            order: budget.reserved(count)?,
            owner: budget.filled(count, 0)?,
            // Median splits stop at 8. Every non-root leaf has >=4 faces.
            nodes: budget.reserved((count / 2).max(1))?,
            built_for: 0,
        })
    }

    pub(super) fn record_incidence(
        &mut self,
        corners: &[u32],
        work: &mut Work,
    ) -> Result<(), Error> {
        work.add(corners.len())?;
        self.incident.clear();
        if self.built_for == 0 {
            self.incident.extend_from_slice(corners);
        } else {
            self.incident.extend(corners.iter().map(|&c| c / 3));
        }
        Ok(())
    }

    // The first incidence list is grouped by vertex. Preserve raw corners
    // until the validated preflight, then restore the face IDs used for
    // live updates. No extra per-face scratch, and no certificate is
    // consulted after the input geometry can have changed.
    fn certify_stars(&mut self, faces: &[u32], p: &[Point], work: &mut Work) -> Result<(), Error> {
        work.add(faces.len())?; // group by center and estimate view direction
        work.add(faces.len())?; // at most one exact check per corner
        work.add(faces.len())?; // publish corner bits and restore incidence
        let mut pending = self.incident.as_mut_slice();
        while let Some(&first) = pending.first() {
            let origin = faces[first as usize];
            let center = p[origin as usize];
            let mut n = [0.; 3];
            let mut len = 0;
            for &corner in pending.iter() {
                if faces[corner as usize] != origin {
                    break;
                }
                let [a, b] = opposite(corner, &self.live, p);
                let normal = super::normal(center, a, b);
                for k in 0..3 {
                    n[k] += normal[k];
                }
                len += 1;
            }
            let (star, rest) = pending.split_at_mut(len);
            let certified = single_turn(
                star.iter().map(|&corner| opposite(corner, &self.live, p)),
                center,
                n,
            );
            for corner in star {
                let id = *corner / 3;
                if certified {
                    self.owner[id as usize] |= 1 << (OWNER_BITS + *corner % 3);
                }
                *corner = id;
            }
            pending = rest;
        }
        Ok(())
    }

    pub(super) fn prepare(
        &mut self,
        faces: &[u32],
        p: &[Point],
        initial: bool,
        work: &mut Work,
    ) -> Result<(), Error> {
        let triangles = faces.as_chunks::<3>().0;
        // Repartition after the tree drops below half occupancy. Until
        // then the replacements still have good spatial locality, and
        // we only need to compact records and tighten the existing tree.
        if !initial && self.built_for > 8 && triangles.len() >= self.built_for.div_ceil(2) {
            return self.refit(triangles, work);
        }
        let first = self.built_for == 0;
        self.built_for = triangles.len();
        work.add(triangles.len())?;
        self.live.clear();
        self.live.extend_from_slice(triangles);
        self.order.clear();
        work.add(triangles.len())?;
        self.order.extend(0..triangles.len() as u32);
        work.add(triangles.len())?;
        self.boxes.clear();
        self.boxes
            .extend(triangles.iter().map(|&t| Bounds::new(t, p)));
        self.nodes.clear();
        self.build(0, triangles.len(), NONE, work)?;
        if first && !self.incident.is_empty() {
            if initial && self.incident.len() == faces.len() {
                self.certify_stars(faces, p, work)?;
            } else {
                work.add(self.incident.len())?;
                self.incident.iter_mut().for_each(|c| *c /= 3);
            }
        }
        if initial {
            if let Some(mut pins) = self.constraints.take_if(|c| c.freeze) {
                // Both members of a contact must stay fixed. A mesh with
                // many coincident shells can have quadratically many hits.
                // After one hit per input face in aggregate, switch to
                // the bounded first-hit query for each individual face.
                let mut left = triangles.len();
                let result = self.initial_contact(0, 0, p, work, &mut |a, b| {
                    pins.pin(self.live[a]);
                    pins.pin(self.live[b]);
                    left -= 1;
                    left == 0
                });
                self.constraints = Some(pins);
                if !result? {
                    return Ok(());
                }
            } else {
                if self.initial_contact(0, 0, p, work, &mut |_, _| true)? {
                    return Err(Error::InvalidTopology);
                }
                return Ok(());
            }
            work.add(triangles.len())?;
            for (id, &face) in triangles.iter().enumerate() {
                let probe = Probe {
                    projection: Projection::new(face, p),
                    face,
                    bounds: self.boxes[id],
                    points: p,
                    excluded: [NONE; 2],
                    ignore: id as u32,
                };
                if self.visit(0, &probe, work)? {
                    if let Some(c) = &mut self.constraints {
                        c.pin(face);
                    }
                }
            }
        }
        Ok(())
    }

    fn refit(&mut self, triangles: &[Face], work: &mut Work) -> Result<(), Error> {
        // accept() updated the faces and boxes in place. Surface::compact
        // discards collapsed faces without reordering the survivors. Reuse
        // the owner array as the old-to-compact face map until the leaves
        // have been remapped. Empty leaves remain valid empty ranges.
        work.add(self.live.len())?;
        let mut next = 0;
        for i in 0..self.live.len() {
            let face = self.live[i];
            if gone(face) {
                self.owner[i] = NONE;
            } else {
                debug_assert_eq!(triangles[next], face);
                self.owner[i] = next as u32;
                self.live[next] = face;
                self.boxes[next] = self.boxes[i];
                next += 1;
            }
        }
        debug_assert_eq!(next, triangles.len());
        self.live.truncate(next);
        self.boxes.truncate(next);

        // build() stores leaves in ascending order of their face ranges.
        // Writes never reach an unread entry, even after several refits.
        work.add(self.nodes.len())?;
        work.add(self.order.len())?;
        let mut dst = 0;
        for node in self.nodes.iter_mut().filter(|n| n.leaf) {
            let range = node.left as usize..node.right as usize;
            node.left = dst as u32;
            for i in range {
                let id = self.owner[self.order[i] as usize];
                if id != NONE {
                    self.order[dst] = id;
                    dst += 1;
                }
            }
            node.right = dst as u32;
        }
        debug_assert_eq!(dst, next);
        self.order.truncate(dst);

        // Children were built after their parent. Restore leaf ownership
        // and propagate exact bounds, including any moved triangle, once.
        work.add(self.nodes.len())?;
        work.add(self.order.len())?;
        for i in (0..self.nodes.len()).rev() {
            let node = &self.nodes[i];
            let mut bounds = Bounds::EMPTY;
            if node.leaf {
                for &face in &self.order[node.left as usize..node.right as usize] {
                    self.owner[face as usize] = i as u32;
                    bounds.union(self.boxes[face as usize]);
                }
            } else {
                bounds = self.nodes[node.left as usize].bounds;
                bounds.union(self.nodes[node.right as usize].bounds);
            }
            self.nodes[i].bounds = bounds;
        }
        Ok(())
    }

    fn build(
        &mut self,
        start: usize,
        end: usize,
        parent: u32,
        work: &mut Work,
    ) -> Result<u32, Error> {
        work.add(end - start)?;
        let order = &mut self.order[start..end];
        let boxes = &self.boxes;
        let mut bounds = boxes[order[0] as usize];
        // Long, thin triangles can span a node even when every center
        // lies on the same line. Split on the spread of actual centers.
        // Fall back to the full extent on overflow or collapsed centers.
        let mut centers = Bounds::EMPTY;
        let leaf = order.len() <= 8;
        for &face in order.iter() {
            let item = boxes[face as usize];
            bounds.union(item);
            if !leaf {
                centers.include([0, 1, 2].map(|i| item.lo[i] + item.hi[i]));
            }
        }
        let index = self.nodes.len() as u32;
        debug_assert!(index <= LEAF_MASK);
        self.nodes.push(Node {
            bounds,
            parent,
            left: start as u32,
            right: end as u32,
            leaf,
        });
        if leaf {
            work.add(order.len())?;
            for &id in order.iter() {
                self.owner[id as usize] = index;
            }
        } else {
            let spans = [0, 1, 2].map(|k| centers.hi[k] - centers.lo[k]);
            let axis = if spans.iter().all(|v| v.is_finite()) && spans != [0.; 3] {
                (1..3).fold(0, |i, j| if spans[i] >= spans[j] { i } else { j })
            } else {
                let span = |k: usize| f64::from(bounds.hi[k]) - f64::from(bounds.lo[k]);
                (1..3).fold(0, |i, j| if span(i) >= span(j) { i } else { j })
            };
            let center = |f: u32| {
                let b = &boxes[f as usize];
                f64::from(b.lo[axis]) + f64::from(b.hi[axis])
            };
            let half = order.len() / 2;
            work.add(super::sort_work(order.len())?)?;
            order.select_nth_unstable_by(half, |&a, &b| {
                center(a).total_cmp(&center(b)).then(a.cmp(&b))
            });
            let mid = start + half;
            let left = self.build(start, mid, index, work)?;
            let right = self.build(mid, end, index, work)?;
            self.nodes[index as usize].left = left;
            self.nodes[index as usize].right = right;
        }
        Ok(index)
    }

    // Visit each unordered pair of subtrees once. For a self-pair this
    // means two self-pairs and a single cross-pair. Return true when
    // the visitor asks us to stop, either for a strict refusal or to
    // finish a dense freeze pass by another traversal.
    fn initial_contact(
        &self,
        left: u32,
        right: u32,
        p: &[Point],
        work: &mut Work,
        stop: &mut impl FnMut(usize, usize) -> bool,
    ) -> Result<bool, Error> {
        work.add(1)?;
        let a = &self.nodes[left as usize];
        let b = &self.nodes[right as usize];
        if left != right && !a.bounds.touches(b.bounds) {
            return Ok(false);
        }
        if !a.leaf && !b.leaf {
            return Ok(self.initial_contact(a.left, b.left, p, work, stop)?
                || self.initial_contact(a.right, b.right, p, work, stop)?
                || self.initial_contact(a.left, b.right, p, work, stop)?
                || (left != right && self.initial_contact(a.right, b.left, p, work, stop)?));
        }
        if !a.leaf {
            return Ok(self.initial_contact(a.left, right, p, work, stop)?
                || self.initial_contact(a.right, right, p, work, stop)?);
        }
        if !b.leaf {
            return Ok(self.initial_contact(left, b.left, p, work, stop)?
                || self.initial_contact(left, b.right, p, work, stop)?);
        }
        for i in a.left..a.right {
            work.add(1)?;
            let id = self.order[i as usize];
            let bounds = self.boxes[id as usize];
            if !bounds.touches(b.bounds) {
                continue;
            }
            let end = if left == right { i } else { b.right };
            for j in b.left..end {
                work.add(1)?;
                let oid = self.order[j as usize];
                if bounds.touches(self.boxes[oid as usize]) {
                    // Preserve the original argument order even when the
                    // two leaves are visited out of input order.
                    let (u, v) = (id.max(oid) as usize, id.min(oid) as usize);
                    let certified = self.owner[u] >> OWNER_BITS;
                    if classify(self.live[u], self.live[v], p, None, certified) && stop(u, v) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    fn visit(&self, id: u32, q: &Probe<'_>, work: &mut Work) -> Result<bool, Error> {
        work.add(1)?;
        let node = &self.nodes[id as usize];
        if !q.bounds.touches(node.bounds) {
            return Ok(false);
        }
        if !node.leaf {
            return Ok(self.visit(node.left, q, work)? || self.visit(node.right, q, work)?);
        }
        for &other in &self.order[node.left as usize..node.right as usize] {
            work.add(1)?;
            if other == q.ignore || !q.bounds.touches(self.boxes[other as usize]) {
                continue;
            }
            let t = self.live[other as usize];
            if gone(t) | t.contains(&q.excluded[0]) | t.contains(&q.excluded[1]) {
                continue;
            }
            if projected_overlaps(q.face, t, q.points, Some(&q.projection)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // Each replacement includes the destination vertex. A node containing
    // it overlaps every replacement box. Else prune individual bits, keeping
    // the original tight boxes even when two faces point in opposite directions.
    // Descendants inherit the subset. One bit left uses the scalar traversal.
    fn visit_fan(
        &self,
        id: u32,
        probes: &[Probe<'_>; 8],
        point: Point,
        mut active: u8,
        group: &Bounds,
        work: &mut Work,
    ) -> Result<bool, Error> {
        if active.is_power_of_two() {
            return self.visit(id, &probes[active.trailing_zeros() as usize], work);
        }
        work.add(1)?;
        let node = &self.nodes[id as usize];
        // Test the union first. Most nodes miss the complete fan. Small
        // batches defer individual slab tests until a leaf or a wide split.
        if !node.bounds.touches(*group) {
            return Ok(false);
        }
        if active.count_ones() > 3 && !node.bounds.contains(point) {
            let mut scan = active;
            work.add(scan.count_ones() as usize)?;
            while scan != 0 {
                let i = scan.trailing_zeros() as usize;
                if !probes[i].bounds.touches(node.bounds) {
                    active &= !(1 << i);
                }
                scan &= scan - 1;
            }
            if active == 0 {
                return Ok(false);
            }
        }
        if !node.leaf {
            return Ok(
                self.visit_fan(node.left, probes, point, active, group, work)?
                    || self.visit_fan(node.right, probes, point, active, group, work)?,
            );
        }
        for &other in &self.order[node.left as usize..node.right as usize] {
            work.add(1)?;
            // The leaf may straddle the whole batch. Eliminate a disjoint
            // face once before loading its indices or visiting each pair.
            let bounds = self.boxes[other as usize];
            if !bounds.touches(*group) {
                continue;
            }
            let t = self.live[other as usize];
            if gone(t) | t.contains(&probes[0].excluded[0]) | t.contains(&probes[0].excluded[1]) {
                continue;
            }
            let mut scan = active;
            while scan != 0 {
                // An earlier hit can end this leaf before the other pairs.
                work.add(1)?;
                let q = &probes[scan.trailing_zeros() as usize];
                if q.bounds.touches(bounds)
                    && projected_overlaps(q.face, t, q.points, Some(&q.projection))
                {
                    return Ok(true);
                }
                scan &= scan - 1;
            }
        }
        Ok(false)
    }

    fn query_batch(
        &self,
        probes: &mut [Probe<'_>; 8],
        point: Point,
        count: usize,
        work: &mut Work,
    ) -> Result<bool, Error> {
        debug_assert!((1..=8).contains(&count));
        work.add(count)?;
        let mut group = Bounds::EMPTY;
        for q in &mut probes[..count] {
            q.bounds = Bounds::new(q.face, q.points);
            group.union(q.bounds);
            q.projection = Projection::new(q.face, q.points);
        }
        let mask = u8::MAX >> (8 - count);
        self.visit_fan(0, probes, point, mask, &group, work)
    }

    // Links::contractible checked the live link condition, so after deleting
    // both faces at the edge, the two open fans join into one directed cycle.
    // Neither endpoint has been locked: no new incident face can have been
    // assigned to either one during this pass. Earlier nearby contractions
    // can still have moved or deleted individual faces. Read their current
    // corners, never the positions of their original neighbors.
    fn certified_merge(
        &self,
        source: &[u32],
        destination: &[u32],
        from: u32,
        to: u32,
        p: &[Point],
        work: &mut Work,
    ) -> Result<bool, Error> {
        // Tiny source fans have at most one replacement. For large hubs
        // retain the original walk and its early exit on the first hit.
        const LIMIT: usize = 32;
        let count = source.len() + destination.len();
        if source.len() <= 3 || destination.len() < 3 || count > LIMIT {
            return Ok(false);
        }
        work.add(count)?;
        let center = p[to as usize];
        let mut edges = [[[0.; 3]; 2]; LIMIT];
        let mut n = [0.; 3];
        let mut len = 0;
        for (fan, pivot, other) in [(source, from, to), (destination, to, from)] {
            let mut deleted = 0;
            for &id in fan {
                let t @ [a, b, c] = self.live[id as usize];
                if gone(t) {
                    continue;
                }
                let (u, v) = if a == pivot {
                    (b, c)
                } else if b == pivot {
                    (c, a)
                } else if c == pivot {
                    (a, b)
                } else {
                    return Ok(false);
                };
                if u == other || v == other {
                    deleted += 1;
                    continue;
                }
                let edge = [p[u as usize], p[v as usize]];
                let normal = super::normal(center, edge[0], edge[1]);
                for k in 0..3 {
                    n[k] += normal[k];
                }
                edges[len] = edge;
                len += 1;
            }
            if deleted != 2 {
                return Ok(false);
            }
        }
        work.add(len)?;
        Ok(len >= 3 && single_turn(edges[..len].iter().copied(), center, n))
    }

    pub(super) fn rejects(
        &self,
        [range, target]: [core::ops::Range<usize>; 2],
        from: u32,
        to: u32,
        wings: [u32; 2],
        p: &[Point],
        work: &mut Work,
    ) -> Result<bool, Error> {
        let fan = &self.incident[range];
        if let Some(c) = &self.constraints {
            if !c.allows(from, to, p, fan, &self.live, work)? {
                return Ok(true);
            }
        }
        let certified = self.certified_merge(fan, &self.incident[target], from, to, p, work)?;
        // A bounded stack batch avoids a second allocation on large fans.
        let point = p[to as usize];
        let mut probes = [Probe {
            projection: Projection::default(),
            face: [NONE; 3],
            bounds: Bounds {
                lo: point,
                hi: point,
            },
            points: p,
            excluded: [from, if certified { to } else { NONE }],
            ignore: NONE,
        }; 8];
        let mut count = 0;
        let mut fronts = wings;
        for (i, &id) in fan.iter().enumerate() {
            work.add(1)?;
            let face = moved(self.live[id as usize], from, to);
            if gone(face) {
                continue;
            }
            let before = fronts;
            if extend_cover(self.live[id as usize], from, to, &mut fronts, p) {
                if count > 0 {
                    count =
                        retry_covered(&mut probes[..count], from, to, before, &mut fronts, work)?;
                }
            } else {
                probes[count].face = face;
                count += 1;
                if count == probes.len() {
                    if self.query_batch(&mut probes, point, count, work)? {
                        return Ok(true);
                    }
                    count = 0;
                }
            }
            // The certificate proves all pairs sharing the destination,
            // including folds at shared edges. Every other contact still
            // needs the external query above or the old-surface proof.
            if certified {
                continue;
            }
            // The old fan is absent from that query. Check replacements
            // against each other when the projection is inconclusive.
            for &prev in &fan[..i] {
                work.add(1)?;
                let other = moved(self.live[prev as usize], from, to);
                if !gone(other) && overlaps(face, other, p) {
                    return Ok(true);
                }
            }
        }
        if count != 0 {
            return self.query_batch(&mut probes, point, count, work);
        }
        Ok(false)
    }

    pub(super) fn accept(
        &mut self,
        range: core::ops::Range<usize>,
        from: u32,
        to: u32,
        p: &[Point],
        work: &mut Work,
    ) -> Result<(), Error> {
        if let Some(c) = &mut self.constraints {
            c.record(from, to, p, &self.incident[range.clone()], &self.live, work)?;
        }
        // Locked endpoints mean no new incident face can have been
        // assigned to an unlocked source vertex earlier in this pass.
        for &id in &self.incident[range] {
            work.add(1)?;
            let face = &mut self.live[id as usize];
            *face = moved(*face, from, to);
            if gone(*face) {
                continue;
            }
            // Bounds only expand during the pass. No accepted replacement
            // can be hidden behind its old bounding box in a later query.
            self.boxes[id as usize] = Bounds::new(*face, p);
            let point = p[to as usize];
            let mut cursor = self.owner[id as usize] & LEAF_MASK;
            while cursor != NONE {
                work.add(1)?;
                let n = &mut self.nodes[cursor as usize];
                if n.bounds.contains(point) {
                    break;
                }
                n.bounds.include(point);
                cursor = n.parent;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_scan_tree_reports_original_pairs_once_with_gaps_and_folds() {
        let mut points = Vec::new();
        let mut faces = Vec::new();
        let mut keep = Vec::new();
        for i in 0..14 {
            let v = points.len() as u32;
            let x = 5. * ((i * 3) % 14) as f32;
            points.extend([
                [x, 0., 0.],
                [x + 2., 0., 0.],
                [x, 2., 0.],
                [x + 0.5, 0.5, 0.],
                [x, -1., 0.],
                [x + 1., 0.25, -1.],
                [x + 1., 0.25, 1.],
                [x + 1.5, 0.25, 1.],
            ]);
            faces.extend([
                [v, v + 1, v + 2],
                [v + 1, v, v + 4],
                [v, v + 1, v + 3],
                [v + 5, v + 6, v + 7],
            ]);
            keep.extend([true, true, i % 2 == 0, i % 3 != 1]);
        }
        let mut expected = Vec::new();
        for (i, &f) in faces.iter().enumerate() {
            for (j, &g) in faces[..i].iter().enumerate() {
                if keep[i] && keep[j] && overlaps(f, g, &points) {
                    expected.push((i, j));
                }
            }
        }
        assert!(expected.contains(&(2, 0)) && expected.contains(&(3, 0)));
        assert!(!expected.contains(&(1, 0)));
        let strided: Vec<_> = points.iter().flat_map(|&[x, y, z]| [1., x, y, z]).collect();
        for pos in [
            crate::Positions::from_packed(&points),
            crate::Positions::from_interleaved(&strided, points.len(), 4, 1).unwrap(),
        ] {
            // Check the reverse query used by triangulation too, with
            // both shared-edge and non-adjacent candidate triangles.
            let fixed: Vec<_> = faces.iter().copied().step_by(4).collect();
            let mut workspace = crate::Workspace::default();
            let mut work = workspace.begin();
            let mut scratch = Budget::new(&mut workspace);
            let surface =
                ScanSurface::new(fixed.as_flattened(), pos, &mut scratch, &mut work).unwrap();
            for batch in faces.as_chunks::<4>().0 {
                for &q in &batch[1..] {
                    assert_eq!(
                        surface.overlaps(q, &mut work).unwrap(),
                        fixed.iter().any(|&g| overlaps(q, g, &points))
                    );
                }
            }
            let run = |ws: &mut crate::Workspace| {
                let mut work = ws.begin();
                let mut b = Budget::new(ws);
                let mut found = Vec::new();
                let result = scan_contact_pairs(
                    faces.as_flattened(),
                    pos,
                    &keep,
                    &mut b,
                    &mut work,
                    |a, b| found.push((a, b)),
                );
                ws.finish(&work);
                result?;
                found.sort_unstable();
                Ok::<_, Error>(found)
            };
            let mut ws = crate::Workspace::default();
            assert_eq!(run(&mut ws).unwrap(), expected);
            let u = ws.usage();
            for (max_bytes, max_work) in [(u.bytes - 1, u.work), (u.bytes, u.work - 1)] {
                let mut limited = crate::Workspace::new(crate::Limits {
                    max_bytes,
                    max_work,
                });
                assert_eq!(run(&mut limited), Err(Error::LimitExceeded));
            }
        }
    }

    #[test]
    fn exact_single_turn_excludes_winding_twice_and_rounded_views() {
        let mut p = [
            [0.; 3],
            [3., 0., 0.],
            [1., 3., 0.],
            [-2., 2., 0.],
            [-2., -2., 0.],
            [1., -3., 0.],
        ];
        let ring = [[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 5], [0, 5, 1]];
        let reverse = ring.map(|[o, u, v]| [o, v, u]);
        let star = [[0, 1, 3], [0, 3, 5], [0, 5, 2], [0, 2, 4], [0, 4, 1]];
        let test = |faces: &[Face], points: &[Point]| {
            single_turn(
                [9, 6, 0, 12, 3]
                    .into_iter()
                    .map(|c| opposite(c, faces, points)),
                points[0],
                [0., 0., 1.],
            )
        };
        // One spoke lies precisely on the counting ray, in both directions.
        assert!(test(&ring, &p));
        assert!(test(&reverse, &p));
        assert!(star
            .iter()
            .all(|&[_, u, v]| turn(p[0], p[u as usize], p[v as usize], 2) > 0.));
        assert!(!test(&star, &p));
        assert!(!test(&star.map(|[o, u, v]| [o, v, u]), &p));
        p[1][2] = f32::from_bits(1);
        assert!(!test(&ring, &p));
        p[1] = [f32::from_bits(1), 0., 3.];
        assert!(!test(&ring, &p));
    }

    #[test]
    fn creased_star_tags_do_not_change_live_ownership_or_incidence() {
        let points = [[0.; 3], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [5.; 3]];
        let faces = [0, 1, 2, 2, 3, 0, 1, 0, 3, 1, 3, 2];
        let corners = [7, 5, 0, 9, 6, 1, 11, 3, 2, 10, 8, 4];
        let mut ws = crate::Workspace::default();
        let mut work = ws.begin();
        let mut guard = Guard::new(4, &mut Budget::new(&mut ws), &mut work).unwrap();
        guard.record_incidence(&corners, &mut work).unwrap();
        guard.prepare(&faces, &points, true, &mut work).unwrap();
        assert_eq!(guard.incident, corners.map(|c| c / 3));
        // The three faces at zero project onto one disk even though
        // dropping any one axis would flatten two of them.
        for &c in &corners[..3] {
            let tag = guard.owner[c as usize / 3];
            assert_ne!(tag & (1 << (OWNER_BITS + c % 3)), 0);
            assert_eq!(tag & LEAF_MASK, 0);
        }
        guard.accept(0..3, 0, 4, &points, &mut work).unwrap();
        assert!(guard.nodes[0].bounds.contains(points[4]));
        assert!(guard.live[..3].iter().all(|t| t.contains(&4)));
        // A subsequent build has no right to reuse input certificates.
        guard.prepare(&faces, &points, false, &mut work).unwrap();
        assert_eq!(guard.owner, [0; 4]);
    }

    #[test]
    fn closed_preflight_keeps_coplanar_folds_bow_ties_and_repeated_turns() {
        let points = [
            [0.; 3],
            [3., 0., 0.],
            [1., 3., 0.],
            [-2., 2., 0.],
            [-2., -2., 0.],
            [1., -3., 0.],
            [0., 0., -1.],
            [0., 0., 1.],
        ];
        let test = |faces: &[u32]| {
            crate::simplify_closed_guarded(
                faces,
                crate::Positions::from_packed(&points),
                crate::SimplifySettings {
                    target_index_count: faces.len(),
                    target_error: 1.,
                    options: crate::SimplifyOptions::EMPTY,
                },
                &mut crate::Workspace::default(),
            )
            .map(|r| r.indices)
        };
        // A single cycle with either a valid, folded or multiply wound cap.
        let shell = |ring: [u32; 5]| {
            let mut faces = Vec::new();
            for i in 0..5 {
                let (u, v) = (ring[i], ring[(i + 1) % 5]);
                faces.extend([0, u, v, 6, v, u]);
            }
            faces
        };
        let good = shell([1, 2, 3, 4, 5]);
        assert_eq!(test(&good), Ok(good));
        let fold = shell([1, 3, 2, 4, 5]);
        assert!(overlaps([0, 1, 3], [0, 3, 2], &points));
        assert_eq!(test(&fold), Err(Error::InvalidTopology));
        assert_eq!(test(&shell([1, 3, 5, 2, 4])), Err(Error::InvalidTopology));
        // Two separate links at the same vertex must fail before certification.
        let tetra = |a, b, c| [0, a, b, 0, b, c, 0, c, a, a, c, b];
        let bow_tie = [tetra(1, 2, 6), tetra(3, 4, 7)].concat();
        assert_eq!(test(&bow_tie), Err(Error::InvalidTopology));
    }

    const SPLIT_POINTS: [Point; 8] = [
        [0., 0.25, 0.5],
        [0.; 3],
        [2., 0., 0.],
        [0., 2., 0.],
        [-2., 0., 0.],
        [0., -2., 0.],
        [-1., -1., 0.],
        [0., 0., -2.],
    ];
    // Splitting the top cap between 0 and 1 leaves a prospective disk at 1.
    const SPLIT: [u32; 36] = [
        0, 2, 3, 0, 3, 4, 0, 4, 1, 0, 1, 2, 1, 4, 6, 1, 6, 5, 1, 5, 2, 7, 3, 2, 7, 4, 3, 7, 6, 4,
        7, 5, 6, 7, 2, 5,
    ];

    #[test]
    fn merged_star_survives_an_earlier_collapse_in_the_destination_fan() {
        use super::super::{incident_range, Links};
        let p = &SPLIT_POINTS;
        let mut ws = crate::Workspace::default();
        let mut work = ws.begin();
        let mut budget = Budget::new(&mut ws);
        let mut links = Links::new(p.len(), SPLIT.len(), &mut budget, &mut work).unwrap();
        links.guard = Some(Guard::new(SPLIT.len() / 3, &mut budget, &mut work).unwrap());
        links.rebuild(&SPLIT, &mut work).unwrap();
        links
            .guard
            .as_mut()
            .unwrap()
            .prepare(&SPLIT, p, true, &mut work)
            .unwrap();
        let mut remap = [0, 1, 2, 3, 4, 5, 6, 7];
        for edited in [false, true] {
            if edited {
                assert!(links.contractible(6, 5, &remap, &mut work).unwrap());
                assert!(!links
                    .rejects_geometry(6, 5, &remap, p, None, &mut work)
                    .unwrap());
                let guard = links.guard.as_mut().unwrap();
                guard
                    .accept(incident_range(&links.offsets, 6), 6, 5, p, &mut work)
                    .unwrap();
                remap[6] = 5;
                assert_eq!(guard.live[4], [1, 4, 5]);
                assert!(gone(guard.live[5]));
            }
            assert!(links.contractible(0, 1, &remap, &mut work).unwrap());
            assert!(!links
                .rejects_geometry(0, 1, &remap, p, None, &mut work)
                .unwrap());
            let g = links.guard.as_ref().unwrap();
            let fan = |v| &g.incident[incident_range(&links.offsets, v)];
            assert!(g
                .certified_merge(fan(0), fan(1), 0, 1, p, &mut work)
                .unwrap());
        }
    }

    #[test]
    fn live_folds_and_unrelated_contacts_still_reject_a_merge() {
        // Isolate the open patch and compare to the unpruned pair walk.
        let check = |p: &[Point], external: bool, prior: bool, certified: bool| {
            let mut faces = SPLIT[..21].to_vec();
            if external {
                faces.extend([8, 9, 10]);
            }
            let mut ws = crate::Workspace::default();
            let mut work = ws.begin();
            let mut g = Guard::new(faces.len() / 3, &mut Budget::new(&mut ws), &mut work).unwrap();
            g.prepare(&faces, p, false, &mut work).unwrap();
            g.record_incidence(&[0, 3, 6, 9, 8, 10, 12, 15, 18, 2, 4], &mut work)
                .unwrap();
            if prior {
                assert!(g
                    .certified_merge(&g.incident[..4], &g.incident[4..9], 0, 1, p, &mut work)
                    .unwrap());
                g.accept(9..11, 3, 8, p, &mut work).unwrap();
                assert!(overlaps([1, 2, 8], [1, 5, 2], p));
            }
            assert_eq!(
                g.certified_merge(&g.incident[..4], &g.incident[4..9], 0, 1, p, &mut work)
                    .unwrap(),
                certified
            );
            for target in [4..9, 0..0] {
                assert!(g
                    .rejects([0..4, target], 0, 1, [2, 4], p, &mut work)
                    .unwrap());
            }
        };
        // Both replacements fold onto the same side of their common edge.
        let mut folded = SPLIT_POINTS;
        folded[4] = [0.5, 1., 0.];
        assert!(overlaps([1, 2, 3], [1, 3, 4], &folded));
        check(&folded, false, false, false);
        // Earlier live edits can invalidate an otherwise good projection.
        let mut moved = SPLIT_POINTS.to_vec();
        moved.push([0., -4., 0.]);
        check(&moved, false, true, false);
        // A certified destination cannot hide an independent piercing face.
        let mut pierced = SPLIT_POINTS.to_vec();
        pierced.extend([[0.5, 0.5, -0.1], [0.5, 0.5, 0.1], [0.6, 0.5, 0.]]);
        check(&pierced, true, false, true);
    }
    fn check_projection(a: Face, b: Face, p: &[Point]) {
        let projection = Projection::new(a, p);
        assert_eq!(
            projected_overlaps(a, b, p, Some(&projection)),
            overlaps(a, b, p),
            "{a:?} {b:?} {p:?}"
        );
    }

    #[test]
    fn cached_half_planes_only_certify_exact_strict_signs() {
        let tiny = f32::from_bits(1);
        let scales = [tiny, f32::MIN_POSITIVE, 1., 1e15, f32::MAX];
        let exact = |[x, y]: [f32; 2]| robust::Coord { x, y };
        let mut rejected = 0;
        for x in scales {
            for y in scales {
                let corners = [
                    [x, y],
                    [-x, -y],
                    [x, -y],
                    [y, x],
                    [0., -0.],
                    [x.next_down(), y],
                    [x, y.next_down()],
                    [tiny, -tiny],
                ];
                for a in corners {
                    for b in corners {
                        let edge = HalfPlane::new(a.map(f64::from), b.map(f64::from));
                        for p in corners {
                            if edge.outside(p.map(f64::from)) {
                                assert!(
                                    robust::orient2d(exact(a), exact(b), exact(p)) > 0.,
                                    "{a:?} {b:?} {p:?}"
                                );
                                rejected += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(rejected > 0);
    }

    #[test]
    fn shared_ray_signs_match_opposite_edge_contacts() {
        // Include collinear rays of either direction, slanted planes, one
        // subnormal step off a plane, and intersections through the interior.
        let tiny = f32::from_bits(1);
        let rays = [
            [1., 0., 0.],
            [0., 1., 0.],
            [-1., 0., 0.],
            [0., -1., 0.],
            [1., 1., 0.],
            [1., -1., 0.],
            [-1., -1., 0.],
            [0., 0., 1.],
            [1., 0., 1.],
            [0., 1., 1.],
            [1., 1., 2.],
            [-1., 0., -1.],
            [1., 1., tiny],
            [1., 1., -tiny],
            [-1., 1., tiny],
        ];
        let o = [0.; 3];
        for (u, v) in [(0, 1), (8, 9), (12, 13), (3, 7)] {
            for &r in &rays {
                for &s in &rays {
                    if (0..3).all(|k| turn(o, r, s, k) == 0.) {
                        continue;
                    }
                    let left = [o, rays[u], rays[v]];
                    let right = [o, r, s];
                    for (x, y) in [(left, right), (right, left)] {
                        let (a, b) = (orient(y, x[1]), orient(y, x[2]));
                        let (c, d) = (orient(x, y[1]), orient(x, y[2]));
                        let expected = !same_side(a, b) && corner_edges(x, y, a, b, c, d);
                        assert_eq!(common_corner(x, y), expected, "{x:?}, {y:?}");
                        // Exercise the common-vertex fast rejection too,
                        // with the indexed pivot in every possible slot.
                        let points = [o, x[1], x[2], y[1], y[2]];
                        for a in [[0, 1, 2], [1, 2, 0], [2, 0, 1]] {
                            for b in [[0, 3, 4], [3, 4, 0], [4, 0, 3]] {
                                check_projection(a, b, &points);
                                assert_eq!(
                                    overlaps(a, b, &points),
                                    expected,
                                    "{a:?}, {b:?}, {points:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn coordinate_planes_preserve_all_orientation_signs() {
        let tiny = f32::from_bits(1);
        for axis in 0..3 {
            let rotate = |mut p: Point| {
                p.rotate_left(axis);
                p
            };
            let points = [[0., 0., tiny], [1., 0., -tiny], [0., -1., 0.]].map(rotate);
            for t in [
                [[0.; 3], [1., 0., 0.], [0., 1., 0.]],
                [[0.; 3], [0., f32::MAX, 0.], [tiny, 0., -0.]],
                [[0.; 3], [1., 1., 0.], [2., 2., 0.]],
            ] {
                let t = t.map(rotate);
                let exact = points.map(|v| orient(t, v));
                let fast = plane_sides(t, points);
                let sign = |v: f64| (v > 0., v < 0.);
                assert_eq!(fast.map(sign), exact.map(sign));
            }
        }
    }

    #[test]
    fn oblique_extrusions_match_3d_signs_in_both_windings() {
        let tiny = f32::from_bits(1);
        let sign = |v: f64| (v > 0., v < 0.);
        for axis in 0..3 {
            let rotate = |mut p: Point| {
                p.rotate_left(axis);
                p
            };
            for height in [tiny, 1., f32::MAX] {
                let [a, b, c] = [[0.; 3], [0., -0., height], [1., 1., 0.]].map(rotate);
                let mut t = [a, b, c];
                for _ in 0..2 {
                    for _ in 0..3 {
                        for points in [
                            [[0., tiny, 1.], [tiny, 0., 1.], [0.5, 0.5, -1.]],
                            [[1., 2., 0.], [2., 1., 0.], [0., 0., height]],
                        ] {
                            let q = points.map(rotate);
                            let signs = q.map(|v| sign(orient(t, v)));
                            assert_eq!(plane_sides(t, q).map(sign), signs);
                            assert_eq!(q.map(|v| sign(side(t, v))), signs);
                        }
                        t.rotate_left(1);
                    }
                    t.swap(0, 1);
                }
            }
        }
    }

    #[test]
    fn line_intervals_match_edge_tests_for_every_cut_sign_pattern() {
        // Plane z=0 versus y=0. Uneven abscissas make every nonconstant
        // sign triple nondegenerate. Also shear both planes off the axes.
        let heights = |n: usize| [n % 3, n / 3 % 3, n / 9].map(|v| v as f32 - 1.);
        let skew = |[x, y, z]: Point| [x + y, y + z, z + x];
        let mut checked = 0;
        for i in 0..27 {
            let [a, b, c] = heights(i);
            if a == b && b == c {
                continue;
            }
            let x = [[0., a, 0.], [1., b, 0.], [3., c, 0.]];
            for j in 0..27 {
                let [u, v, w] = heights(j);
                if u == v && v == w {
                    continue;
                }
                for t in [-3., -1., -0.5, 0., 0.5, 1., 3.] {
                    let y = [[t, 0., u], [t + 1., 0., v], [t + 3., 0., w]];
                    for (x, y) in [(x, y), (x.map(skew), y.map(skew))] {
                        let dx = x.map(|p| orient(y, p));
                        let dy = y.map(|p| orient(x, p));
                        assert!(cuts(dx).is_some() && cuts(dy).is_some());
                        let expected = edge_contacts(x, y, dx, dy);
                        let p = [x[0], x[1], x[2], y[0], y[1], y[2]];
                        check_projection([0, 1, 2], [3, 4, 5], &p);
                        assert_eq!(overlaps([0, 1, 2], [3, 4, 5], &p), expected, "{x:?} {y:?}");
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, 24 * 24 * 7 * 2);
    }

    #[test]
    fn collinear_interval_ends_distinguish_one_float_step() {
        for end in [f32::from_bits(1), f32::MIN_POSITIVE, 1., 1e30] {
            for (start, expected) in [(end.next_down(), true), (end, true), (end.next_up(), false)]
            {
                // Both boxes touch at x=end even with a gap between the
                // two edges on the common line. No index is shared.
                let p = [
                    [-end, 0., 0.],
                    [end, 0., 0.],
                    [0., end, 0.],
                    [start, 0., 0.],
                    [3. * end, 0., 0.],
                    [end, 0., end],
                ];
                for a in [[0, 1, 2], [2, 1, 0]] {
                    for b in [[3, 4, 5], [5, 4, 3]] {
                        check_projection(a, b, &p);
                        check_projection(b, a, &p);
                        assert_eq!(overlaps(a, b, &p), expected, "{end}, {start}");
                        assert_eq!(overlaps(b, a, &p), expected, "{end}, {start}");
                    }
                }
            }
        }
    }

    #[test]
    fn fan_subsets_match_individual_tree_walks() {
        let mut p = Vec::new();
        let mut faces = Vec::new();
        for id in 0..32 {
            let x = id as f32 * 2.;
            p.extend([[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]]);
            faces.extend([id * 3, id * 3 + 1, id * 3 + 2]);
        }
        let point = [0., 0., 1.];
        p.push(point);
        for i in 0..8 {
            // Cross z=0 inside alternating tiles and gaps.
            let x = (i * 16 + 4 + 2 * (i % 2)) as f32 + 0.5;
            p.extend([[x, 0.4, -1.], [x, 0.6, -1.]]);
        }
        let mut ws = crate::Workspace::default();
        let mut work = ws.begin();
        let mut guard = Guard::new(32, &mut Budget::new(&mut ws), &mut work).unwrap();
        guard.prepare(&faces, &p, true, &mut work).unwrap();
        let probes = core::array::from_fn(|i| {
            let a = 97 + 2 * i as u32;
            let face = [96, a, a + 1];
            Probe {
                face,
                bounds: Bounds::new(face, &p),
                projection: Projection::new(face, &p),
                points: &p,
                excluded: [NONE; 2],
                ignore: NONE,
            }
        });
        let hits = probes.map(|q| guard.visit(0, &q, &mut work).unwrap());
        assert_eq!(hits, [true, false, true, false, true, false, true, false]);
        for mask in 1..=u8::MAX {
            let expected = (0..8).any(|i| mask & (1 << i) != 0 && hits[i]);
            let mut group = Bounds::EMPTY;
            for (i, q) in probes.iter().enumerate() {
                if mask & (1 << i) != 0 {
                    group.union(q.bounds);
                }
            }
            assert_eq!(
                guard
                    .visit_fan(0, &probes, point, mask, &group, &mut work)
                    .unwrap(),
                expected
            );
        }
    }

    #[test]
    fn a_disjoint_batch_only_charges_the_root() {
        let p = [
            [20., 0., 0.],
            [21., 0., 0.],
            [20., 1., 0.],
            [0., 0., 0.],
            [1., 0., 0.],
            [0., 1., 0.],
        ];
        let mut ws = crate::Workspace::default();
        let mut work = ws.begin();
        let mut guard = Guard::new(1, &mut Budget::new(&mut ws), &mut work).unwrap();
        guard.prepare(&[0, 1, 2], &p, false, &mut work).unwrap();
        let face = [3, 4, 5];
        let batch = [Probe {
            face,
            bounds: Bounds::new(face, &p),
            projection: Projection::new(face, &p),
            points: &p,
            excluded: [NONE; 2],
            ignore: NONE,
        }; 8];
        let mut limited = crate::Workspace::new(crate::Limits {
            max_work: 1,
            ..Default::default()
        });
        assert_eq!(
            guard.visit_fan(
                0,
                &batch,
                p[3],
                u8::MAX,
                &batch[0].bounds,
                &mut limited.begin()
            ),
            Ok(false)
        );
    }

    #[test]
    fn a_second_batch_reaches_an_external_face_beyond_the_first_bounds() {
        let mut p = Vec::from([[0., 0., 1.], [0., 0., 0.]]);
        let mut faces = Vec::new();
        for i in 0..=10 {
            p.push([1., i as f32, 0.]);
            if i < 10 {
                faces.extend([0, i + 2, i + 3]);
            }
        }
        // The small face crosses only the tenth replacement, below
        // the old tilted fan and above the first batch in Y.
        p.extend([[0.95, 9.1, -0.01], [0.95, 9.1, 0.01], [0.95, 9.2, 0.01]]);
        faces.extend([13, 14, 15]);
        let mut ws = crate::Workspace::default();
        let mut work = ws.begin();
        let mut guard = Guard::new(11, &mut Budget::new(&mut ws), &mut work).unwrap();
        guard.prepare(&faces, &p, true, &mut work).unwrap();
        guard
            .record_incidence(&[0, 3, 6, 9, 12, 15, 18, 21, 24, 27], &mut work)
            .unwrap();
        assert_eq!(
            guard.rejects([0..9, 0..0], 0, 1, [NONE; 2], &p, &mut work),
            Ok(false)
        );
        assert_eq!(
            guard.rejects([0..10, 0..0], 0, 1, [NONE; 2], &p, &mut work),
            Ok(true)
        );
    }

    #[test]
    fn disjoint_leaf_faces_do_not_charge_all_pairs_in_a_straddling_node() {
        let p = [
            [-4., 0., 0.],
            [-3., 0., 0.],
            [-4., 1., 0.],
            [3., 0., 0.],
            [4., 0., 0.],
            [3., 1., 0.],
            [0., 0., 0.],
            [1., 0., 0.],
            [0., 1., 0.],
        ];
        let mut ws = crate::Workspace::default();
        let mut work = ws.begin();
        let mut guard = Guard::new(2, &mut Budget::new(&mut ws), &mut work).unwrap();
        guard
            .prepare(&[0, 1, 2, 3, 4, 5], &p, false, &mut work)
            .unwrap();
        let face = [6, 7, 8];
        let batch = [Probe {
            face,
            bounds: Bounds::new(face, &p),
            projection: Projection::new(face, &p),
            points: &p,
            excluded: [NONE; 2],
            ignore: NONE,
        }; 8];
        let run = |max_work| {
            let mut limit = crate::Workspace::new(crate::Limits {
                max_work,
                ..Default::default()
            });
            guard.visit_fan(
                0,
                &batch,
                p[6],
                u8::MAX,
                &batch[0].bounds,
                &mut limit.begin(),
            )
        };
        // One node and two leaf records. The union spans the destination,
        // but neither individual face can touch any of the eight queries.
        assert_eq!(run(2), Err(Error::LimitExceeded));
        assert_eq!(run(3), Ok(false));
    }

    #[test]
    fn refit_unions_include_extremes_and_ignore_empty_children() {
        let a = [f32::MAX, -0., -f32::from_bits(1)];
        let b = [-f32::MAX, 0., f32::from_bits(1)];
        let mut empty = Bounds::EMPTY;
        empty.union(Bounds::EMPTY);
        assert!(!empty.contains(a));
        let mut bounds = Bounds::EMPTY;
        bounds.include(a);
        bounds.union(empty);
        assert!(bounds.contains(a));
        assert!(!bounds.contains(b));
        bounds.union(Bounds { lo: b, hi: b });
        assert!(bounds.contains(a) && bounds.contains(b));
        assert!(bounds.touches(Bounds {
            lo: [0.; 3],
            hi: [0.; 3]
        }));
        assert!(!bounds.touches(empty));
    }

    #[test]
    fn first_leaf_hit_only_charges_the_pair_examined() {
        let points = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        let [a, b, c] = points;
        let p = [a, b, c, a, b, c];
        let mut ws = crate::Workspace::default();
        let mut work = ws.begin();
        let mut guard = Guard::new(1, &mut Budget::new(&mut ws), &mut work).unwrap();
        guard.prepare(&[0, 1, 2], &p, false, &mut work).unwrap();
        let face = [3, 4, 5];
        let batch = [Probe {
            face,
            bounds: Bounds::new(face, &p),
            projection: Projection::new(face, &p),
            points: &p,
            excluded: [NONE; 2],
            ignore: NONE,
        }; 8];
        // The root contains the common corner. Count the node, one leaf
        // record and one pair, even with eight probes still in the mask.
        let run = |max_work| {
            let mut ws = crate::Workspace::new(crate::Limits {
                max_work,
                ..Default::default()
            });
            guard.visit_fan(0, &batch, a, u8::MAX, &batch[0].bounds, &mut ws.begin())
        };
        assert_eq!(run(2), Err(Error::LimitExceeded));
        assert_eq!(run(3), Ok(true));
    }

    #[test]
    fn coverage_requires_each_positive_subtriangle_and_an_exact_plane() {
        // To=(0,0), U=(2,0), V=(0,2). The old apex lies across TV,
        // on TV, inside TUV, on UV, or across UV. Rotate and reverse
        // both old and new faces to exercise each coordinate projection.
        for (o, wings, expected) in [
            ([-1., 1., 0.], [2, NONE], true),
            ([-1., 1., 0.], [3, NONE], false),
            ([0., 1., 0.], [2, NONE], true),
            ([0.5, 0.5, 0.], [2, 3], true),
            ([0.5, 0.5, 0.], [2, NONE], false),
            ([1., 1., 0.], [2, 3], false),
            ([2., 2., 0.], [2, 3], false),
            ([1., -1., 0.], [3, NONE], true),
            ([-1., 1., f32::from_bits(1)], [2, 3], false),
        ] {
            for axis in 0..3 {
                let p = [o, [0.; 3], [2., 0., 0.], [0., 2., 0.]].map(|mut point| {
                    point.rotate_left(axis);
                    point
                });
                for mut face in [[0, 2, 3], [0, 3, 2]] {
                    for _ in 0..3 {
                        let mut fronts = wings;
                        assert_eq!(
                            extend_cover(face, 0, 1, &mut fronts, &p),
                            expected,
                            "{p:?} {wings:?} {face:?}"
                        );
                        face.rotate_left(1);
                    }
                }
            }
        }
    }

    #[test]
    fn coplanar_strips_reach_the_middle_in_either_incidence_order() {
        let run = |late: bool, lifted: bool, max_work| {
            let p = [
                [0.; 3],
                [-3., 0., 0.],
                [-2., -2., 0.],
                [0., -3., if lifted { f32::from_bits(1) } else { 0. }],
                [2., -2., 0.],
                [3., 0., 0.],
                [2., 2., 0.],
                [0., 3., 0.],
                [-2., 2., 0.],
                [-0.5, -1., 0.],
                [-0.5, -1., -1.],
                [-0.5, -0.9, -1.],
            ];
            let faces = [
                0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 5, 0, 5, 6, 0, 6, 7, 0, 7, 8, 0, 8, 1, 9, 10, 11,
            ];
            let mut ws = crate::Workspace::default();
            let mut work = ws.begin();
            let mut g = Guard::new(9, &mut Budget::new(&mut ws), &mut work).unwrap();
            let n = if lifted { 27 } else { 24 };
            g.prepare(&faces[..n], &p, true, &mut work).unwrap();
            // The first two faces disappear. In the late order, all four
            // middle faces are already pending before either end arrives.
            let order = if late {
                [0, 21, 6, 9, 12, 15, 3, 18]
            } else {
                [0, 21, 3, 6, 9, 18, 15, 12]
            };
            g.record_incidence(&order, &mut work).unwrap();
            let mut limited = crate::Workspace::new(crate::Limits {
                max_work,
                ..Default::default()
            });
            g.rejects([0..8, 0..0], 0, 1, [2, 8], &p, &mut limited.begin())
        };
        // Eight records, 2+3+4+5+6+7 internal pairs. The late order
        // also checks seven pending slots. Neither has a tree walk.
        for (late, limit) in [(false, 35), (true, 42)] {
            assert_eq!(run(late, false, limit - 1), Err(Error::LimitExceeded));
            assert_eq!(run(late, false, limit), Ok(false));
            // One ULP above zero breaks the proof partway. The external
            // tip on the new 1-4 diagonal is below the old surface.
            assert_eq!(run(late, true, u64::MAX), Ok(true));
        }
    }

    #[test]
    fn scrambled_strips_keep_a_swapped_probe_after_a_full_batch() {
        for hit in [false, true] {
            let tiny = f32::from_bits(1);
            let mut p = Vec::from([[0.; 3], [-4., 0., 0.]]);
            p.extend((-4..=4).map(|x| [x as f32, -2., 0.]));
            p.push([4., 0., 0.]);
            p.extend((-4..=4).rev().map(|x| [x as f32, 2., 0.]));
            p[5][2] = tiny;
            // Directly above the tip, the original face (0,4,5) has a
            // positive height below one f32 step. Only replacement 7,
            // (1,8,9), reaches the tip when it lies exactly in z=0.
            p.extend([
                [-0.75, -1., if hit { 0. } else { -tiny }],
                [-0.75, -1., -1.],
                [-0.5, -1., -1.],
            ]);
            let mut faces = Vec::new();
            for i in 1..=20 {
                faces.extend([0, i, 1 + i % 20]);
            }
            let needle = [21, 22, 23];
            faces.extend(needle);
            let mut ws = crate::Workspace::default();
            let mut work = ws.begin();
            let mut g = Guard::new(21, &mut Budget::new(&mut ws), &mut work).unwrap();
            g.prepare(&faces, &p, true, &mut work).unwrap();
            let mut expected = false;
            for (i, &old) in g.live[..20].iter().enumerate() {
                let t = moved(old, 0, 1);
                if gone(t) {
                    continue;
                }
                let touches = overlaps(t, needle, &p);
                assert_eq!(touches, hit && i == 7);
                expected |= touches
                    || g.live[..i].iter().any(|&prior| {
                        let u = moved(prior, 0, 1);
                        !gone(u) && overlaps(t, u, &p)
                    });
            }
            assert_eq!(expected, hit);
            // The first eight faces fill a batch. In the next batch
            // face 1 covers face 2, swapping face 7 into slot zero.
            let order = [
                9, 10, 11, 12, 13, 14, 15, 16, 2, 7, 1, 3, 4, 5, 6, 8, 17, 18, 0, 19,
            ];
            g.record_incidence(&order.map(|id| 3 * id), &mut work)
                .unwrap();
            assert_eq!(
                g.rejects([0..20, 0..0], 0, 1, [2, 20], &p, &mut work),
                Ok(expected)
            );
        }
    }

    #[test]
    fn an_uncovered_gap_stops_the_swept_triangle_certificate() {
        let mut p = [
            [0.; 3],
            [-3., 0., 0.],
            [-2., -2., 0.],
            [0., -3., 0.],
            [2., -2., 0.],
            [3., 0., 0.],
        ];
        for reversed in [false, true] {
            let face = |x, y| if reversed { [y, x, 0] } else { [0, x, y] };
            let mut fronts = [2, NONE];
            assert!(extend_cover(face(2, 3), 0, 1, &mut fronts, &p));
            assert_eq!(fronts, [3, NONE]);
            p[4][2] = f32::from_bits(1);
            assert!(!extend_cover(face(3, 4), 0, 1, &mut fronts, &p));
            assert_eq!(fronts, [3, NONE]);
            p[4][2] = 0.;
            assert!(!extend_cover(face(4, 5), 0, 1, &mut fronts, &p));
            assert!(extend_cover(face(3, 4), 0, 1, &mut fronts, &p));
            assert!(extend_cover(face(4, 5), 0, 1, &mut fronts, &p));
            assert_eq!(fronts, [5, NONE]);
        }
    }

    #[test]
    fn only_a_covered_patch_can_avoid_the_external_walk() {
        let run = |height, freeze, max_work| {
            let p = [
                [0., 0., height],
                [-1., 0., 0.],
                [0., -1., 0.],
                [1., 0., 0.],
                [0., 1., 0.],
                [0., 0., 0.],
                [0., 0., -1.],
                [0., 0.1, -1.],
            ];
            let mut ws = crate::Workspace::default();
            let mut work = ws.begin();
            let mut guard = Guard::new(5, &mut Budget::new(&mut ws), &mut work).unwrap();
            let faces = [0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 1, 5, 6, 7];
            // For a flat fan omit the probe whose tip is at the apex.
            let n = if height == 0. { 12 } else { 15 };
            if freeze {
                guard.constraints = Some(
                    crate::closed::solid::Constraints::new(
                        crate::SolidOptions {
                            freeze_intersections: true,
                            ..Default::default()
                        },
                        &p,
                        &faces[..n],
                        &mut Budget::new(&mut ws),
                        &mut work,
                    )
                    .unwrap(),
                );
            }
            guard.prepare(&faces[..n], &p, true, &mut work).unwrap();
            guard.record_incidence(&[0, 3, 6, 9], &mut work).unwrap();
            let mut limited = crate::Workspace::new(crate::Limits {
                max_work,
                ..Default::default()
            });
            guard.rejects([0..4, 0..0], 0, 1, [2, 4], &p, &mut limited.begin())
        };
        // Four fan records and one plus two previous-face comparisons.
        // Even covered triangles must check all their replacements.
        assert_eq!(run(0., false, 6), Err(Error::LimitExceeded));
        assert_eq!(run(0., false, 7), Ok(false));
        // A clean fan has the same proof when freezing existing contacts.
        assert_eq!(run(0., true, 6), Err(Error::LimitExceeded));
        assert_eq!(run(0., true, 7), Ok(false));
        // A single step above z=0 uncovers the probe tip on the new diagonal.
        for freeze in [false, true] {
            assert_eq!(run(f32::from_bits(1), freeze, 7), Err(Error::LimitExceeded));
            assert_eq!(run(f32::from_bits(1), freeze, u64::MAX), Ok(true));
        }
    }

    #[test]
    fn freeze_marks_both_partners_across_leaves_and_dense_fallback() {
        // The sparse case has one coincident pair at each end. In the
        // dense case 16 copies force the traversal switch before the
        // remote pair. Unrelated triangles in the middle must stay free.
        for copies in [2, 16] {
            let mut p = Vec::new();
            for i in 0..26 {
                let x = if i < copies {
                    0.
                } else {
                    2. * i.min(24) as f32
                };
                p.extend([[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]]);
            }
            let faces: Vec<u32> = (0..p.len() as u32).collect();
            let mut ws = crate::Workspace::default();
            let mut work = ws.begin();
            let mut budget = Budget::new(&mut ws);
            let mut guard = Guard::new(faces.len() / 3, &mut budget, &mut work).unwrap();
            guard.constraints = Some(
                crate::closed::solid::Constraints::new(
                    crate::SolidOptions {
                        freeze_intersections: true,
                        ..Default::default()
                    },
                    &p,
                    &faces,
                    &mut budget,
                    &mut work,
                )
                .unwrap(),
            );
            guard.prepare(&faces, &p, true, &mut work).unwrap();
            let c = guard.constraints.as_ref().unwrap();
            for &i in &faces {
                let free = (copies..24).contains(&(i / 3));
                assert_eq!(
                    c.allows(i, i, &p, &[], &guard.live, &mut work),
                    Ok(free),
                    "{copies} copies, corner {i}"
                );
            }
        }
    }

    #[test]
    fn replacements_still_check_pairs_across_batch_boundaries() {
        let mut p = Vec::from([[0., 0., 1.], [0., 0., 0.]]);
        let mut faces = Vec::new();
        for i in 0..=8 {
            p.push([1., i as f32, 0.]);
            if i < 8 {
                faces.extend([0, i + 2, i + 3]);
            }
        }
        // The ninth replacement overlaps only the first. The tree ignores
        // every old face in the fan, so the cross-batch pair check is vital.
        p.extend([[1., 0.25, 0.], [1., 0.75, 0.]]);
        faces.extend([0, 11, 12]);
        let mut ws = crate::Workspace::default();
        let mut work = ws.begin();
        let mut guard = Guard::new(9, &mut Budget::new(&mut ws), &mut work).unwrap();
        guard.prepare(&faces, &p, false, &mut work).unwrap();
        guard
            .record_incidence(&[0, 3, 6, 9, 12, 15, 18, 21, 24], &mut work)
            .unwrap();
        assert!(!guard
            .rejects([0..8, 0..0], 0, 1, [NONE; 2], &p, &mut work)
            .unwrap());
        assert!(guard
            .rejects([0..9, 0..0], 0, 1, [NONE; 2], &p, &mut work)
            .unwrap());
    }

    #[test]
    fn accepted_edit_expands_the_old_leaf_before_the_next_probe() {
        let mut p = Vec::new();
        let mut faces = Vec::new();
        for id in 0..16 {
            let x = id as f32 * 2.;
            p.extend([[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]]);
            faces.extend([id * 3, id * 3 + 1, id * 3 + 2]);
        }
        // Move corner 0 beyond all earlier leaf bounds. The probe cuts the
        // new face at x=36, away from the unchanged triangles.
        p.extend([
            [40., 0., 0.],
            [36., 0.05, -1.],
            [36., 0.05, 1.],
            [36., 0.1, 0.],
        ]);
        let mut ws = crate::Workspace::default();
        let mut work = ws.begin();
        let mut guard = Guard::new(16, &mut Budget::new(&mut ws), &mut work).unwrap();
        guard.prepare(&faces, &p, true, &mut work).unwrap();
        guard.record_incidence(&[0], &mut work).unwrap();
        let face = [49, 50, 51];
        let query = Probe {
            face,
            bounds: Bounds::new(face, &p),
            projection: Projection::new(face, &p),
            points: &p,
            excluded: [NONE; 2],
            ignore: NONE,
        };
        assert!(!guard.visit(0, &query, &mut work).unwrap());
        guard.accept(0..1, 0, 48, &p, &mut work).unwrap();
        assert!(guard.visit(0, &query, &mut work).unwrap());
    }

    #[test]
    fn refit_compacts_empty_leaves_and_preserves_live_updates() {
        let mut points = Vec::new();
        let mut faces = Vec::new();
        for i in 0..32 {
            let x = i as f32 * 2.;
            points.extend([[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]]);
            faces.extend([i * 3, i * 3 + 1, i * 3 + 2]);
        }
        let mut ws = crate::Workspace::default();
        let mut work = ws.begin();
        let mut guard = Guard::new(32, &mut Budget::new(&mut ws), &mut work).unwrap();
        guard.prepare(&faces, &points, true, &mut work).unwrap();
        // Empty one complete leaf at a time by collapsing each face
        // onto its second corner. Remapped IDs must survive two passes.
        for pass in 0..2 {
            guard
                .record_incidence(&[0, 3, 6, 9, 12, 15, 18, 21], &mut work)
                .unwrap();
            for i in 0..8 {
                let from = faces[3 * i];
                guard
                    .accept(i..i + 1, from, from + 1, &points, &mut work)
                    .unwrap();
            }
            faces.drain(..24);
            guard.prepare(&faces, &points, false, &mut work).unwrap();
            assert_eq!(guard.live, faces.as_chunks::<3>().0);
            assert_eq!(guard.built_for, 32);
            assert_eq!(
                guard
                    .nodes
                    .iter()
                    .filter(|n| n.leaf && n.left == n.right)
                    .count(),
                pass + 1
            );
            for (id, face) in guard.live.iter().enumerate() {
                let owner = &guard.nodes[guard.owner[id] as usize];
                assert!(owner.leaf);
                assert!(
                    guard.order[owner.left as usize..owner.right as usize].contains(&(id as u32))
                );
                assert!(face
                    .iter()
                    .all(|&v| owner.bounds.contains(points[v as usize])));
            }
        }
        // Move the first surviving face beyond all previous bounds, then
        // compare the refitted hierarchy with a freshly partitioned one.
        points.extend([
            [80., 0., 0.],
            [74., 0.05, -1.],
            [74., 0.05, 1.],
            [74., 0.1, 0.],
        ]);
        guard.record_incidence(&[0], &mut work).unwrap();
        guard
            .accept(0..1, faces[0], 96, &points, &mut work)
            .unwrap();
        faces[0] = 96;
        let face = [97, 98, 99];
        let query = Probe {
            face,
            bounds: Bounds::new(face, &points),
            projection: Projection::new(face, &points),
            points: &points,
            excluded: [NONE; 2],
            ignore: NONE,
        };
        assert!(guard.visit(0, &query, &mut work).unwrap());
        guard.prepare(&faces, &points, false, &mut work).unwrap();
        assert!(guard.visit(0, &query, &mut work).unwrap());
        let mut fresh = Guard::new(16, &mut Budget::new(&mut ws), &mut work).unwrap();
        fresh.prepare(&faces, &points, false, &mut work).unwrap();
        for i in 0..32 {
            let a = i * 3;
            let probe = Probe {
                face: [a, a + 1, a + 2],
                bounds: Bounds::new([a, a + 1, a + 2], &points),
                projection: Projection::new([a, a + 1, a + 2], &points),
                ..query
            };
            assert_eq!(
                guard.visit(0, &probe, &mut work).unwrap(),
                fresh.visit(0, &probe, &mut work).unwrap()
            );
        }
    }

    #[test]
    fn paired_tree_finds_contacts_across_unequal_depths() {
        let mut ws = crate::Workspace::default();
        let mut work = ws.begin();
        let mut guard = Guard::new(33, &mut Budget::new(&mut ws), &mut work).unwrap();
        let mut points = Vec::new();
        let mut faces = Vec::new();
        // 33 faces split into 16 and 17, then into leaves at two
        // different depths. Projected onto XY, the first large triangle
        // contains every tip. Move each tip onto it one at a time.
        points.extend([[0., 0., 0.], [68., 0., 0.], [0., 4., 0.]]);
        faces.extend([0, 1, 2]);
        for i in 1..33 {
            let x = (2 * i) as f32;
            points.extend([[x, 0.01, 1.], [x, 0.2, 1.], [x + 0.2, 0.1, 1.]]);
            faces.extend([3 * i, 3 * i + 1, 3 * i + 2]);
        }
        guard.prepare(&faces, &points, true, &mut work).unwrap();
        for tip in (3..points.len()).step_by(3) {
            points[tip][2] = 0.;
            assert_eq!(
                guard.prepare(&faces, &points, true, &mut work),
                Err(Error::InvalidTopology)
            );
            points[tip][2] = 1.;
        }
    }

    #[test]
    fn coplanar_overlap_and_shared_simplices() {
        let p = [
            [0., 0., 0.],
            [2., 0., 0.],
            [0., 2., 0.],
            [2., 2., 0.],
            [1., 0.5, 0.],
            [1., -1., 0.],
            [3., -1., 0.],
            [1., 2., 1.],
            [1., 2., -1.],
            [0., 3., 0.],
            [3., 0., 0.],
            [3., 3., 0.],
            [1., 0., 0.],
        ];
        for (face, expected) in [
            ([1, 2, 3], false),   // opposite sides of an indexed edge
            ([0, 1, 4], true),    // folded coplanar neighbor
            ([0, 2, 7], false),   // noncoplanar hinge
            ([0, 4, 3], true),    // intrudes through the opposite edge
            ([0, 5, 6], false),   // only the origin is common
            ([0, 7, 8], true),    // segment from the origin into the face
            ([3, 4, 6], true),    // interior vertex
            ([9, 10, 11], false), // boxes overlap but triangles are separated
            ([5, 6, 12], true),   // contact exactly on an edge
        ] {
            for axis in 0..3 {
                let t = p.map(|mut v| {
                    v.rotate_left(axis);
                    v
                });
                // Exercise both winding orders and every pivot position
                // for the common corner and the second edge endpoint.
                let orders = |[x, y, z]: Face| {
                    [
                        [x, y, z],
                        [z, x, y],
                        [y, z, x],
                        [x, z, y],
                        [y, x, z],
                        [z, y, x],
                    ]
                };
                for a in orders([0, 1, 2]) {
                    for b in orders(face) {
                        check_projection(a, b, &t);
                        check_projection(b, a, &t);
                        assert_eq!(overlaps(a, b, &t), expected, "{a:?} {b:?}");
                        assert_eq!(overlaps(b, a, &t), expected, "{b:?} {a:?}");
                    }
                }
            }
        }
    }
}
