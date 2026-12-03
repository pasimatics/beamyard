//! The built-in catalog. `assets/library/catalog.ron` is generated from this
//! (see `tests/catalog_file.rs`; regenerate with `BY_LIBRARY_BLESS=1`).

use crate::{
    atmosphere::{AtmosphereKind, HazerSpec},
    catalog::{Category, ItemParams, LibraryItem, MaterialHint},
    props::{BoxSpec, DeskSpec, LineArraySpec, MannequinSpec, SpeakerSpec},
    rigging::{BridleSpec, ClampSpec, HoistSpec, PipeSpec},
    stage::{DeckSpec, RailingSpec, RiserSpec, StairsSpec},
    truss::{GroundSupportPart, GroundSupportSpec, TrussArm, TrussProfile, TrussShape, TrussSpec},
    video::{LedWallSpec, ScreenSpec},
};

/// Straight truss lengths in millimeters.
pub const TRUSS_LENGTHS_MM: [u32; 7] = [500, 1000, 1500, 2000, 2500, 3000, 4000];

/// A generic truss family.
struct Family {
    /// Id code, e.g. `"f34"` (size digit + chord count).
    code: &'static str,
    profile: TrussProfile,
    width: f32,
    chord: f32,
    brace: f32,
    /// Approximate weight per meter (kg).
    kg_per_m: f32,
}

const FAMILIES: [Family; 9] = [
    fam("f22", TrussProfile::Ladder, 0.22, 0.048, 0.016, 2.0),
    fam("f32", TrussProfile::Ladder, 0.29, 0.05, 0.018, 2.4),
    fam("f23", TrussProfile::Triangle, 0.22, 0.048, 0.016, 2.8),
    fam("f33", TrussProfile::Triangle, 0.29, 0.05, 0.018, 3.8),
    fam("f43", TrussProfile::Triangle, 0.39, 0.05, 0.02, 5.0),
    fam("f24", TrussProfile::Square, 0.22, 0.048, 0.016, 3.5),
    fam("f34", TrussProfile::Square, 0.29, 0.05, 0.018, 5.0),
    fam("f44", TrussProfile::Square, 0.39, 0.05, 0.02, 6.5),
    fam("f54", TrussProfile::Square, 0.52, 0.051, 0.02, 9.0),
];

const fn fam(
    code: &'static str,
    profile: TrussProfile,
    width: f32,
    chord: f32,
    brace: f32,
    kg_per_m: f32,
) -> Family {
    Family {
        code,
        profile,
        width,
        chord,
        brace,
        kg_per_m,
    }
}

impl Family {
    fn label(&self) -> String {
        let kind = match self.profile {
            TrussProfile::Ladder => "Ladder truss 2-chord",
            TrussProfile::Triangle => "Triangle truss 3-chord",
            TrussProfile::Square => "Box truss 4-chord",
        };
        format!(
            "{kind} {} mm ({}-style)",
            (self.width * 1000.0).round(),
            self.code.to_uppercase()
        )
    }

    fn spec(&self, shape: TrussShape) -> TrussSpec {
        TrussSpec {
            profile: self.profile,
            width: self.width,
            chord_diameter: self.chord,
            brace_diameter: self.brace,
            shape,
        }
    }

    fn tags(&self, extra: &[&str]) -> Vec<String> {
        let profile = match self.profile {
            TrussProfile::Ladder => "ladder",
            TrussProfile::Triangle => "triangle",
            TrussProfile::Square => "square",
        };
        let mut t = vec![
            "truss".to_string(),
            profile.to_string(),
            self.code.to_string(),
        ];
        t.extend(extra.iter().map(|s| s.to_string()));
        t
    }
}

fn round1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

fn tags(t: &[&str]) -> Vec<String> {
    t.iter().map(|s| s.to_string()).collect()
}

fn item(
    id: impl Into<String>,
    name: impl Into<String>,
    category: Category,
    material: MaterialHint,
    params: ItemParams,
    weight_kg: Option<f32>,
    tags: Vec<String>,
) -> LibraryItem {
    LibraryItem {
        id: id.into(),
        name: name.into(),
        category,
        material,
        params,
        weight_kg,
        tags,
    }
}

