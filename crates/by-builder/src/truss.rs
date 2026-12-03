//! Truss spans and rectangles.

use crate::{BatchBuilder, BuildError, BuildOutput, fmt_m, transform};
use by_core::{ObjectId, ObjectKind, Transform};
use by_library::{
    Catalog, ItemParams, LibraryItem, TrussProfile, TrussShape,
    truss::{GroundSupportPart, TrussArm},
};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::FRAC_PI_2;

/// Tolerance for "exact fit" in millimeters.
const FIT_TOL_MM: u32 = 1;

/// A set of ground support parts for one truss width.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroundSupportParts {
    pub base_plate: String,
    /// Base plate thickness (top surface height).
    pub base_height: f32,
    /// Tower sections `(height mm, item id)`, longest first.
    pub towers: Vec<(u32, String)>,
    pub sleeve: String,
    /// Distance from the tower axis to the sleeve's side coupling plane.
    pub sleeve_arm: f32,
}

/// The parts of one truss family (e.g. `"f34"`) available in a catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrussFamily {
    /// Family code, e.g. `"f34"`.
    pub code: String,
    pub profile: TrussProfile,
    /// Outer cross-section width (m).
    pub width: f32,
    /// Straight segments `(length mm, item id)`, longest first.
    pub straights: Vec<(u32, String)>,
    /// 2-way 90° corner block (arms −X and +Y) if available.
    pub corner: Option<String>,
    /// Distance from a corner block's center to its coupling plane.
    pub corner_arm: f32,
    /// Ground support parts matching the family width, if any.
    pub ground_support: Option<GroundSupportParts>,
}

fn arm_offset(item: &LibraryItem, connector: &str, fallback: f32) -> f32 {
    item.connectors()
        .iter()
        .find(|c| c.name == connector)
        .map(|c| c.position.length())
        .filter(|d| *d > 1e-4)
        .unwrap_or(fallback)
}

impl TrussFamily {
    /// Normalizes `"F34"`, `"truss/f34"`, `"truss/f34/2000"` to `"f34"`.
    pub fn normalize_code(family: &str) -> String {
        let f = family.trim().to_ascii_lowercase();
        let f = f.strip_prefix("truss/").unwrap_or(&f);
        f.split('/').next().unwrap_or("").to_string()
    }

    /// Collects the family `family` from the catalog.
    pub fn from_catalog(catalog: &Catalog, family: &str) -> Result<Self, BuildError> {
        let code = Self::normalize_code(family);
        let prefix = format!("truss/{code}/");
        let mut straights = Vec::new();
        let mut corner = None;
        let mut spec = None;
        for item in catalog.items() {
            if !item.id.starts_with(&prefix) {
                continue;
            }
            let ItemParams::Truss(t) = &item.params else {
                continue;
            };
            match &t.shape {
                TrussShape::Straight { length } => {
                    straights.push(((length * 1000.0).round() as u32, item.id.clone()));
                    spec.get_or_insert_with(|| t.clone());
                }
                TrussShape::Junction { arms, .. } => {
                    if arms.len() == 2
                        && arms.contains(&TrussArm::NegX)
                        && arms.contains(&TrussArm::PosY)
                    {
                        corner = Some(item);
                    }
                }
                TrussShape::Arc { .. } => {}
            }
        }
        let Some(spec) = spec else {
            return Err(BuildError::UnknownFamily(family.to_string()));
        };
        straights.sort_by_key(|s| std::cmp::Reverse(s.0));
        let width = spec.width;
        let corner_arm = corner.map_or(width / 2.0, |c| arm_offset(c, "+y", width / 2.0));

        // Ground support with the same tower width.
        let gs: Vec<&LibraryItem> = catalog
            .items()
            .iter()
            .filter(|i| matches!(&i.params, ItemParams::GroundSupport(g) if (g.truss_width - width).abs() < 1e-3))
            .collect();
        let mut base = None;
        let mut sleeve = None;
        let mut towers = Vec::new();
        for i in gs {
            let ItemParams::GroundSupport(g) = &i.params else {
                continue;
            };
            match g.part {
                GroundSupportPart::BasePlate { thickness, .. } => {
                    base = Some((i.id.clone(), thickness))
                }
                GroundSupportPart::Tower { height } => {
                    towers.push(((height * 1000.0).round() as u32, i.id.clone()))
                }
                GroundSupportPart::Sleeve { .. } => {
                    sleeve = Some((i.id.clone(), arm_offset(i, "+x", width / 2.0 + 0.032)))
                }
            }
        }
        towers.sort_by_key(|t| std::cmp::Reverse(t.0));
        let ground_support = match (base, sleeve) {
            (Some((base_plate, base_height)), Some((sleeve, sleeve_arm))) if !towers.is_empty() => {
                Some(GroundSupportParts {
                    base_plate,
                    base_height,
                    towers,
                    sleeve,
                    sleeve_arm,
                })
            }
            _ => None,
        };
        Ok(Self {
            code,
            profile: spec.profile,
            width,
            straights,
            corner: corner.map(|c| c.id.clone()),
            corner_arm,
            ground_support,
        })
    }

