//! DMX → [`FixtureState`] evaluation.

use crate::FixtureError;
use crate::color::{additive_primary, ct_tint, mul, normalize};
use crate::state::{CellState, ColorSplit, FixtureState, GoboRef, Shutter};
use by_gdtf::{ChannelFunction, DmxValue, FixtureType, GeometryKind, Wheel};

/// What a channel function controls (classified from the GDTF attribute).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Dimmer,
    Pan,
    Tilt,
    Shutter,
    Strobe,
    ColorAdd([f32; 3]),
    ColorSub(usize),
    /// `Color<n>` / `Color<n>WheelIndex`: slot via channel set, otherwise a
    /// (fractional) wheel position from the physical value.
    ColorWheel,
    ColorWheelSpin,
    /// CTO / CTC / CTB (physical in Kelvin, or 0..1 fraction).
    ColorTemp {
        warm: bool,
    },
    GoboSelect(u8),
    GoboSelectShake(u8),
    GoboWheelSpin(u8),
    GoboPos(u8),
    GoboPosRotate(u8),
    GoboPosShake(u8),
    Prism,
    PrismPos,
    PrismPosRotate,
    PrismWheelSpin,
    Zoom,
    Focus,
    Frost,
    Iris,
    Ignore,
}

/// Split `"Gobo12Pos"` with prefix `"Gobo"` into `(12, "Pos")`.
fn numbered<'a>(attr: &'a str, prefix: &str) -> Option<(u8, &'a str)> {
    let rest = attr.strip_prefix(prefix)?;
    let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    Some((rest[..digits].parse().ok()?, &rest[digits..]))
}

fn classify(attr: &str) -> Kind {
    match attr {
        "Dimmer" => return Kind::Dimmer,
        "Pan" => return Kind::Pan,
        "Tilt" => return Kind::Tilt,
        "CTO" | "CTC" => return Kind::ColorTemp { warm: true },
        "CTB" => return Kind::ColorTemp { warm: false },
        "Zoom" => return Kind::Zoom,
        "Iris" => return Kind::Iris,
        "StrobeFrequency" | "StrobeRate" => return Kind::Strobe,
        _ => {}
    }
    if let Some(s) = attr
        .strip_prefix("ColorAdd_")
        .or_else(|| attr.strip_prefix("ColorRGB_"))
    {
        return additive_primary(s)
            .map(Kind::ColorAdd)
            .unwrap_or(Kind::Ignore);
    }
    if let Some(s) = attr.strip_prefix("ColorSub_") {
        return match s {
            "C" => Kind::ColorSub(0),
            "M" => Kind::ColorSub(1),
            "Y" => Kind::ColorSub(2),
            _ => Kind::Ignore,
        };
    }
    if let Some((_, rest)) = numbered(attr, "Shutter") {
        return match rest {
            "" => Kind::Shutter,
            r if r.starts_with("Strobe") => Kind::Strobe,
            _ => Kind::Ignore,
        };
    }
    if let Some((_, rest)) = numbered(attr, "Color") {
        return match rest {
            "" | "WheelIndex" => Kind::ColorWheel,
            "WheelSpin" | "SelectSpin" => Kind::ColorWheelSpin,
            _ => Kind::Ignore,
        };
    }
    if let Some((n, rest)) = numbered(attr, "Gobo") {
        return match rest {
            "" | "WheelIndex" => Kind::GoboSelect(n),
            "SelectShake" | "WheelShake" => Kind::GoboSelectShake(n),
            "WheelSpin" | "SelectSpin" => Kind::GoboWheelSpin(n),
            "Pos" => Kind::GoboPos(n),
            "PosRotate" => Kind::GoboPosRotate(n),
            "PosShake" => Kind::GoboPosShake(n),
            _ => Kind::Ignore,
        };
    }
    if let Some((_, rest)) = numbered(attr, "Prism") {
        return match rest {
            "" => Kind::Prism,
            "Pos" => Kind::PrismPos,
            "PosRotate" => Kind::PrismPosRotate,
            "WheelSpin" | "SelectSpin" => Kind::PrismWheelSpin,
            _ => Kind::Ignore,
        };
    }
    if let Some((_, rest)) = numbered(attr, "Focus") {
        return if rest.is_empty() {
            Kind::Focus
        } else {
            Kind::Ignore
        };
    }
    if let Some((_, rest)) = numbered(attr, "Frost") {
        return if rest.is_empty() {
            Kind::Frost
        } else {
            Kind::Ignore
        };
    }
    Kind::Ignore
}

