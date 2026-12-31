//! Constrained local edits to a closed scan.
use super::*;
use crate::{lod_quality, LodQuality, LodQualityMesh, LodQualityOptions};

type Face = [u32; 3];

/// Optional geometric constraints for [reconstruct_scan_preserving] and
/// [reconstruct_fragmented_scan].
/// By default no new connecting edges or support points are allowed.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScanConstraints<'a> {
    /// Longest permitted new edge in a bridge or a support insertion, in
    /// position units. Existing edges and the initial repair use their own
    /// policies. Must be finite and nonnegative.
    pub max_edge_length: f64,
    /// Keep a source vertex at each extreme of every direction over the
    /// entire indexed input, including isolated triangles. Directions need
    /// not be normalized. Projections use f64 arithmetic.
    pub directions: &'a [[f32; 3]],
    /// Specific original vertex indices that must occur in the output.
    /// Each must be referenced in the input.
    pub required_vertices: &'a [u32],
    /// Permit a requested point referenced only by canceled triangles.
    /// Requires two surviving neighbors on a single component. Leave off
    /// when opposite-winding duplicates may represent scanning noise.
    pub allow_canceled_points: bool,
    /// Local wall and clearance checks on the final reconstruction. Ambiguous
    /// or out-of-range crossings reject the result. Use outward winding.
    pub spans: &'a [crate::ScanSpan],
    /// Optional maximum observed source/output gap in position units,
    /// including the extra triangle centers. Must be finite and nonnegative.
    pub max_sampled_distance: Option<f64>,
}

/// A closed reconstruction satisfying the requested scan constraints.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PreservedScan {
    /// Retained original faces in input order followed by generated triangles.
    pub indices: Vec<u32>,
    /// Original zero-based face numbers absent from the retained prefix, in
    /// ascending order. Includes original faces replaced during stitching.
    pub removed_faces: Vec<u32>,
    /// Sorted, distinct source indices for the nominated vertices and
    /// both ends of each requested direction. Pass to
    /// [crate::SolidOptions::locked_vertices] when reducing this mesh.
    /// Use [crate::simplify_solid_with_probes] for local spans as well.
    pub landmarks: Vec<u32>,
    /// Number of pairs of separate shells joined across damaged regions.
    pub bridges: usize,
    /// Number of previously absent source vertices reinserted into the surface.
    pub inserted_vertices: usize,
    /// Quality of the initial closed surface before connecting closed
    /// shells or inserting landmarks.
    pub before: LodQuality,
    /// Quality of the returned surface relative to the original input.
    pub quality: LodQuality,
    /// Maximum distance from a face centroid to the opposite surface.
    pub centroid_max: f64,
}

impl PreservedScan {
    /// Largest measured distance in either direction, including face centers.
    pub fn sampled_max(&self) -> f64 {
        self.quality.symmetric.max.max(self.centroid_max)
    }
}

/// Keep each surviving input component connected and retain nominated
/// landmarks or directional extents. Requires `intersection-guard`.
///
/// Starts with [reconstruct_scan_with_detail]. Connectivity is by shared
/// vertex index after opposite-winding duplicate cancellation. Original components are never joined to each other.
/// The isolated triangle allowance still applies. The initial repair may
/// remove a thin feature even if the remaining surface stays connected.
///
/// With a positive edge allowance the algorithm can replace two triangles
/// along a removed region with a six-triangle bridge, or subdivide one face
/// to include a missing source point. This can add material or change a
/// cavity. Inspect the result. Directional extents do not bound local wall
/// thickness. Use trusted measurements for critical features. Constrained
/// patches can increase sampled error. Set a distance limit when needed.
/// No positions are moved. Supply attributes for the generated suffix.
///
/// # Errors
/// Returns the errors of [reconstruct_scan_with_detail]. Invalid directions
/// or bounds return [Error::InvalidParameter]. Unreferenced landmarks, an
/// unsatisfied constraint or failure to find a valid local patch returns
/// [Error::InvalidTopology]. The search is greedy. All passes share the
/// workspace limits and errors never return a partial mesh.
pub fn reconstruct_scan_preserving(
    indices: &[u32],
    positions: Positions<'_>,
    options: ScanRepairOptions,
    sampling: &LodQualityOptions,
    constraints: ScanConstraints<'_>,
    workspace: &mut Workspace,
) -> Result<PreservedScan, Error> {
    let mut work = workspace.begin();
    let result = preserve::<false>(
        indices,
        positions,
        options,
        sampling,
        constraints,
        workspace,
        &mut work,
    );
    workspace.finish(&work);
    result
}

