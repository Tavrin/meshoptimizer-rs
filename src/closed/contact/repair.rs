//! Explicit local repairs. Unlike simplification, this never contracts a vertex.
use super::super::{dot, normal, topology, Links, Positions, Surface, Workspace};
use super::{orient, overlaps, Bounds, Budget, Error, Face, Guard, Point, Vec, Work, NONE};

/// Input and output of a bounded diagonal-flip repair.
#[derive(Clone, Debug, PartialEq)]
pub struct IntersectionRepair {
    /// Faces reference the original positions. Only flipped pairs can change.
    pub indices: Vec<u32>,
    /// Unordered face pairs intersecting beyond a shared indexed vertex or edge.
    pub original_pairs: u64,
    /// Unresolved pairs. Check for zero before using the strict contact guard.
    pub remaining_pairs: u64,
    /// Number of replaced diagonals.
    pub flips: usize,
    /// Sum of absolute swept tetrahedron volumes in cubic input units.
    pub volume_change_bound: f64,
}

/// Try to remove existing intersections by flipping diagonals of adjacent
/// triangles. Each accepted patch must remove a contact, preserve orientation
/// relative to the original patch normal and be completely clear of all other
/// triangles. Vertex positions, connected components and face count stay fixed.
/// Each flip consumes the absolute volume of its four-point tetrahedron from
/// `volume_budget`, calculated in f64. Use `max_flips = 0` for an audit only.
///
/// Returns partial progress when no eligible patch remains. Intersecting shells
/// and deeply folded surfaces may need a different repair. Use on geometry
/// before assigning corner attributes, or remap them after editing. This is a
/// discrete surface test, with no bound on local thickness or clearance.
///
/// # Errors
/// Returns an error for invalid indices, non-manifold or degenerate input,
/// non-finite or negative budgets, allocation failures or exhausted [`crate::Limits`].
/// The initial tree scan uses linear scratch. Each attempted flip can scan
/// the entire surface, so many overlapping faces can take quadratic work.
pub fn repair_closed_intersections(
    indices: &[u32],
    positions: Positions<'_>,
    max_flips: usize,
    volume_budget: f64,
    workspace: &mut Workspace,
) -> Result<IntersectionRepair, Error> {
    let mut work = workspace.begin();
    let result = (|| {
        if volume_budget < 0. || !volume_budget.is_finite() {
            return Err(Error::InvalidParameter);
        }
        let n = positions.len();
        topology(indices, n, &mut work)?;
        if indices.is_empty() {
            return Err(Error::InvalidTopology);
        }
        let mut budget = Budget::new(workspace);
        let (mut surface, _) = Surface::new(indices, positions, false, &mut budget, &mut work)?;
        let p = &surface.points;
        let mut links = Links::new(n, indices.len(), &mut budget, &mut work)?;
        links.rebuild(indices, &mut work)?;
        let count = indices.len() / 3;
        let mut guard = Guard::new(count, &mut budget, &mut work)?;
        guard.prepare(indices, p, false, &mut work)?;
        let mut affected = budget.filled(count, false)?;
        let original_pairs = guard.audit(p, &mut affected, &mut work)?;
        let mut flips = 0;
        let mut spent = 0.;
        if original_pairs != 0 && max_flips > 0 {
            work.add(count)?;
            for (id, &marked) in affected.iter().enumerate() {
                if flips == max_flips {
                    break;
                }
                // A previous flip can clear both sides of a marked pair.
                if !marked || !guard.still_touches(id, p, &mut work)? {
                    continue;
                }
                for edge in 0..3 {
                    if let Some(cost) = guard.flip(id, edge, p, volume_budget - spent, &mut work)? {
                        spent += cost;
                        flips += 1;
                        break;
                    }
                }
            }
        }
        let remaining_pairs = if flips == 0 {
            original_pairs
        } else {
            work.add(indices.len())?;
            surface
                .faces
                .as_chunks_mut::<3>()
                .0
                .copy_from_slice(&guard.live);
            links.rebuild(&surface.faces, &mut work)?;
            // Rebuild using the final boxes. No query uses stale tree bounds.
            guard.nodes.clear();
            guard.build(0, count, NONE, &mut work)?;
            let pairs = guard.audit(p, &mut affected, &mut work)?;
            if pairs >= original_pairs {
                return Err(Error::InvalidTopology);
            }
            pairs
        };
        Ok(IntersectionRepair {
            indices: surface.faces,
            original_pairs,
            remaining_pairs,
            flips,
            volume_change_bound: spent,
        })
    })();
    workspace.finish(&work);
    result
}