#[derive(Debug, Clone)]
struct RSet {
    name_lc: String,
    from: u32,
    to: u32,
    physical: Option<(f32, f32)>,
    slot: Option<u32>,
}

#[derive(Debug, Clone)]
struct RFunction {
    kind: Kind,
    name_lc: String,
    from: u32,
    to: u32,
    physical: (f32, f32),
    wheel: Option<usize>,
    sets: Vec<RSet>,
    /// (channel index, from, to) at the master's resolution.
    mode_master: Option<(usize, u32, u32)>,
}

#[derive(Debug, Clone)]
struct RChannel {
    /// 0-based offsets relative to the start slot, MSB first; empty = virtual.
    offsets: Vec<usize>,
    bytes: u8,
    default: u32,
    cell: Option<usize>,
    name: String,
    functions: Vec<RFunction>,
    /// Master of a `Multiply` relation: a dimmer acting through its
    /// followers does not additionally set the fixture intensity.
    multiply_master: bool,
}

/// A resolved GDTF `<Relation>`.
#[derive(Debug, Clone)]
struct RRelation {
    master: usize,
    follower: usize,
    /// Restrict to this follower function (lowercase name), if given.
    function: Option<String>,
    multiply: bool,
}

/// Evaluates a DMX universe into [`FixtureState`] for one fixture type and
/// mode. Construction resolves the GDTF mode once; [`evaluate`] is cheap.
///
/// [`evaluate`]: FixtureEvaluator::evaluate
#[derive(Debug, Clone)]
pub struct FixtureEvaluator {
    mode: String,
    footprint: usize,
    channels: Vec<RChannel>,
    relations: Vec<RRelation>,
    wheels: Vec<Wheel>,
    cells: Vec<String>,
    cell_beams: Vec<Vec<String>>,
    native_ct: f32,
    default_zoom: f32,
    pan_axis: Option<String>,
    tilt_axis: Option<String>,
}

fn sorted_ranges(froms: &[u32], max: u32) -> Vec<u32> {
    // For each item, `to` = next strictly greater `from` − 1, else max.
    froms
        .iter()
        .map(|&f| {
            froms
                .iter()
                .copied()
                .filter(|&g| g > f)
                .min()
                .map(|g| g - 1)
                .unwrap_or(max)
        })
        .collect()
}

/// Pick the channel named `name`, preferring one in `cell`.
fn find_channel(channels: &[RChannel], name: &str, cell: Option<usize>) -> Option<usize> {
    channels
        .iter()
        .position(|c| c.name == name && c.cell == cell)
        .or_else(|| channels.iter().position(|c| c.name == name))
}