/// Reconstruct fragments known to belong to one scanned object.
///
/// This opts into joining distinct source components. Prefer
/// [reconstruct_scan_preserving] for assemblies, neighboring parts or
/// scans with unidentified debris. Use outward winding and a positive
/// [edge limit](ScanConstraints::max_edge_length) in position units.
///
/// If the initial detailed reconstruction cannot close the input, try
/// trimming conflicts and joining nearby open boundaries. As a separate
/// step, a requested landmark on a discarded single triangle may be
/// restored on a nearby retained face. The triangle still counts toward
/// both removal allowances. All three of its corners must lie within the
/// edge limit of all three face corners, with only one nearby shell.
/// The original face stays on the removal list. Only requested points
/// are reinserted, at most one per discarded triangle. Unrequested
/// debris cannot initiate such a patch.
///
/// When trimming removes all immediate neighbors of a requested point,
/// two surviving face corners must be reachable within two original
/// edges, each within the edge limit. Only outward insertions are tried.
/// Previously inserted points cannot extend this search.
///
/// The [bridge count](PreservedScan::bridges) covers joins between closed
/// shells, excluding boundary repair. Inspect generated faces after the
/// retained prefix. A new connection can add material or close a clearance.
/// Use [spans](ScanConstraints::spans) and
/// [a distance limit](ScanConstraints::max_sampled_distance) to reject
/// unsuitable results. Sampling does not bound continuous surface error.
///
/// # Errors
/// As for [reconstruct_scan_preserving]. All attempts share the workspace
/// limits. The search is greedy and can return [Error::InvalidTopology]
/// even if another repair exists.
pub fn reconstruct_fragmented_scan(
    indices: &[u32],
    positions: Positions<'_>,
    options: ScanRepairOptions,
    sampling: &LodQualityOptions,
    constraints: ScanConstraints<'_>,
    workspace: &mut Workspace,
) -> Result<PreservedScan, Error> {
    let mut work = workspace.begin();
    let result = preserve::<true>(
        indices,
        positions,
        options,
        sampling,
        constraints,
        workspace,
        &mut work,
    );
    workspace.finish(&work);
    result
}

fn preserve<const FRAGMENTED: bool>(
    indices: &[u32],
    positions: Positions<'_>,
    opt: ScanRepairOptions,
    sampling: &LodQualityOptions,
    limits: ScanConstraints<'_>,
    ws: &mut Workspace,
    work: &mut Work,
) -> Result<PreservedScan, Error> {
    let valid = |x: f64| x.is_finite() && x >= 0.;
    if !valid(limits.max_edge_length) || !limits.max_sampled_distance.is_none_or(valid) {
        return Err(Error::InvalidParameter);
    }
    for &d in limits.directions {
        work.add(1)?;
        if d == [0.; 3] || !d.iter().all(|v| v.is_finite()) {
            return Err(Error::InvalidParameter);
        }
    }
    for span in limits.spans {
        work.add(1)?;
        if !valid(span.min_width)
            || !valid(span.max_width)
            || span.min_width > span.max_width
            || span.probe.axis > 2
            || !span.probe.origin.iter().all(|v| v.is_finite())
        {
            return Err(Error::InvalidParameter);
        }
    }
    let initial = match detail::fit(indices, positions, opt, sampling, ws, work) {
        Err(Error::InvalidTopology)
            if FRAGMENTED
                && limits.max_edge_length > 0.
                && !indices.is_empty()
                && indices.len().is_multiple_of(3) =>
        {
            super::fragment::fit(indices, positions, opt, sampling, limits, ws, work)?
        }
        result => result?,
    };
    let before = initial.quality;
    let (mut output, held) = {
        let mut b = Budget::with_bytes(ws, detail::bytes(&initial.mesh)?);
        let source = indices.as_chunks::<3>().0;
        let mut surface = Surface::new(source, initial.mesh, positions, opt, limits, &mut b, work)?;
        surface.connect(&mut b, work)?;
        let landmarks = surface.landmarks::<FRAGMENTED>(source, limits, &mut b, work)?;
        surface.finish(
            source.len(),
            before,
            initial.centroid_max,
            landmarks,
            &mut b,
            work,
        )?
    };
    if output.bridges != 0 || output.inserted_vertices != 0 {
        crate::closed::check_scan(
            &output.indices,
            positions,
            &mut Budget::with_bytes(ws, held),
            work,
        )?;
        (output.quality, output.centroid_max) = lod_quality::measure_impl::<u32, true>(
            LodQualityMesh::new(indices, positions).into(),
            LodQualityMesh::new(&output.indices, positions).into(),
            sampling,
            &mut Budget::with_bytes(ws, held),
            work,
        )?;
    }
    if limits
        .max_sampled_distance
        .is_some_and(|max| output.sampled_max() > max)
    {
        return Err(Error::InvalidTopology);
    }
    crate::closed::check_scan_spans(
        &output.indices,
        positions,
        limits.spans,
        &mut Budget::with_bytes(ws, held),
        work,
    )?;
    Ok(output)
}