fn truss_items(out: &mut Vec<LibraryItem>) {
    use TrussArm::*;
    for f in &FAMILIES {
        for mm in TRUSS_LENGTHS_MM {
            let len = mm as f32 / 1000.0;
            out.push(item(
                format!("truss/{}/{mm}", f.code),
                format!("{}, {len} m", f.label()),
                Category::Truss,
                MaterialHint::Aluminium,
                ItemParams::Truss(f.spec(TrussShape::Straight { length: len })),
                Some(round1(f.kg_per_m * len + 0.6)),
                f.tags(&["straight"]),
            ));
        }
        if f.profile != TrussProfile::Square {
            continue;
        }
        let junctions: [(&str, &str, Vec<TrussArm>); 6] = [
            ("corner-2way-90", "2-way corner 90°", vec![NegX, PosY]),
            ("corner-3way", "3-way corner", vec![NegX, PosY, NegZ]),
            ("t-piece", "T-piece 3-way", vec![NegX, PosX, PosY]),
            ("cross-4way", "Cross 4-way", vec![NegX, PosX, NegY, PosY]),
            ("t-4way", "4-way T (down)", vec![NegX, PosX, PosY, NegZ]),
            (
                "cube-6way",
                "Box corner / cube 6-way",
                TrussArm::ALL.to_vec(),
            ),
        ];
        for (code, label, arms) in junctions {
            out.push(item(
                format!("truss/{}/{code}", f.code),
                format!("{}, {label}", f.label()),
                Category::Truss,
                MaterialHint::Aluminium,
                ItemParams::Truss(f.spec(TrussShape::Junction {
                    arms,
                    arm_length: 0.0,
                })),
                Some(round1(f.kg_per_m * f.width * 3.0 + 1.0)),
                f.tags(&["junction", "corner"]),
            ));
        }
        for (radius_mm, angle) in [(2000u32, 90u32), (3000, 45), (3000, 90), (5000, 30)] {
            let radius = radius_mm as f32 / 1000.0;
            let len = radius * (angle as f32).to_radians();
            out.push(item(
                format!("truss/{}/arc-r{radius_mm}-{angle}", f.code),
                format!("{}, circle segment r {radius} m / {angle}°", f.label()),
                Category::Truss,
                MaterialHint::Aluminium,
                ItemParams::Truss(f.spec(TrussShape::Arc {
                    radius,
                    angle_deg: angle as f32,
                })),
                Some(round1(f.kg_per_m * len * 1.1 + 0.6)),
                f.tags(&["arc", "circle"]),
            ));
        }
    }

    // Ground support for the 290 and 390 box families.
    for (code, width) in [("f34", 0.29f32), ("f44", 0.39)] {
        let gs = |part| GroundSupportSpec {
            truss_width: width,
            part,
        };
        let label = format!("{} mm box truss", (width * 1000.0).round());
        out.push(item(
            format!("truss/ground/{code}/base-plate"),
            format!("Ground support base plate ({label})"),
            Category::Truss,
            MaterialHint::BlackSteel,
            ItemParams::GroundSupport(gs(GroundSupportPart::BasePlate {
                size: 0.8,
                thickness: 0.012,
            })),
            Some(48.0),
            tags(&["truss", "ground-support", "base", code]),
        ));
        for mm in [1000u32, 2000, 3000] {
            let h = mm as f32 / 1000.0;
            out.push(item(
                format!("truss/ground/{code}/tower-{mm}"),
                format!("Ground support tower section {h} m ({label})"),
                Category::Truss,
                MaterialHint::Aluminium,
                ItemParams::GroundSupport(gs(GroundSupportPart::Tower { height: h })),
                Some(round1(width * 18.0 * h + 0.6)),
                tags(&["truss", "ground-support", "tower", code]),
            ));
        }
        out.push(item(
            format!("truss/ground/{code}/sleeve-block"),
            format!("Ground support sleeve block ({label})"),
            Category::Truss,
            MaterialHint::Aluminium,
            ItemParams::GroundSupport(gs(GroundSupportPart::Sleeve { height: 0.6 })),
            Some(22.0),
            tags(&["truss", "ground-support", "sleeve", code]),
        ));
    }
}

