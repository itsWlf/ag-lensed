// Sensor dust: shadows of particles on the filter stack in front of the sensor, as a gain map over the sensor.
// This module builds the stage tables (the particles and the parameters) and holds the CPU reference of the gain that kernels/sensordust.wgsl draws.
//
// Model.
// Dust sits on the outer face of the filter stack (cover glass, low pass and infrared filters), sensor.dust.distanceMm in front of the sensor.
// The stack's refraction is not modeled: the distance is taken in air.
// A sensor point receives a cone of light from the exit pupil, of radius R = exitPupilRadius * irisScale at the distance P = sensor.z - exitPupilZ (the paraxial trace at 550 nm).
// At the dust plane, t = distanceMm in front of the sensor, the cone has the radius rho = t R / P, centered where the ray from the sensor point to the exit pupil center crosses that plane, x (P - t) / P.
// The irradiance across the exit pupil is taken as uniform, so an opaque disc of radius a blocks the fraction of the cone equal to the overlap area of the disc of radius a and the circle of radius rho over pi rho^2.
// The gain at the sensor point is 1 - sensor.dust.gain times that fraction, at least 0, and overlapping particles multiply.
// A particle's shadow therefore reaches (a + rho) P / (P - t) from its projected center: stopping down shrinks rho with the exit pupil, so the shadow gets smaller and darker, and a particle smaller than rho never blocks more than (a / rho)^2.
// The cone is taken as circular; the iris polygon and vignetting of the cone at the edge of the field are not modeled.
// Particle sizes follow IEST-STD-CC1246E at sensor.dust.level, as for lens dust (stages/contamination.rs), over the sensor area.
//
// Texture.
// sensor.dust.texture is an image of the intensity transmission at the dust plane over the sensor rectangle (column 0 at x = sensor.width / 2, row 0 at y = -sensor.height / 2, the plate orientation), read as stored values over the maximum code value.
// It replaces the particles: its shadow is the mean of 1 - transmission over the cone at the dust plane, from SENSOR_DUST_TAPS samples on a Vogel spiral, times the gain.
// While its image is missing the gain map is 1.
//
// The gain map multiplies the plate, the primary layer, and the ghost layer in the viewport and the beauty frame, and exports as its own layer.

use lensed_core::rig::AUTO_FOCUS_LAMBDA_NM;
use lensed_core::{paraxial_trace, Rig};

use crate::bytes::{f32_bytes, padded16, Words};
use crate::optics::iris_scale_of;
use crate::scene::{self, Blob};
use crate::stages::contamination::{dust_sizes, mulberry32};
use crate::stages::StageContext;
use crate::textures::GrayImage;
use crate::Error;

// Samples of the texture shadow over the cone.
pub const SENSOR_DUST_TAPS: u32 = 64;

// Byte size of Params in kernels/sensordust.wgsl.
const SENSOR_PARAMS_BYTES: usize = 48;

// Cone geometry of the sensor dust.
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    // Radius rho of the cone at the dust plane.
    pub cone_radius_mm: f64,
    // Distance P from the exit pupil to the sensor.
    pub pupil_distance_mm: f64,
    // Distance t of the dust plane in front of the sensor.
    pub distance_mm: f64,
    // P / (P - t).
    pub magnification: f64,
}

// Cone geometry of a normalized rig.
pub fn sensor_dust_geometry(rig: &Rig) -> Result<Geometry, Error> {
    let para = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?;
    let r = para.exit_pupil_radius * iris_scale_of(rig)?;
    let p = rig.sensor.z.mm() - para.exit_pupil_z;
    let t = rig.sensor.dust.distance_mm;
    Ok(Geometry { cone_radius_mm: (t * r) / p.abs(), pupil_distance_mm: p, distance_mm: t, magnification: p / (p - t) })
}

// The sensor dust model of a normalized rig.
pub struct Model {
    // (x, y, a, 0) per particle at the dust plane in mm, as the Float32Array stores them, at least one particle of zeros.
    pub particles: Vec<f32>,
    pub count: usize,
    pub geometry: Geometry,
    pub gain: f64,
}

