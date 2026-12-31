//! Restore whole source faces before filling a trimmed opening.
use super::*;
use crate::{lod_quality, LodQuality, LodQualityMesh, LodQualityOptions};

/// A checked reconstruction and its distances to the original input.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DetailedScan {
    /// Chosen mesh, including the final list of removed original faces.
    pub mesh: ReconstructedScan,
    /// Number of original faces recovered after the initial trimming passes.
    pub restored_faces: usize,
    /// Distances measured for the initial [reconstruction](reconstruct_scan).
    pub baseline: LodQuality,
    /// Distances for the chosen output, measured against the same source.
    pub quality: LodQuality,
    /// Largest distance from a face centroid to the opposite surface
    /// in either direction before original triangles were restored.
    pub baseline_centroid_max: f64,
    /// The same additional centroid check after selecting the output.
    pub centroid_max: f64,
}

impl DetailedScan {
    /// Largest observed distance across both the ordinary samples and
    /// the extra face centroids, in the same units as the positions.
    pub fn sampled_max(&self) -> f64 {
        self.quality.symmetric.max.max(self.centroid_max)
    }
}

/// Recover original scan detail while closing non-manifold input.
///
/// Starts with [`reconstruct_scan`]. Around openings left by trimming, tries
/// reattaching original triangles in both input orders, then closing the
/// remaining holes. Keeps a candidate only after full topology and contact
/// validation and a comparison with [`crate::measure_lod_quality`]. Neither
/// directed sampled maximum nor the symmetric RMS may increase. The maximum
/// over all source and output face centroids must also hold or improve.
/// Ties favor more surviving source faces. The removal allowance applies
/// before recovery.
///
/// All distances are in input units. Use a positive `samples_per_unit_area`
/// to sample triangle interiors beyond the extra centroids. Check
/// [`DetailedScan::sampled_max`] against your tolerance. Sampling can miss
/// detail and does not certify continuous error.
/// Source faces are returned in input order. Supply attributes for the cap
/// triangles after them as for [`reconstruct_scan`].
///
/// # Errors
/// Returns the errors of [`reconstruct_scan`] or [`crate::measure_lod_quality`].
/// Negative or nonfinite sampling density returns [`Error::InvalidParameter`].
/// All trials share the same workspace limits. Only an invalid alternative
/// topology is skipped. Resource errors abort the entire operation.
pub fn reconstruct_scan_with_detail(
    indices: &[u32],
    positions: Positions<'_>,
    options: ScanRepairOptions,
    sampling: &LodQualityOptions,
    workspace: &mut Workspace,
) -> Result<DetailedScan, Error> {
    let mut work = workspace.begin();
    let result = fit(indices, positions, options, sampling, workspace, &mut work);
    workspace.finish(&work);
    result
}

pub(super) fn bytes(mesh: &ReconstructedScan) -> Result<usize, Error> {
    let a = checked_bytes(mesh.indices.capacity(), size_of::<u32>())?;
    let b = checked_bytes(mesh.removed_faces.capacity(), size_of::<u32>())?;
    let c = checked_bytes(mesh.caps.capacity(), size_of::<HoleLoop>())?;
    a.checked_add(b)
        .and_then(|n| n.checked_add(c))
        .ok_or(Error::SizeOverflow)
}

