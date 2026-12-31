//! Explicitly bounded removal of damaged scan faces followed by checked closure.
use super::*;

mod detail;
mod fragment;
mod preserve;
pub use detail::{reconstruct_scan_with_detail, DetailedScan};
pub use preserve::{
    reconstruct_fragmented_scan, reconstruct_scan_preserving, PreservedScan, ScanConstraints,
};

/// Limits for [`reconstruct_scan`]. All openings are treated as defects.
/// The default allows no face removal and no caps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScanRepairOptions {
    /// Total source triangles that may disappear, including duplicate copies.
    pub max_removed_faces: usize,
    /// Number of original single-triangle components that may be dropped.
    /// Each also consumes one unit of the total face removal allowance.
    pub max_isolated_triangles: usize,
    /// Maximum rounds of trimming or clearing stranded triangles.
    pub max_passes: usize,
    /// Maximum edge count of each opening after trimming.
    pub max_hole_edges: usize,
    /// Maximum relative departure from the cap plane, as in [`close_scan_holes`].
    pub max_relative_deviation: f64,
}

/// Checked scan reconstruction using only input positions.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReconstructedScan {
    /// Surviving triangles in original order followed by the new caps.
    pub indices: Vec<u32>,
    /// Original zero-based face numbers removed, in ascending order.
    pub removed_faces: Vec<u32>,
    /// Number of removed faces from duplicate cancellation before trimming.
    pub duplicate_faces: usize,
    /// Original single-triangle components discarded with explicit permission.
    pub isolated_triangles: usize,
    /// Number of trimming or cleanup passes applied.
    pub passes: usize,
    /// Newly capped openings, in the order appended to `indices`.
    pub caps: Vec<HoleLoop>,
}

/// Reconstruct a scanned surface with overlapping face copies, non-manifold
/// edges or disconnected vertex fans. Requires `intersection-guard`.
///
/// This operation can **remove original faces**. Prefer [`close_scan_holes`]
/// for an intact open surface. Review the removal list and new caps before
/// using the result. Vertex indices stay valid. Remap surviving corner data
/// with the removal list and supply attributes for new cap corners.
///
/// Coincident index triples with opposite winding cancel in pairs. A nonzero
/// balance keeps the first face in the majority direction. Each pass removes
/// the faces incident to either endpoint of edges with more than two faces or
/// two faces in the same direction, and to vertices with disconnected face
/// fans. Once these defects are clear, a pass can trim folded fans at
/// interior or boundary vertices where triangles intersect beyond a
/// shared vertex or edge. Another pass can remove stranded triangles.
/// Components connected by shared indices must retain a face, except for original
/// single triangles allowed by `max_isolated_triangles`. A sheet attached at
/// just one vertex can disappear within that component. No vertices move.
/// The remaining simple holes are triangulated and the complete result
/// must pass the same closed-manifold and contact checks as
/// [`crate::simplify_closed_guarded`]. A cap may cover missing detail.
///
/// # Errors
/// Returns [`Error::InvalidTopology`] if a removal limit is exceeded, a
/// component would disappear or the result fails validation. See
/// [`close_scan_holes`] for numerical and resource errors. All passes share
/// the workspace limits. An error never returns a partially repaired mesh.
pub fn reconstruct_scan(
    indices: &[u32],
    positions: Positions<'_>,
    options: ScanRepairOptions,
    workspace: &mut Workspace,
) -> Result<ReconstructedScan, Error> {
    let mut work = workspace.begin();
    let result = reconstruct(
        indices,
        positions,
        options,
        &mut Budget::new(workspace),
        &mut work,
    );
    workspace.finish(&work);
    result
}