// Builds the sensor dust model of a normalized rig: the particles, or none when sensor.dust.texture names an image.
pub fn sensor_dust_model(rig: &Rig) -> Result<Model, Error> {
    let d = &rig.sensor.dust;
    let geometry = sensor_dust_geometry(rig)?;
    let w = rig.sensor.width;
    let h = rig.sensor.height;
    let mut rand = mulberry32(d.seed);
    let sizes = if d.texture.is_empty() { dust_sizes(d.level, d.min_size_um, w * h, &mut rand) } else { vec![] };
    let mut particles = vec![0f32; sizes.len().max(1) * 4];
    for (i, &size) in sizes.iter().enumerate() {
        particles[i * 4] = ((rand.draw() - 0.5) * w) as f32;
        particles[i * 4 + 1] = ((rand.draw() - 0.5) * h) as f32;
        particles[i * 4 + 2] = (size / 2000.0) as f32;
    }
    Ok(Model { particles, count: sizes.len(), geometry, gain: d.gain })
}

// Radius in mm on the sensor of the shadow of a particle of radius a_mm: (a + rho) P / (P - t).
pub fn shadow_radius_mm(rig: &Rig, a_mm: f64) -> Result<f64, Error> {
    let g = sensor_dust_geometry(rig)?;
    Ok((a_mm + g.cone_radius_mm) * g.magnification.abs())
}

// Area of the overlap of two circles of radii a and b whose centers are d apart.
// circleOverlap in kernels/sensordust.wgsl computes the same value.
pub fn circle_overlap(a: f64, b: f64, d: f64) -> f64 {
    if d >= a + b {
        return 0.0;
    }
    let lo = a.min(b);
    if d <= (a - b).abs() {
        return std::f64::consts::PI * lo * lo;
    }
    let a2 = a * a;
    let b2 = b * b;
    let ca = ((d * d + a2 - b2) / (2.0 * d * a)).clamp(-1.0, 1.0);
    let cb = ((d * d + b2 - a2) / (2.0 * d * b)).clamp(-1.0, 1.0);
    let k = ((-d + a + b) * (d + a - b) * (d - a + b) * (d + a + b)).max(0.0);
    a2 * ca.acos() + b2 * cb.acos() - 0.5 * k.sqrt()
}

// Gain of the shadow of a particle (x, y, a) at the dust plane, at sensor point (x, y): 1 - gain * overlap / (pi rho^2), at least 0.
// fsBlob in kernels/sensordust.wgsl draws the same value.
pub fn particle_gain(geometry: &Geometry, gain: f64, particle: [f64; 3], x: f64, y: f64) -> f64 {
    let rho = geometry.cone_radius_mm;
    let k = 1.0 / geometry.magnification;
    let d = (x * k - particle[0]).hypot(y * k - particle[1]);
    let a = particle[2];
    let blocked = if rho > 0.0 {
        circle_overlap(a, rho, d) / (std::f64::consts::PI * rho * rho)
    } else if d <= a {
        1.0
    } else {
        0.0
    };
    (1.0 - gain * blocked).max(0.0)
}

// A decoded dust texture: the intensity transmission, row major, row 0 at y = -sensor.height / 2 and column 0 at x = sensor.width / 2.
pub struct DustImage<'a> {
    pub width: usize,
    pub height: usize,
    pub data: &'a [f32],
}

// Bilinear sample of the texture at dust plane point (x, y) mm on a sensor of `sensor` mm (width, height), with texel centers at (i + 0.5) / size and clamp to edge.
pub fn sample_dust_image(img: &DustImage, sensor: [f64; 2], x: f64, y: f64) -> f64 {
    let (w, h) = (img.width as i64, img.height as i64);
    let px = (0.5 - x / sensor[0]) * w as f64 - 0.5;
    let py = (0.5 + y / sensor[1]) * h as f64 - 0.5;
    let (x0, y0) = (px.floor(), py.floor());
    let (fx, fy) = (px - x0, py - y0);
    let at = |i: i64, j: i64| img.data[(j.clamp(0, h - 1) * w + i.clamp(0, w - 1)) as usize] as f64;
    let (i, j) = (x0 as i64, y0 as i64);
    let a = at(i, j) * (1.0 - fx) + at(i + 1, j) * fx;
    let b = at(i, j + 1) * (1.0 - fx) + at(i + 1, j + 1) * fx;
    a * (1.0 - fy) + b * fy
}