impl Guard {
    fn audit(&self, p: &[Point], affected: &mut [bool], work: &mut Work) -> Result<u64, Error> {
        let mut count = 0;
        work.add(self.live.len())?;
        for i in 0..self.live.len() {
            count += self.count_pairs(0, i, p, affected, work)?;
        }
        Ok(count)
    }

    fn count_pairs(
        &self,
        node: u32,
        i: usize,
        p: &[Point],
        affected: &mut [bool],
        work: &mut Work,
    ) -> Result<u64, Error> {
        work.add(1)?;
        let n = &self.nodes[node as usize];
        if !n.bounds.touches(self.boxes[i]) {
            return Ok(0);
        }
        if !n.leaf {
            return Ok(self.count_pairs(n.left, i, p, affected, work)?
                + self.count_pairs(n.right, i, p, affected, work)?);
        }
        let mut count = 0;
        for &id in &self.order[n.left as usize..n.right as usize] {
            work.add(1)?;
            let j = id as usize;
            if j < i
                && self.boxes[i].touches(self.boxes[j])
                && overlaps(self.live[i], self.live[j], p)
            {
                affected[i] = true;
                affected[j] = true;
                count += 1;
            }
        }
        Ok(count)
    }

    fn still_touches(&self, i: usize, p: &[Point], work: &mut Work) -> Result<bool, Error> {
        for (j, &other) in self.live.iter().enumerate() {
            work.add(1)?;
            if i != j && self.boxes[i].touches(self.boxes[j]) && overlaps(self.live[i], other, p) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn flip(
        &mut self,
        i: usize,
        edge: usize,
        p: &[Point],
        left: f64,
        work: &mut Work,
    ) -> Result<Option<f64>, Error> {
        let mut face = self.live[i];
        face.rotate_left(edge);
        let [a, b, c] = face;
        let mut opposite = None;
        for (j, &other) in self.live.iter().enumerate() {
            work.add(1)?;
            if j != i && other.contains(&a) && other.contains(&b) {
                opposite = other
                    .into_iter()
                    .find(|&v| v != a && v != b)
                    .map(|d| (j, d));
                break;
            }
        }
        let (j, d) = opposite.ok_or(Error::InvalidTopology)?;
        let points = |face: Face| face.map(|v| p[v as usize]);
        let cost = orient(points(face), p[d as usize]).abs() / 6.;
        if cost > left || !cost.is_finite() {
            return Ok(None);
        }
        let candidates = [[c, a, d], [d, b, c]];
        let normals = |f| {
            let [x, y, z] = points(f);
            normal(x, y, z)
        };
        let (m, n) = (normals(face), normals(self.live[j]));
        let patch = [m[0] + n[0], m[1] + n[1], m[2] + n[2]];
        if candidates.iter().any(|&f| dot(normals(f), patch) <= 0.)
            || overlaps(candidates[0], candidates[1], p)
        {
            return Ok(None);
        }
        let boxes = candidates.map(|f| Bounds::new(f, p));
        for (k, &t) in self.live.iter().enumerate() {
            work.add(1)?;
            if k == i || k == j {
                continue;
            }
            // The new diagonal must not already belong to this mesh.
            if t.contains(&c) && t.contains(&d) {
                return Ok(None);
            }
            for side in 0..2 {
                if boxes[side].touches(self.boxes[k]) && overlaps(candidates[side], t, p) {
                    return Ok(None);
                }
            }
        }
        for (side, k) in [i, j].into_iter().enumerate() {
            self.live[k] = candidates[side];
            self.boxes[k] = boxes[side];
        }
        Ok(Some(cost))
    }
}