// Component labels for the full input, the surviving surface after duplicate
// cancellation. Unreferenced vertices have label NONE.
fn labels(
    nv: usize,
    faces: impl Iterator<Item = Face>,
    b: &mut Budget<'_>,
    work: &mut Work,
) -> Result<Vec<u32>, Error> {
    work.add(nv)?;
    let mut parent = b.reserved(nv)?;
    parent.extend(0..nv);
    work.add(nv)?;
    let mut rank = b.filled(nv, 0u8)?;
    work.add(nv)?;
    let mut out = b.filled(nv, NONE)?;
    for [u, v, w] in faces {
        work.add(1)?;
        for j in [u, v, w] {
            out[j as usize] = 0;
        }
        for j in [v, w] {
            let mut l = fan_root(&mut parent, u as usize, work)?;
            let mut r = fan_root(&mut parent, j as usize, work)?;
            if l != r {
                if rank[l] < rank[r] {
                    core::mem::swap(&mut l, &mut r);
                }
                parent[r] = l;
                if rank[l] == rank[r] {
                    rank[l] += 1;
                }
            }
        }
    }
    work.add(nv)?;
    for (i, t) in out.iter_mut().enumerate() {
        if *t != NONE {
            *t = fan_root(&mut parent, i, work)? as u32;
        }
    }
    b.release(parent);
    b.release(rank);
    Ok(out)
}

// Preserve anchor eligibility even after a recovered point goes live.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Unused,
    Removed,
    Retained,
}

struct Surface<'a> {
    positions: Positions<'a>,
    faces: Vec<Face>,
    // Only the first original.len() entries can have source provenance.
    original: Vec<u32>,
    lost: usize,
    allowance: usize,
    max2: f64,
    source: Vec<u32>,
    canonical: Vec<bool>,
    origin: Vec<Origin>,
    cuts: Vec<Face>,
    // The first entries are vanished components. This provenance stays
    // fixed as requested points enter the live surface.
    isolated_count: usize,
    allow_canceled_points: bool,
    live: Vec<u32>,
    bridges: usize,
    inserted: usize,
}

