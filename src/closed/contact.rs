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

fn overlaps(a: Face, b: Face, p: &[Point]) -> bool {
    projected_overlaps(a, b, p, None)
}

fn projected_overlaps(a: Face, b: Face, p: &[Point], projection: Option<&Projection>) -> bool {
    let mut x = a.map(|i| p[i as usize]);
    let mut y = b.map(|i| p[i as usize]);
    let Some(i) = a.iter().position(|v| b.contains(v)) else {
        if projection.is_some_and(|s| s.separates(x, y, false)) {
            return false;
        }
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
    let j = if b[0] == a[i] {
        0
    } else if b[1] == a[i] {
        1
    } else {
        2
    };
    let pivot = |[a, b, c]: Triangle, k| match k {
        0 => [a, b, c],
        1 => [b, c, a],
        _ => [c, a, b],
    };
    x = pivot(x, i);
    y = pivot(y, j);
    let u = a[(i + 1) % 3];
    let v = a[(i + 2) % 3];
    if b.contains(&u) || b.contains(&v) {
        // Two triangles sharing an edge can only overlap beyond that edge
        // when coplanar and their two remaining vertices lie on the same side.
        if !b.contains(&u) {
            x.swap(1, 2);
        }
        let edge = if b.contains(&u) { u } else { v };
        if b[(j + 1) % 3] != edge {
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
    if projection.is_some_and(|s| s.separates(x, y, true)) {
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

    // Refitting can empty a leaf. Union of two empty boxes remains empty.
    fn union(&mut self, other: Self) {
        for k in 0..3 {
            self.lo[k] = self.lo[k].min(other.lo[k]);
            self.hi[k] = self.hi[k].max(other.hi[k]);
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
        for (k, x) in v.into_iter().enumerate() {
            self.lo[k] = self.lo[k].min(x);
            self.hi[k] = self.hi[k].max(x);
        }
    }

    fn contains(self, point: Point) -> bool {
        (0..3).all(|k| self.lo[k] <= point[k] && self.hi[k] >= point[k])
    }

    fn touches(self, other: Self) -> bool {
        (0..3).all(|k| self.lo[k] <= other.hi[k] && self.hi[k] >= other.lo[k])
    }
}

struct Node {
    bounds: Bounds,
    parent: u32,
    // Leaf ranges have nonzero length. Otherwise left and right are
    // the two child node indices.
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

// Project to a plane with a large signed area. Only the exact turn
// sign determines separation, so even a poor axis choice is harmless.
#[derive(Clone, Copy, Default)]
struct Projection {
    axis: usize,
    area: f64,
}

impl Projection {
    fn new(face: Face, points: &[Point]) -> Self {
        let [a, b, c] = face.map(|id| points[id as usize]);
        let n = super::normal(a, b, c);
        let axis = (1..3).fold(0, |i, j| if n[i].abs() >= n[j].abs() { i } else { j });
        Self {
            axis,
            area: turn(a, b, c, axis),
        }
    }

    fn separates(&self, x: Triangle, y: Triangle, shared: bool) -> bool {
        // With only the origin shared, use the two edges through it.
        // Strict exclusion of both other corners proves the open rays
        // cannot touch. Test all three corners for independent faces.
        let outside = |i: usize, j: usize| {
            let at = |p| same_side(-self.area, turn(x[i], x[j], p, self.axis));
            at(y[1]) && at(y[2]) && (shared || at(y[0]))
        };
        outside(0, 1) || outside(2, 0) || (!shared && outside(1, 2))
    }
}

#[derive(Clone, Copy)]
struct Probe<'a> {
    projection: Projection,
    face: Face,
    bounds: Bounds,
    points: &'a [Point],
    removed: u32,
    ignore: u32,
}

impl Guard {
    pub(super) fn new(
        count: usize,
        budget: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<Self, Error> {
        work.add(count)?;
        Ok(Self {
            boxes: budget.reserved(count)?,
            constraints: None,
            live: budget.reserved(count)?,
            incident: budget.reserved(count.checked_mul(3).ok_or(Error::SizeOverflow)?)?,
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
        self.incident.extend(corners.iter().map(|&c| c / 3));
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
        if initial {
            if !self.constraints.as_ref().is_some_and(|c| c.freeze) {
                if self.initial_contact(0, 0, p, work)? {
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
                    removed: NONE,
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
        for &face in &order[1..] {
            let b = boxes[face as usize];
            bounds.include(b.lo);
            bounds.include(b.hi);
        }
        let index = self.nodes.len() as u32;
        let leaf = order.len() <= 8;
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
            let span = |k: usize| f64::from(bounds.hi[k]) - f64::from(bounds.lo[k]);
            let axis = (1..3).fold(0, |i, j| if span(i) >= span(j) { i } else { j });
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
    // means two self-pairs and a single cross-pair. The scalar walk remains
    // useful for freezing preexisting contacts, where each face needs its
    // own first hit, and for queries against the live replacement tree.
    fn initial_contact(
        &self,
        left: u32,
        right: u32,
        p: &[Point],
        work: &mut Work,
    ) -> Result<bool, Error> {
        work.add(1)?;
        let a = &self.nodes[left as usize];
        let b = &self.nodes[right as usize];
        if left != right && !a.bounds.touches(b.bounds) {
            return Ok(false);
        }
        if !a.leaf && !b.leaf {
            return Ok(self.initial_contact(a.left, b.left, p, work)?
                || self.initial_contact(a.right, b.right, p, work)?
                || self.initial_contact(a.left, b.right, p, work)?
                || (left != right && self.initial_contact(a.right, b.left, p, work)?));
        }
        if !a.leaf {
            return Ok(self.initial_contact(a.left, right, p, work)?
                || self.initial_contact(a.right, right, p, work)?);
        }
        if !b.leaf {
            return Ok(self.initial_contact(left, b.left, p, work)?
                || self.initial_contact(left, b.right, p, work)?);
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
                    let x = self.live[id.max(oid) as usize];
                    let y = self.live[id.min(oid) as usize];
                    if overlaps(x, y, p) {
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
            if gone(t) || t.contains(&q.removed) {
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
        work: &mut Work,
    ) -> Result<bool, Error> {
        if active.is_power_of_two() {
            return self.visit(id, &probes[active.trailing_zeros() as usize], work);
        }
        work.add(1)?;
        let node = &self.nodes[id as usize];
        if !node.bounds.contains(point) {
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
            return Ok(self.visit_fan(node.left, probes, point, active, work)?
                || self.visit_fan(node.right, probes, point, active, work)?);
        }
        for &other in &self.order[node.left as usize..node.right as usize] {
            work.add(1)?;
            let t = self.live[other as usize];
            if gone(t) || t.contains(&probes[0].removed) {
                continue;
            }
            let bounds = self.boxes[other as usize];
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

    pub(super) fn rejects(
        &self,
        range: core::ops::Range<usize>,
        from: u32,
        to: u32,
        p: &[Point],
        work: &mut Work,
    ) -> Result<bool, Error> {
        let fan = &self.incident[range];
        if let Some(c) = &self.constraints {
            if !c.allows(from, to, p, fan, &self.live, work)? {
                return Ok(true);
            }
        }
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
            removed: from,
            ignore: NONE,
        }; 8];
        let mut active = 0u8;
        for (i, &id) in fan.iter().enumerate() {
            work.add(1)?;
            let face = moved(self.live[id as usize], from, to);
            if gone(face) {
                continue;
            }
            let slot = &mut probes[active.count_ones() as usize];
            slot.face = face;
            slot.bounds = Bounds::new(face, p);
            slot.projection = Projection::new(face, p);
            active = (active << 1) | 1;
            if active == u8::MAX {
                if self.visit_fan(0, &probes, point, active, work)? {
                    return Ok(true);
                }
                active = 0;
            }
            // The old fan is absent during the query. Also compare its
            // replacements with each other, including folds at shared edges.
            for &prev in &fan[..i] {
                work.add(1)?;
                let other = moved(self.live[prev as usize], from, to);
                if !gone(other) && overlaps(face, other, p) {
                    return Ok(true);
                }
            }
        }
        if active != 0 {
            return self.visit_fan(0, &probes, point, active, work);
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
            let mut cursor = self.owner[id as usize];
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

    fn check_projection(a: Face, b: Face, p: &[Point]) {
        let projection = Projection::new(a, p);
        assert_eq!(
            projected_overlaps(a, b, p, Some(&projection)),
            overlaps(a, b, p),
            "{a:?} {b:?} {p:?}"
        );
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
                removed: NONE,
                ignore: NONE,
            }
        });
        let hits = probes.map(|q| guard.visit(0, &q, &mut work).unwrap());
        assert_eq!(hits, [true, false, true, false, true, false, true, false]);
        for mask in 1..=u8::MAX {
            let expected = (0..8).any(|i| mask & (1 << i) != 0 && hits[i]);
            assert_eq!(
                guard.visit_fan(0, &probes, point, mask, &mut work).unwrap(),
                expected
            );
        }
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
            removed: NONE,
            ignore: NONE,
        }; 8];
        // The root contains the common corner. Count the node, one leaf
        // record and one pair, even with eight probes still in the mask.
        let run = |max_work| {
            let mut ws = crate::Workspace::new(crate::Limits {
                max_work,
                ..Default::default()
            });
            guard.visit_fan(0, &batch, a, u8::MAX, &mut ws.begin())
        };
        assert_eq!(run(2), Err(Error::LimitExceeded));
        assert_eq!(run(3), Ok(true));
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
        assert!(!guard.rejects(0..8, 0, 1, &p, &mut work).unwrap());
        assert!(guard.rejects(0..9, 0, 1, &p, &mut work).unwrap());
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
            removed: NONE,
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
            removed: NONE,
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
                for a in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
                    let [x, y, z] = face;
                    for b in [face, [y, x, z], [z, x, y]] {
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
