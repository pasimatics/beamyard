//! Hanging fixtures on truss.
//!
//! Fixture orientation convention (as in GDTF/MVR): with an identity
//! rotation a fixture **hangs** (base up) and its beam points down (−Z).
//! A standing fixture is rotated 180° about X (beam up).

use crate::{BatchBuilder, BuildError, BuildOutput, fmt_m, transform, with_descendants};
use by_core::{DmxAddress, ObjectId, ObjectKind, Scene};
use by_library::{Catalog, ItemParams, TrussShape};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

/// Fixture mounting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FixtureOrientation {
    /// Under the truss (bottom chord), base up.
    #[default]
    Hanging,
    /// On top of the truss (top chord), base down.
    Standing,
}

/// Where the beam points at rest.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aim {
    /// Straight down.
    #[default]
    Down,
    /// Straight up.
    Up,
    /// Horizontally towards the audience (−Y).
    Front,
    /// Horizontally upstage (+Y).
    Back,
    /// At a world point (e.g. center stage at head height).
    Point(Vec3),
}

/// How many fixtures and where along the truss.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HangLayout {
    /// `n` fixtures with equal spacing; the end gaps are half a spacing.
    Count(u32),
    /// Fixtures every `spacing` meters, centered on the truss.
    Spacing(f32),
}

/// Parameters of [`hang_fixtures`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HangFixtures {
    /// Truss group (e.g. from `truss_span`) or a single truss segment.
    pub target: ObjectId,
    /// Fixture type id, e.g. `"generic/moving-spot"`.
    pub fixture_type: String,
    pub mode: String,
    pub layout: HangLayout,
    pub orientation: FixtureOrientation,
    pub aim: Aim,
    /// Name prefix; fixtures are numbered from 1.
    pub name: Option<String>,
    /// Keep this distance (m) from the truss ends.
    pub end_margin: f32,
    /// Assign FIDs from here (consecutive).
    pub start_fid: Option<u32>,
}

impl HangFixtures {
    pub fn new(
        target: ObjectId,
        fixture_type: impl Into<String>,
        mode: impl Into<String>,
        layout: HangLayout,
    ) -> Self {
        Self {
            target,
            fixture_type: fixture_type.into(),
            mode: mode.into(),
            layout,
            orientation: FixtureOrientation::Hanging,
            aim: Aim::Down,
            name: None,
            end_margin: 0.0,
            start_fid: None,
        }
    }
}

/// The straight center line of a truss run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrussLine {
    pub start: Vec3,
    pub end: Vec3,
    /// Cross-section width.
    pub width: f32,
    /// Local "up" of the cross-section (world).
    pub up: Vec3,
}

/// Finds the straight truss line of `target` (a straight truss item or a
/// group whose descendants contain straight truss segments).
pub fn truss_line(
    scene: &Scene,
    catalog: &Catalog,
    target: ObjectId,
) -> Result<TrussLine, BuildError> {
    if scene.get(target).is_none() {
        return Err(BuildError::NotFound(target));
    }
    let mut points = Vec::new();
    let mut dir = None;
    let mut width: f32 = 0.0;
    let mut up = Vec3::Z;
    for id in with_descendants(scene, target) {
        let o = scene.get(id).expect("descendant exists");
        let ObjectKind::LibraryItem { item } = &o.kind else {
            continue;
        };
        let Some(item) = catalog.get(item) else {
            continue;
        };
        let ItemParams::Truss(t) = &item.params else {
            continue;
        };
        let TrussShape::Straight { length } = t.shape else {
            continue;
        };
        let d = o.transform.rotation * Vec3::X;
        let a = o.transform.translation;
        points.push(a);
        points.push(a + d * length);
        width = width.max(t.width);
        if dir.is_none() {
            dir = Some(d);
            up = o.transform.rotation * Vec3::Z;
        }
    }
    let Some(dir) = dir else {
        return Err(BuildError::Invalid(format!(
            "object {target:?} contains no straight truss"
        )));
    };
    let origin = points[0];
    let proj = |p: &Vec3| (*p - origin).dot(dir);
    let min = points
        .iter()
        .min_by(|a, b| proj(a).total_cmp(&proj(b)))
        .copied()
        .expect("non-empty");
    let max = points
        .iter()
        .max_by(|a, b| proj(a).total_cmp(&proj(b)))
        .copied()
        .expect("non-empty");
    Ok(TrussLine {
        start: min,
        end: max,
        width,
        up,
    })
}

