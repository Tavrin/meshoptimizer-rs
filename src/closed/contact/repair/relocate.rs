//! Deterministic vertex motion after the diagonal pass.
use super::super::super::{delta, solid::swept_volume};
use super::super::turn;
use super::{
    dot, normal, overlaps, Bounds, Error, Guard, IntersectionRepair, Point, Positions, Vec, Work,
    Workspace,
};

/// Limits for [`repair_closed_with_relocation`]. The defaults only audit.
/// Both the diagonal pass and the relocation pass are opt-in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RelocationOptions<'a> {
    /// Maximum number of diagonal flips before trying vertex motion.
    pub max_flips: usize,
    /// Maximum number of vertices to move. Each can move at most once.
    pub max_moves: usize,
    /// Maximum length of any move, in input units.
    pub max_displacement: f64,
    /// Total absolute swept volume allowed across both passes, in cubic input units.
    pub volume_budget: f64,
    /// Vertex IDs that may neither move nor participate in flipped patches.
    /// Pin all three corners of a particular face to retain it.
    pub locked_vertices: &'a [u32],
}

/// Result of a contact repair with optional vertex motion.
#[derive(Clone, Debug, PartialEq)]
pub struct RelocatedRepair {
    /// Updated faces and a fresh contact count, including any unresolved contacts.
    pub repair: IntersectionRepair,
    /// Packed XYZ coordinates for [`Self::repair`]'s indices, in input order.
    pub positions: Vec<[f32; 3]>,
    /// IDs of changed vertices in acceptance order.
    pub moved_vertices: Vec<u32>,
    /// Largest accepted displacement measured on the returned f32 coordinates.
    pub max_displacement: f64,
    /// Number of candidate positions evaluated, including rejected positions.
    pub attempted_moves: u64,
}

/// Try diagonal flips followed by local vertex relocation on a closed mesh.
///
/// Each candidate must clear the entire incident fan, keep its faces oriented
/// and stay within the displacement and absolute volume budgets. Accepted
/// moves touch disjoint sets of faces. Each vertex is considered at most once,
/// at up to 24 positions, with scans against the current mesh. Worst-case
/// work is quadratic in the face count. Workspace limits include outputs.
///
/// Use the returned positions **and** indices. Inspect
/// [`IntersectionRepair::remaining_pairs`] before simplifying. This local search
/// may return a partial repair. Tests cover the final surfaces, without
/// checking continuous motion, containment, minimum clearance or thickness.
/// Recompute face attributes and check critical dimensions after editing.
///
/// # Errors
/// Returns the errors of [`super::repair_closed_intersections`], plus
/// [`Error::InvalidParameter`] for an invalid lock or displacement limit.
pub fn repair_closed_with_relocation(
    indices: &[u32],
    positions: Positions<'_>,
    options: RelocationOptions<'_>,
    workspace: &mut Workspace,
) -> Result<RelocatedRepair, Error> {
    super::repair(indices, positions, options, true, workspace)
}

pub(super) fn spend(spent: f64, face: [Point; 3], point: Point) -> f64 {
    let volume = swept_volume(face, point);
    if volume == 0. {
        spent
    } else {
        (spent + volume).next_up()
    }
}

// Conservative positive normal dot product. Each component is a signed
// projected area. Require compatible exact signs on all three axes and
// strict agreement on at least one, even for near-collinear f32 vertices.
fn oriented([a, b, c]: [Point; 3], [x, y, z]: [Point; 3]) -> bool {
    let mut positive = false;
    for k in 0..3 {
        let u = turn(a, b, c, k);
        let v = turn(x, y, z, k);
        if u != 0. && v != 0. {
            if (u > 0.) != (v > 0.) {
                return false;
            }
            positive = true;
        }
    }
    let (u, v) = (normal(a, b, c), normal(x, y, z));
    positive && dot(u, v) > 0.25 * libm::sqrt(dot(u, u)) * libm::sqrt(dot(v, v))
}

impl RelocatedRepair {
    pub(super) fn relocate(
        &mut self,
        guard: &mut Guard,
        options: RelocationOptions<'_>,
        affected: &[bool],
        blocked: &mut [bool],
        work: &mut Work,
    ) -> Result<(), Error> {
        for (i, &marked) in affected.iter().enumerate() {
            work.add(1)?;
            // Earlier edits cannot introduce contacts, only remove them.
            if !marked || !guard.still_touches(i, &self.positions, work)? {
                continue;
            }
            for v in guard.live[i] {
                if core::mem::replace(&mut blocked[v as usize], true) {
                    continue;
                }
                if self.try_vertex(guard, v, options, work)? {
                    // Preserve each face's original reference orientation:
                    // no later move can change a face from this fan again.
                    work.add(guard.incident.len())?;
                    for &id in &guard.incident {
                        for corner in guard.live[id as usize] {
                            blocked[corner as usize] = true;
                        }
                    }
                    if self.moved_vertices.len() == options.max_moves {
                        return Ok(());
                    }
                    break;
                }
            }
        }
        Ok(())
    }