    /// Codes of all truss families with straight segments in the catalog.
    pub fn list(catalog: &Catalog) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for item in catalog.items() {
            if let ItemParams::Truss(t) = &item.params
                && matches!(t.shape, TrussShape::Straight { .. })
                && let Some(rest) = item.id.strip_prefix("truss/")
                && let Some(code) = rest.split('/').next()
                && !out.iter().any(|c| c == code)
            {
                out.push(code.to_string());
            }
        }
        out
    }

    fn straight_id(&self, mm: u32) -> &str {
        &self
            .straights
            .iter()
            .find(|s| s.0 == mm)
            .expect("length from list")
            .1
    }
}

/// Chooses pieces from `available` (lengths in mm) to fill `target` mm.
///
/// Minimizes the number of pieces among exact fits (±1 mm); ties prefer
/// longer pieces first (e.g. 9000 from 3000/2000/1000/500 → 3×3000). If
/// no exact fit exists, the longest reachable total below `target` is
/// used. Returns pieces (longest first) and the leftover in mm.
pub fn fill_lengths(available: &[u32], target: u32) -> (Vec<u32>, u32) {
    let mut lens: Vec<u32> = available.iter().copied().filter(|&l| l > 0).collect();
    lens.sort_unstable_by(|a, b| b.cmp(a));
    lens.dedup();
    if lens.is_empty() || target == 0 {
        return (Vec::new(), target);
    }
    // Work at the gcd resolution to keep the table small.
    let g = lens.iter().fold(0u32, |a, &b| gcd(a, b));
    let t = ((target + FIT_TOL_MM) / g) as usize;
    let units: Vec<usize> = lens.iter().map(|&l| (l / g) as usize).collect();
    const INF: u32 = u32::MAX;
    let mut count = vec![INF; t + 1];
    count[0] = 0;
    for s in 1..=t {
        for &u in &units {
            if u <= s && count[s - u] != INF {
                count[s] = count[s].min(count[s - u] + 1);
            }
        }
    }
    // Best reachable sum: exact (within tolerance) or the largest below.
    let mut best = t;
    while best > 0 && count[best] == INF {
        best -= 1;
    }
    let mut pieces = Vec::new();
    let mut s = best;
    while s > 0 {
        let u = *units
            .iter()
            .find(|&&u| u <= s && count[s - u] != INF && count[s - u] + 1 == count[s])
            .expect("reconstructible");
        pieces.push(u as u32 * g);
        s -= u;
    }
    let total: u32 = pieces.iter().sum();
    (pieces, target.saturating_sub(total))
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Rotation that maps local +X onto `dir` while keeping the local Y axis
/// horizontal (yaw, then elevation).
pub fn rotation_along(dir: Vec3) -> Quat {
    let d = dir.normalize_or(Vec3::X);
    let yaw = d.y.atan2(d.x);
    let elev = d.z.clamp(-1.0, 1.0).asin();
    if d.truncate().length() < 1e-6 {
        // Vertical: pitch only.
        return Quat::from_rotation_y(-elev);
    }
    Quat::from_rotation_z(yaw) * Quat::from_rotation_y(-elev)
}

/// Result of laying out one straight run of truss.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpanResult {
    /// Segment lengths (m) in placement order.
    pub segments: Vec<f32>,
    /// Requested length (m).
    pub length: f32,
    /// Uncovered length at the end (m); 0 for an exact fit.
    pub leftover: f32,
}