/// Fixture rotation for an orientation and aim, given its position.
pub fn fixture_rotation(orientation: FixtureOrientation, aim: Aim, position: Vec3) -> Quat {
    let base = match orientation {
        FixtureOrientation::Hanging => Quat::IDENTITY,
        FixtureOrientation::Standing => Quat::from_rotation_x(PI),
    };
    let rest = base * Vec3::NEG_Z;
    let target = match aim {
        Aim::Down => Vec3::NEG_Z,
        Aim::Up => Vec3::Z,
        Aim::Front => Vec3::NEG_Y,
        Aim::Back => Vec3::Y,
        Aim::Point(p) => (p - position).normalize_or(rest),
    };
    if (target - rest).length() < 1e-6 {
        return base;
    }
    if (target + rest).length() < 1e-6 {
        // Opposite: flip about X (keeps the fixture's X axis).
        return Quat::from_rotation_x(PI) * base;
    }
    Quat::from_rotation_arc(rest, target) * base
}

/// Distances along a line of `length` for the layout.
pub fn layout_positions(length: f32, margin: f32, layout: HangLayout) -> Vec<f32> {
    let usable = (length - 2.0 * margin).max(0.0);
    match layout {
        HangLayout::Count(0) => Vec::new(),
        HangLayout::Count(n) => {
            let s = usable / n as f32;
            (0..n).map(|i| margin + s * (i as f32 + 0.5)).collect()
        }
        HangLayout::Spacing(s) if s <= 0.0 => Vec::new(),
        HangLayout::Spacing(s) => {
            let n = (usable / s + 1e-4).floor() as u32 + 1;
            let span = s * (n - 1) as f32;
            let first = margin + (usable - span) / 2.0;
            (0..n).map(|i| first + s * i as f32).collect()
        }
    }
}

