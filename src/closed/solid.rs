//! Extra manufacturing constraints for the contact guard.
use super::{delta, dot, normal, Budget, Error, Point, Vec, Vector, Work};

/// Optional constraints for [`simplify_solid`](super::simplify_solid).
/// All defaults reproduce the strict intersection guard.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SolidOptions<'a> {
    /// Sum of absolute local volume changes allowed per connected
    /// shell, divided by its original absolute volume. Use `0.01` for 1%.
    /// Computed in f64. For intersecting shells this uses algebraic volume.
    pub max_volume_change: Option<f64>,
    /// Maximum total distance an original vertex may travel through all
    /// contractions, in input units. Conservative even for flat regions.
    pub max_displacement: Option<f64>,
    /// Original vertex indices which may never be removed. Pin all three
    /// corners to retain a particular face, e.g. on a thin wall.
    pub locked_vertices: &'a [u32],
    /// Keep both faces of each pre-existing intersection fixed. Other
    /// faces must still pass the contact guard. Does not repair overlaps.
    pub freeze_intersections: bool,
}

#[derive(Clone, Copy, Default)]
struct Sum {
    total: f64,
    err: f64,
}
impl Sum {
    fn add(&mut self, x: f64) {
        let v = x - self.err;
        let next = self.total + v;
        self.err = (next - self.total) - v;
        self.total = next;
    }
}

struct Volumes {
    shell: Vec<u32>,
    remaining: Vec<Sum>,
    // Per-pass estimates used only to order candidates.
    gradient: Vec<Vector>,
    inverse_area: Vec<f64>,
}

fn root(parent: &mut [u32], mut v: u32, work: &mut Work) -> Result<u32, Error> {
    while parent[v as usize] != v {
        work.add(1)?;
        let next = parent[v as usize];
        parent[v as usize] = parent[next as usize];
        v = parent[v as usize];
    }
    Ok(v)
}