fn stage_items(out: &mut Vec<LibraryItem>) {
    for (w, d, kg) in [
        (2.0f32, 1.0f32, 40.0f32),
        (2.0, 0.5, 22.0),
        (1.0, 1.0, 21.0),
    ] {
        for h_mm in [200u32, 400, 600, 800, 1000, 1200] {
            let h = h_mm as f32 / 1000.0;
            let (wm, dm) = ((w * 1000.0) as u32, (d * 1000.0) as u32);
            out.push(item(
                format!("stage/deck/{wm}x{dm}/{h_mm}"),
                format!("Stage deck {w} × {d} m, height {h} m"),
                Category::Stage,
                MaterialHint::StageDeck,
                ItemParams::Deck(DeckSpec {
                    width: w,
                    depth: d,
                    height: h,
                    frame_height: 0.1,
                    legs: if w * d >= 2.0 { 6 } else { 4 },
                    leg_size: 0.05,
                }),
                Some(round1(kg + 4.0 * h * 1.5)),
                tags(&["stage", "deck", "platform"]),
            ));
        }
    }
    for h_mm in [400u32, 600, 800, 1000, 1200] {
        let h = h_mm as f32 / 1000.0;
        out.push(item(
            format!("stage/stairs/1000/{h_mm}"),
            format!("Stage stairs 1 m wide to {h} m"),
            Category::Stage,
            MaterialHint::StageDeck,
            ItemParams::Stairs(StairsSpec {
                width: 1.0,
                height: h,
                max_riser: 0.18,
                tread: 0.28,
            }),
            None,
            tags(&["stage", "stairs"]),
        ));
    }
    for mm in [1000u32, 2000] {
        let l = mm as f32 / 1000.0;
        out.push(item(
            format!("stage/railing/{mm}"),
            format!("Stage railing {l} m"),
            Category::Stage,
            MaterialHint::BlackSteel,
            ItemParams::Railing(RailingSpec {
                length: l,
                height: 1.0,
                post_spacing: 1.0,
                tube: 0.04,
            }),
            Some(round1(6.0 * l)),
            tags(&["stage", "railing", "safety"]),
        ));
    }
    for (id, name, w, d, h, wheels) in [
        (
            "stage/riser/2000x2000x400",
            "Rolling riser 2 × 2 m, 0.4 m",
            2.0,
            2.0,
            0.4,
            true,
        ),
        (
            "stage/riser/2000x1000x200",
            "Riser 2 × 1 m, 0.2 m",
            2.0,
            1.0,
            0.2,
            false,
        ),
    ] {
        out.push(item(
            id,
            name,
            Category::Stage,
            MaterialHint::StageDeck,
            ItemParams::Riser(RiserSpec {
                width: w,
                depth: d,
                height: h,
                wheels,
            }),
            None,
            tags(&["stage", "riser"]),
        ));
    }
}

fn rigging_items(out: &mut Vec<LibraryItem>) {
    for (cap, body, kg, chains) in [
        ("500kg", [0.25f32, 0.3, 0.4], 45.0f32, [2.0f32, 5.0, 10.0]),
        ("1000kg", [0.3, 0.35, 0.5], 60.0, [2.0, 5.0, 10.0]),
    ] {
        for chain in chains {
            out.push(item(
                format!("rigging/hoist/{cap}/{chain}m"),
                format!("Chain hoist {cap}, {chain} m chain"),
                Category::Rigging,
                MaterialHint::BlackSteel,
                ItemParams::Hoist(HoistSpec {
                    chain_length: chain,
                    body,
                }),
                Some(round1(kg + 1.1 * chain)),
                tags(&["rigging", "hoist", "motor"]),
            ));
        }
    }
    for mm in [1000u32, 2000, 3000, 4000, 6000] {
        let l = mm as f32 / 1000.0;
        out.push(item(
            format!("rigging/pipe/{mm}"),
            format!("Pipe / batten Ø48 mm, {l} m"),
            Category::Rigging,
            MaterialHint::Steel,
            ItemParams::Pipe(PipeSpec {
                length: l,
                diameter: 0.048,
            }),
            Some(round1(4.4 * l)),
            tags(&["rigging", "pipe", "batten"]),
        ));
    }
    for d_mm in [48u32, 51] {
        out.push(item(
            format!("rigging/clamp/{d_mm}"),
            format!("Half coupler clamp for Ø{d_mm} mm tube"),
            Category::Rigging,
            MaterialHint::Aluminium,
            ItemParams::Clamp(ClampSpec {
                tube_diameter: d_mm as f32 / 1000.0,
            }),
            Some(0.3),
            tags(&["rigging", "clamp"]),
        ));
    }
    for mm in [2000u32, 4000] {
        let span = mm as f32 / 1000.0;
        out.push(item(
            format!("rigging/bridle/{mm}"),
            format!("Two-leg bridle, span {span} m"),
            Category::Rigging,
            MaterialHint::Steel,
            ItemParams::Bridle(BridleSpec {
                span,
                height: span / 2.0,
            }),
            None,
            tags(&["rigging", "bridle", "steel"]),
        ));
    }
}