/// Places fixtures along the truss `p.target`: under the bottom chord when
/// hanging, on the top chord when standing. Fixtures are parented to the
/// target and get FIDs if `start_fid` is set (unpatched otherwise).
pub fn hang_fixtures(
    scene: &Scene,
    catalog: &Catalog,
    p: &HangFixtures,
) -> Result<BuildOutput, BuildError> {
    let line = truss_line(scene, catalog, p.target)?;
    let length = (line.end - line.start).length();
    let dir = (line.end - line.start).normalize_or(Vec3::X);
    let positions = layout_positions(length, p.end_margin, p.layout);
    if positions.is_empty() {
        return Err(BuildError::Invalid("layout yields no fixtures".into()));
    }
    let up = line.up.normalize_or(Vec3::Z);
    let offset = match p.orientation {
        FixtureOrientation::Hanging => -up * (line.width / 2.0),
        FixtureOrientation::Standing => up * (line.width / 2.0),
    };
    let prefix = p.name.clone().unwrap_or_else(|| {
        p.fixture_type
            .rsplit('/')
            .next()
            .unwrap_or(&p.fixture_type)
            .replace('-', " ")
    });
    let mut b = BatchBuilder::default();
    for (i, s) in positions.iter().enumerate() {
        let pos = line.start + dir * *s + offset;
        let rot = fixture_rotation(p.orientation, p.aim, pos);
        b.add(
            format!("{prefix} {}", i + 1),
            ObjectKind::Fixture {
                fixture_type: p.fixture_type.clone(),
                mode: p.mode.clone(),
                address: None::<DmxAddress>,
                fid: p.start_fid.map(|f| f + i as u32),
            },
            transform(pos, rot),
            Some(p.target),
        );
    }
    let target_name = &scene.get(p.target).expect("checked").name;
    let summary = format!(
        "{} × {} ({}) {} on \"{}\" ({} m), spacing {} m",
        positions.len(),
        p.fixture_type,
        p.mode,
        match p.orientation {
            FixtureOrientation::Hanging => "hanging",
            FixtureOrientation::Standing => "standing",
        },
        target_name,
        fmt_m(length),
        fmt_m(if positions.len() > 1 {
            positions[1] - positions[0]
        } else {
            0.0
        }),
    );
    Ok(b.finish("hang fixtures", None, summary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::truss::truss_span;

    #[test]
    fn layouts() {
        assert_eq!(
            layout_positions(8.0, 0.0, HangLayout::Count(4)),
            vec![1.0, 3.0, 5.0, 7.0]
        );
        assert_eq!(
            layout_positions(10.0, 1.0, HangLayout::Count(2)),
            vec![3.0, 7.0]
        );
        let s = layout_positions(10.0, 0.0, HangLayout::Spacing(3.0));
        assert_eq!(s, vec![0.5, 3.5, 6.5, 9.5]);
        assert!(layout_positions(1.0, 0.0, HangLayout::Count(0)).is_empty());
    }

    #[test]
    fn rotations() {
        let p = Vec3::new(0.0, 0.0, 7.0);
        let q = fixture_rotation(FixtureOrientation::Hanging, Aim::Down, p);
        assert_eq!(q, Quat::IDENTITY);
        let q = fixture_rotation(FixtureOrientation::Standing, Aim::Up, p);
        assert!((q * Vec3::NEG_Z - Vec3::Z).length() < 1e-5);
        let q = fixture_rotation(FixtureOrientation::Hanging, Aim::Front, p);
        assert!((q * Vec3::NEG_Z - Vec3::NEG_Y).length() < 1e-5);
        let q = fixture_rotation(
            FixtureOrientation::Hanging,
            Aim::Point(Vec3::new(0.0, -7.0, 0.0)),
            p,
        );
        let beam = q * Vec3::NEG_Z;
        assert!((beam - Vec3::new(0.0, -1.0, -1.0).normalize()).length() < 1e-5);
        let q = fixture_rotation(FixtureOrientation::Standing, Aim::Down, p);
        assert!((q * Vec3::NEG_Z - Vec3::NEG_Z).length() < 1e-5);
    }

    #[test]
    fn hang_eight_on_ten_meters() {
        let cat = Catalog::builtin();
        let (span, _) = truss_span(
            &cat,
            "f34",
            Vec3::new(-5.0, -3.0, 7.0),
            Vec3::new(5.0, -3.0, 7.0),
            Some("Front truss"),
        )
        .unwrap();
        let mut scene = Scene::default();
        scene.apply(span.command).unwrap();
        let group = span.group.unwrap();
        let line = truss_line(&scene, &cat, group).unwrap();
        assert!((line.start - Vec3::new(-5.0, -3.0, 7.0)).length() < 1e-4);
        assert!((line.end - Vec3::new(5.0, -3.0, 7.0)).length() < 1e-4);
        let mut p = HangFixtures::new(
            group,
            "generic/moving-spot",
            "Standard",
            HangLayout::Count(8),
        );
        p.start_fid = Some(101);
        let out = hang_fixtures(&scene, &cat, &p).unwrap();
        assert_eq!(out.created.len(), 8);
        scene.apply(out.command).unwrap();
        let fx: Vec<_> = scene.fixtures().collect();
        assert_eq!(fx.len(), 8);
        let w = line.width;
        assert!(
            (fx[0].transform.translation - Vec3::new(-5.0 + 0.625, -3.0, 7.0 - w / 2.0)).length()
                < 1e-4
        );
        assert!(fx.iter().all(|f| f.parent == Some(group)));
        assert!(matches!(
            fx[7].kind,
            ObjectKind::Fixture { fid: Some(108), .. }
        ));
    }

    #[test]
    fn standing_on_top_and_errors() {
        let cat = Catalog::builtin();
        let (span, _) = truss_span(
            &cat,
            "f34",
            Vec3::new(0.0, 0.0, 3.0),
            Vec3::new(4.0, 0.0, 3.0),
            None,
        )
        .unwrap();
        let mut scene = Scene::default();
        scene.apply(span.command).unwrap();
        let mut p = HangFixtures::new(
            span.group.unwrap(),
            "generic/led-par",
            "Default",
            HangLayout::Spacing(1.0),
        );
        p.orientation = FixtureOrientation::Standing;
        p.aim = Aim::Up;
        let out = hang_fixtures(&scene, &cat, &p).unwrap();
        assert_eq!(out.created.len(), 5);
        scene.apply(out.command).unwrap();
        assert!(scene.fixtures().all(|f| f.transform.translation.z > 3.0));
        p.target = ObjectId::new();
        assert!(matches!(
            hang_fixtures(&scene, &cat, &p),
            Err(BuildError::NotFound(_))
        ));
        let g = scene.add("empty", ObjectKind::Group, Default::default());
        p.target = g;
        assert!(hang_fixtures(&scene, &cat, &p).is_err());
    }
}