/// Places straight segments from `start` towards `end` (truss end planes on
/// the center line) under `parent`.
pub(crate) fn lay_span(
    b: &mut BatchBuilder,
    family: &TrussFamily,
    start: Vec3,
    end: Vec3,
    parent: Option<ObjectId>,
    name: &str,
) -> SpanResult {
    let delta = end - start;
    let length = delta.length();
    let rot = rotation_along(delta);
    let dir = delta.normalize_or(Vec3::X);
    let avail: Vec<u32> = family.straights.iter().map(|s| s.0).collect();
    let (pieces, leftover) = fill_lengths(&avail, (length * 1000.0).round() as u32);
    let mut offset = 0.0;
    for (i, mm) in pieces.iter().enumerate() {
        let id = family.straight_id(*mm).to_string();
        let len = *mm as f32 / 1000.0;
        b.item(
            format!("{name} seg {} ({} m)", i + 1, fmt_m(len)),
            &id,
            transform(start + dir * offset, rot),
            parent,
        );
        offset += len;
    }
    let leftover = leftover as f32 / 1000.0;
    if leftover > 0.0005 {
        b.warnings.push(format!(
            "{name}: {} m of {} m not covered by available segment lengths",
            fmt_m(leftover),
            fmt_m(length)
        ));
    }
    SpanResult {
        segments: pieces.iter().map(|&p| p as f32 / 1000.0).collect(),
        length,
        leftover,
    }
}

/// Builds a straight truss run from `start` to `end` (center line, m) out
/// of the family's straight segments, grouped under a new group object.
pub fn truss_span(
    catalog: &Catalog,
    family: &str,
    start: Vec3,
    end: Vec3,
    name: Option<&str>,
) -> Result<(BuildOutput, SpanResult), BuildError> {
    let fam = TrussFamily::from_catalog(catalog, family)?;
    if (end - start).length() < 0.01 {
        return Err(BuildError::Invalid("span start and end coincide".into()));
    }
    let name = name.unwrap_or("Truss span");
    let mut b = BatchBuilder::default();
    let group = b.add(
        name,
        ObjectKind::Group,
        transform(start, rotation_along(end - start)),
        None,
    );
    let span = lay_span(&mut b, &fam, start, end, Some(group), name);
    let pieces: Vec<String> = span.segments.iter().map(|s| fmt_m(*s)).collect();
    let summary = format!(
        "{name}: {} m of {} truss = {} m{}",
        fmt_m(span.length),
        fam.code.to_uppercase(),
        if pieces.is_empty() {
            "nothing".into()
        } else {
            pieces.join(" + ")
        },
        if span.leftover > 0.0005 {
            format!(", {} m leftover", fmt_m(span.leftover))
        } else {
            String::new()
        }
    );
    Ok((b.finish("build truss span", Some(group), summary), span))
}

/// How a truss rectangle is supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HangMode {
    /// Lying on the floor (height is ignored).
    Floor,
    /// Standing on ground support towers at the corners.
    GroundSupport,
    /// Flown from chain hoists (one per corner plus intermediate points).
    #[default]
    Hoists,
}

/// Parameters of [`truss_rectangle`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrussRectangle {
    /// Truss family code, e.g. `"f34"`.
    pub family: String,
    /// Center-line size along X (m), corner center to corner center.
    pub width: f32,
    /// Center-line size along Y (m).
    pub depth: f32,
    /// Height of the truss center line above `center.z` (m).
    pub height: f32,
    /// Floor point below the rectangle center.
    pub center: Vec3,
    pub mode: HangMode,
    /// Maximum distance between hoists (m), for [`HangMode::Hoists`].
    pub max_hoist_spacing: f32,
    pub name: Option<String>,
}

impl Default for TrussRectangle {
    fn default() -> Self {
        Self {
            family: "f34".into(),
            width: 8.0,
            depth: 6.0,
            height: 6.0,
            center: Vec3::ZERO,
            mode: HangMode::Hoists,
            max_hoist_spacing: 6.0,
            name: None,
        }
    }
}

fn pick_hoist(catalog: &Catalog, height: f32) -> Option<(&LibraryItem, f32)> {
    let mut hoists: Vec<(&LibraryItem, f32, f32)> = catalog
        .items()
        .iter()
        .filter_map(|i| match &i.params {
            ItemParams::Hoist(h) => Some((i, h.chain_length, h.total_height())),
            _ => None,
        })
        .collect();
    hoists.sort_by(|a, b| a.1.total_cmp(&b.1));
    hoists
        .iter()
        .find(|h| h.1 >= height)
        .or(hoists.last())
        .map(|h| (h.0, h.2))
}

