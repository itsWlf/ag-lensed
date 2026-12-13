//! Lens prescriptions: pbrt lens files, Zemax .zmx surface import, and surface layout (core/prescription.js).

use crate::coatings::Coating;
use crate::glass::{catalog, index_at, Glass, LINE_D};
use crate::lens::{Surface, SurfaceType};
use crate::trace::ASPHERE_MAX_COEFFICIENTS;
use crate::util::js_number;

/// Abbe number given to every glass parsed from a pbrt file, which carries one index per glass.
pub const PBRT_DEFAULT_ABBE: f64 = 60.0;

/// Radius written for flat surfaces in pbrt output, since pbrt reserves 0 for the stop.
pub const PBRT_FLAT_RADIUS: f64 = 1e7;

/// Parses a pbrt lens file (pbrt-v4 RealisticCamera: radius, thickness, eta, aperture diameter per surface, `#` comments) into rig surfaces.
/// Each index other than 0 or 1 becomes {n, v} with v = PBRT_DEFAULT_ABBE; a radius of 0 is the stop.
pub fn surfaces_from_pbrt(text: &str) -> Result<Vec<Surface>, String> {
    let mut values = vec![];
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let line = match raw.find('#') {
            Some(h) => &raw[..h],
            None => raw,
        };
        for token in line.split(|c: char| c.is_whitespace() || c == ',') {
            if token.is_empty() {
                continue;
            }
            let v = js_number(Some(token));
            if !v.is_finite() {
                return Err(format!("pbrt lens: not a number \"{token}\""));
            }
            values.push(v);
        }
    }
    if values.is_empty() {
        return Err("pbrt lens: no values".into());
    }
    if values.len() % 4 != 0 {
        return Err(format!("pbrt lens: expected a multiple of four values, read {}", values.len()));
    }
    Ok(values
        .chunks(4)
        .map(|c| {
            let (radius, thickness, eta, aperture) = (c[0], c[1], c[2], c[3]);
            let glass = if eta == 0.0 || eta == 1.0 { Glass::air() } else { Glass::index(eta, Some(PBRT_DEFAULT_ABBE)) };
            let kind = if radius == 0.0 { SurfaceType::Stop } else { SurfaceType::Sphere };
            Surface::new(kind, radius, thickness, glass, aperture / 2.0)
        })
        .collect())
}

// String(Number(x.toPrecision(10))) for the values a pbrt file holds.
fn fmt10(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return crate::util::js_num(x);
    }
    // The value is rounded to 10 significant digits from its exact decimal expansion, as toPrecision rounds it; scaling and rounding in binary misrounds a value near a tie.
    let mut v: f64 = format!("{x:.9e}").parse().unwrap_or(x);
    // toPrecision rounds an exact tie away from zero, and the formatting above rounds it to the even digit.
    let exact = format!("{:.30e}", x.abs());
    let tail = exact.split('e').next().unwrap_or("").chars().filter(|c| c.is_ascii_digit()).skip(10).collect::<String>();
    if tail.starts_with('5') && tail[1..].chars().all(|c| c == '0') {
        let up: f64 = format!("{:.9e}", x.abs() * (1.0 + 4.0 * f64::EPSILON)).parse().unwrap_or(v.abs());
        v = up.copysign(x);
    }
    crate::util::js_num(v)
}

/// Writes rig surfaces as a pbrt lens file: glass as its index at the d line, air as 1, air after the stop as 0, flat surfaces with radius PBRT_FLAT_RADIUS.
pub fn surfaces_to_pbrt(surfaces: &[Surface]) -> Result<String, String> {
    let mut lines = vec!["# lensed export".to_string(), "# radius\tthickness\tior\taperture".to_string()];
    for s in surfaces {
        let mut radius = s.radius;
        if s.kind == SurfaceType::Stop {
            radius = 0.0;
        } else if s.kind == SurfaceType::Flat || radius == 0.0 {
            radius = PBRT_FLAT_RADIUS;
        }
        let eta = if s.glass.is_air() {
            if s.kind == SurfaceType::Stop {
                0.0
            } else {
                1.0
            }
        } else if let Glass::Index { n, .. } = &s.glass {
            *n
        } else {
            index_at(&s.glass, LINE_D).map_err(|e| e.to_string())?
        };
        lines.push([fmt10(radius), fmt10(s.thickness), fmt10(eta), fmt10(2.0 * s.semi_diameter)].join("\t"));
    }
    Ok(lines.join("\n") + "\n")
}