impl Volumes {
    fn new(
        p: &[Point],
        ix: &[u32],
        fraction: f64,
        budget: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<Self, Error> {
        work.add(p.len())?;
        let mut shell: Vec<u32> = budget.reserved(p.len())?;
        shell.extend(0..p.len() as u32);
        let mut rank = budget.filled(p.len(), 0u8)?;
        work.add(ix.len())?;
        for &[a, b, c] in ix.as_chunks::<3>().0 {
            for v in [b, c] {
                let (mut x, mut y) = (root(&mut shell, a, work)?, root(&mut shell, v, work)?);
                if x == y {
                    continue;
                }
                if rank[x as usize] < rank[y as usize] {
                    core::mem::swap(&mut x, &mut y);
                }
                shell[y as usize] = x;
                rank[x as usize] += u8::from(rank[x as usize] == rank[y as usize]);
            }
        }
        budget.release(rank);
        work.add(p.len())?;
        for i in 0..p.len() {
            shell[i] = root(&mut shell, i as u32, work)?;
        }
        // Allocate one accumulator per occupied component, excluding
        // unused vertices. No allocation occurs during candidate checks.
        work.add(p.len())?;
        let mut ids = budget.filled(p.len(), super::NONE)?;
        let mut count = 0;
        work.add(ix.len())?;
        for &i in ix {
            let root = shell[i as usize] as usize;
            if ids[root] == super::NONE {
                ids[root] = count;
                count += 1;
            }
        }
        work.add(p.len())?;
        for i in &mut shell {
            *i = ids[*i as usize];
        }
        budget.release(ids);
        let mut totals = budget.filled(count as usize, Volume([0; 48]))?;
        work.add(ix.len())?;
        for &face in ix.as_chunks::<3>().0 {
            let id = shell[face[0] as usize] as usize;
            totals[id].face(face.map(|v| p[v as usize]), 1);
        }
        work.add(totals.len())?;
        let mut remaining = budget.filled(totals.len(), Sum::default())?;
        for (x, v) in remaining.iter_mut().zip(&totals) {
            x.total = (v.magnitude() * fraction).min(f64::MAX);
        }
        budget.release(totals);
        Ok(Self {
            shell,
            remaining,
            gradient: Vec::new(),
            inverse_area: Vec::new(),
        })
    }

    fn prepare(
        &mut self,
        points: &[Point],
        faces: &[u32],
        budget: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<(), Error> {
        // For a closed fan the gradient of six times signed volume at its
        // centre equals the sum of the incident oriented double areas. The
        // edge terms around the ring cancel. A dot product with the directed
        // displacement therefore estimates the change in constant time.
        work.add(points.len())?;
        if self.gradient.is_empty() {
            self.gradient = budget.filled(points.len(), [0.; 3])?;
        } else {
            self.gradient.fill([0.; 3]);
        }
        work.add(faces.len())?;
        for &face in faces.as_chunks::<3>().0 {
            let [a, b, c] = face.map(|i| points[i as usize]);
            let n = normal(a, b, c);
            for v in face {
                for (g, x) in self.gradient[v as usize].iter_mut().zip(n) {
                    *g += x;
                }
            }
        }
        // Divide a volume by an area to get a length, like sqrt(quadric).
        // The area shrinks as this shell's allowance runs out. Clamp tiny
        // denominators only for ranking. The live test uses the real budget.
        work.add(self.remaining.len())?;
        if self.inverse_area.is_empty() {
            self.inverse_area = budget.reserved(self.remaining.len())?;
        }
        self.inverse_area.clear();
        for left in &self.remaining {
            let scale = libm::cbrt(left.total.max(f64::MIN_POSITIVE));
            self.inverse_area.push(1. / (scale * scale));
        }
        Ok(())
    }
}

pub(super) struct Constraints {
    pub freeze: bool,
    fixed: Vec<bool>,
    spans: Vec<super::spans::Fence>,
    volume: Option<Volumes>,
    travel: Option<(f64, Vec<f64>)>,
}

impl Constraints {
    pub fn new(
        opts: SolidOptions<'_>,
        p: &[Point],
        ix: &[u32],
        budget: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<Self, Error> {
        for n in [opts.max_volume_change, opts.max_displacement]
            .into_iter()
            .flatten()
        {
            if !n.is_finite() || n < 0. {
                return Err(Error::InvalidParameter);
            }
        }
        let mut fixed = Vec::new();
        if opts.freeze_intersections || !opts.locked_vertices.is_empty() {
            work.add(p.len())?;
            fixed = budget.filled(p.len(), false)?;
            work.add(opts.locked_vertices.len())?;
            for &i in opts.locked_vertices {
                *fixed.get_mut(i as usize).ok_or(Error::InvalidParameter)? = true;
            }
        }
        let travel = if let Some(max) = opts.max_displacement {
            work.add(p.len())?;
            Some((max, budget.filled(p.len(), 0.)?))
        } else {
            None
        };
        let volume = opts
            .max_volume_change
            .map(|max| Volumes::new(p, ix, max, budget, work))
            .transpose()?;
        Ok(Self {
            freeze: opts.freeze_intersections,
            fixed,
            spans: Vec::new(),
            travel,
            volume,
        })
    }

    pub fn protect(
        &mut self,
        probes: &[super::SpanProbe],
        points: &[Point],
        faces: &[u32],
        budget: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<(), Error> {
        if probes.is_empty() {
            return Ok(());
        }
        if self.fixed.is_empty() {
            work.add(points.len())?;
            self.fixed = budget.filled(points.len(), false)?;
        }
        self.spans = budget.reserved(probes.len())?;
        for &probe in probes {
            let fence = super::spans::Fence::new(probe, points, faces, work)?;
            for face in fence.endpoints {
                self.pin(face);
            }
            self.spans.push(fence);
        }
        Ok(())
    }

    pub fn ranked(&self) -> bool {
        self.volume.is_some() || self.travel.is_some()
    }

    pub fn prepare(
        &mut self,
        points: &[Point],
        faces: &[u32],
        budget: &mut Budget<'_>,
        work: &mut Work,
    ) -> Result<(), Error> {
        if let Some(vol) = &mut self.volume {
            vol.prepare(points, faces, budget, work)?;
        }
        Ok(())
    }

    // Only the quadric error can rule out a direction at this stage. In
    // particular, fan estimates can change after a neighbouring collapse.
    // Keep a finite rank for every other candidate, including ties at the
    // tail. allows() still evaluates the actual remapped triangles.
    pub fn rank(&self, from: u32, d: Vector, mut error: f64) -> f64 {
        const LAST: f64 = f64::MAX / 2.;
        let i = from as usize;
        if self.fixed.get(i) == Some(&true) {
            return LAST;
        }
        if let Some((max, r)) = &self.travel {
            let distance = r[i] + libm::sqrt(dot(d, d));
            if distance > *max || *max == 0. {
                return LAST;
            }
            // Weight movement relative to quadric error: a long flat
            // move should still precede removing a short sharp feature.
            // Break planar ties with a scale-relative rounding term.
            let fraction = distance / max;
            error += (error + f64::EPSILON * distance * distance) * (fraction * fraction);
        }
        if let Some(vol) = &self.volume {
            let penalty = dot(d, vol.gradient[i]) * vol.inverse_area[vol.shell[i] as usize];
            error += penalty * penalty;
        }
        error.min(LAST)
    }

    pub fn pin(&mut self, face: [u32; 3]) {
        for i in face {
            self.fixed[i as usize] = true;
        }
    }

    pub fn allows(
        &self,
        from: u32,
        to: u32,
        p: &[Point],
        fan: &[u32],
        live: &[[u32; 3]],
        work: &mut Work,
    ) -> Result<bool, Error> {
        if self.fixed.get(from as usize) == Some(&true) {
            return Ok(false);
        }
        let d = delta(p[to as usize], p[from as usize]);
        if let Some((max, r)) = &self.travel {
            if r[from as usize] + libm::sqrt(dot(d, d)) > *max {
                return Ok(false);
            }
        }
        for span in &self.spans {
            work.add(fan.len())?;
            for &id in fan {
                let face = live[id as usize].map(|i| if i == from { to } else { i });
                if !super::contact::gone(face) && span.blocks(face.map(|i| p[i as usize])) {
                    return Ok(false);
                }
            }
        }
        if let Some(vol) = &self.volume {
            let spent = change(from, to, p, fan, live, work)?;
            if spent > vol.remaining[vol.shell[from as usize] as usize].total {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn record(
        &mut self,
        from: u32,
        to: u32,
        p: &[Point],
        fan: &[u32],
        live: &[[u32; 3]],
        work: &mut Work,
    ) -> Result<(), Error> {
        if let Some((_, r)) = &mut self.travel {
            let d = delta(p[to as usize], p[from as usize]);
            r[to as usize] = r[to as usize].max(r[from as usize] + libm::sqrt(dot(d, d)));
        }
        if let Some(vol) = &mut self.volume {
            let spent = change(from, to, p, fan, live, work)?;
            vol.remaining[vol.shell[from as usize] as usize].add(-spent);
        }
        Ok(())
    }
}

fn change(
    from: u32,
    to: u32,
    p: &[Point],
    fan: &[u32],
    live: &[[u32; 3]],
    work: &mut Work,
) -> Result<f64, Error> {
    work.add(fan.len())?;
    let mut change = Volume([0; 48]);
    for &id in fan {
        let t = live[id as usize];
        if super::contact::gone(t) {
            continue;
        }
        if !t.contains(&from) {
            return Err(Error::InvalidTopology);
        }
        change.face(t.map(|i| p[i as usize]), -1);
        if !t.contains(&to) {
            change.face(t.map(|i| p[if i == from { to } else { i } as usize]), 1);
        }
    }
    Ok(change.magnitude())
}

// Accumulate the determinant of (a-d, b-d, c-d) exactly in the same
// bins used by the shell budgets. Adaptive orientation predicates guarantee
// a sign, but their returned magnitude need not equal the swept volume.
pub(super) fn swept_volume([a, b, c]: [Point; 3], d: Point) -> f64 {
    let mut sum = Volume([0; 48]);
    sum.face([a, b, c], 1);
    sum.face([d, b, c], -1);
    sum.face([a, d, c], -1);
    sum.face([a, b, d], -1);
    // Conversion sums 48 nonnegative terms and a carry, followed by
    // division by six. Bias up to cover rounding while keeping zero exact.
    sum.magnitude() / 6. * (1. + 64. * f64::EPSILON)
}

// A finite f32 is a signed 24-bit integer times 2^(e-149), where
// 0 <= e <= 253. Accumulate the six triple products of each determinant
// in 16-bit exponent bins. A product needs at most 72+15 bits, and a
// validated u32 corner count adds fewer than 36 bits even for both sides
// of every changed triangle. This leaves headroom for carry propagation.
// Cancel large opposing terms *before* converting to f64, including
// cancellations across the entire fan or across a translated shell.
#[derive(Clone)]
struct Volume([i128; 48]);

impl Volume {
    fn face(&mut self, [a, b, c]: [Point; 3], sign: i128) {
        fn split(v: f32) -> (i128, usize) {
            let bits = v.to_bits();
            let exponent = (bits >> 23) & 255;
            let m = i128::from((bits & 0x7fffff) | (u32::from(exponent != 0) << 23));
            (
                if bits >> 31 == 0 { m } else { -m },
                exponent.saturating_sub(1) as usize,
            )
        }
        let [a, b, c] = [a, b, c].map(|p| p.map(split));
        let mut add =
            |(ma, ea): (i128, usize), (mb, eb): (i128, usize), (mc, ec): (i128, usize), s: i128| {
                let e = ea + eb + ec;
                self.0[e / 16] += (s * ma * mb * mc) << (e % 16);
            };
        for (i, factor) in a.into_iter().enumerate() {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            add(factor, b[j], c[k], sign);
            add(factor, b[k], c[j], -sign);
        }
    }

    fn magnitude(&self) -> f64 {
        // Find the sign with an arithmetic carry, then normalize the
        // magnitude from low to high. All converted terms have one sign.
        let carry = self.0.iter().fold(0, |carry, x| (carry + x) >> 16);
        let sign = if carry < 0 { -1 } else { 1 };
        let mut v = 0.;
        let mut carry = 0i128;
        let mut weight = f64::from_bits((1023 - 447) << 52);
        for &x in &self.0 {
            let word = sign * x + carry;
            v += (word & 65535) as f64 * weight;
            carry = word >> 16;
            weight *= 65536.;
        }
        v + carry as f64 * weight
    }
}

#[cfg(test)]
mod tests {
    use super::Volume;
    #[test]
    fn opposing_terms_cancel_across_all_f32_exponents() {
        let mut volume = Volume([0; 48]);
        let basis = |x| [[x, 0., 0.], [0., x, 0.], [0., 0., x]];
        let tiny = f32::from_bits(1);
        volume.face(basis(f32::MAX), 1);
        volume.face(basis(tiny), -1);
        volume.face(basis(f32::MAX), -1);
        assert_eq!(volume.magnitude(), f64::from_bits((1023 - 447) << 52));
        volume.face(basis(tiny), 1);
        assert_eq!(volume.magnitude(), 0.);
        volume.face(basis(1.), -1);
        assert_eq!(volume.magnitude(), 1.);
    }
    #[test]
    fn earlier_displacements_count_against_later_moves() {
        let points = [[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]];
        let mut ws = crate::Workspace::default();
        let mut work = ws.begin();
        let mut c = super::Constraints::new(
            super::SolidOptions {
                max_displacement: Some(1.5),
                ..Default::default()
            },
            &points,
            &[],
            &mut super::Budget::new(&mut ws),
            &mut work,
        )
        .unwrap();
        assert!(c.allows(1, 2, &points, &[], &[], &mut work).unwrap());
        c.record(0, 1, &points, &[], &[], &mut work).unwrap();
        assert!(!c.allows(1, 2, &points, &[], &[], &mut work).unwrap());
        assert!(c.allows(2, 1, &points, &[], &[], &mut work).unwrap());
    }
}
