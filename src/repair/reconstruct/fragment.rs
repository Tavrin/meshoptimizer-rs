//! Contact removal and boundary stitching for fragmented scans.
use super::*;
use crate::{lod_quality, LodQualityMesh, LodQualityOptions};

type Face = [u32; 3];

pub(super) fn fit(
    indices: &[u32],
    positions: Positions<'_>,
    opt: ScanRepairOptions,
    sampling: &LodQualityOptions,
    limits: ScanConstraints<'_>,
    ws: &mut Workspace,
    work: &mut Work,
) -> Result<DetailedScan, Error> {
    // The ordinary reconstruction validated indices, positions, options and
    // sampling before rejecting this nonempty triangle list on topology.
    if opt.max_passes == 0 || opt.max_hole_edges < 3 || limits.max_edge_length <= 0. {
        return Err(Error::InvalidTopology);
    }
    let b = &mut Budget::new(ws);
    let n = indices.len() / 3;
    work.add(n)?;
    let mut keep = b.filled(n, false)?;
    cancel(indices, &mut keep, b, work)?;
    work.add(n)?;
    let duplicate_faces = keep.iter().filter(|&&k| !k).count();
    let mut current = b.reserved(indices.len())?;
    // Cut both sides of crossings. Leaving a pierced triangle as a boundary
    // frequently blocks every possible diagonal across the other side.
    work.add(n)?;
    let mut cut = b.filled(n, false)?;
    crate::closed::scan_contact_pairs(indices, positions, &keep, b, work, |i, j| {
        cut[i] = true;
        cut[j] = true;
    })?;
    let mut pass = 0;
    let mut map = b.reserved(n)?;
    let max2 = limits.max_edge_length * limits.max_edge_length;
    let mesh = loop {
        if pass >= opt.max_passes {
            return Err(Error::InvalidTopology);
        }
        pass += 1;
        work.add(n)?;
        for (k, &remove) in keep.iter_mut().zip(&cut) {
            *k &= !remove;
        }
        collect(indices, &keep, &mut current, opt.max_removed_faces, work)?;
        map.clear();
        work.add(n)?;
        map.extend((0..n).filter(|&i| keep[i]));
        // A cut can leave unrelated fans at a point. Keep the largest;
        // resolve equal sizes by their last surviving input corner.
        let es = edges(&current, positions.len(), b, work)?;
        let fans = fan_labels(&es, &current, b, work)?;
        b.release(es);
        work.add(fans.len())?;
        work.add(n)?;
        cut.fill(false);
        for star in fans.chunk_by(|x, y| x.0 == y.0) {
            work.add(star.len())?;
            let mut best = (0, 0, 0);
            for fan in star.chunk_by(|x, y| x.1 == y.1) {
                best = best.max((fan.len(), fan[fan.len() - 1].2, fan[0].1));
            }
            work.add(star.len())?;
            for &(_, label, corner) in star {
                if label != best.2 {
                    cut[map[corner / 3]] = true;
                }
            }
        }
        b.release(fans);
        work.add(n)?;
        for (k, &remove) in keep.iter_mut().zip(&cut) {
            *k &= !remove;
        }
        collect(indices, &keep, &mut current, opt.max_removed_faces, work)?;
        map.clear();
        work.add(n)?;
        map.extend((0..n).filter(|&i| keep[i]));
        let isolated_triangles = preserve_components(
            indices,
            &keep,
            positions.len(),
            opt.max_isolated_triangles,
            b,
            work,
        )?;
        let held = b.bytes();
        let mut scratch = Budget::with_bytes(b.ws, held);
        let Some(out) = stitch(
            &current,
            positions,
            opt,
            max2,
            (&map, &mut cut),
            &mut scratch,
            work,
        )?
        else {
            continue;
        };
        let mut removed_faces = scratch.reserved(n - current.len() / 3)?;
        work.add(n)?;
        for (i, &survives) in keep.iter().enumerate() {
            if !survives {
                removed_faces.push(i as u32);
            }
        }
        break ReconstructedScan {
            indices: out,
            removed_faces,
            duplicate_faces,
            isolated_triangles,
            passes: pass,
            caps: Vec::new(),
        };
    };
    b.release(cut);
    b.release(current);
    b.release(map);
    b.release(keep);
    let (quality, centroid_max) = lod_quality::measure_impl::<u32, true>(
        LodQualityMesh::new(indices, positions).into(),
        LodQualityMesh::new(&mesh.indices, positions).into(),
        sampling,
        &mut Budget::with_bytes(ws, detail::bytes(&mesh)?),
        work,
    )?;
    Ok(DetailedScan {
        mesh,
        restored_faces: 0,
        baseline: quality,
        quality,
        baseline_centroid_max: centroid_max,
        centroid_max,
    })
}