fn reconstruct(
    indices: &[u32],
    positions: Positions<'_>,
    opt: ScanRepairOptions,
    b: &mut Budget<'_>,
    work: &mut Work,
) -> Result<ReconstructedScan, Error> {
    if !(0.0..=1.0).contains(&opt.max_relative_deviation) {
        return Err(Error::InvalidParameter);
    }
    if indices.is_empty() || !indices.len().is_multiple_of(3) {
        return Err(Error::InvalidTopology);
    }
    let n = indices.len() / 3;
    u32::try_from(n).map_err(|_| Error::SizeOverflow)?;
    work.add(indices.len())?;
    for &v in indices {
        let p = positions.get(v as usize).ok_or(Error::IndexOutOfBounds)?;
        if !p.iter().all(|x| x.is_finite()) {
            return Err(Error::NumericalFailure);
        }
    }
    work.add(n)?;
    let mut keep = b.filled(n, false)?;
    cancel(indices, &mut keep, b, work)?;
    let mut current = b.reserved::<u32>(indices.len())?;
    collect(indices, &keep, &mut current, opt.max_removed_faces, work)?;
    let duplicate_faces = n - current.len() / 3;
    let mut checked_folds = false;
    let mut passes = 0;
    loop {
        let mut es = edges(&current, positions.len(), b, work)?;
        let mut bad = b.reserved(current.len().checked_mul(2).ok_or(Error::SizeOverflow)?)?;
        work.add(es.len())?;
        for group in groups(&es) {
            if group.len() > 2 || (group.len() == 2 && group[0].forward == group[1].forward) {
                bad.extend_from_slice(&group[0].key)
            }
        }
        mark_disconnected_fans(&es, &current, &mut bad, b, work)?;
        // An isolated triangle has no possible cap except a coincident
        // copy. Look after trimming or explicit opt-in, after resolving disconnected
        // fans. Then a flagged vertex can belong to just this one face.
        if (passes != 0 || opt.max_isolated_triangles != 0)
            && bad.is_empty()
            && passes < opt.max_passes
        {
            work.add(current.len() / 3)?;
            let mut exposed = b.filled(current.len() / 3, 0u8)?;
            work.add(es.len())?;
            for group in groups(&es) {
                if let [e] = group {
                    exposed[e.face as usize] += 1;
                }
            }
            work.add(exposed.len())?;
            for (i, &count) in exposed.iter().enumerate() {
                if count == 3 {
                    bad.push(current[3 * i]);
                }
            }
            b.release(exposed);
        }
        // Removing faces cannot introduce new overlaps among survivors.
        // Caps are handled separately by the final whole-mesh check.
        if bad.is_empty()
            && !checked_folds
            && passes < opt.max_passes
            && n - current.len() / 3 < opt.max_removed_faces
        {
            checked_folds = true;
            mark_folded_fans(&mut es, &current, positions, &mut bad, work)?;
        }
        b.release(es);
        if bad.is_empty() {
            b.release(bad);
            break;
        }
        if passes >= opt.max_passes {
            return Err(Error::InvalidTopology);
        }
        work.add(sort_work(bad.len())?)?;
        bad.sort_unstable();
        work.add(n)?;
        for (t, k) in indices.as_chunks::<3>().0.iter().zip(&mut keep) {
            if *k {
                work.add(3 * steps(bad.len()))?;
                *k = !t.iter().any(|v| bad.binary_search(v).is_ok());
            }
        }
        b.release(bad);
        collect(indices, &keep, &mut current, opt.max_removed_faces, work)?;
        passes += 1;
    }
    let isolated_triangles = if current.len() != indices.len() {
        preserve_components(
            indices,
            &keep,
            positions.len(),
            opt.max_isolated_triangles,
            b,
            work,
        )?
    } else {
        0
    };
    let mut removed_faces = b.reserved(n - current.len() / 3)?;
    work.add(n)?;
    for (i, &k) in keep.iter().enumerate() {
        if !k {
            removed_faces.push(i as u32)
        }
    }
    b.release(keep);
    let (indices, caps) = checked_caps(&current, positions, opt, b, work)?;
    Ok(ReconstructedScan {
        indices,
        removed_faces,
        duplicate_faces,
        isolated_triangles,
        passes,
        caps,
    })
}

