//! Energy bookkeeping between the layers a source is drawn into, core/energy.js.

use crate::Rig;

/// Gain of the direct path for the disks the renderer draws for emitters: 1 less the share of the emitter's energy the starburst and the glare draw elsewhere, at least 0; drawnPrimaryGain in core/energy.js.
/// The starburst carries `starburst.gain` of the emitter's energy and the glare `glare.gain * (fraction + veil)`, each while its section is enabled, so what they draw leaves the disk.
/// The plate is never scaled, and lens contamination is not counted, since its screen already takes the scattered and blocked light out of every traced path.
pub fn drawn_primary_gain(rig: &Rig) -> f64 {
    primary_gain(rig.starburst.enabled.then_some(rig.starburst.gain), rig.glare.enabled.then_some([rig.glare.gain, rig.glare.fraction, rig.glare.veil]))
}

/// The share of the light the glare takes, `glare.gain * (fraction + veil)` while the glare is enabled, in [0, 1]; glareShare in core/energy.js.
/// The lens contamination's scatter loses this share to the glare as the disk does.
pub fn glare_share(rig: &Rig) -> f64 {
    if !rig.glare.enabled {
        return 0.0;
    }
    let g = &rig.glare;
    (g.gain.max(0.0) * (g.fraction.max(0.0) + g.veil.max(0.0))).min(1.0)
}

/// drawn_primary_gain from the gain of an enabled starburst and the gain, fraction, and veil of an enabled glare, each None while its section is off.
pub fn primary_gain(starburst_gain: Option<f64>, glare: Option<[f64; 3]>) -> f64 {
    let mut lost = 0.0;
    if let Some(gain) = starburst_gain {
        lost += gain.max(0.0);
    }
    if let Some([gain, fraction, veil]) = glare {
        lost += gain.max(0.0) * (fraction.max(0.0) + veil.max(0.0));
    }
    (1.0 - lost).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig::default_rig_value;

    #[test]
    fn takes_the_starburst_and_glare_shares_out_and_clamps_at_zero() {
        let mut rig = Rig::from_value(&default_rig_value()).unwrap();
        let want = 1.0 - rig.starburst.gain - rig.glare.gain * (rig.glare.fraction + rig.glare.veil);
        assert!((drawn_primary_gain(&rig) - want).abs() < 1e-15);
        rig.starburst.enabled = false;
        rig.glare.enabled = false;
        assert_eq!(drawn_primary_gain(&rig), 1.0);
        rig.starburst.enabled = true;
        rig.starburst.gain = 2.0;
        assert_eq!(drawn_primary_gain(&rig), 0.0);
    }
}