fn neighbor(positions: Positions<'_>, face: Face) -> Result<Neighbor, Error> {
    let [a, b, c] = face.map(|v| positions.get(v as usize).ok_or(Error::IndexOutOfBounds));
    Ok(Neighbor {
        face,
        points: [a?, b?, c?],
    })
}

fn squared(pos: Positions<'_>, u: u32, v: u32) -> Result<f64, Error> {
    let a = pos
        .get(u as usize)
        .ok_or(Error::IndexOutOfBounds)?
        .map(f64::from);
    let b = pos
        .get(v as usize)
        .ok_or(Error::IndexOutOfBounds)?
        .map(f64::from);
    Ok((0..3).map(|i| (a[i] - b[i]) * (a[i] - b[i])).sum())
}

// Each bridge joins two *open* surfaces by reversing a pair of boundary
// edges. No edge joining previously connected regions can introduce a handle.
fn join(
    current: &[u32],
    opt: ScanRepairOptions,
    pos: Positions<'_>,
    max2: f64,
    b: &mut Budget<'_>,
    work: &mut Work,
) -> Result<Vec<u32>, Error> {
    let es = edges(current, pos.len(), b, work)?;
    let mut rim = b.reserved(es.len())?;
    work.add(sort_work(es.len())?)?;
    for group in groups(&es) {
        match group {
            [edge] => rim.push(directed(edge)),
            [a, b] if a.forward != b.forward => (),
            _ => return Err(Error::InvalidTopology),
        }
    }
    b.release(es);
    // Enforce the caller's limit on every opening after trimming and
    // before merging rims. A bridge does not add to the total rim length.
    work.add(pos.len())?;
    let mut next = b.filled(pos.len(), NONE)?;
    work.add(rim.len())?;
    for &[u, v] in &rim {
        if next[u as usize] != NONE {
            return Err(Error::InvalidTopology);
        }
        next[u as usize] = v;
    }
    let mut ring = b.reserved(rim.len())?;
    let mut active = b.reserved(rim.len())?;
    let mut projected = b.reserved(rim.len())?;
    work.add(next.len())?;
    for u in 0..next.len() {
        if next[u] == NONE {
            continue;
        }
        let mut at = u;
        ring.clear();
        while next[at] != NONE {
            work.add(1)?;
            ring.push(at as u32);
            at = core::mem::replace(&mut next[at], NONE) as usize;
        }
        if ring.len() > opt.max_hole_edges
            || at != u
            || check_rim(
                &ring,
                pos,
                opt.max_relative_deviation,
                (&mut projected, &mut active),
                true,
                work,
            )?
            .is_err()
        {
            return Err(Error::InvalidTopology);
        }
    }
    b.release(ring);
    b.release(active);
    b.release(projected);
    b.release(next);
    work.add(pos.len())?;
    let mut part = b.reserved(pos.len())?;
    part.extend(0..pos.len());
    let mut triangles = b.reserved(
        (current.len() / 3)
            .checked_add(rim.len())
            .ok_or(Error::SizeOverflow)?,
    )?;
    for &face in current.as_chunks::<3>().0 {
        work.add(1)?;
        triangles.push(neighbor(pos, face)?);
        for &v in &face[1..] {
            let a = fan_root(&mut part, face[0] as usize, work)?;
            let c = fan_root(&mut part, v as usize, work)?;
            part[c] = a;
        }
    }
    work.add(pos.len())?;
    for i in 0..part.len() {
        part[i] = fan_root(&mut part, i, work)?;
    }
    loop {
        let mut best = None;
        let mut score = f64::INFINITY;
        work.add(rim.len())?;
        for (i, &[a, c]) in rim.iter().enumerate() {
            work.add(rim.len())?;
            for (j, &[x, y]) in rim.iter().enumerate() {
                if part[a as usize] == part[x as usize] {
                    continue;
                }
                let lengths = [
                    squared(pos, a, y)?,
                    squared(pos, c, x)?,
                    squared(pos, c, y)?,
                ];
                let cost = lengths.iter().sum::<f64>();
                if cost >= score || lengths.iter().any(|&v| v > max2) {
                    continue;
                }
                let f = neighbor(pos, [c, a, y])?;
                let g = neighbor(pos, [c, y, x])?;
                if clear(f.face, f.points, &triangles, work)?
                    && clear(g.face, g.points, &triangles, work)?
                    && clear(f.face, f.points, core::slice::from_ref(&g), work)?
                {
                    score = cost;
                    best = Some((i, j, f, g));
                }
            }
        }
        let Some((i, j, f, g)) = best else { break };
        let old = part[rim[i][0] as usize];
        let new = part[rim[j][0] as usize];
        work.add(part.len())?;
        for p in &mut part {
            if *p == old {
                *p = new;
            }
        }
        rim.swap_remove(i.max(j));
        rim.swap_remove(i.min(j));
        triangles.push(f);
        triangles.push(g);
    }
    b.release(part);
    b.release(rim);
    let count = triangles.len().checked_mul(3).ok_or(Error::SizeOverflow)?;
    work.add(count)?;
    let mut out = b.reserved(count)?;
    for t in &triangles {
        out.extend_from_slice(&t.face);
    }
    b.release(triangles);
    Ok(out)
}

