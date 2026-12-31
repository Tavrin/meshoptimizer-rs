//! Explicit local repairs. Unlike simplification, this never contracts a vertex.
use super::super::{dot, normal, topology, Links, Positions, Surface, Workspace};
use super::{orient, overlaps, Bounds, Budget, Error, Face, Guard, Point, Vec, Work, NONE};

mod relocate;
pub use relocate::{repair_closed_with_relocation, RelocatedRepair, RelocationOptions};

/// Updated indices and diagnostics for a bounded intersection repair.
#[derive(Clone, Debug, PartialEq)]
pub struct IntersectionRepair {
    /// Faces reference the original positions for a fixed-position repair,
    /// or [the returned positions](RelocatedRepair::positions) after relocation.
    /// Only flipped pairs can change their vertex indices.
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
/// To also allow bounded vertex motion, use [`repair_closed_with_relocation`].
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
    repair(
        indices,
        positions,
        RelocationOptions {
            max_flips,
            volume_budget,
            ..Default::default()
        },
        false,
        workspace,
    )
    .map(|result| result.repair)
}

fn repair(
    indices: &[u32],
    positions: Positions<'_>,
    options: RelocationOptions<'_>,
    relocate: bool,
    workspace: &mut Workspace,
) -> Result<RelocatedRepair, Error> {
    let mut work = workspace.begin();
    let result = (|| {
        let volume_budget = options.volume_budget;
        let distance = options.max_displacement;
        if volume_budget < 0.
            || !volume_budget.is_finite()
            || distance < 0.
            || !distance.is_finite()
        {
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
        let mut blocked = Vec::new();
        if !options.locked_vertices.is_empty() || (options.max_moves != 0 && distance > 0.) {
            work.add(n)?;
            blocked = budget.filled(n, false)?;
            work.add(options.locked_vertices.len())?;
            for &v in options.locked_vertices {
                *blocked.get_mut(v as usize).ok_or(Error::InvalidParameter)? = true;
            }
        }
        let mut affected = budget.filled(count, false)?;
        let original_pairs = guard.audit(p, &mut affected, &mut work)?;
        let mut flips = 0;
        let mut spent = 0.;
        if original_pairs != 0 && options.max_flips > 0 {
            work.add(count)?;
            for (id, &marked) in affected.iter().enumerate() {
                if flips == options.max_flips {
                    break;
                }
                // A previous flip can clear both sides of a marked pair.
                if !marked || !guard.still_touches(id, p, &mut work)? {
                    continue;
                }
                for edge in 0..3 {
                    let limits = FlipLimits {
                        locked: &blocked,
                        volume_budget,
                        spent,
                        conservative: relocate,
                    };
                    if let Some(total) = guard.flip(id, edge, p, limits, &mut work)? {
                        spent = total;
                        flips += 1;
                        break;
                    }
                }
            }
        }
        if flips != 0 {
            work.add(indices.len())?;
            surface
                .faces
                .as_chunks_mut::<3>()
                .0
                .copy_from_slice(&guard.live);
            links.rebuild(&surface.faces, &mut work)?;
        }
        let positions = if relocate {
            match &mut surface.points {
                alloc::borrow::Cow::Owned(points) => core::mem::take(points),
                alloc::borrow::Cow::Borrowed(points) => {
                    work.add(points.len())?;
                    budget.copied(points)?
                }
            }
        } else {
            Vec::new()
        };
        let mut result = RelocatedRepair {
            repair: IntersectionRepair {
                indices: surface.faces,
                original_pairs,
                remaining_pairs: original_pairs,
                flips,
                volume_change_bound: spent,
            },
            positions,
            moved_vertices: Vec::new(),
            max_displacement: 0.,
            attempted_moves: 0,
        };
        if original_pairs > 0 && options.max_moves > 0 && distance > 0. {
            result.moved_vertices = budget.reserved(options.max_moves.min(n))?;
            result.relocate(&mut guard, options, &affected, &mut blocked, &mut work)?;
        }
        if flips != 0 || !result.moved_vertices.is_empty() {
            // No tree queries during edits. Rebuild with the final boxes.
            guard.nodes.clear();
            guard.build(0, count, NONE, &mut work)?;
            let p = if relocate {
                &result.positions[..]
            } else {
                &surface.points[..]
            };
            let pairs = guard.audit(p, &mut affected, &mut work)?;
            if pairs >= original_pairs {
                return Err(Error::InvalidTopology);
            }
            result.repair.remaining_pairs = pairs;
        }
        Ok(result)
    })();
    workspace.finish(&work);
    result
}

struct FlipLimits<'a> {
    locked: &'a [bool],
    volume_budget: f64,
    spent: f64,
    conservative: bool,
}

impl Guard {
    fn audit(&self, p: &[Point], affected: &mut [bool], work: &mut Work) -> Result<u64, Error> {
        // A triangle list has at most (2^32 - 1) / 3 faces, so the
        // number of unordered pairs fits in u64, even for coincident shells.
        let mut count = 0;
        self.initial_contact(0, 0, p, work, &mut |a, b| {
            affected[a] = true;
            affected[b] = true;
            count += 1;
            false
        })?;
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
        limits: FlipLimits<'_>,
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
        if !limits.locked.is_empty() && [a, b, c, d].iter().any(|&v| limits.locked[v as usize]) {
            return Ok(None);
        }
        let total = if limits.conservative {
            relocate::spend(limits.spent, points(face), p[d as usize])
        } else {
            let cost = orient(points(face), p[d as usize]).abs() / 6.;
            if cost > limits.volume_budget - limits.spent {
                return Ok(None);
            }
            limits.spent + cost
        };
        if total > limits.volume_budget || !total.is_finite() {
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
        Ok(Some(total))
    }
}