// EVENASPH parameter that holds A4.
const ZEMAX_FIRST_PARM: usize = 2;

fn zemax_unit_mm(u: &str) -> Option<f64> {
    match u {
        "MM" => Some(1.0),
        "CM" => Some(10.0),
        "IN" => Some(25.4),
        "METER" => Some(1000.0),
        _ => None,
    }
}

fn zemax_number(token: Option<&str>, what: &str) -> Result<f64, String> {
    let v = js_number(token);
    if !v.is_finite() {
        return Err(format!("zemax: {what} is not a number: \"{}\"", token.unwrap_or("undefined")));
    }
    Ok(v)
}

struct ZBlock {
    index: String,
    kind: String,
    curv: f64,
    disz: f64,
    glas: Option<Vec<String>>,
    diam: Option<f64>,
    conic: f64,
    parm: Vec<(f64, f64)>,
    stop: bool,
}

impl ZBlock {
    fn parm(&self, n: f64) -> f64 {
        self.parm.iter().rev().find(|(k, _)| *k == n).map_or(0.0, |(_, v)| *v)
    }
}

/// Parses the surface table of a Zemax .zmx file, already decoded to a string, into rig surfaces (`surfacesFromZemaxText`).
/// STANDARD surfaces become sphere, flat, or (with a conic) asphere surfaces; EVENASPH surfaces become aspheres with PARM 2 to 11 as A4 to A22.
/// A stop on a curved surface becomes a stop of thickness 0 followed by the surface; object and image surfaces are dropped.
pub fn surfaces_from_zemax_text(text: &str) -> Result<Vec<Surface>, String> {
    let mut unit = 1.0;
    let mut blocks: Vec<ZBlock> = vec![];
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let tokens: Vec<&str> = raw.split_whitespace().collect();
        let Some(first) = tokens.first() else { continue };
        let key = first.to_uppercase();
        if key == "UNIT" {
            let u = tokens.get(1).map_or("MM".to_string(), |t| t.to_uppercase());
            unit = zemax_unit_mm(&u).ok_or_else(|| format!("zemax: unknown lens unit {u}"))?;
            continue;
        }
        if key == "SURF" {
            blocks.push(ZBlock {
                index: crate::util::js_num(js_number(tokens.get(1).copied())),
                kind: "STANDARD".into(),
                curv: 0.0,
                disz: 0.0,
                glas: None,
                diam: None,
                conic: 0.0,
                parm: vec![],
                stop: false,
            });
            continue;
        }
        let Some(cur) = blocks.last_mut() else { continue };
        let at = format!("surface {}", cur.index);
        match key.as_str() {
            "TYPE" => cur.kind = tokens.get(1).map_or(String::new(), |t| t.to_uppercase()),
            "CURV" => cur.curv = zemax_number(tokens.get(1).copied(), &format!("{at} CURV"))?,
            "DISZ" => {
                cur.disz = if tokens.get(1).is_some_and(|t| t.to_uppercase() == "INFINITY") {
                    f64::INFINITY
                } else {
                    zemax_number(tokens.get(1).copied(), &format!("{at} DISZ"))?
                }
            }
            "GLAS" => cur.glas = Some(tokens[1..].iter().map(|s| s.to_string()).collect()),
            "DIAM" => cur.diam = Some(zemax_number(tokens.get(1).copied(), &format!("{at} DIAM"))?),
            "CONI" => cur.conic = zemax_number(tokens.get(1).copied(), &format!("{at} CONI"))?,
            "PARM" => {
                let k = zemax_number(tokens.get(1).copied(), &format!("{at} PARM index"))?;
                let v = zemax_number(tokens.get(2).copied(), &format!("{at} PARM value"))?;
                cur.parm.push((k, v));
            }
            "STOP" => cur.stop = true,
            _ => {}
        }
    }
    if blocks.len() < 3 {
        return Err("zemax: expected an object surface, at least one lens surface, and an image surface".into());
    }
    let body = &blocks[1..blocks.len() - 1];
    if !body.iter().any(|b| b.stop) {
        return Err("zemax: no surface is marked STOP".into());
    }
    let mut surfaces = vec![];
    let mut medium_before = Glass::air();
    let last_parm = ZEMAX_FIRST_PARM + ASPHERE_MAX_COEFFICIENTS - 1;
    for b in body {
        let at = format!("zemax: surface {}", b.index);
        if b.kind != "STANDARD" && b.kind != "EVENASPH" {
            return Err(format!("{at}: type {} is not supported", b.kind));
        }
        if !b.disz.is_finite() {
            return Err(format!("{at}: DISZ must be finite"));
        }
        let Some(diam) = b.diam else { return Err(format!("{at}: no DIAM line")) };
        let glass = zemax_glass(b.glas.as_deref(), &at)?;
        let radius = if b.curv == 0.0 { 0.0 } else { unit / b.curv };
        let thickness = b.disz * unit;
        let semi_diameter = diam * unit;
        let mut coefficients = vec![0.0; 4];
        if b.kind == "EVENASPH" {
            if b.parm(1.0) != 0.0 {
                return Err(format!("{at}: the r^2 term (PARM 1) is not supported"));
            }
            for &(k, _) in &b.parm {
                if b.parm(k) != 0.0 && (k.fract() != 0.0 || k > last_parm as f64) {
                    return Err(format!("{at}: terms above r^{} (PARM {}) are not supported", 2 * last_parm, crate::util::js_num(k)));
                }
            }
            for n in ZEMAX_FIRST_PARM..=last_parm {
                let v = b.parm(n as f64);
                if v != 0.0 {
                    let j = n - ZEMAX_FIRST_PARM;
                    if coefficients.len() <= j {
                        coefficients.resize(j + 1, 0.0);
                    }
                    coefficients[j] = v * unit.powi(1 - 2 * n as i32);
                }
            }
        }
        let mut surface;
        if b.kind == "EVENASPH" || b.conic != 0.0 {
            surface = Surface::new(SurfaceType::Asphere, radius, thickness, glass.clone(), semi_diameter);
            surface.conic = Some(b.conic);
            surface.coefficients = Some(coefficients);
        } else {
            let kind = if radius == 0.0 { SurfaceType::Flat } else { SurfaceType::Sphere };
            surface = Surface::new(kind, radius, thickness, glass.clone(), semi_diameter);
        }
        surface.coating = Coating::None;
        if b.stop {
            if surface.kind == SurfaceType::Flat {
                surface.kind = SurfaceType::Stop;
            } else {
                surfaces.push(Surface::new(SurfaceType::Stop, 0.0, 0.0, medium_before.clone(), semi_diameter));
            }
        }
        surfaces.push(surface);
        medium_before = glass;
    }
    Ok(surfaces)
}