impl FixtureEvaluator {
    /// Resolve `mode` of `ft`.
    pub fn new(ft: &FixtureType, mode: &str) -> Result<Self, FixtureError> {
        let dmx_mode = ft.mode(mode).ok_or_else(|| FixtureError::UnknownMode {
            mode: mode.to_string(),
            available: ft.dmx_modes.iter().map(|m| m.name.clone()).collect(),
        })?;
        let instances = ft.mode_channels(dmx_mode);
        let geos = ft.geometry_instances(dmx_mode);

        // Cells: geometry references, or else every beam when there are
        // several beams.
        let mut cells: Vec<String> = geos
            .iter()
            .filter(|g| matches!(g.geometry.kind, GeometryKind::Reference { .. }))
            .map(|g| g.geometry.name.clone())
            .collect();
        let mut cell_beams: Vec<Vec<String>> = (0..cells.len())
            .map(|i| {
                geos.iter()
                    .filter(|g| g.cell == Some(i) && g.geometry.beam().is_some())
                    .map(|g| g.path.clone())
                    .collect()
            })
            .collect();
        // geometry name → beam cell index (beam-cell mode only).
        let mut beam_cell_of_geometry: Vec<(String, usize)> = Vec::new();
        if cells.is_empty() {
            let beam_idx: Vec<usize> = (0..geos.len())
                .filter(|&i| geos[i].geometry.beam().is_some())
                .collect();
            if beam_idx.len() > 1 {
                for &bi in &beam_idx {
                    cells.push(geos[bi].geometry.name.clone());
                    cell_beams.push(vec![geos[bi].path.clone()]);
                }
                // Each geometry belongs to the nearest beam among itself
                // and its ancestors.
                for (gi, g) in geos.iter().enumerate() {
                    let mut cur = Some(gi);
                    while let Some(i) = cur {
                        if let Some(ci) = beam_idx.iter().position(|&b| b == i) {
                            beam_cell_of_geometry.push((g.geometry.name.clone(), ci));
                            break;
                        }
                        cur = geos[i].parent;
                    }
                }
            }
        }

        let mut channels: Vec<RChannel> = Vec::new();
        let mut pending_masters: Vec<(usize, usize, &ChannelFunction)> = Vec::new();
        for inst in instances.iter().filter(|c| c.dmx_break == 1) {
            let ch = inst.channel;
            let bytes = ch.bytes();
            let max = DmxValue::max_for(bytes);
            let funcs: Vec<&ChannelFunction> = ch.functions().collect();
            let froms: Vec<u32> = funcs
                .iter()
                .map(|f| f.dmx_from.to_resolution(bytes))
                .collect();
            let tos = sorted_ranges(&froms, max);
            let ci = channels.len();
            let mut functions = Vec::new();
            for (fi, f) in funcs.iter().enumerate() {
                let (from, to) = (froms[fi], tos[fi]);
                let set_froms: Vec<u32> = f
                    .channel_sets
                    .iter()
                    .map(|s| s.dmx_from.to_resolution(bytes))
                    .collect();
                let set_tos = sorted_ranges(&set_froms, to);
                let sets = f
                    .channel_sets
                    .iter()
                    .enumerate()
                    .map(|(si, s)| RSet {
                        name_lc: s.name.to_ascii_lowercase(),
                        from: set_froms[si],
                        to: set_tos[si].min(to),
                        physical: match (s.physical_from, s.physical_to) {
                            (Some(a), Some(b)) => Some((a, b)),
                            (Some(a), None) => Some((a, a)),
                            _ => None,
                        },
                        slot: s.wheel_slot_index,
                    })
                    .collect();
                if f.mode_master.is_some() {
                    pending_masters.push((ci, fi, f));
                }
                functions.push(RFunction {
                    kind: classify(&f.attribute),
                    name_lc: f.name.to_ascii_lowercase(),
                    from,
                    to,
                    physical: (f.physical_from, f.physical_to),
                    wheel: f
                        .wheel
                        .as_ref()
                        .and_then(|w| ft.wheels.iter().position(|x| &x.name == w)),
                    sets,
                    mode_master: None,
                });
            }
            let cell = inst.cell.or_else(|| {
                beam_cell_of_geometry
                    .iter()
                    .find(|(g, _)| *g == ch.geometry)
                    .map(|(_, c)| *c)
            });
            let base = |o: &u32| (*o as usize).saturating_sub(1);
            channels.push(RChannel {
                offsets: inst.offsets.iter().map(base).collect(),
                bytes,
                default: ch.default_value(),
                cell,
                name: ch.name(),
                functions,
                multiply_master: false,
            });
        }
        // Mode masters (prefer a master in the same cell).
        for (ci, fi, f) in pending_masters {
            let master_name = f.mode_master.as_deref().unwrap_or_default();
            let chan_name = master_name.split('.').next().unwrap_or(master_name);
            if let Some(mi) = find_channel(&channels, chan_name, channels[ci].cell) {
                let b = channels[mi].bytes;
                channels[ci].functions[fi].mode_master =
                    Some((mi, f.mode_from.to_resolution(b), f.mode_to.to_resolution(b)));
            }
        }
        // Relations: one per follower channel instance.
        let mut relations = Vec::new();
        for rel in &dmx_mode.relations {
            let multiply = !rel.relation_type.eq_ignore_ascii_case("Override");
            let master_name = rel.master.split('.').next().unwrap_or(&rel.master);
            let mut parts = rel.follower.split('.');
            let follower_name = parts.next().unwrap_or_default();
            let function = parts.nth(1).map(|s| s.to_ascii_lowercase());
            let followers: Vec<usize> = (0..channels.len())
                .filter(|&i| channels[i].name == follower_name)
                .collect();
            for fi in followers {
                if let Some(mi) = find_channel(&channels, master_name, channels[fi].cell) {
                    if mi == fi {
                        continue;
                    }
                    if multiply {
                        channels[mi].multiply_master = true;
                    }
                    relations.push(RRelation {
                        master: mi,
                        follower: fi,
                        function: function.clone(),
                        multiply,
                    });
                }
            }
        }

        let first_beam = ft
            .beams(dmx_mode)
            .into_iter()
            .next()
            .map(|(_, b)| b.clone());
        Ok(Self {
            mode: dmx_mode.name.clone(),
            footprint: ft.mode_footprint(&dmx_mode.name).unwrap_or(0),
            channels,
            relations,
            wheels: ft.wheels.clone(),
            cells,
            cell_beams,
            native_ct: first_beam
                .as_ref()
                .map(|b| b.color_temperature)
                .unwrap_or(6500.0),
            default_zoom: first_beam.as_ref().map(|b| b.beam_angle).unwrap_or(25.0),
            pan_axis: ft
                .axis_for_attribute(dmx_mode, "Pan")
                .map(|g| g.name.clone()),
            tilt_axis: ft
                .axis_for_attribute(dmx_mode, "Tilt")
                .map(|g| g.name.clone()),
        })
    }