// Gain of the texture shadow at sensor point (x, y): 1 - gain times the mean of 1 - transmission over the cone, at least 0.
// fsTexture in kernels/sensordust.wgsl draws the same value.
pub fn texture_gain(geometry: &Geometry, gain: f64, img: &DustImage, sensor: [f64; 2], x: f64, y: f64) -> f64 {
    let golden_angle = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    let k = 1.0 / geometry.magnification;
    let mut blocked = 0.0;
    for j in 0..SENSOR_DUST_TAPS {
        let r = geometry.cone_radius_mm * ((j as f64 + 0.5) / SENSOR_DUST_TAPS as f64).sqrt();
        let ang = j as f64 * golden_angle;
        let t = sample_dust_image(img, sensor, x * k + r * ang.cos(), y * k + r * ang.sin()).clamp(0.0, 1.0);
        blocked += 1.0 - t;
    }
    (1.0 - (gain * blocked) / SENSOR_DUST_TAPS as f64).max(0.0)
}

impl Model {
    // The particle i as (x, y, a) in mm at the dust plane.
    pub fn particle(&self, i: usize) -> [f64; 3] {
        [self.particles[i * 4] as f64, self.particles[i * 4 + 1] as f64, self.particles[i * 4 + 2] as f64]
    }

    // Gain map value at sensor point (x, y) mm: the product of every particle's gain.
    pub fn gain_at(&self, x: f64, y: f64) -> f64 {
        (0..self.count).map(|i| particle_gain(&self.geometry, self.gain, self.particle(i), x, y)).product()
    }

    // Gain map at cols by rows pixel centers of a sensor of `sensor` mm (width, height), row major, row 0 at the top.
    pub fn gain_map(&self, sensor: [f64; 2], cols: usize, rows: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(cols * rows);
        for row in 0..rows {
            let y = ((row as f64 + 0.5) / rows as f64 - 0.5) * sensor[1];
            for col in 0..cols {
                let x = (0.5 - (col as f64 + 0.5) / cols as f64) * sensor[0];
                out.push(self.gain_at(x, y) as f32);
            }
        }
        out
    }
}

// The sensor_dust section of the packed scene for a frame whose rig enables the stage, at the primary layer size, with the image of sensor.dust.texture from the frame's texture images.
pub fn pack(ctx: &StageContext) -> Result<scene::SensorDust, Error> {
    let rig = ctx.rig;
    let model = sensor_dust_model(rig)?;
    let image: Option<&GrayImage> = ctx.images.get(&rig.sensor.dust.texture).map(|i| i.as_ref());
    let [cols, rows] = ctx.layer_size;
    let g = model.geometry;
    let mut p = Words::zeros(SENSOR_PARAMS_BYTES / 4);
    p.fs(0, &[rig.sensor.width, rig.sensor.height, g.cone_radius_mm, g.magnification, 1.0 / g.magnification, model.gain]);
    p.u(6, SENSOR_DUST_TAPS);
    p.f(7, (rig.sensor.width / cols as f64).max(rig.sensor.height / rows as f64));
    p.f(8, cols as f64);
    p.f(9, rows as f64);
    Ok(scene::SensorDust {
        params: Blob(p.bytes()),
        particles: Blob(padded16(f32_bytes(&model.particles))),
        // The blob draw has one instance per particle and is skipped without particles.
        count: model.count as u32,
        image: image.map(|i| scene::Image1 { width: i.width, height: i.height, data: Blob(f32_bytes(&i.data)) }),
    })
}