fn stitch(
    current: &[u32],
    pos: Positions<'_>,
    opt: ScanRepairOptions,
    max2: f64,
    (map, cut): (&[usize], &mut [bool]),
    b: &mut Budget<'_>,
    work: &mut Work,
) -> Result<Option<Vec<u32>>, Error> {
    let base = join(current, opt, pos, max2, b, work)?;
    let es = edges(&base, pos.len(), b, work)?;
    work.add(pos.len())?;
    let mut next = b.filled(pos.len(), NONE)?;
    work.add(sort_work(es.len())?)?;
    let mut count = 0usize;
    for group in groups(&es) {
        if let [edge] = group {
            let [u, v] = directed(edge);
            if next[u as usize] != NONE {
                return Ok(None);
            }
            next[u as usize] = v;
            count += 1;
        }
    }
    let mut ring = b.reserved(count)?;
    let mut rims = b.reserved(count)?;
    let mut polygons = b.reserved(count / 3)?;
    let mut projected = b.reserved(count)?;
    let mut active = b.reserved(count)?;
    let capacity = count
        .checked_mul(3)
        .and_then(|k| k.checked_add(base.len()))
        .ok_or(Error::SizeOverflow)?;
    let mut out = b.reserved(capacity)?;
    work.add(base.len())?;
    out.extend_from_slice(&base);
    let tris = crate::closed::ScanSurface::new(&base, pos, b, work)?;
    let mut seams = b.reserved(
        count
            .checked_add((base.len() - current.len()) / 3)
            .ok_or(Error::SizeOverflow)?,
    )?;
    work.add(base.len() - current.len())?;
    for &face in base[current.len()..].as_chunks::<3>().0 {
        seams.push(neighbor(pos, face)?);
    }
    work.add(next.len())?;
    for k in 0..next.len() {
        if next[k] == NONE {
            continue;
        }
        let mut at = k;
        ring.clear();
        while next[at] != NONE {
            work.add(1)?;
            ring.push(at as u32);
            at = core::mem::replace(&mut next[at], NONE) as usize;
        }
        if at != k || ring.len() < 3 {
            return Err(Error::InvalidTopology);
        }
        // An open seam may consume more than the first pair of triangles.
        // Extend it along the two rims, taking the shortest clear diagonal
        // first, until the remaining cap fits the original hole allowance.
        while ring.len() > opt.max_hole_edges {
            let n = ring.len();
            let mut best = None;
            let mut cost = f64::INFINITY;
            work.add(n)?;
            for i in 0..n {
                let (u, v, w) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
                let len = squared(pos, u, w)?;
                if len > max2 || len >= cost {
                    continue;
                }
                work.add(seams.len())?;
                if !seams
                    .iter()
                    .any(|t| t.face.contains(&v) && (t.face.contains(&u) || t.face.contains(&w)))
                {
                    continue;
                }
                work.add(steps(es.len()))?;
                if es
                    .binary_search_by_key(&[u.min(w), u.max(w)], |e| e.key)
                    .is_ok()
                {
                    continue;
                }
                let tri = neighbor(pos, [w, v, u])?;
                if !tris.overlaps(tri.face, work)? && clear(tri.face, tri.points, &seams, work)? {
                    best = Some((i, tri));
                    cost = len;
                }
            }
            let (i, t) = best.ok_or(Error::InvalidTopology)?;
            work.add(n)?;
            ring.remove(i);
            out.extend_from_slice(&t.face);
            seams.push(t);
        }
        if check_rim(
            &ring,
            pos,
            opt.max_relative_deviation,
            (&mut projected, &mut active),
            true,
            work,
        )?
        .is_err()
        {
            return Err(Error::InvalidTopology);
        }
        work.add(ring.len())?;
        let begin = rims.len();
        rims.extend_from_slice(&ring);
        polygons.push(begin..rims.len());
    }
    b.release(active);
    b.release(projected);
    b.release(ring);
    b.release(next);
    let joined = out.len();
    let mut rejected = b.reserved::<Face>(count)?;
    // Triangulations can intersect one another despite being clear of
    // every retained face. When there is no further source cut to make,
    // retry with the offending cap triangles excluded. No new trim pass
    // or extra removal allowance is introduced by this local search.
    for _ in 0..4 {
        out.truncate(joined);
        let constraints = PatchConstraints {
            tris: &tris,
            es: &es,
            seams: &seams,
            rejected: &rejected,
        };
        work.add(polygons.len())?;
        for range in &polygons {
            patch(
                &rims[range.clone()],
                pos,
                max2,
                &constraints,
                &mut out,
                b,
                work,
            )?;
        }
        let count = out.len() / 3;
        work.add(out.len())?;
        let mut marked = b.filled(count, false)?;
        let all = b.filled(count, true)?;
        crate::closed::scan_contact_pairs(&out, pos, &all, b, work, |i, j| {
            marked[i] = true;
            marked[j] = true;
        })?;
        b.release(all);
        work.add(count)?;
        if !marked.contains(&true) {
            crate::closed::check_scan(&out, pos, b, work)?;
            return Ok(Some(out));
        }
        let es = edges(&out, pos.len(), b, work)?;
        work.add(sort_work(es.len())?)?;
        for group in groups(&es) {
            if group.iter().any(|e| marked[e.face as usize]) {
                for e in group {
                    if let Some(&id) = map.get(e.face as usize) {
                        cut[id] = true;
                    }
                }
            }
        }
        b.release(es);
        work.add(map.len())?;
        if map.iter().any(|&i| cut[i]) {
            return Ok(None);
        }
        let before = rejected.len();
        work.add(count)?;
        let extra = marked[joined / 3..].iter().filter(|&&m| m).count();
        if extra == 0 {
            return Err(Error::InvalidTopology);
        }
        let after = before.checked_add(extra).ok_or(Error::SizeOverflow)?;
        work.add(after)?;
        b.reuse(&mut rejected, after, [0; 3])?;
        let mut j = before;
        work.add(count)?;
        for (i, &hit) in marked.iter().enumerate().skip(joined / 3) {
            if hit {
                rejected[j] = out.as_chunks::<3>().0[i];
                j += 1;
            }
        }
        work.add(sort_work(rejected.len())?)?;
        rejected.sort_unstable();
        b.release(marked);
    }
    Err(Error::InvalidTopology)
}

