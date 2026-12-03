// Volumetric beam: in-scattering of a (soft-edged, gobo-masked,
// prism-split) light cone in homogeneous haze with a little animated noise.
//
// The mesh is a unit cylinder (x/z on the unit circle, y in [-1, 0]) with
// caps; the vertex shader places it as the bounding cone of the beam in
// world space from the uniforms (the entity transform only feeds frustum
// culling). Only the far faces are drawn (front faces culled), so every
// covered pixel runs the fragment shader once, also with the camera inside
// the beam. The fragment shader intersects the view ray analytically with
// the bounding cone, the length slab and the receiving plane and
// integrates along that segment.

import package::shaders::beam_common::{beam, beam_coords, beam_light};
import bevy_pbr::render::mesh_view_bindings::view;

struct ConeVertex {
    @location(0) position: vec3<f32>,
}

struct ConeOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
}

@vertex
fn vertex(v: ConeVertex) -> ConeOutput {
    let z = -v.position.y * beam.axis.w;
    // The polygon is inscribed in the circle; grow it slightly so it covers
    // the analytic cone.
    let radius = (beam.origin.w + z * beam.up.w) * 1.03 + 0.003;
    let p = beam.origin.xyz + beam.axis.xyz * z
        + (beam.right.xyz * v.position.x + beam.up.xyz * v.position.z) * radius;
    var out: ConeOutput;
    out.clip_position = view.clip_from_world * vec4<f32>(p, 1.0);
    out.world_position = p;
    return out;
}

// Ray segment [t0, t1] inside the bounding cone ∩ length slab ∩ lit side of
// the receiving plane. Empty when t1 <= t0.
fn cone_interval(ro: vec3<f32>, rd: vec3<f32>) -> vec2<f32> {
    let empty = vec2<f32>(1.0, 0.0);
    var lo = -1.0e9;
    var hi = 1.0e9;
    let axis = beam.axis.xyz;
    let len = beam.axis.w;
    let tan_b = max(beam.up.w, 1.0e-4);

    // Slab 0 <= z <= len.
    let z0 = dot(ro - beam.origin.xyz, axis);
    let vd = dot(rd, axis);
    if abs(vd) > 1.0e-6 {
        let ta = -z0 / vd;
        let tb = (len - z0) / vd;
        lo = max(lo, min(ta, tb));
        hi = min(hi, max(ta, tb));
    } else if z0 < 0.0 || z0 > len {
        return empty;
    }

    // Receiving plane.
    let s0 = dot(beam.plane.xyz, ro) + beam.plane.w;
    let sd = dot(beam.plane.xyz, rd);
    if abs(sd) > 1.0e-6 {
        let tp = -s0 / sd;
        if sd > 0.0 {
            lo = max(lo, tp);
        } else {
            hi = min(hi, tp);
        }
    } else if s0 < 0.0 {
        return empty;
    }

    // Cone (apex behind the lens so that the radius at z = 0 is the lens
    // radius). Inside the slab only the forward nappe exists, so the inside
    // set is one interval.
    let apex = beam.origin.xyz - axis * (beam.origin.w / tan_b);
    let k = 1.0 / (1.0 + tan_b * tan_b);
    let w = ro - apex;
    let wd = dot(w, axis);
    let a = vd * vd - k;
    let b = 2.0 * (vd * wd - k * dot(rd, w));
    let c = wd * wd - k * dot(w, w);
    if abs(a) < 1.0e-6 {
        if abs(b) > 1.0e-9 {
            let tl = -c / b;
            if b > 0.0 {
                lo = max(lo, tl);
            } else {
                hi = min(hi, tl);
            }
        } else if c < 0.0 {
            return empty;
        }
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            if a < 0.0 {
                return empty;
            }
        } else {
            let sq = sqrt(disc);
            let r1 = min((-b - sq) / (2.0 * a), (-b + sq) / (2.0 * a));
            let r2 = max((-b - sq) / (2.0 * a), (-b + sq) / (2.0 * a));
            if a < 0.0 {
                lo = max(lo, r1);
                hi = min(hi, r2);
            } else if lo < r1 {
                hi = min(hi, r1);
            } else {
                lo = max(lo, r2);
            }
        }
    }
    return vec2<f32>(lo, hi);
}