    /// Name of the resolved DMX mode.
    pub fn mode(&self) -> &str {
        &self.mode
    }

    /// Number of DMX slots the fixture occupies.
    pub fn footprint(&self) -> usize {
        self.footprint
    }

    /// Geometry name of the axis driven by Pan, if any.
    pub fn pan_axis(&self) -> Option<&str> {
        self.pan_axis.as_deref()
    }

    /// Geometry name of the axis driven by Tilt, if any.
    pub fn tilt_axis(&self) -> Option<&str> {
        self.tilt_axis.as_deref()
    }

    /// Names of the cells, in [`FixtureState::cells`] order: geometry
    /// reference names, or beam geometry names for fixtures with several
    /// beams and no references.
    pub fn cell_names(&self) -> &[String] {
        &self.cells
    }

    fn raw(&self, ch: &RChannel, universe: &[u8; 512], start: usize) -> u32 {
        if ch.offsets.is_empty() {
            return ch.default;
        }
        ch.offsets.iter().fold(0u32, |acc, &o| {
            let v = universe.get(start + o).copied().unwrap_or(0);
            (acc << 8) | v as u32
        })
    }

    /// Evaluate the fixture patched at 0-based `start_slot` of `universe`.
    pub fn evaluate(&self, universe: &[u8; 512], start_slot: usize) -> FixtureState {
        let mut raws: Vec<u32> = self
            .channels
            .iter()
            .map(|c| self.raw(c, universe, start_slot))
            .collect();
        // Override relations replace the follower's DMX value.
        for r in self.relations.iter().filter(|r| !r.multiply) {
            let (mb, fb) = (
                self.channels[r.master].bytes,
                self.channels[r.follower].bytes,
            );
            raws[r.follower] = DmxValue::new(raws[r.master], mb).to_resolution(fb);
        }
        let mut main = Acc::default();
        let mut cells: Vec<Acc> = vec![Acc::default(); self.cells.len()];
        for (ci, ch) in self.channels.iter().enumerate() {
            let v = raws[ci];
            let active = ch.functions.iter().rev().find(|f| {
                v >= f.from
                    && v <= f.to
                    && f.mode_master
                        .is_none_or(|(mi, lo, hi)| (lo..=hi).contains(&raws[mi]))
            });
            let Some(f) = active else { continue };
            if ch.multiply_master && f.kind == Kind::Dimmer {
                continue; // acts through its followers
            }
            let factor: f32 = self
                .relations
                .iter()
                .filter(|r| {
                    r.multiply
                        && r.follower == ci
                        && r.function.as_ref().is_none_or(|n| *n == f.name_lc)
                })
                .map(|r| {
                    let m = &self.channels[r.master];
                    raws[r.master] as f32 / DmxValue::max_for(m.bytes).max(1) as f32
                })
                .product();
            let acc = match ch.cell {
                Some(c) if c < cells.len() => &mut cells[c],
                _ => &mut main,
            };
            self.apply(acc, f, v, factor);
        }
        self.compose(&main, &cells)
    }