fn checked_caps(
    current: &[u32],
    positions: Positions<'_>,
    opt: ScanRepairOptions,
    b: &mut Budget<'_>,
    work: &mut Work,
) -> Result<(Vec<u32>, Vec<HoleLoop>), Error> {
    // Prefer the existing projected closure. A rejected candidate must
    // release all scratch charges but retain work and peak byte usage.
    let bytes = b.bytes();
    let attempt = |spatial: bool, b: &mut Budget<'_>, work: &mut Work| {
        close(
            current,
            positions,
            opt,
            spatial,
            &mut Budget::with_bytes(b.ws, bytes),
            work,
        )
    };
    match attempt(false, b, work) {
        Err(Error::InvalidTopology) => attempt(true, b, work),
        other => other,
    }
}

fn close(
    current: &[u32],
    positions: Positions<'_>,
    opt: ScanRepairOptions,
    spatial: bool,
    b: &mut Budget<'_>,
    work: &mut Work,
) -> Result<(Vec<u32>, Vec<HoleLoop>), Error> {
    let (added, report) = fill_plan(
        current,
        positions,
        opt.max_hole_edges,
        opt.max_relative_deviation,
        spatial,
        b,
        work,
    )?;
    if !(report.too_large.is_empty() && report.non_simple.is_empty() && report.ambiguous.is_empty())
    {
        return Err(Error::InvalidTopology);
    }
    b.release(report.too_large);
    b.release(report.non_simple);
    b.release(report.ambiguous);
    let len = current
        .len()
        .checked_add(added.len())
        .ok_or(Error::SizeOverflow)?;
    work.add(len)?;
    let mut out = b.reserved(len)?;
    out.extend_from_slice(current);
    out.extend_from_slice(&added);
    b.release(added);
    crate::closed::check_scan(&out, positions, b, work)?;
    Ok((out, report.filled))
}

fn collect(
    indices: &[u32],
    keep: &[bool],
    out: &mut Vec<u32>,
    limit: usize,
    work: &mut Work,
) -> Result<(), Error> {
    work.add(indices.len())?;
    out.clear();
    for (face, &k) in indices.as_chunks::<3>().0.iter().zip(keep) {
        if k {
            out.extend_from_slice(face);
        }
    }
    if out.is_empty() || keep.len() - out.len() / 3 > limit {
        return Err(Error::InvalidTopology);
    }
    Ok(())
}

fn cancel(
    indices: &[u32],
    keep: &mut [bool],
    b: &mut Budget<'_>,
    work: &mut Work,
) -> Result<(), Error> {
    let mut records = b.reserved(keep.len())?;
    work.add(keep.len())?;
    for (i, &face) in indices.as_chunks::<3>().0.iter().enumerate() {
        let [a, b, c] = face;
        let mut key = face;
        key.sort_unstable();
        if key[0] == key[1] || key[1] == key[2] {
            return Err(Error::InvalidTopology);
        }
        let reverse = (a < b) ^ (b < c) ^ (c < a);
        records.push((key, reverse, i));
    }
    work.add(sort_work(records.len())?)?;
    records.sort_unstable();
    work.add(records.len())?;
    for group in records.chunk_by(|a, b| a.0 == b.0) {
        let count = group.iter().take_while(|r| !r.1).count();
        let other = group.len() - count;
        if count != other {
            keep[group[if count > other { 0 } else { count }].2] = true;
        }
    }
    b.release(records);
    Ok(())
}