fn hash3(p: vec3<f32>) -> f32 {
    var q = fract(p * 0.1031);
    q += dot(q, q.zyx + 31.32);
    return fract((q.x + q.y) * q.z);
}

fn value_noise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let n000 = hash3(i);
    let n100 = hash3(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = hash3(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = hash3(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = hash3(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = hash3(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = hash3(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = hash3(i + vec3<f32>(1.0, 1.0, 1.0));
    let x00 = mix(n000, n100, u.x);
    let x10 = mix(n010, n110, u.x);
    let x01 = mix(n001, n101, u.x);
    let x11 = mix(n011, n111, u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
}

// Slowly drifting haze density variation, mean ~1.
fn haze_noise(p: vec3<f32>) -> f32 {
    let strength = beam.misc.z;
    if strength <= 0.0 {
        return 1.0;
    }
    let t = beam.misc.y;
    let drift = vec3<f32>(0.21, 0.05, 0.13) * t;
    let n = 0.6 * value_noise(p * 0.7 + drift) + 0.4 * value_noise(p * 1.9 - drift * 1.7);
    return mix(1.0, 0.2 + 1.6 * n, strength);
}

// Henyey-Greenstein phase function mixed with isotropic scattering:
// beams look brighter when looking into them.
fn phase(cos_theta: f32) -> f32 {
    let g = beam.misc.w;
    let hg = (1.0 - g * g) / pow(max(1.0 + g * g - 2.0 * g * cos_theta, 1.0e-4), 1.5);
    return 0.5 + 0.5 * hg;
}

// Scattered light at beam coordinates `b` per meter of path.
fn in_scatter(b: vec3<f32>) -> vec3<f32> {
    // Light per area falls off with the beam cross-section; r0 keeps the
    // lens end finite.
    let radius = beam.origin.w + max(b.z, 0.0) * beam.right.w;
    let density = 0.06 / (radius * radius + 0.03);
    // Gobos are blurred near the lens (out of focus there).
    let lod_bias = max(0.0, 1.5 - b.z) * 1.5;
    // Haze absorbs a little over distance.
    let extinction = exp(-0.03 * beam.color_mix.w * b.z);
    return beam_light(b, lod_bias) * density * extinction;
}

// Interleaved gradient noise for per-pixel ray-march jitter.
fn ign(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fragment(input: ConeOutput) -> @location(0) vec4<f32> {
    let ro = view.world_position;
    let to_frag = input.world_position - ro;
    let rd = normalize(to_frag);
    let seg = cone_interval(ro, rd);
    let t0 = max(seg.x, 0.0);
    let t1 = seg.y;
    if t1 <= t0 {
        discard;
    }
    let steps = i32(beam.misc.x);
    var acc = vec3<f32>(0.0);
    if steps <= 0 {
        // Cheap mode: one sample where the ray passes closest to the axis.
        let w0 = ro - beam.origin.xyz;
        let ad = dot(rd, beam.axis.xyz);
        let denom = max(1.0 - ad * ad, 1.0e-4);
        let tc = clamp((dot(w0, beam.axis.xyz) * ad - dot(w0, rd)) / denom, t0, t1);
        acc = in_scatter(beam_coords(ro + rd * tc)) * (t1 - t0);
    } else {
        let ds = (t1 - t0) / f32(steps);
        let jitter = ign(input.clip_position.xy);
        for (var i = 0; i < steps; i++) {
            let p = ro + rd * (t0 + (f32(i) + jitter) * ds);
            acc += in_scatter(beam_coords(p)) * haze_noise(p);
        }
        acc *= ds;
    }
    let col = acc * phase(dot(-rd, beam.axis.xyz)) * beam.color_a.w;
    // Additive (premultiplied blend with alpha 0).
    return vec4<f32>(max(col, vec3<f32>(0.0)), 0.0);
}