impl<'a> Surface<'a> {
    fn new(
        src: &[Face],
        mesh: ReconstructedScan,
        positions: Positions<'a>,
        opt: ScanRepairOptions,
        limits: ScanConstraints<'_>,
        b: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<Self, Error> {
        let nv = positions.len();
        // Canceled copies cannot connect otherwise separate parts, even
        // when they touch both parts and share vertices with real defects.
        work.add(src.len())?;
        let mut canonical = b.filled(src.len(), false)?;
        cancel(src.as_flattened(), &mut canonical, b, work)?;
        work.add(src.len())?;
        let source = labels(
            nv,
            src.iter()
                .enumerate()
                .filter(|(i, _)| canonical[*i])
                .map(|(_, t)| *t),
            b,
            work,
        )?;
        let live = labels(nv, mesh.indices.as_chunks::<3>().0.iter().copied(), b, work)?;
        work.add(nv)?;
        // Temporarily mark each component represented in the initial repair.
        let mut origin = b.filled(nv, Origin::Unused)?;
        work.add(nv)?;
        for (&part, &current) in source.iter().zip(&live) {
            if current != NONE {
                if part == NONE {
                    return Err(Error::InvalidTopology);
                }
                origin[part as usize] = Origin::Retained;
            }
        }
        let mut cuts = b.reserved(mesh.removed_faces.len() - mesh.duplicate_faces)?;
        work.add(mesh.removed_faces.len())?;
        let mut vanished = 0;
        for &id in &mesh.removed_faces {
            let i = id as usize;
            if canonical[i] {
                let face = src[i];
                let index = cuts.len();
                cuts.push(face);
                if origin[source[face[0] as usize] as usize] == Origin::Unused {
                    cuts.swap(vanished, index);
                    vanished += 1;
                }
            }
        }
        if vanished != mesh.isolated_triangles {
            return Err(Error::InvalidTopology);
        }
        work.add(nv)?;
        origin.fill(Origin::Unused);
        work.add(src.len())?;
        for &t in src {
            for v in t {
                let i = v as usize;
                origin[i] = if live[i] == NONE {
                    Origin::Removed
                } else {
                    Origin::Retained
                };
            }
        }
        let mut faces = b.reserved(mesh.indices.len() / 3)?;
        work.add(mesh.indices.len() / 3)?;
        faces.extend_from_slice(mesh.indices.as_chunks::<3>().0);
        let mut original = b.reserved(src.len() - mesh.removed_faces.len())?;
        let mut it = mesh.removed_faces.iter().copied().peekable();
        work.add(src.len())?;
        for i in 0..src.len() as u32 {
            if it.peek() == Some(&i) {
                it.next();
            } else {
                original.push(i);
            }
        }
        let lost = mesh.removed_faces.len();
        b.release(mesh.indices);
        b.release(mesh.caps);
        b.release(mesh.removed_faces);
        Ok(Self {
            positions,
            faces,
            original,
            lost,
            allowance: opt.max_removed_faces,
            max2: limits.max_edge_length * limits.max_edge_length,
            source,
            canonical,
            origin,
            cuts,
            isolated_count: vanished,
            allow_canceled_points: limits.allow_canceled_points,
            live,
            bridges: 0,
            inserted: 0,
        })
    }

    fn cost(&self, index: usize) -> usize {
        usize::from(self.original.get(index).is_some_and(|&v| v != NONE))
    }

    fn replace(&mut self, index: usize, face: Face) {
        self.lost += self.cost(index);
        if let Some(id) = self.original.get_mut(index) {
            *id = NONE;
        }
        self.faces[index] = face;
    }

    fn grow(&mut self, n: usize, b: &mut Budget<'_>, work: &mut Work) -> Result<usize, Error> {
        let offset = self.faces.len();
        let count = offset.checked_add(n).ok_or(Error::SizeOverflow)?;
        u32::try_from(count).map_err(|_| Error::SizeOverflow)?;
        work.add(count)?;
        b.reuse(&mut self.faces, count, [0; 3])?;
        Ok(offset)
    }

    fn point(&self, v: u32) -> Result<[f32; 3], Error> {
        self.positions
            .get(v as usize)
            .ok_or(Error::IndexOutOfBounds)
    }

    fn squared(&self, a: u32, b: u32) -> Result<f64, Error> {
        let x = self.point(a)?.map(f64::from);
        let y = self.point(b)?.map(f64::from);
        Ok((0..3).map(|d| (x[d] - y[d]) * (x[d] - y[d])).sum())
    }

    fn neighbor(&self, face: Face) -> Result<Neighbor, Error> {
        let [a, b, c] = face;
        Ok(Neighbor {
            face,
            points: [self.point(a)?, self.point(b)?, self.point(c)?],
        })
    }

    fn accepts(&self, patch: &[Face], skip: [usize; 2], work: &mut Work) -> Result<bool, Error> {
        for (i, &face) in patch.iter().enumerate() {
            work.add(1)?;
            let t = self.neighbor(face)?;
            let [a, b, c] = t.points.map(|p| p.map(f64::from));
            if (0..3).all(|d| {
                let j = (d + 1) % 3;
                (b[d] - a[d]) * (c[j] - a[j]) == (c[d] - a[d]) * (b[j] - a[j])
            }) {
                return Ok(false);
            }
            for &earlier in &patch[..i] {
                if !clear(face, t.points, &[self.neighbor(earlier)?], work)? {
                    return Ok(false);
                }
            }
            for (j, &other) in self.faces.iter().enumerate() {
                work.add(1)?;
                if !skip.contains(&j) && !clear(face, t.points, &[self.neighbor(other)?], work)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn split(&self, first: &mut [u32], work: &mut Work) -> Result<bool, Error> {
        work.add(first.len())?;
        first.fill(NONE);
        work.add(self.live.len())?;
        for (&src, &component) in self.source.iter().zip(&self.live) {
            if component != NONE {
                let previous = &mut first[src as usize];
                if *previous != NONE && *previous != component {
                    return Ok(true);
                }
                *previous = component;
            }
        }
        Ok(false)
    }

    fn connect(&mut self, b: &mut Budget<'_>, work: &mut Work) -> Result<(), Error> {
        let nv = self.live.len();
        work.add(nv)?;
        let mut first = b.filled(nv, NONE)?;
        while self.split(&mut first, work)? {
            if self.max2 == 0. {
                return Err(Error::InvalidTopology);
            }
            // A bridge needs evidence at both rims, not just two faces
            // belonging to the same (possibly long) strip of damage.
            work.add(nv)?;
            let mut near = b.filled(nv, 0u8)?;
            work.add(self.cuts.len())?;
            for &t in &self.cuts {
                for v in t {
                    near[v as usize] = 1;
                }
            }
            let mut candidates = b.reserved(self.faces.len())?;
            work.add(self.faces.len())?;
            for (i, &f) in self.faces.iter().enumerate() {
                let touched = f.iter().filter(|&&v| near[v as usize] != 0).count();
                if touched != 0 {
                    candidates.push((i, touched));
                }
            }
            let mut best = None;
            let mut score = (usize::MAX, f64::INFINITY);
            for (index, &(i, left)) in candidates.iter().enumerate() {
                let a = self.faces[i];
                // Reach the opposite rim over a removed edge or across
                // two such edges via an absent vertex. Compute both
                // layers independently so traversal order cannot extend it.
                work.add(nv)?;
                near.fill(0);
                work.add(self.cuts.len())?;
                for &t in &self.cuts {
                    if t.iter().any(|u| a.contains(u)) {
                        for v in t {
                            near[v as usize] = 1;
                        }
                    }
                }
                work.add(self.cuts.len())?;
                for &t in &self.cuts {
                    if t.iter()
                        .any(|&u| near[u as usize] & 1 != 0 && self.live[u as usize] == NONE)
                    {
                        for v in t {
                            near[v as usize] |= 2;
                        }
                    }
                }
                for &(j, right) in &candidates[..index] {
                    work.add(1)?;
                    let other = self.faces[j];
                    let removed = self.cost(i) + self.cost(j);
                    if self.live[a[0] as usize] == self.live[other[0] as usize]
                        || self.source[a[0] as usize] != self.source[other[0] as usize]
                        || self.lost + removed > self.allowance
                        || !other.iter().any(|&v| near[v as usize] != 0)
                        || left + right < 3
                    {
                        continue;
                    }
                    // A point pinch can leave just the shared tip on
                    // one side. In that case require a whole trimmed
                    // triangle spanning this pair of rims.
                    if left.min(right) == 1 {
                        work.add(self.cuts.len())?;
                        if !self.cuts.iter().any(|t| {
                            t.iter().any(|u| a.contains(u))
                                && t.iter().any(|u| other.contains(u))
                                && t.iter().all(|u| a.contains(u) || other.contains(u))
                        }) {
                            continue;
                        }
                    }
                    // Match the second rim in reverse order. For each of
                    // the three offsets, try both diagonals on each side.
                    for shift in 0..3 {
                        work.add(1)?;
                        let c = [0, 1, 2].map(|k| other[(shift + 3 - k) % 3]);
                        let mut cost = 0.;
                        let mut longest: f64 = 0.;
                        for k in 0..3 {
                            let len = self.squared(a[k], c[k])?;
                            longest = longest.max(len);
                            cost += len;
                        }
                        if longest > self.max2 || (removed, cost) >= score {
                            continue;
                        }
                        for mask in 0..8 {
                            work.add(1)?;
                            let mut total = cost;
                            let mut longest = longest;
                            let mut patch = [[0; 3]; 6];
                            for k in 0..3 {
                                let next = (k + 1) % 3;
                                let (u, v, x, y) = (a[k], a[next], c[k], c[next]);
                                let (l, r, d) = if mask & (1 << k) == 0 {
                                    ([u, v, x], [v, y, x], self.squared(v, x)?)
                                } else {
                                    ([u, v, y], [u, y, x], self.squared(u, y)?)
                                };
                                patch[2 * k] = l;
                                patch[2 * k + 1] = r;
                                total += d;
                                longest = longest.max(d);
                            }
                            if longest <= self.max2
                                && (removed, total) < score
                                && self.accepts(&patch, [i, j], work)?
                            {
                                score = (removed, total);
                                best = Some((i, j, patch));
                            }
                        }
                    }
                }
            }
            b.release(near);
            b.release(candidates);
            let (i, j, patch) = best.ok_or(Error::InvalidTopology)?;
            let start = self.grow(4, b, work)?;
            self.replace(i, patch[0]);
            self.replace(j, patch[1]);
            self.faces[start..].copy_from_slice(&patch[2..]);
            self.bridges += 1;
            let updated = labels(nv, self.faces.iter().copied(), b, work)?;
            b.release(core::mem::replace(&mut self.live, updated));
        }
        b.release(first);
        Ok(())
    }

    fn landmarks<const FRAGMENTED: bool>(
        &mut self,
        src: &[Face],
        limits: ScanConstraints<'_>,
        b: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<Vec<u32>, Error> {
        let capacity = limits
            .directions
            .len()
            .checked_mul(2)
            .and_then(|n| n.checked_add(limits.required_vertices.len()))
            .ok_or(Error::SizeOverflow)?;
        let mut landmarks = b.reserved(capacity)?;
        for &v in limits.required_vertices {
            work.add(1)?;
            if *self.origin.get(v as usize).ok_or(Error::IndexOutOfBounds)? == Origin::Unused {
                return Err(Error::InvalidTopology);
            }
            self.insert::<FRAGMENTED>(v, src, b, work)?;
            landmarks.push(v);
        }
        for &direction in limits.directions {
            let d = direction.map(f64::from);
            let mut lo = NONE;
            let mut hi = NONE;
            work.add(self.origin.len())?;
            for (i, &used) in self.origin.iter().enumerate() {
                if used == Origin::Unused {
                    continue;
                }
                let v = i as u32;
                if lo == NONE {
                    lo = v;
                    hi = v;
                    continue;
                }
                let p = self.point(v)?;
                let low = compare_support(p, self.point(lo)?, d);
                let high = compare_support(p, self.point(hi)?, d);
                if low.is_lt() || (low.is_eq() && self.live[i] != NONE) {
                    lo = v;
                }
                if high.is_gt() || (high.is_eq() && self.live[i] != NONE) {
                    hi = v;
                }
            }
            self.insert::<FRAGMENTED>(lo, src, b, work)?;
            self.insert::<FRAGMENTED>(hi, src, b, work)?;
            landmarks.extend([lo, hi]);
        }
        work.add(sort_work(landmarks.len())?)?;
        landmarks.sort_unstable();
        work.add(landmarks.len())?;
        landmarks.dedup();
        Ok(landmarks)
    }

    // Distinct parts can be very close. Restrict proximity-based recovery
    // to a single detached face with just one nearby destination shell.
    // Check isolation on the raw input so canceled copies cannot authorize
    // a connection. Require the entire fragment to fit in the neighborhood
    // of each destination corner, not just its closest tip.
    fn isolated_neighbors(
        &self,
        v: u32,
        src: &[Face],
        neighbors: &mut [bool],
        work: &mut Work,
    ) -> Result<(), Error> {
        work.add(src.len())?;
        let &island = src
            .iter()
            .find(|t| t.contains(&v))
            .ok_or(Error::InvalidTopology)?;
        work.add(src.len())?;
        if src
            .iter()
            .filter(|t| t.iter().any(|u| island.contains(u)))
            .count()
            != 1
        {
            return Err(Error::InvalidTopology);
        }
        let mut shell = NONE;
        work.add(self.live.len())?;
        for (i, &part) in self.live.iter().enumerate() {
            if part == NONE {
                continue;
            }
            let mut near = 0;
            for corner in island {
                if self.squared(corner, i as u32)? <= self.max2 {
                    near += 1;
                }
            }
            if near != 0 {
                if shell != NONE && shell != part {
                    return Err(Error::InvalidTopology);
                }
                shell = part;
                neighbors[i] = near == 3;
            }
        }
        if shell == NONE {
            return Err(Error::InvalidTopology);
        }
        // A broad neighboring panel can approach the island with every
        // vertex outside the search radius. Require an axis gap beyond
        // that radius between its box and the entire fragment. Overlapping
        // boxes remain ambiguous even when the meshes are disjoint.
        let fragment = self.neighbor(island)?.points;
        work.add(self.faces.len())?;
        for &face in &self.faces {
            if self.live[face[0] as usize] == shell {
                continue;
            }
            let other = self.neighbor(face)?.points;
            if !(0..3).any(|axis| {
                let apart = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| {
                    let lo = a[0][axis].min(a[1][axis]).min(a[2][axis]);
                    let hi = b[0][axis].max(b[1][axis]).max(b[2][axis]);
                    let gap = f64::from(lo) - f64::from(hi);
                    gap > 0. && gap * gap > self.max2
                };
                apart(fragment, other) || apart(other, fragment)
            }) {
                return Err(Error::InvalidTopology);
            }
        }
        Ok(())
    }

    // A cut around a crossing may remove the landmark's complete
    // one-ring. Only walk one more original edge, through missing
    // vertices and uncanceled triangles of this component. Two separate
    // passes keep the reachable set independent of input face order.
    fn second_ring(
        &self,
        v: u32,
        neighbors: &mut [bool],
        b: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<(), Error> {
        work.add(self.live.len())?;
        let mut rim = b.filled(self.live.len(), false)?;
        work.add(self.cuts.len())?;
        for t in &self.cuts {
            if t.contains(&v) {
                for &u in t {
                    if u != v
                        && self.origin[u as usize] == Origin::Removed
                        && self.squared(v, u)? <= self.max2
                    {
                        rim[u as usize] = true;
                    }
                }
            }
        }
        work.add(self.cuts.len())?;
        for t in &self.cuts {
            for &mid in t {
                if !rim[mid as usize] {
                    continue;
                }
                for &u in t {
                    let i = u as usize;
                    if self.origin[i] == Origin::Retained
                        && self.source[i] == self.source[v as usize]
                        && self.squared(mid, u)? <= self.max2
                    {
                        neighbors[i] = true;
                    }
                }
            }
        }
        b.release(rim);
        Ok(())
    }

    fn insert<const FRAGMENTED: bool>(
        &mut self,
        v: u32,
        src: &[Face],
        b: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<(), Error> {
        if self.live[v as usize] != NONE {
            return Ok(());
        }
        if self.max2 == 0. {
            return Err(Error::InvalidTopology);
        }
        let canceled = self.source[v as usize] == NONE;
        if canceled && !self.allow_canceled_points {
            return Err(Error::InvalidTopology);
        }
        let isolated = if FRAGMENTED {
            work.add(self.isolated_count)?;
            self.cuts[..self.isolated_count]
                .iter()
                .any(|t| t.contains(&v))
        } else {
            false
        };
        // A canceled-only point has no reliable topology. Only consider
        // it on explicit request, anchored by two different live vertices
        // from the same surviving original component.
        work.add(self.live.len())?;
        let mut neighbors = b.filled(self.live.len(), false)?;
        let mut anchors = 0;
        let mut part = NONE;
        work.add(src.len())?;
        for (i, &t) in src.iter().enumerate() {
            if (canceled || self.canonical[i]) && t.contains(&v) {
                for u in t {
                    let j = u as usize;
                    if self.source[j] == NONE || self.live[j] == NONE || neighbors[j] {
                        continue;
                    }
                    if FRAGMENTED && !isolated && self.origin[j] != Origin::Retained {
                        continue;
                    }
                    if part != NONE && self.source[j] != part {
                        return Err(Error::InvalidTopology);
                    }
                    part = self.source[j];
                    neighbors[j] = true;
                    anchors += 1;
                }
            }
        }
        if canceled && anchors < 2 {
            return Err(Error::InvalidTopology);
        }
        if isolated {
            // A point recovered from this very island must never become
            // evidence for attaching a second point, possibly inside the
            // solid. Repeated requests for the same vertex returned above.
            if anchors != 0 {
                return Err(Error::InvalidTopology);
            }
            self.isolated_neighbors(v, src, &mut neighbors, work)?;
        }
        let beyond_cut = FRAGMENTED && !isolated && !canceled && anchors == 0;
        if beyond_cut {
            self.second_ring(v, &mut neighbors, b, work)?;
        }
        let required = if isolated {
            3
        } else {
            1 + usize::from(canceled || beyond_cut)
        };
        let mut best = None;
        let mut score = f64::INFINITY;
        for (i, &face) in self.faces.iter().enumerate() {
            work.add(1)?;
            if self.lost + self.cost(i) > self.allowance
                || (isolated && self.cost(i) == 0)
                || face.iter().filter(|&&u| neighbors[u as usize]).count() < required
            {
                continue;
            }
            let [u, w, x] = face;
            let lengths = [
                self.squared(v, u)?,
                self.squared(v, w)?,
                self.squared(v, x)?,
            ];
            let cost = lengths.iter().sum::<f64>();
            if cost >= score || lengths.iter().any(|&d| d > self.max2) {
                continue;
            }
            if isolated || beyond_cut {
                // A detached landmark must see the front of the target
                // face. Do not carve a recess through a back-facing wall.
                let point = |[x, y, z]: [f32; 3]| robust::Coord3D { x, y, z };
                let [a, b, c] = self.neighbor(face)?.points.map(point);
                if robust::orient3d(a, b, c, point(self.point(v)?)) >= 0. {
                    continue;
                }
            }
            let patch = [[u, w, v], [w, x, v], [x, u, v]];
            if self.accepts(&patch, [i, i], work)? {
                score = cost;
                best = Some((i, patch));
            }
        }
        b.release(neighbors);
        let (i, patch) = best.ok_or(Error::InvalidTopology)?;
        self.live[v as usize] = self.live[patch[0][0] as usize];
        let offset = self.grow(2, b, work)?;
        self.replace(i, patch[0]);
        self.faces[offset..].copy_from_slice(&patch[1..]);
        self.inserted += 1;
        Ok(())
    }

    fn finish(
        self,
        n: usize,
        before: LodQuality,
        centroid_max: f64,
        landmarks: Vec<u32>,
        b: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<(PreservedScan, usize), Error> {
        b.release(self.source);
        b.release(self.canonical);
        b.release(self.origin);
        b.release(self.cuts);
        b.release(self.live);
        let count = self.faces.len().checked_mul(3).ok_or(Error::SizeOverflow)?;
        let mut indices = b.reserved(count)?;
        let mut removed_faces = b.reserved(self.lost)?;
        work.add(n)?;
        work.add(count)?;
        let mut k = 0;
        for (i, &id) in self.original.iter().enumerate() {
            if id == NONE {
                continue;
            }
            removed_faces.extend(k..id);
            indices.extend_from_slice(&self.faces[i]);
            k = id + 1;
        }
        removed_faces.extend(k..n as u32);
        for (i, face) in self.faces.iter().enumerate() {
            if self.original.get(i).is_none_or(|&id| id == NONE) {
                indices.extend_from_slice(face);
            }
        }
        b.release(self.faces);
        b.release(self.original);
        Ok((
            PreservedScan {
                indices,
                removed_faces,
                landmarks,
                bridges: self.bridges,
                inserted_vertices: self.inserted,
                before,
                quality: before,
                centroid_max,
            },
            b.bytes(),
        ))
    }
}

// Compare two dot products without losing a small term between large
// ones. Each product of f32 operands is exact in f64. Grow a nonoverlapping
// expansion with TwoSum. All six products and residuals fit the f64 range.
fn compare_support(a: [f32; 3], b: [f32; 3], d: [f64; 3]) -> core::cmp::Ordering {
    let mut terms = [0.; 6];
    let mut n = 0;
    for i in 0..3 {
        for mut x in [f64::from(a[i]) * d[i], -f64::from(b[i]) * d[i]] {
            let mut len = 0;
            for k in 0..n {
                let y = terms[k];
                let sum = x + y;
                let v = sum - x;
                let tail = (x - (sum - v)) + (y - v);
                if tail != 0. {
                    terms[len] = tail;
                    len += 1;
                }
                x = sum;
            }
            terms[len] = x;
            n = len + 1;
        }
    }
    for &x in terms[..n].iter().rev() {
        if x > 0. {
            return core::cmp::Ordering::Greater;
        }
        if x < 0. {
            return core::cmp::Ordering::Less;
        }
    }
    core::cmp::Ordering::Equal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimmed_tip_needs_two_original_anchors_within_two_short_edges() {
        let run = |reverse: bool, middle: f32, tip: f32, chain: bool, fragments: bool| {
            let points = [
                [0., 0., 0.],
                [1., 0., 0.],
                [0., 1., 0.],
                [0., 0., -1.],
                [0.25, 0.25, tip],
                [middle, 0., 0.125],
                [0.25, 0.375, 0.125],
                [0.18, 0.17, 0.08],
                [0.26, 0.18, 0.08],
            ];
            let mut src = [
                [0, 1, 2],
                [0, 3, 1],
                [0, 2, 3],
                [1, 3, 2],
                [0, 1, 5],
                [5, 4, 6],
                [4, 7, 8],
            ];
            if reverse {
                src[4..].reverse();
            }
            let mesh = ReconstructedScan {
                indices: src[..4].as_flattened().to_vec(),
                removed_faces: Vec::from([4, 5, 6]),
                duplicate_faces: 0,
                isolated_triangles: 0,
                passes: 1,
                caps: Vec::new(),
            };
            let pos = Positions::from_packed(&points);
            let mut ws = Workspace::default();
            let mut work = ws.begin();
            let mut b = Budget::with_bytes(&mut ws, detail::bytes(&mesh)?);
            let mut s = Surface::new(
                &src,
                mesh,
                pos,
                ScanRepairOptions {
                    max_removed_faces: 5,
                    ..Default::default()
                },
                ScanConstraints {
                    max_edge_length: 1.,
                    ..Default::default()
                },
                &mut b,
                &mut work,
            )?;
            if !fragments {
                return s.insert::<false>(4, &src, &mut b, &mut work);
            }
            s.insert::<true>(4, &src, &mut b, &mut work)?;
            assert_eq!(s.faces.len(), 6);
            crate::closed::check_scan(s.faces.as_flattened(), pos, &mut b, &mut work)?;
            if chain {
                // 7 only touches the original rim through 4 and 5.
                s.insert::<true>(7, &src, &mut b, &mut work)?;
            }
            Ok(())
        };
        for reverse in [false, true] {
            assert_eq!(run(reverse, 0.5, 0.25, false, true), Ok(()));
            for (middle, tip, chain, fragments) in [
                (0.5, 0.25, false, false),
                (0.5, -0.25, false, true),
                (2., 0.25, false, true),
                (0., 0.25, false, true),
                (0.5, 0.25, true, true),
            ] {
                assert_eq!(
                    run(reverse, middle, tip, chain, fragments),
                    Err(Error::InvalidTopology)
                );
            }
        }
    }
}