// Mark each original connected component via its vertex representative.
// A tiny disconnected shell cannot be discarded just to pass closure.
fn preserve_components(
    indices: &[u32],
    keep: &[bool],
    n: usize,
    limit: usize,
    b: &mut Budget<'_>,
    work: &mut Work,
) -> Result<usize, Error> {
    work.add(n)?;
    let mut parent = b.reserved(n)?;
    parent.extend(0..n);
    work.add(n)?;
    let mut size = b.filled(n, 1usize)?;
    for t in indices.as_chunks::<3>().0 {
        for &v in &t[1..] {
            let mut l = fan_root(&mut parent, t[0] as usize, work)?;
            let mut r = fan_root(&mut parent, v as usize, work)?;
            if l != r {
                if size[l] < size[r] {
                    core::mem::swap(&mut l, &mut r)
                }
                parent[r] = l;
                size[l] += size[r];
            }
        }
    }
    work.add(keep.len())?;
    for (t, &k) in indices.as_chunks::<3>().0.iter().zip(keep) {
        if k {
            size[fan_root(&mut parent, t[0] as usize, work)?] = 0
        }
    }
    // A missing component is eligible only if it contained exactly one
    // input triangle. Any second face at the same root rejects the whole
    // reconstruction, including opposite-winding duplicates.
    let mut isolated = 0;
    for t in indices.as_chunks::<3>().0 {
        let root = fan_root(&mut parent, t[0] as usize, work)?;
        if size[root] != 0 {
            if size[root] != 3 || isolated >= limit {
                return Err(Error::InvalidTopology);
            }
            size[root] = usize::MAX;
            isolated += 1;
        }
    }
    b.release(parent);
    b.release(size);
    Ok(isolated)
}

// Limit candidate checks to source faces and earlier caps near this loop.
struct Neighbor {
    face: [u32; 3],
    points: [[f32; 3]; 3],
}

fn touches(points: &[[f32; 3]], lo: [f32; 3], hi: [f32; 3]) -> bool {
    (0..3).all(|d| points.iter().any(|p| p[d] >= lo[d]) && points.iter().any(|p| p[d] <= hi[d]))
}

fn clear(
    face: [u32; 3],
    points: [[f32; 3]; 3],
    neighbors: &[Neighbor],
    work: &mut Work,
) -> Result<bool, Error> {
    let lo = [0, 1, 2].map(|d| points[0][d].min(points[1][d]).min(points[2][d]));
    let hi = [0, 1, 2].map(|d| points[0][d].max(points[1][d]).max(points[2][d]));
    for other in neighbors {
        work.add(1)?;
        if !touches(&other.points, lo, hi) {
            continue;
        }
        // Keep shared vertex identity while using a six-point local buffer.
        let ids = [0, 1, 2].map(|i| {
            face.iter()
                .position(|v| *v == other.face[i])
                .unwrap_or(i + 3) as u32
        });
        let [a, b, c] = points;
        let [d, e, f] = other.points;
        if crate::closed::scan_overlap([0, 1, 2], ids, &[a, b, c, d, e, f]) {
            return Ok(false);
        }
    }
    Ok(true)
}

// A connected fan can still double back through itself. Each triangle
// contributes one outgoing edge at each corner, even away from the rim.
// Reuse the edge buffer as a sorted list of incident faces at each vertex.
fn mark_folded_fans(
    edges: &mut [Edge],
    indices: &[u32],
    positions: Positions<'_>,
    bad: &mut Vec<u32>,
    work: &mut Work,
) -> Result<(), Error> {
    work.add(sort_work(edges.len())?)?;
    edges.sort_unstable_by_key(|e| (directed(e)[0], e.face));
    let faces = indices.as_chunks::<3>().0;
    let triangle = |edge: &Edge| -> Result<Neighbor, Error> {
        let face = faces[edge.face as usize];
        let [a, b, c] = face.map(|v| positions.get(v as usize).ok_or(Error::IndexOutOfBounds));
        Ok(Neighbor {
            face,
            points: [a?, b?, c?],
        })
    };
    work.add(edges.len())?;
    'vertex: for fan in edges.chunk_by(|a, b| directed(a)[0] == directed(b)[0]) {
        let v = directed(&fan[0])[0];
        for (i, e) in fan.iter().enumerate() {
            work.add(1)?;
            let t = triangle(e)?;
            for other in &fan[..i] {
                if !clear(t.face, t.points, &[triangle(other)?], work)? {
                    bad.push(v);
                    continue 'vertex;
                }
            }
        }
    }
    Ok(())
}