/// Builds a closed truss rectangle with corner blocks, optionally on ground
/// support towers or flown from hoists.
pub fn truss_rectangle(catalog: &Catalog, p: &TrussRectangle) -> Result<BuildOutput, BuildError> {
    let fam = TrussFamily::from_catalog(catalog, &p.family)?;
    if p.width <= fam.width * 2.0 || p.depth <= fam.width * 2.0 {
        return Err(BuildError::Invalid(format!(
            "rectangle {} × {} m is too small for {} m truss",
            fmt_m(p.width),
            fmt_m(p.depth),
            fmt_m(fam.width)
        )));
    }
    let name = p.name.clone().unwrap_or_else(|| "Truss rectangle".into());
    let z = match p.mode {
        HangMode::Floor => fam.width / 2.0,
        _ => p.height,
    };
    let c = p.center + Vec3::Z * z;
    let (hw, hd) = (p.width / 2.0, p.depth / 2.0);
    let mut b = BatchBuilder::default();
    let group = b.add(
        &name,
        ObjectKind::Group,
        Transform::from_translation(c),
        None,
    );

    // Corner points: front-left, front-right, back-right, back-left
    // (audience at −Y) with the yaw that turns arms (−X, +Y) inwards.
    let corners = [
        (Vec3::new(-hw, -hd, 0.0), -FRAC_PI_2, "FL"),
        (Vec3::new(hw, -hd, 0.0), 0.0, "FR"),
        (Vec3::new(hw, hd, 0.0), FRAC_PI_2, "BR"),
        (Vec3::new(-hw, hd, 0.0), std::f32::consts::PI, "BL"),
    ];

    let gs = match p.mode {
        HangMode::GroundSupport => match &fam.ground_support {
            Some(gs) => Some(gs.clone()),
            None => {
                return Err(BuildError::Invalid(format!(
                    "no ground support parts for {} in the library",
                    fam.code
                )));
            }
        },
        _ => None,
    };

    // Coupling-plane distance from each corner center.
    let arm = match &gs {
        Some(gs) => gs.sleeve_arm,
        None if fam.corner.is_some() => fam.corner_arm,
        None => 0.0,
    };
    if fam.corner.is_none() && gs.is_none() {
        b.warnings.push(format!(
            "no corner block for {} in the library; straight runs meet at the corners",
            fam.code
        ));
    }

    for (pos, yaw, label) in corners {
        let at = c + pos;
        if let Some(gs) = &gs {
            let tower = b.add(
                format!("{name} tower {label}"),
                ObjectKind::Group,
                Transform::from_translation(Vec3::new(at.x, at.y, p.center.z)),
                Some(group),
            );
            let floor = Vec3::new(at.x, at.y, p.center.z);
            b.item(
                format!("{name} base plate {label}"),
                &gs.base_plate,
                Transform::from_translation(floor),
                Some(tower),
            );
            // Towers reach at least 0.5 m above the truss.
            let need = (p.height + 0.5 - gs.base_height).max(0.5);
            let avail: Vec<u32> = gs.towers.iter().map(|t| t.0).collect();
            let need_mm = (need * 1000.0).ceil() as u32;
            let min = *avail.iter().min().unwrap_or(&1000);
            let target = need_mm.div_ceil(min) * min;
            let (pieces, _) = fill_lengths(&avail, target);
            let mut zt = gs.base_height;
            for mm in pieces {
                let id = &gs.towers.iter().find(|t| t.0 == mm).expect("listed").1;
                b.item(
                    format!("{name} tower {label} {} m", fmt_m(mm as f32 / 1000.0)),
                    id,
                    Transform::from_translation(floor + Vec3::Z * zt),
                    Some(tower),
                );
                zt += mm as f32 / 1000.0;
            }
            b.item(
                format!("{name} sleeve {label}"),
                &gs.sleeve,
                transform(at, Quat::from_rotation_z(yaw)),
                Some(tower),
            );
        } else if let Some(corner) = &fam.corner {
            b.item(
                format!("{name} corner {label}"),
                corner,
                transform(at, Quat::from_rotation_z(yaw)),
                Some(group),
            );
        }
    }

    // Sides: front (L→R), right (F→B), back (R→L), left (B→F).
    let sides = ["front", "right", "back", "left"];
    let mut runs = Vec::new();
    for i in 0..4 {
        let a = c + corners[i].0;
        let e = c + corners[(i + 1) % 4].0;
        let dir = (e - a).normalize();
        let sub = b.add(
            format!("{name} {}", sides[i]),
            ObjectKind::Group,
            transform(a + dir * arm, rotation_along(dir)),
            Some(group),
        );
        let span = lay_span(
            &mut b,
            &fam,
            a + dir * arm,
            e - dir * arm,
            Some(sub),
            &format!("{name} {}", sides[i]),
        );
        runs.push(span);
    }

    let mut hoists = 0;
    if p.mode == HangMode::Hoists {
        match pick_hoist(catalog, p.height) {
            Some((hoist, total)) => {
                let top = fam.width / 2.0 + total;
                let mut points: Vec<(Vec3, String)> = corners
                    .iter()
                    .map(|(pos, _, l)| (*pos, l.to_string()))
                    .collect();
                for i in 0..4 {
                    let a = corners[i].0;
                    let e = corners[(i + 1) % 4].0;
                    let len = (e - a).length();
                    let n = (len / p.max_hoist_spacing.max(1.0)).ceil() as usize;
                    for k in 1..n {
                        points.push((
                            a + (e - a) * (k as f32 / n as f32),
                            format!("{} {k}", sides[i]),
                        ));
                    }
                }
                for (pos, label) in points {
                    b.item(
                        format!("{name} hoist {label}"),
                        &hoist.id,
                        Transform::from_translation(c + pos + Vec3::Z * top),
                        Some(group),
                    );
                    hoists += 1;
                }
            }
            None => b.warnings.push("no chain hoist in the library".into()),
        }
    }

    let leftover: f32 = runs.iter().map(|r| r.leftover).sum();
    let segs: usize = runs.iter().map(|r| r.segments.len()).sum();
    let summary = format!(
        "{name}: {} × {} m {} rectangle at {} m ({}), {} segments{}{}",
        fmt_m(p.width),
        fmt_m(p.depth),
        fam.code.to_uppercase(),
        fmt_m(z),
        match p.mode {
            HangMode::Floor => "on floor",
            HangMode::GroundSupport => "ground support",
            HangMode::Hoists => "flown",
        },
        segs,
        if hoists > 0 {
            format!(", {hoists} hoists")
        } else {
            String::new()
        },
        if leftover > 0.0005 {
            format!(", {} m total leftover", fmt_m(leftover))
        } else {
            String::new()
        }
    );
    Ok(b.finish("build truss rectangle", Some(group), summary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use by_core::{Scene, SceneCommand};

    #[test]
    fn fill_examples() {
        let l = [3000, 2000, 1000, 500];
        assert_eq!(fill_lengths(&l, 9000), (vec![3000, 3000, 3000], 0));
        assert_eq!(fill_lengths(&l, 9500), (vec![3000, 3000, 3000, 500], 0));
        assert_eq!(fill_lengths(&l, 7000), (vec![3000, 3000, 1000], 0));
        // Not reachable exactly: leftover.
        assert_eq!(fill_lengths(&l, 9710), (vec![3000, 3000, 3000, 500], 210));
        // Greedy largest-first would fail here (3+? for 5 with 3 and 2.5).
        assert_eq!(fill_lengths(&[3000, 2500], 5000), (vec![2500, 2500], 0));
        // Within 1 mm counts as exact.
        assert_eq!(fill_lengths(&[1000], 2999), (vec![1000, 1000, 1000], 0));
        assert_eq!(fill_lengths(&[1000], 400), (vec![], 400));
        assert_eq!(fill_lengths(&[], 400), (vec![], 400));
    }

    #[test]
    fn family_from_catalog() {
        let cat = Catalog::builtin();
        let f = TrussFamily::from_catalog(&cat, "F34").unwrap();
        assert_eq!(f.code, "f34");
        assert!(f.straights.iter().any(|s| s.0 == 2000));
        assert!(f.corner.is_some());
        assert!(f.ground_support.is_some());
        assert!(TrussFamily::from_catalog(&cat, "truss/f34/2000").is_ok());
        assert!(TrussFamily::from_catalog(&cat, "nope").is_err());
        assert!(TrussFamily::list(&cat).contains(&"f34".to_string()));
    }

    #[test]
    fn span_along_y_is_oriented() {
        let cat = Catalog::builtin();
        let (out, span) = truss_span(
            &cat,
            "f34",
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::new(0.0, 10.0, 5.0),
            None,
        )
        .unwrap();
        assert_eq!(span.leftover, 0.0);
        assert!((span.segments.iter().sum::<f32>() - 10.0).abs() < 1e-4);
        let mut scene = Scene::default();
        scene.apply(out.command.clone()).unwrap();
        // Every segment runs along +Y.
        let segs: Vec<_> = scene
            .objects
            .iter()
            .filter(|o| matches!(o.kind, ObjectKind::LibraryItem { .. }))
            .collect();
        assert_eq!(segs.len(), span.segments.len());
        for s in &segs {
            assert!((s.transform.rotation * Vec3::X - Vec3::Y).length() < 1e-5);
            assert_eq!(s.parent, out.group);
        }
        // Last segment ends at the span end.
        let last = segs.last().unwrap();
        let end = last.transform.translation + Vec3::Y * *span.segments.last().unwrap();
        assert!((end - Vec3::new(0.0, 10.0, 5.0)).length() < 1e-4);
        assert!(matches!(out.command, SceneCommand::Batch { .. }));
    }

    #[test]
    fn rotation_along_vertical_and_diagonal() {
        let up = rotation_along(Vec3::Z);
        assert!((up * Vec3::X - Vec3::Z).length() < 1e-5);
        let d = Vec3::new(1.0, 1.0, 1.0).normalize();
        let q = rotation_along(d);
        assert!((q * Vec3::X - d).length() < 1e-5);
        // Local Y stays horizontal.
        assert!((q * Vec3::Y).z.abs() < 1e-5);
    }

    #[test]
    fn rectangle_hoists() {
        let cat = Catalog::builtin();
        let out = truss_rectangle(
            &cat,
            &TrussRectangle {
                width: 10.0,
                depth: 6.0,
                height: 7.0,
                ..Default::default()
            },
        )
        .unwrap();
        let mut scene = Scene::default();
        scene.apply(out.command.clone()).unwrap();
        let ids: Vec<&str> = scene
            .objects
            .iter()
            .filter_map(|o| match &o.kind {
                ObjectKind::LibraryItem { item } => Some(item.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(ids.iter().filter(|i| i.contains("corner-2way")).count(), 4);
        // 10 m sides need one extra hoist each with 6 m max spacing.
        assert_eq!(ids.iter().filter(|i| i.contains("hoist")).count(), 6);
        // Straight runs: 10 - 2 × arm on front/back.
        let fam = TrussFamily::from_catalog(&cat, "f34").unwrap();
        let expected = 2.0 * (10.0 - 2.0 * fam.corner_arm) + 2.0 * (6.0 - 2.0 * fam.corner_arm);
        let covered: f32 = scene
            .objects
            .iter()
            .filter_map(|o| match &o.kind {
                ObjectKind::LibraryItem { item } => match &cat.get(item)?.params {
                    ItemParams::Truss(t) if matches!(t.shape, TrussShape::Straight { .. }) => {
                        Some(t.length())
                    }
                    _ => None,
                },
                _ => None,
            })
            .sum();
        let leftover: f32 = expected - covered;
        assert!(leftover >= -1e-3);
        assert!(out.summary.contains("flown"), "{}", out.summary);
    }

    #[test]
    fn rectangle_ground_support() {
        let cat = Catalog::builtin();
        let out = truss_rectangle(
            &cat,
            &TrussRectangle {
                width: 8.0,
                depth: 6.0,
                height: 5.0,
                mode: HangMode::GroundSupport,
                ..Default::default()
            },
        )
        .unwrap();
        let mut scene = Scene::default();
        scene.apply(out.command).unwrap();
        let count = |s: &str| {
            scene
                .objects
                .iter()
                .filter(|o| matches!(&o.kind, ObjectKind::LibraryItem { item } if item.contains(s)))
                .count()
        };
        assert_eq!(count("base-plate"), 4);
        assert_eq!(count("sleeve"), 4);
        assert!(count("tower-") >= 4);
        assert_eq!(count("corner"), 0);
    }

    #[test]
    fn rectangle_floor() {
        let cat = Catalog::builtin();
        let out = truss_rectangle(
            &cat,
            &TrussRectangle {
                mode: HangMode::Floor,
                ..Default::default()
            },
        )
        .unwrap();
        let mut scene = Scene::default();
        scene.apply(out.command).unwrap();
        let fam = TrussFamily::from_catalog(&cat, "f34").unwrap();
        for o in &scene.objects {
            if matches!(o.kind, ObjectKind::LibraryItem { .. }) {
                assert!((o.transform.translation.z - fam.width / 2.0).abs() < 1e-5);
            }
        }
        assert!(
            truss_rectangle(
                &cat,
                &TrussRectangle {
                    width: 0.3,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
}