pub(super) fn fit(
    indices: &[u32],
    positions: Positions<'_>,
    opt: ScanRepairOptions,
    sampling: &LodQualityOptions,
    workspace: &mut Workspace,
    work: &mut Work,
) -> Result<DetailedScan, Error> {
    if !sampling.samples_per_unit_area.is_finite() || sampling.samples_per_unit_area < 0. {
        return Err(Error::InvalidParameter);
    }
    let base = reconstruct(indices, positions, opt, &mut Budget::new(workspace), work)?;
    let base_bytes = bytes(&base)?;
    let measure = |mesh: &ReconstructedScan, held, ws: &mut Workspace, work: &mut Work| {
        lod_quality::measure_impl::<u32, true>(
            LodQualityMesh::new(indices, positions).into(),
            LodQualityMesh::new(&mesh.indices, positions).into(),
            sampling,
            &mut Budget::with_bytes(ws, held),
            work,
        )
    };
    let (baseline, baseline_centroid_max) = measure(&base, base_bytes, workspace, work)?;
    let mut quality = baseline;
    let mut centroid_max = baseline_centroid_max;
    let mut best = None;
    let mut restored_faces = 0;
    if !base.caps.is_empty()
        && base.removed_faces.len() > base.duplicate_faces + base.isolated_triangles
    {
        for reverse in [false, true] {
            // The baseline and any accepted trial stay live during the next
            // attempt. Scratch from a rejected trial is released, work is not.
            let held = match &best {
                None => base_bytes,
                Some(mesh) => base_bytes
                    .checked_add(bytes(mesh)?)
                    .ok_or(Error::SizeOverflow)?,
            };
            let trial = restore(
                indices,
                positions,
                opt,
                &base,
                reverse,
                &mut Budget::with_bytes(workspace, held),
                work,
            );
            let mesh = match trial {
                Ok(Some(mesh)) => mesh,
                Ok(None) | Err(Error::InvalidTopology) => continue,
                Err(e) => return Err(e),
            };
            let kept = base.removed_faces.len() - mesh.removed_faces.len();
            let held = held.checked_add(bytes(&mesh)?).ok_or(Error::SizeOverflow)?;
            let (q, centers) = measure(&mesh, held, workspace, work)?;
            if q.source_to_level.max <= baseline.source_to_level.max
                && q.level_to_source.max <= baseline.level_to_source.max
                && q.symmetric.rms <= baseline.symmetric.rms
                && centers <= baseline_centroid_max
                && (
                    q.symmetric.max.max(centers),
                    q.symmetric.rms,
                    core::cmp::Reverse(kept),
                ) < (
                    quality.symmetric.max.max(centroid_max),
                    quality.symmetric.rms,
                    core::cmp::Reverse(restored_faces),
                )
            {
                quality = q;
                centroid_max = centers;
                restored_faces = kept;
                best = Some(mesh);
            }
        }
    }
    Ok(DetailedScan {
        mesh: best.unwrap_or(base),
        restored_faces,
        baseline,
        quality,
        baseline_centroid_max,
        centroid_max,
    })
}

fn restore(
    indices: &[u32],
    positions: Positions<'_>,
    opt: ScanRepairOptions,
    base: &ReconstructedScan,
    reverse: bool,
    b: &mut Budget<'_>,
    work: &mut Work,
) -> Result<Option<ReconstructedScan>, Error> {
    let n = indices.len() / 3;
    work.add(n)?;
    let mut keep = b.filled(n, false)?;
    cancel(indices, &mut keep, b, work)?;
    let mut candidates = b.reserved(base.removed_faces.len())?;
    work.add(base.removed_faces.len())?;
    for &id in &base.removed_faces {
        let i = id as usize;
        if keep[i] {
            candidates.push(i);
            keep[i] = false;
        }
    }
    if reverse {
        work.add(candidates.len())?;
        candidates.reverse();
    }
    // Each newly attached face can enlarge a boundary by at most one
    // edge. Every surviving opening contributes edges - 2 cap triangles.
    let mut start = (n - base.removed_faces.len()) * 3;
    let bound = (base.indices.len() - start)
        .checked_add(candidates.len() * 3)
        .ok_or(Error::SizeOverflow)?;
    let capacity = indices
        .len()
        .checked_add(bound)
        .ok_or(Error::SizeOverflow)?;
    let mut current = b.reserved(capacity)?;
    let mut added = b.reserved(bound)?;
    let mut caps = b.reserved(base.caps.len())?;
    let mut proposed = b.reserved(candidates.len())?;
    work.add(positions.len())?;
    let mut used = b.filled(positions.len(), false)?;
    work.add(positions.len())?;
    let mut next = b.filled(positions.len(), NONE)?;
    let mut recovered = 0;
    for &opening in &base.caps {
        work.add(1)?;
        let end = start + (opening.edges - 2) * 3;
        let old = &base.indices[start..end];
        start = end;
        // The reversed border of the old cap is the exposed source rim.
        // Leave every other opening sealed, including those still to come.
        work.add(next.len())?;
        next.fill(NONE);
        let es = edges(old, positions.len(), b, work)?;
        work.add(es.len())?;
        for group in groups(&es) {
            if let [e] = group {
                let [u, v] = directed(e);
                next[v as usize] = u;
            }
        }
        b.release(es);
        let pending = &base.indices[end..];
        collect(indices, &keep, &mut current, opt.max_removed_faces, work)?;
        work.add(added.len() + pending.len())?;
        current.extend_from_slice(&added);
        current.extend_from_slice(pending);
        work.add(used.len())?;
        used.fill(false);
        work.add(current.len())?;
        for &v in &current {
            used[v as usize] = true;
        }
        let offset = current.len();
        proposed.clear();
        let mut rim = Rim {
            next: &mut next,
            used: &mut used,
            proposed: &mut proposed,
        };
        rim.grow(
            indices,
            positions,
            &candidates,
            &mut keep,
            &mut current,
            work,
        )?;
        // A whole patch may not admit a cap. Retry successively shorter
        // prefixes in attachment order, then retain the original checked
        // cap for this opening. Never suppress budget or numeric errors.
        let mut k = proposed.len();
        loop {
            if k == 0 {
                work.add(old.len())?;
                added.extend_from_slice(old);
                caps.push(opening);
                break;
            }
            let prefix = &current[..offset + k * 3];
            match checked_caps(prefix, positions, opt, b, work) {
                Ok((closed, loops)) => {
                    let tail = &closed[prefix.len()..];
                    if loops.len() > 1 || added.len() + tail.len() > bound {
                        return Err(Error::InvalidTopology);
                    }
                    work.add(tail.len())?;
                    added.extend_from_slice(tail);
                    caps.extend_from_slice(&loops);
                    recovered += k;
                    break;
                }
                Err(Error::InvalidTopology) => k /= 2,
                Err(e) => return Err(e),
            }
        }
        work.add(proposed.len() - k)?;
        for &id in &proposed[k..] {
            keep[id] = false;
        }
    }
    if recovered == 0 {
        return Ok(None);
    }
    b.release(next);
    b.release(used);
    b.release(proposed);
    b.release(candidates);
    // Rebuild in source order so the public face and corner mapping holds.
    collect(indices, &keep, &mut current, opt.max_removed_faces, work)?;
    let mut removed_faces = b.reserved(n - current.len() / 3)?;
    work.add(base.removed_faces.len())?;
    for &id in &base.removed_faces {
        if !keep[id as usize] {
            removed_faces.push(id);
        }
    }
    b.release(keep);
    work.add(added.len())?;
    current.extend_from_slice(&added);
    b.release(added);
    crate::closed::check_scan(&current, positions, b, work)?;
    Ok(Some(ReconstructedScan {
        indices: current,
        removed_faces,
        caps,
        passes: base.passes,
        duplicate_faces: base.duplicate_faces,
        isolated_triangles: base.isolated_triangles,
    }))
}