// A simple space curve can cross itself in every coordinate projection.
// Minimize total 3D triangle area among triangulations of the ordered ring.
// Forbid diagonals already present in the surviving mesh. The contact guard
// still checks the chosen surface, since a minimum need not be embedded.
pub(super) fn cap(
    polygon: &[u32],
    positions: Positions<'_>,
    edges: &[Edge],
    source: &[u32],
    b: &mut Budget<'_>,
    added: &mut Vec<u32>,
    work: &mut Work,
) -> Result<LoopResult, Error> {
    let n = polygon.len();
    let cells = n.checked_mul(n).ok_or(Error::SizeOverflow)?;
    work.add(cells)?;
    let mut table = b.filled(cells, (f64::INFINITY, 0usize))?;
    work.add(n)?;
    let mut coords = b.reserved(n)?;
    for &v in polygon {
        coords.push(
            positions
                .get(v as usize)
                .ok_or(Error::IndexOutOfBounds)?
                .map(f64::from),
        );
    }
    work.add(6 * n)?;
    let lo = [0, 1, 2].map(|d| {
        coords
            .iter()
            .map(|p| p[d] as f32)
            .fold(f32::INFINITY, f32::min)
    });
    let hi = [0, 1, 2].map(|d| {
        coords
            .iter()
            .map(|p| p[d] as f32)
            .fold(f32::NEG_INFINITY, f32::max)
    });
    let nearby = |work: &mut Work, emit: &mut dyn FnMut(Neighbor)| -> Result<(), Error> {
        for &face in source
            .as_chunks::<3>()
            .0
            .iter()
            .chain(added.as_chunks::<3>().0)
        {
            work.add(3)?;
            let [a, b, c] = face.map(|v| positions.get(v as usize).ok_or(Error::IndexOutOfBounds));
            let points = [a?, b?, c?];
            if touches(&points, lo, hi) {
                emit(Neighbor { face, points })
            }
        }
        Ok(())
    };
    let mut count = 0;
    nearby(work, &mut |_| count += 1)?;
    let mut neighbors = b.reserved(count)?;
    nearby(work, &mut |t| neighbors.push(t))?;
    work.add(n - 1)?;
    for i in 0..n - 1 {
        table[i * n + i + 1].0 = 0.;
    }
    for span in 2..n {
        for i in 0..n - span {
            let j = i + span;
            if span != n - 1 {
                work.add(steps(edges.len()))?;
                let (u, v) = (polygon[i], polygon[j]);
                if edges
                    .binary_search_by_key(&[u.min(v), u.max(v)], |e| e.key)
                    .is_ok()
                {
                    continue;
                }
            }
            work.add(span - 1)?;
            let a = coords[i];
            let u = [0, 1, 2].map(|d| coords[j][d] - a[d]);
            let mut best = (f64::INFINITY, 0);
            for k in i + 1..j {
                let base = table[i * n + k].0 + table[k * n + j].0;
                if base >= best.0 {
                    continue;
                }
                let v = [0, 1, 2].map(|d| coords[k][d] - a[d]);
                let cross = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                let area = libm::sqrt(cross.into_iter().map(|x| x * x).sum());
                if area > 0.
                    && base + area < best.0
                    && clear(
                        [polygon[i], polygon[j], polygon[k]],
                        [i, j, k].map(|x| coords[x].map(|v| v as f32)),
                        &neighbors,
                        work,
                    )?
                {
                    best = (base + area, k)
                }
            }
            table[i * n + j] = best;
        }
    }
    b.release(neighbors);
    b.release(coords);
    let mut todo = b.reserved(n)?;
    todo.push((0, n - 1));
    let mut result = LoopResult::Filled;
    while let Some((i, j)) = todo.pop() {
        work.add(1)?;
        let (_, k) = table[i * n + j];
        if k <= i || k >= j {
            result = LoopResult::NonSimple;
            break;
        }
        added.extend_from_slice(&[polygon[i], polygon[j], polygon[k]]);
        if k + 1 < j {
            todo.push((k, j))
        }
        if i + 1 < k {
            todo.push((i, k))
        }
    }
    b.release(todo);
    b.release(table);
    Ok(result)
}
