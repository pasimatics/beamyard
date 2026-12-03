//! Stage decks, stairs and railings.

use crate::truss::fill_lengths;
use crate::{BatchBuilder, BuildError, BuildOutput, fmt_m, transform};
use by_core::{ObjectKind, Transform};
use by_library::{Catalog, ItemParams};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::FRAC_PI_2;

/// Where to put stairs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StairsSide {
    /// Audience side (−Y), centered.
    Front,
    /// Stage left as seen from the audience (−X side).
    Left,
    /// +X side.
    Right,
    /// Upstage (+Y), centered.
    Back,
}

/// Railing / stairs sides use the same names.
pub type Side = StairsSide;

/// Parameters of [`stage`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StageOptions {
    /// Size along X (m).
    pub width: f32,
    /// Size along Y (m).
    pub depth: f32,
    /// Deck top height (m).
    pub height: f32,
    /// Floor point below the stage center.
    pub center: Vec3,
    /// Allowed deck footprints `[w, d]` in meters (either orientation).
    /// Empty = all deck sizes in the catalog. Larger decks are preferred,
    /// placed with the long side along X.
    pub deck_sizes: Vec<[f32; 2]>,
    pub stairs: Vec<StairsSide>,
    /// Sides that get a railing on the deck edge.
    pub railings: Vec<Side>,
    pub name: Option<String>,
}

impl Default for StageOptions {
    fn default() -> Self {
        Self {
            width: 8.0,
            depth: 6.0,
            height: 1.0,
            center: Vec3::ZERO,
            deck_sizes: Vec::new(),
            stairs: Vec::new(),
            railings: Vec::new(),
            name: None,
        }
    }
}

struct DeckOption {
    id: String,
    w: u32,
    d: u32,
}