    /// Wheel slot (1-based) and, between slots, the next slot and fraction.
    fn wheel_position(&self, wheel: usize, phys: f32, range_max: f32) -> (u32, Option<(u32, f32)>) {
        let n = self.wheels[wheel].slots.len().max(1) as f32;
        // Physical is a 1-based slot position, or an angle when the range
        // exceeds the slot count.
        let pos = if range_max > n + 1.0001 {
            1.0 + phys.rem_euclid(360.0) / 360.0 * n
        } else {
            phys
        };
        let pos = (pos - 1.0).rem_euclid(n) + 1.0;
        let a = pos.floor();
        let t = pos - a;
        let a = a as u32;
        let next = |s: u32| if s as f32 >= n { 1 } else { s + 1 };
        if t < 0.01 {
            (a, None)
        } else if t > 0.99 {
            (next(a), None)
        } else {
            (a, Some((next(a), t)))
        }
    }

    fn apply(&self, acc: &mut Acc, f: &RFunction, v: u32, factor: f32) {
        let set = f.sets.iter().find(|s| v >= s.from && v <= s.to);
        let (p0, p1, lo, hi) = match set.and_then(|s| s.physical.map(|p| (p, s))) {
            Some(((a, b), s)) => (a, b, s.from, s.to),
            None => (f.physical.0, f.physical.1, f.from, f.to),
        };
        let t = if hi > lo {
            (v - lo) as f32 / (hi - lo) as f32
        } else {
            0.0
        };
        let phys = (p0 + (p1 - p0) * t) * factor;
        let range_max = f.physical.0.abs().max(f.physical.1.abs());
        let norm = || {
            if range_max > 1.0001 {
                (phys / range_max).clamp(0.0, 1.0)
            } else {
                phys.clamp(0.0, 1.0)
            }
        };
        let set_slot = || -> Option<(usize, u32)> { Some((f.wheel?, set.and_then(|s| s.slot)?)) };
        // Exact slot from a set, else from the (rounded) physical value.
        let slot = || -> Option<(usize, u32)> {
            set_slot().or_else(|| {
                let w = f.wheel?;
                let i = phys.round();
                (i >= 1.0).then_some((w, i as u32))
            })
        };
        let shake_hz = |p: f32| {
            if range_max <= 1.0001 {
                0.5 + 9.5 * p.clamp(0.0, 1.0)
            } else {
                p.max(0.0)
            }
        };
        let gobo_ref = |w: usize, idx: u32| {
            let wheel = &self.wheels[w];
            let s = wheel.slot(idx)?;
            (!s.is_open()).then(|| GoboRef {
                wheel: wheel.name.clone(),
                slot: idx,
                name: s.name.clone(),
                media_file: s.media_file_name.clone(),
            })
        };
        match f.kind {
            Kind::Dimmer => acc.dimmer = Some(norm()),
            Kind::Pan => acc.pan = Some(phys),
            Kind::Tilt => acc.tilt = Some(phys),
            Kind::Shutter => {
                let name = set.map(|s| s.name_lc.as_str()).unwrap_or("");
                let open = if name.contains("closed") {
                    false
                } else if name.contains("open") {
                    true
                } else if f.name_lc.contains("closed") {
                    false
                } else if f.name_lc.contains("open") {
                    true
                } else {
                    norm() >= 0.5
                };
                acc.shutter = Some(if open { Shutter::Open } else { Shutter::Closed });
            }
            Kind::Strobe => {
                let hz = if range_max <= 1.0001 {
                    1.0 + 24.0 * phys
                } else {
                    phys
                };
                acc.shutter = Some(if hz > 0.0 {
                    Shutter::Strobe { hz }
                } else {
                    Shutter::Open
                });
            }
            Kind::ColorAdd(c) => {
                let n = norm();
                let a = acc.add.get_or_insert([0.0; 3]);
                for i in 0..3 {
                    a[i] += c[i] * n;
                }
            }
            Kind::ColorSub(i) => acc.sub[i] = norm(),
            Kind::ColorWheel => {
                let Some(w) = f.wheel else { return };
                let color = |idx: u32| {
                    self.wheels[w]
                        .slot(idx)
                        .map(|s| s.color.to_linear_srgb_normalized())
                };
                acc.color_spin = Some(0.0);
                if let Some((_, idx)) = set_slot() {
                    acc.wheel_color = color(idx);
                    acc.color_split = None;
                    return;
                }
                if phys < 1.0 && range_max <= self.wheels[w].slots.len() as f32 + 1.0001 {
                    return; // no slot addressed
                }
                let (a, split) = self.wheel_position(w, phys, range_max);
                match split {
                    None => {
                        acc.wheel_color = color(a);
                        acc.color_split = None;
                    }
                    Some((b, t)) => {
                        let (Some(ca), Some(cb)) = (color(a), color(b)) else {
                            return;
                        };
                        acc.wheel_color =
                            Some(std::array::from_fn(|i| ca[i] + (cb[i] - ca[i]) * t));
                        acc.color_split = Some(ColorSplit {
                            from: ca,
                            to: cb,
                            position: t,
                        });
                    }
                }
            }
            Kind::ColorWheelSpin => {
                acc.color_spin = Some(phys);
                acc.wheel_color = None;
                acc.color_split = None;
            }
            Kind::ColorTemp { warm } => {
                let target = if range_max > 100.0 {
                    phys
                } else {
                    // Fraction of a full correction, linear in mired.
                    let full = if warm { 3200.0 } else { 8000.0 };
                    let m0 = 1e6 / self.native_ct;
                    let m1 = 1e6 / full;
                    1e6 / (m0 + (m1 - m0) * norm())
                };
                acc.ct = Some(ct_tint(self.native_ct, target));
            }
            Kind::GoboSelect(n) | Kind::GoboSelectShake(n) | Kind::GoboWheelSpin(n) => {
                if acc.gobo_wheel_no.is_some_and(|m| m < n) {
                    return; // lower-numbered gobo wheel wins
                }
                acc.gobo_wheel_no = Some(n);
                acc.gobo_wheel_spin = Some(0.0);
                acc.gobo_shake = Some(0.0);
                match f.kind {
                    Kind::GoboWheelSpin(_) => {
                        acc.gobo = None;
                        acc.gobo_wheel_spin = Some(phys);
                    }
                    Kind::GoboSelectShake(_) => {
                        acc.gobo = slot().and_then(|(w, i)| gobo_ref(w, i));
                        acc.gobo_shake = Some(shake_hz(phys));
                    }
                    _ => {
                        acc.gobo = slot().and_then(|(w, i)| gobo_ref(w, i));
                        if set.is_some_and(|s| s.name_lc.contains("shake")) {
                            let hz = if set.and_then(|s| s.physical).is_some() {
                                shake_hz(phys)
                            } else {
                                2.0
                            };
                            acc.gobo_shake = Some(hz);
                        }
                    }
                }
            }
            Kind::GoboPos(1) => {
                acc.gobo_rot = Some(phys);
                acc.gobo_spin = Some(0.0);
            }
            Kind::GoboPosRotate(1) => acc.gobo_spin = Some(phys),
            Kind::GoboPosShake(1) => acc.gobo_shake = Some(shake_hz(phys)),
            Kind::Prism => {
                acc.prism = Some(slot().and_then(|(w, idx)| {
                    let s = self.wheels[w].slot(idx)?;
                    (!s.facets.is_empty()).then(|| s.facets.len().min(255) as u8)
                }));
                acc.prism_wheel_spin = Some(0.0);
            }
            Kind::PrismPos => {
                acc.prism_rot = Some(phys);
                acc.prism_spin = Some(0.0);
            }
            Kind::PrismPosRotate => acc.prism_spin = Some(phys),
            Kind::PrismWheelSpin => {
                acc.prism_wheel_spin = Some(phys);
                acc.prism = Some(None);
            }
            Kind::Zoom => acc.zoom = Some(phys),
            Kind::Focus => acc.focus = Some(norm()),
            Kind::Frost => acc.frost = Some(norm()),
            Kind::Iris => acc.iris = Some(norm()),
            Kind::GoboPos(_) | Kind::GoboPosRotate(_) | Kind::GoboPosShake(_) | Kind::Ignore => {}
        }
    }