struct Rim<'a> {
    next: &'a mut [u32],
    used: &'a mut [bool],
    proposed: &'a mut Vec<usize>,
}

impl Rim<'_> {
    fn grow(
        &mut self,
        indices: &[u32],
        positions: Positions<'_>,
        candidates: &[usize],
        keep: &mut [bool],
        current: &mut Vec<u32>,
        work: &mut Work,
    ) -> Result<(), Error> {
        let Self {
            next,
            used,
            proposed,
        } = self;
        let faces = indices.as_chunks::<3>().0;
        loop {
            let before = current.len();
            for &i in candidates {
                work.add(1)?;
                if keep[i] {
                    continue;
                }
                let face = faces[i];
                let [a, b, c] = face;
                let sides = [[a, b], [b, c], [c, a]];
                let attached = sides.map(|[u, v]| next[v as usize] == u);
                // Glue only along a connected path of reversed boundary edges.
                // A third vertex already elsewhere on the rim would pinch it.
                if !attached.contains(&true)
                    || (0..3)
                        .any(|j| used[face[j] as usize] && !attached[j] && !attached[(j + 2) % 3])
                    || !fits(face, current, positions, work)?
                {
                    continue;
                }
                for (j, &[_, v]) in sides.iter().enumerate() {
                    if attached[j] {
                        next[v as usize] = NONE;
                    }
                }
                for (j, &[u, v]) in sides.iter().enumerate() {
                    if !attached[j] {
                        next[u as usize] = v;
                    }
                    used[u as usize] = true;
                }
                keep[i] = true;
                proposed.push(i);
                current.extend_from_slice(&face);
            }
            if before == current.len() {
                break;
            }
        }
        Ok(())
    }
}

// A chord through a surviving patch may already belong to two faces.
// In that case at least one uses our direction. Also reject contact
// beyond the shared simplex, including contact with an earlier addition.
fn fits(
    face: [u32; 3],
    current: &[u32],
    positions: Positions<'_>,
    work: &mut Work,
) -> Result<bool, Error> {
    let points = |t: [u32; 3]| -> Result<[[f32; 3]; 3], Error> {
        let [a, b, c] = t.map(|i| positions.get(i as usize).ok_or(Error::IndexOutOfBounds));
        Ok([a?, b?, c?])
    };
    let p = points(face)?;
    for &other in current.as_chunks::<3>().0 {
        work.add(1)?;
        if (0..3)
            .any(|i| (0..3).any(|j| face[i] == other[j] && face[(i + 1) % 3] == other[(j + 1) % 3]))
            || !clear(
                face,
                p,
                &[Neighbor {
                    face: other,
                    points: points(other)?,
                }],
                work,
            )?
        {
            return Ok(false);
        }
    }
    Ok(true)
}