fn video_items(out: &mut Vec<LibraryItem>) {
    for (cols, rows) in [(1u32, 1u32), (4, 3), (8, 4), (12, 6), (16, 9)] {
        out.push(item(
            format!("video/led/500/{cols}x{rows}"),
            format!(
                "LED wall {cols} × {rows} tiles (500 mm), {} × {} m",
                cols as f32 * 0.5,
                rows as f32 * 0.5
            ),
            Category::Video,
            MaterialHint::LedPanel,
            ItemParams::LedWall(LedWallSpec {
                cols,
                rows,
                tile_size: 0.5,
                depth: 0.08,
                flying_bar: rows > 1,
                pixel_pitch_mm: Some(3.9),
            }),
            Some(round1(8.0 * (cols * rows) as f32)),
            tags(&["video", "led", "wall"]),
        ));
    }
    for (id, name, w, h, e) in [
        (
            "video/screen/4000x2250",
            "Projection screen 4 × 2.25 m (16:9)",
            4.0,
            2.25,
            1.0,
        ),
        (
            "video/screen/6000x3375",
            "Projection screen 6 × 3.375 m (16:9)",
            6.0,
            3.375,
            1.0,
        ),
        (
            "video/screen/3000x2250",
            "Projection screen 3 × 2.25 m (4:3)",
            3.0,
            2.25,
            0.8,
        ),
    ] {
        out.push(item(
            id,
            name,
            Category::Video,
            MaterialHint::BlackSteel,
            ItemParams::Screen(ScreenSpec {
                width: w,
                height: h,
                frame: 0.08,
                elevation: e,
            }),
            None,
            tags(&["video", "screen", "projection"]),
        ));
    }
}

fn atmosphere_items(out: &mut Vec<LibraryItem>) {
    for (id, name, kind, size, kg) in [
        (
            "atmosphere/hazer",
            "Hazer",
            AtmosphereKind::Hazer,
            [0.3f32, 0.55, 0.3],
            14.0f32,
        ),
        (
            "atmosphere/fogger",
            "Fog machine",
            AtmosphereKind::Fogger,
            [0.35, 0.6, 0.28],
            18.0,
        ),
        (
            "atmosphere/low-fog",
            "Low fog machine",
            AtmosphereKind::LowFog,
            [0.6, 0.8, 0.45],
            40.0,
        ),
    ] {
        out.push(item(
            id,
            name,
            Category::Atmosphere,
            MaterialHint::BlackPlastic,
            ItemParams::Hazer(HazerSpec { kind, size }),
            Some(kg),
            tags(&["atmosphere", "haze", "fog"]),
        ));
    }
}

fn props_items(out: &mut Vec<LibraryItem>) {
    out.push(item(
        "props/mannequin/1800",
        "Human figure 1.8 m",
        Category::Props,
        MaterialHint::Mannequin,
        ItemParams::Mannequin(MannequinSpec { height: 1.8 }),
        None,
        tags(&["props", "human", "scale"]),
    ));
    for (id, name, w, d, screens) in [
        (
            "props/desk/console-large",
            "Lighting console (large) on table",
            1.4f32,
            0.8f32,
            3u32,
        ),
        (
            "props/desk/console-compact",
            "Lighting console (compact) on table",
            0.8,
            0.6,
            1,
        ),
    ] {
        out.push(item(
            id,
            name,
            Category::Props,
            MaterialHint::BlackPlastic,
            ItemParams::Desk(DeskSpec {
                width: w,
                depth: d,
                table_height: 0.75,
                screens,
            }),
            None,
            tags(&["props", "desk", "console", "foh"]),
        ));
    }
    for (id, name, size, drivers, kg) in [
        (
            "props/speaker/point-source",
            "Point-source speaker",
            [0.4f32, 0.4, 0.65],
            2u32,
            25.0f32,
        ),
        ("props/speaker/sub", "Subwoofer", [0.6, 0.8, 0.6], 1, 60.0),
    ] {
        out.push(item(
            id,
            name,
            Category::Props,
            MaterialHint::BlackPlastic,
            ItemParams::Speaker(SpeakerSpec { size, drivers }),
            Some(kg),
            tags(&["props", "audio", "speaker"]),
        ));
    }
    for n in [6u32, 8, 12] {
        out.push(item(
            format!("props/line-array/{n}"),
            format!("Line array hang, {n} boxes"),
            Category::Props,
            MaterialHint::BlackPlastic,
            ItemParams::LineArray(LineArraySpec {
                boxes: n,
                box_size: [0.8, 0.5, 0.25],
                splay_deg: 2.0,
            }),
            Some(round1(35.0 * n as f32 + 30.0)),
            tags(&["props", "audio", "line-array", "flown"]),
        ));
    }
    for (id, name, size) in [
        (
            "props/box/flightcase",
            "Flight case 1.2 × 0.6 × 0.8 m",
            [1.2f32, 0.6, 0.8],
        ),
        ("props/box/cube-1m", "Cube 1 m", [1.0, 1.0, 1.0]),
    ] {
        out.push(item(
            id,
            name,
            Category::Props,
            MaterialHint::BlackPlastic,
            ItemParams::Box(BoxSpec { size }),
            None,
            tags(&["props", "box"]),
        ));
    }
}

/// All built-in items.
pub(crate) fn items() -> Vec<LibraryItem> {
    let mut out = Vec::new();
    truss_items(&mut out);
    stage_items(&mut out);
    rigging_items(&mut out);
    video_items(&mut out);
    atmosphere_items(&mut out);
    props_items(&mut out);
    out
}