    fn try_vertex(
        &mut self,
        guard: &mut Guard,
        v: u32,
        options: RelocationOptions<'_>,
        work: &mut Work,
    ) -> Result<bool, Error> {
        let i = v as usize;
        let old = self.positions[i];
        let mut area = [0.; 3];
        let mut center = [0.; 3];
        let mut shortest = f64::INFINITY;
        // Reuse the guard's incidence buffer. Its initial topology may
        // have changed in the diagonal pass, so gather the current fan.
        guard.incident.clear();
        work.add(guard.live.len())?;
        for (id, &face) in guard.live.iter().enumerate() {
            let Some(j) = face.iter().position(|&x| x == v) else {
                continue;
            };
            guard.incident.push(id as u32);
            let a = self.positions[face[(j + 1) % 3] as usize];
            let b = self.positions[face[(j + 2) % 3] as usize];
            let n = normal(old, a, b);
            let edge = delta(a, old);
            shortest = shortest.min(dot(edge, edge));
            for k in 0..3 {
                area[k] += n[k];
                center[k] += edge[k];
            }
        }
        let limit = options.max_displacement.min(0.5 * libm::sqrt(shortest));
        // Search small moves first, toward the ring centroid and along
        // both directions of the area-weighted normal. Round to the output
        // precision *before* validating the move, including its length.
        for scale in [128., 64., 32., 16., 8., 4., 2., 1.] {
            for direction in [center, area.map(|x| -x), area] {
                let length = libm::sqrt(dot(direction, direction));
                if length == 0. {
                    continue;
                }
                let candidate = core::array::from_fn(|k| {
                    (f64::from(old[k]) + direction[k] / length * (limit / scale)) as f32
                });
                if candidate == old || !candidate.iter().all(|x| x.is_finite()) {
                    continue;
                }
                let d = delta(candidate, old);
                let distance = libm::sqrt(dot(d, d));
                if distance > limit {
                    continue;
                }
                self.attempted_moves += 1;
                self.positions[i] = candidate;
                if let Some(total) = self.validate(guard, v, old, options.volume_budget, work)? {
                    self.repair.volume_change_bound = total;
                    self.max_displacement = self.max_displacement.max(distance);
                    self.moved_vertices.push(v);
                    work.add(guard.incident.len())?;
                    for &id in &guard.incident {
                        let j = id as usize;
                        guard.boxes[j] = Bounds::new(guard.live[j], &self.positions);
                    }
                    return Ok(true);
                }
                self.positions[i] = old;
            }
        }
        Ok(false)
    }

    fn validate(
        &self,
        guard: &Guard,
        v: u32,
        old: Point,
        volume_budget: f64,
        work: &mut Work,
    ) -> Result<Option<f64>, Error> {
        let p = &self.positions;
        let mut total = self.repair.volume_change_bound;
        for &id in &guard.incident {
            work.add(1)?;
            let face = guard.live[id as usize];
            let before = face.map(|u| if u == v { old } else { p[u as usize] });
            if !oriented(before, face.map(|u| p[u as usize])) {
                return Ok(None);
            }
            total = spend(total, before, p[v as usize]);
            if total > volume_budget {
                return Ok(None);
            }
            let bounds = Bounds::new(face, p);
            for (j, &other) in guard.live.iter().enumerate() {
                work.add(1)?;
                // Two incident triangles share the moved vertex and
                // therefore always touch in the broad phase. Test each
                // such pair once, without trusting its old bounding box.
                if other.contains(&v) {
                    if j >= id as usize {
                        continue;
                    }
                } else if !bounds.touches(guard.boxes[j]) {
                    continue;
                }
                if overlaps(face, other, p) {
                    return Ok(None);
                }
            }
        }
        Ok(Some(total))
    }
}

#[cfg(test)]
mod tests {
    use super::{oriented, spend};

    #[test]
    fn reversed_or_collapsed_fans_fail_orientation() {
        let [a, b, c] = [[0.; 3], [1., 0., 0.], [0., 1., 0.]];
        assert!(!oriented([a, b, c], [a, c, b]));
        assert!(!oriented([a, b, c], [a, a, b]));
        assert!(oriented([a, b, c], [a, b, [0., 1., 0.1]]));
    }

    #[test]
    fn small_swept_volumes_survive_large_coordinate_cancellation() {
        let a = 4096f32;
        let b = a.next_up();
        let base = [[a, a, a], [b, a, a], [a, b, a]];
        let edge = f64::from(b - a);
        let exact = edge * edge * edge / 6.;
        let cost = spend(0., base, [a, a, b]);
        assert!(cost >= exact && cost < exact * (1. + 1e-12));
        assert_eq!(spend(1., base, [b, b, a]), 1.);
    }
}
