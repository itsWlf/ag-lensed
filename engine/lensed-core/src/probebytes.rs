//! Field probes as bytes, for a host that traces them on other threads without shared memory (the probe Workers of the browser host).
//! write_probe and read_probe carry a geometry probe, write_throughput and read_throughput the throughput of its fine samples; every value is little endian and reads back to the same bits.

use crate::cutoff::{FieldProbe, Ledger, ProbeBlock};

fn put_f64s(out: &mut Vec<u8>, values: &[f64]) {
    out.extend_from_slice(&(values.len() as u32).to_le_bytes());
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn put_block(out: &mut Vec<u8>, b: &ProbeBlock) {
    out.extend_from_slice(&(b.nr as u32).to_le_bytes());
    out.extend_from_slice(&(b.nt as u32).to_le_bytes());
    for v in [b.r0, b.r1, b.t0, b.t1, b.dr, b.dt] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for a in [&b.r, &b.t, &b.stop_radius, &b.sx, &b.sy, &b.cross, &b.land_lo, &b.land_hi] {
        put_f64s(out, a);
    }
    out.extend_from_slice(&(b.alive.len() as u32).to_le_bytes());
    out.extend(b.alive.iter().map(|&a| a as u8));
    out.extend_from_slice(&(b.rim.len() as u32).to_le_bytes());
    for v in &b.rim {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// Appends a geometry probe to `out`.
pub fn write_probe(out: &mut Vec<u8>, p: &FieldProbe) {
    out.extend_from_slice(&p.tan.to_le_bytes());
    out.push(p.empty as u8);
    out.extend_from_slice(&p.ledger.start.to_le_bytes());
    out.extend_from_slice(&p.ledger.stop.to_le_bytes());
    out.push(p.ledger.dense as u8);
    for block in [&p.fine, &p.coarse] {
        out.push(block.is_some() as u8);
        if let Some(b) = block {
            put_block(out, b);
        }
    }
}

/// Appends the throughput of a probe's fine samples to `out`.
pub fn write_throughput(out: &mut Vec<u8>, throughput: &[f64]) {
    put_f64s(out, throughput);
}

/// Reads the values the writers of this module wrote, in the order they were written.
pub struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, at: 0 }
    }

    /// True when every byte was read.
    pub fn done(&self) -> bool {
        self.at >= self.data.len()
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.data.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
    }

    fn i32(&mut self) -> Option<i32> {
        self.take(4).map(|b| i32::from_le_bytes(b.try_into().expect("4 bytes")))
    }

    fn f64(&mut self) -> Option<f64> {
        self.take(8).map(|b| f64::from_le_bytes(b.try_into().expect("8 bytes")))
    }

    fn f64s(&mut self) -> Option<Vec<f64>> {
        let n = self.u32()? as usize;
        let bytes = self.take(n.checked_mul(8)?)?;
        Some(bytes.as_chunks::<8>().0.iter().map(|b| f64::from_le_bytes(*b)).collect())
    }

    fn block(&mut self) -> Option<ProbeBlock> {
        let nr = self.u32()? as usize;
        let nt = self.u32()? as usize;
        let [r0, r1, t0, t1, dr, dt] = [self.f64()?, self.f64()?, self.f64()?, self.f64()?, self.f64()?, self.f64()?];
        let r = self.f64s()?;
        let t = self.f64s()?;
        let stop_radius = self.f64s()?;
        let sx = self.f64s()?;
        let sy = self.f64s()?;
        let cross = self.f64s()?;
        let land_lo = self.f64s()?;
        let land_hi = self.f64s()?;
        let n = self.u32()? as usize;
        let alive = self.take(n)?.iter().map(|&b| b != 0).collect();
        let n = self.u32()? as usize;
        let rim = self.take(n.checked_mul(4)?)?.as_chunks::<4>().0.iter().map(|b| i32::from_le_bytes(*b)).collect();
        Some(ProbeBlock { nr, nt, r0, r1, t0, t1, dr, dt, r, t, alive, stop_radius, sx, sy, rim, cross, land_lo, land_hi })
    }

    /// The next geometry probe, None when the bytes end early.
    pub fn probe(&mut self) -> Option<FieldProbe> {
        let tan = self.f64()?;
        let empty = self.u8()? != 0;
        let ledger = Ledger { start: self.i32()?, stop: self.i32()?, dense: self.u8()? != 0 };
        let fine = if self.u8()? != 0 { Some(self.block()?) } else { None };
        let coarse = if self.u8()? != 0 { Some(self.block()?) } else { None };
        Some(FieldProbe { tan, empty, fine, coarse, ledger })
    }

    /// The next throughput, None when the bytes end early.
    pub fn throughput(&mut self) -> Option<Vec<f64>> {
        self.f64s()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cutoff::{field_context, probe_field_geometry, probe_throughput, rig_paths};
    use crate::rig::Rig;

    #[test]
    fn probes_read_back_to_the_same_bits() {
        let rig = Rig::default_normalized();
        let ctx = field_context(&rig).unwrap();
        let (paths, _) = rig_paths(&rig);
        let mut bytes = Vec::new();
        let mut written = Vec::new();
        for (i, path) in paths.iter().enumerate().take(6) {
            let probe = probe_field_geometry(&rig.lens, path.as_ref(), &ctx, (i as f64 * 0.05).tan()).unwrap();
            let throughput = probe_throughput(&rig.lens, path.as_ref(), &ctx, &probe).unwrap();
            write_probe(&mut bytes, &probe);
            write_throughput(&mut bytes, &throughput);
            written.push((probe, throughput));
        }
        let mut reader = Reader::new(&bytes);
        for (probe, throughput) in &written {
            // Debug prints every float with the digits that read back to the same bits, and NaN as NaN.
            assert_eq!(format!("{:?}", reader.probe().unwrap()), format!("{probe:?}"));
            let back = reader.throughput().unwrap();
            assert_eq!(back.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), throughput.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        }
        assert!(reader.done());
        assert!(Reader::new(&bytes[..bytes.len() - 3]).probe().is_some());
        assert!(Reader::new(&bytes[..40]).probe().is_none());
    }
}