fn zemax_glass(tokens: Option<&[String]>, at: &str) -> Result<Glass, String> {
    let Some(tokens) = tokens.filter(|t| !t.is_empty()) else { return Ok(Glass::air()) };
    let name = &tokens[0];
    if name.to_uppercase() == "MIRROR" {
        return Err(format!("{at}: mirrors are not supported"));
    }
    if catalog(name).is_some() {
        return Ok(Glass::Name(name.clone()));
    }
    let nd = js_number(tokens.get(3).map(String::as_str));
    let vd = js_number(tokens.get(4).map(String::as_str));
    if !(nd >= 1.0) {
        return Err(format!("{at}: glass {name} is not in the catalog and its GLAS line has no index"));
    }
    if nd == 1.0 {
        return Ok(Glass::air());
    }
    Ok(Glass::index(nd, Some(if vd > 0.0 { vd } else { PBRT_DEFAULT_ABBE })))
}

/// A copy of the surfaces with `vertexZ` on each: the sum of thicknesses of the surfaces before it.
pub fn layout_surfaces(surfaces: &[Surface]) -> Vec<Surface> {
    let mut z = 0.0;
    surfaces
        .iter()
        .map(|s| {
            let mut c = s.clone();
            c.vertex_z = Some(z);
            z += s.thickness;
            c
        })
        .collect()
}

/// Index of the stop surface, if any.
pub fn stop_index(surfaces: &[Surface]) -> Option<usize> {
    surfaces.iter().position(|s| s.kind == SurfaceType::Stop)
}