struct PatchConstraints<'a, 'p> {
    tris: &'a crate::closed::ScanSurface<'p>,
    es: &'a [Edge],
    seams: &'a [Neighbor],
    rejected: &'a [Face],
}

// Rank triangulations by the number of source conflicts, then total
// squared chord length. A nonzero minimum is only a guide for the next
// trimming pass and cannot authorize a contact.
fn patch(
    ring: &[u32],
    pos: Positions<'_>,
    max2: f64,
    constraints: &PatchConstraints<'_, '_>,
    out: &mut Vec<u32>,
    b: &mut Budget<'_>,
    work: &mut Work,
) -> Result<(), Error> {
    let PatchConstraints {
        tris,
        es,
        seams,
        rejected,
    } = constraints;
    let n = ring.len();
    let cells = n.checked_mul(n).ok_or(Error::SizeOverflow)?;
    work.add(cells)?;
    let mut table = b.filled(cells, (usize::MAX, 0f64, 0usize))?;
    work.add(n - 1)?;
    for i in 0..n - 1 {
        table[i * n + i + 1] = (0, 0., 0);
    }
    for span in 2..n {
        for i in 0..n - span {
            let j = i + span;
            let (a, c) = (ring[i], ring[j]);
            work.add(steps(es.len()))?;
            let len = squared(pos, a, c)?;
            if span != n - 1
                && (len > max2
                    || es
                        .binary_search_by_key(&[a.min(c), a.max(c)], |e| e.key)
                        .is_ok())
            {
                continue;
            }
            let mut best = (usize::MAX, 0., 0usize);
            work.add(span - 1)?;
            for k in i + 1..j {
                let (l, x, _) = table[i * n + k];
                let (r, y, _) = table[k * n + j];
                if l == usize::MAX || r == usize::MAX {
                    continue;
                }
                let mut score = (l + r, x + y + len, k);
                if score >= best {
                    continue;
                }
                let t = neighbor(pos, [a, c, ring[k]])?;
                work.add(steps(rejected.len()))?;
                if rejected.binary_search(&t.face).is_ok() {
                    continue;
                }
                if tris.overlaps(t.face, work)? || !clear(t.face, t.points, seams, work)? {
                    score.0 += 1;
                }
                if score < best {
                    best = score;
                }
            }
            table[i * n + j] = best;
        }
    }
    let mut todo = b.reserved(n)?;
    todo.push((0, n - 1));
    while let Some((i, j)) = todo.pop() {
        work.add(1)?;
        let k = table[i * n + j].2;
        if k <= i || k >= j {
            return Err(Error::InvalidTopology);
        }
        out.extend_from_slice(&[ring[i], ring[j], ring[k]]);
        if k > i + 1 {
            todo.push((i, k));
        }
        if j > k + 1 {
            todo.push((k, j));
        }
    }
    b.release(todo);
    b.release(table);
    Ok(())
}