    fn color_of(&self, acc: &Acc, inherit: Option<&Acc>) -> ([f32; 3], bool) {
        let add = acc.add.or_else(|| inherit.and_then(|m| m.add));
        let base = match add {
            Some(a) => {
                let m = a[0].max(a[1]).max(a[2]);
                if m > 1.0 {
                    [a[0] / m, a[1] / m, a[2] / m]
                } else {
                    a
                }
            }
            None => ct_tint(6500.0, self.native_ct),
        };
        let pick = |f: &dyn Fn(&Acc) -> Option<[f32; 3]>| f(acc).or_else(|| inherit.and_then(f));
        let sub = if acc.sub != [0.0; 3] {
            acc.sub
        } else {
            inherit.map(|m| m.sub).unwrap_or([0.0; 3])
        };
        let mut c = mul(base, [1.0 - sub[0], 1.0 - sub[1], 1.0 - sub[2]]);
        if let Some(w) = pick(&|a| a.wheel_color) {
            c = mul(c, w);
        }
        if let Some(t) = pick(&|a| a.ct) {
            c = mul(c, t);
        }
        (c, add.is_some())
    }

    fn compose(&self, main: &Acc, cells: &[Acc]) -> FixtureState {
        let (mut color, additive) = self.color_of(main, None);
        // Without a dimmer channel an additive fixture's intensity is its
        // brightest emitter.
        let mut intensity = match main.dimmer {
            Some(d) => d,
            None if additive => {
                let m = color[0].max(color[1]).max(color[2]);
                color = normalize(color);
                if m <= 0.0 {
                    color = [1.0; 3];
                }
                m
            }
            None => 1.0,
        };
        let master = main.dimmer.unwrap_or(1.0);
        let cell_states: Vec<CellState> = cells
            .iter()
            .zip(&self.cells)
            .zip(&self.cell_beams)
            .map(|((c, name), beams)| {
                let (mut cc, cell_add) = self.color_of(c, Some(main));
                let level = match c.dimmer {
                    Some(d) => d,
                    None if cell_add => {
                        let m = cc[0].max(cc[1]).max(cc[2]);
                        cc = normalize(cc);
                        if m <= 0.0 {
                            cc = [1.0; 3];
                        }
                        m
                    }
                    None => 1.0,
                };
                CellState {
                    geometry: name.clone(),
                    intensity: (level * master).clamp(0.0, 1.0),
                    color: cc,
                    beams: beams.clone(),
                }
            })
            .collect();
        if !cell_states.is_empty() {
            intensity = cell_states.iter().map(|c| c.intensity).fold(0.0, f32::max);
        }
        let d = FixtureState::dark();
        FixtureState {
            intensity: intensity.clamp(0.0, 1.0),
            pan_deg: main.pan.unwrap_or(0.0),
            tilt_deg: main.tilt.unwrap_or(0.0),
            color,
            zoom_deg: main.zoom.unwrap_or(self.default_zoom),
            focus: main.focus.unwrap_or(d.focus),
            shutter: main.shutter.unwrap_or(Shutter::Open),
            gobo: main.gobo.clone(),
            gobo_rotation_deg: main.gobo_rot.unwrap_or(0.0),
            gobo_spin_dps: main.gobo_spin.unwrap_or(0.0),
            prism: main.prism.flatten(),
            frost: main.frost.unwrap_or(0.0),
            iris: main.iris.unwrap_or(1.0),
            cells: cell_states,
            color_wheel_spin_dps: main.color_spin.unwrap_or(0.0),
            color_split: main.color_split,
            prism_rotation_deg: main.prism_rot.unwrap_or(0.0),
            prism_spin_dps: main.prism_spin.unwrap_or(0.0),
            prism_wheel_spin_dps: main.prism_wheel_spin.unwrap_or(0.0),
            gobo_wheel_spin_dps: main.gobo_wheel_spin.unwrap_or(0.0),
            gobo_shake_hz: main.gobo_shake.unwrap_or(0.0),
        }
    }
}

/// Per-geometry accumulator of evaluated attributes.
#[derive(Debug, Clone, Default)]
struct Acc {
    dimmer: Option<f32>,
    pan: Option<f32>,
    tilt: Option<f32>,
    add: Option<[f32; 3]>,
    sub: [f32; 3],
    wheel_color: Option<[f32; 3]>,
    color_split: Option<ColorSplit>,
    color_spin: Option<f32>,
    ct: Option<[f32; 3]>,
    shutter: Option<Shutter>,
    gobo_wheel_no: Option<u8>,
    gobo: Option<GoboRef>,
    gobo_rot: Option<f32>,
    gobo_spin: Option<f32>,
    gobo_wheel_spin: Option<f32>,
    gobo_shake: Option<f32>,
    prism: Option<Option<u8>>,
    prism_rot: Option<f32>,
    prism_spin: Option<f32>,
    prism_wheel_spin: Option<f32>,
    zoom: Option<f32>,
    focus: Option<f32>,
    frost: Option<f32>,
    iris: Option<f32>,
}