fn mm(v: f32) -> u32 {
    (v * 1000.0).round().max(0.0) as u32
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Tiles a stage of `width × depth` with decks of `height`, adds stairs and
/// railings. Returns an error if the catalog has no deck of that height.
pub fn stage(catalog: &Catalog, p: &StageOptions) -> Result<BuildOutput, BuildError> {
    if p.width <= 0.0 || p.depth <= 0.0 || p.height <= 0.0 {
        return Err(BuildError::Invalid(
            "stage size and height must be positive".into(),
        ));
    }
    let h_mm = mm(p.height);
    let mut heights: Vec<u32> = Vec::new();
    let mut opts: Vec<DeckOption> = Vec::new();
    for item in catalog.items() {
        let ItemParams::Deck(d) = &item.params else {
            continue;
        };
        let dh = mm(d.height);
        if !heights.contains(&dh) {
            heights.push(dh);
        }
        if dh.abs_diff(h_mm) > 1 {
            continue;
        }
        let (w, dd) = (mm(d.width), mm(d.depth));
        let allowed = p.deck_sizes.is_empty()
            || p.deck_sizes.iter().any(|s| {
                let (a, b) = (mm(s[0]), mm(s[1]));
                (a == w && b == dd) || (a == dd && b == w)
            });
        if allowed {
            opts.push(DeckOption {
                id: item.id.clone(),
                w,
                d: dd,
            });
        }
    }
    if opts.is_empty() {
        heights.sort_unstable();
        let hs: Vec<String> = heights.iter().map(|h| fmt_m(*h as f32 / 1000.0)).collect();
        return Err(BuildError::Invalid(format!(
            "no deck with height {} m{}; available heights: {} m",
            fmt_m(p.height),
            if p.deck_sizes.is_empty() {
                ""
            } else {
                " and the requested sizes"
            },
            hs.join(", ")
        )));
    }
    // Placement candidates: (id, size x, size y), largest area first, long
    // side along X first.
    let mut cands: Vec<(usize, u32, u32)> = Vec::new();
    for (i, o) in opts.iter().enumerate() {
        let (a, b) = (o.w.max(o.d), o.w.min(o.d));
        cands.push((i, a, b));
        if a != b {
            cands.push((i, b, a));
        }
    }
    cands.sort_by(|x, y| (y.1 * y.2).cmp(&(x.1 * x.2)).then(y.1.cmp(&x.1)));

    let cell = cands.iter().fold(0, |g, c| gcd(gcd(g, c.1), c.2)).max(1);
    let (w_mm, d_mm) = (mm(p.width), mm(p.depth));
    let (nx, ny) = ((w_mm / cell) as usize, (d_mm / cell) as usize);
    let mut grid = vec![false; nx * ny];

    let name = p.name.clone().unwrap_or_else(|| "Stage".into());
    let mut b = BatchBuilder::default();
    let group = b.add(
        &name,
        ObjectKind::Group,
        Transform::from_translation(p.center),
        None,
    );
    let decks_group = b.add(
        format!("{name} decks"),
        ObjectKind::Group,
        Transform::from_translation(p.center),
        Some(group),
    );
    let (x0, y0) = (p.center.x - p.width / 2.0, p.center.y - p.depth / 2.0);
    let mut placed = 0;
    let mut counts: Vec<(String, usize)> = Vec::new();
    for gy in 0..ny {
        for gx in 0..nx {
            if grid[gy * nx + gx] {
                continue;
            }
            for &(i, sx, sy) in &cands {
                let (cx, cy) = ((sx / cell) as usize, (sy / cell) as usize);
                if gx + cx > nx || gy + cy > ny {
                    continue;
                }
                if (gy..gy + cy).any(|y| (gx..gx + cx).any(|x| grid[y * nx + x])) {
                    continue;
                }
                for y in gy..gy + cy {
                    for x in gx..gx + cx {
                        grid[y * nx + x] = true;
                    }
                }
                let o = &opts[i];
                let rotated = sx != o.w;
                let pos = Vec3::new(
                    x0 + (gx as u32 * cell + sx / 2) as f32 / 1000.0,
                    y0 + (gy as u32 * cell + sy / 2) as f32 / 1000.0,
                    p.center.z,
                );
                let rot = if rotated {
                    Quat::from_rotation_z(FRAC_PI_2)
                } else {
                    Quat::IDENTITY
                };
                placed += 1;
                b.item(
                    format!("{name} deck {placed}"),
                    &o.id,
                    transform(pos, rot),
                    Some(decks_group),
                );
                match counts.iter_mut().find(|c| c.0 == o.id) {
                    Some(c) => c.1 += 1,
                    None => counts.push((o.id.clone(), 1)),
                }
                break;
            }
        }
    }
    let uncovered = grid.iter().filter(|c| !**c).count();
    let strip_x = (w_mm % cell) as f32 / 1000.0;
    let strip_y = (d_mm % cell) as f32 / 1000.0;
    if uncovered > 0 || strip_x > 0.0 || strip_y > 0.0 {
        b.warnings.push(format!(
            "stage not fully covered: {} cells of {} m² uncovered{}{}",
            uncovered,
            fmt_m((cell as f32 / 1000.0).powi(2)),
            if strip_x > 0.0 {
                format!(", {} m strip at +X", fmt_m(strip_x))
            } else {
                String::new()
            },
            if strip_y > 0.0 {
                format!(", {} m strip at +Y", fmt_m(strip_y))
            } else {
                String::new()
            },
        ));
    }

    // Stairs.
    let (xl, xr) = (x0, x0 + p.width);
    let (yf, yb) = (y0, y0 + p.depth);
    for side in &p.stairs {
        let stairs = catalog.items().iter().find_map(|i| match &i.params {
            ItemParams::Stairs(s) if mm(s.height).abs_diff(h_mm) <= 1 => Some((i, s)),
            _ => None,
        });
        let Some((item, spec)) = stairs else {
            b.warnings.push(format!(
                "no stairs for height {} m in the library",
                fmt_m(p.height)
            ));
            break;
        };
        let run = spec.depth();
        // Stairs climb along their local +Y towards the deck edge.
        let (pos, yaw) = match side {
            StairsSide::Front => (Vec3::new(p.center.x, yf - run, p.center.z), 0.0),
            StairsSide::Back => (
                Vec3::new(p.center.x, yb + run, p.center.z),
                std::f32::consts::PI,
            ),
            StairsSide::Left => (Vec3::new(xl - run, p.center.y, p.center.z), -FRAC_PI_2),
            StairsSide::Right => (Vec3::new(xr + run, p.center.y, p.center.z), FRAC_PI_2),
        };
        b.item(
            format!("{name} stairs {side:?}")
                .to_lowercase()
                .replacen("stage", "Stage", 1),
            &item.id,
            transform(pos, Quat::from_rotation_z(yaw)),
            Some(group),
        );
    }

    // Railings on the deck top along the edges.
    let rails: Vec<(u32, String)> = catalog
        .items()
        .iter()
        .filter_map(|i| match &i.params {
            ItemParams::Railing(r) => Some((mm(r.length), i.id.clone())),
            _ => None,
        })
        .collect();
    for side in &p.railings {
        if rails.is_empty() {
            b.warnings.push("no railing in the library".into());
            break;
        }
        let z = p.center.z + p.height;
        let (start, dir) = match side {
            Side::Back => (Vec3::new(xl, yb, z), Vec3::X),
            Side::Front => (Vec3::new(xl, yf, z), Vec3::X),
            Side::Left => (Vec3::new(xl, yf, z), Vec3::Y),
            Side::Right => (Vec3::new(xr, yf, z), Vec3::Y),
        };
        let len = if dir == Vec3::X { p.width } else { p.depth };
        let avail: Vec<u32> = rails.iter().map(|r| r.0).collect();
        let (pieces, left) = fill_lengths(&avail, mm(len));
        let rot = Quat::from_rotation_arc(Vec3::X, dir);
        let mut off = 0.0;
        for m in pieces {
            let id = &rails.iter().find(|r| r.0 == m).expect("listed").1;
            b.item(
                format!("{name} railing {side:?} {}", fmt_m(m as f32 / 1000.0))
                    .replace("Railing", "railing"),
                id,
                transform(start + dir * off, rot),
                Some(group),
            );
            off += m as f32 / 1000.0;
        }
        if left > 0 {
            b.warnings.push(format!(
                "{side:?} railing: {} m not covered",
                fmt_m(left as f32 / 1000.0)
            ));
        }
    }

    let deck_list: Vec<String> = counts.iter().map(|(id, n)| format!("{n}× {id}")).collect();
    let summary = format!(
        "{name}: {} × {} m at {} m height, {} decks ({}){}{}",
        fmt_m(p.width),
        fmt_m(p.depth),
        fmt_m(p.height),
        placed,
        deck_list.join(", "),
        if p.stairs.is_empty() {
            String::new()
        } else {
            format!(", stairs {:?}", p.stairs).to_lowercase()
        },
        if p.railings.is_empty() {
            String::new()
        } else {
            format!(", railings {:?}", p.railings).to_lowercase()
        },
    );
    Ok(b.finish("build stage", Some(group), summary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use by_core::{ObjectKind, Scene};

    fn items(scene: &Scene) -> Vec<(&str, Vec3, Quat)> {
        scene
            .objects
            .iter()
            .filter_map(|o| match &o.kind {
                ObjectKind::LibraryItem { item } => {
                    Some((item.as_str(), o.transform.translation, o.transform.rotation))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn ten_by_six_uses_2x1_decks() {
        let cat = Catalog::builtin();
        let out = stage(
            &cat,
            &StageOptions {
                width: 10.0,
                depth: 6.0,
                height: 1.0,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let mut scene = Scene::default();
        scene.apply(out.command).unwrap();
        let decks = items(&scene);
        assert_eq!(decks.len(), 30);
        assert!(decks.iter().all(|d| d.0 == "stage/deck/2000x1000/1000"));
        // Corner deck centered at (-4, -2.5).
        assert!(
            decks
                .iter()
                .any(|d| (d.1 - Vec3::new(-4.0, -2.5, 0.0)).length() < 1e-4)
        );
    }

    #[test]
    fn odd_sizes_use_smaller_decks() {
        let cat = Catalog::builtin();
        let out = stage(
            &cat,
            &StageOptions {
                width: 5.0,
                depth: 3.0,
                height: 0.4,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let mut scene = Scene::default();
        scene.apply(out.command).unwrap();
        let area: f32 = items(&scene)
            .iter()
            .map(|(id, ..)| match &cat.get(id).unwrap().params {
                ItemParams::Deck(d) => d.width * d.depth,
                _ => 0.0,
            })
            .sum();
        assert!((area - 15.0).abs() < 1e-4);
    }

    #[test]
    fn restricted_sizes_and_rotation() {
        let cat = Catalog::builtin();
        let out = stage(
            &cat,
            &StageOptions {
                width: 1.0,
                depth: 2.0,
                height: 1.0,
                deck_sizes: vec![[2.0, 1.0]],
                ..Default::default()
            },
        )
        .unwrap();
        let mut scene = Scene::default();
        scene.apply(out.command).unwrap();
        let d = items(&scene);
        assert_eq!(d.len(), 1);
        assert!((d[0].2 * Vec3::X - Vec3::Y).length() < 1e-5);
    }

    #[test]
    fn bad_height_errors() {
        let cat = Catalog::builtin();
        let err = stage(
            &cat,
            &StageOptions {
                height: 0.77,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("available heights"), "{err}");
    }

    #[test]
    fn stairs_and_railings() {
        let cat = Catalog::builtin();
        let out = stage(
            &cat,
            &StageOptions {
                width: 6.0,
                depth: 4.0,
                height: 1.0,
                stairs: vec![StairsSide::Front, StairsSide::Left],
                railings: vec![Side::Back],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let mut scene = Scene::default();
        scene.apply(out.command).unwrap();
        let all = items(&scene);
        let stairs: Vec<_> = all.iter().filter(|i| i.0.contains("stairs")).collect();
        assert_eq!(stairs.len(), 2);
        let ItemParams::Stairs(spec) = &cat.get(stairs[0].0).unwrap().params else {
            panic!()
        };
        // Front stairs top lands on the front edge (y = -2).
        let top = stairs[0].1 + stairs[0].2 * Vec3::new(0.0, spec.depth(), 0.0);
        assert!((top.y + 2.0).abs() < 1e-4, "{top}");
        // Left stairs top lands on the left edge (x = -3).
        let top = stairs[1].1 + stairs[1].2 * Vec3::new(0.0, spec.depth(), 0.0);
        assert!((top.x + 3.0).abs() < 1e-4, "{top}");
        let rails: Vec<_> = all.iter().filter(|i| i.0.contains("railing")).collect();
        assert_eq!(rails.len(), 3);
        assert!(
            rails
                .iter()
                .all(|r| (r.1.z - 1.0).abs() < 1e-5 && (r.1.y - 2.0).abs() < 1e-5)
        );
    }
}
