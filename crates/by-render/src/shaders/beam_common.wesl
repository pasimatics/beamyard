// Shared beam description and light profile for the volumetric beam cone
// (`beam.wesl`) and the projected gobo on surfaces (`beam_spot.wesl`).
//
// Written for WebGL2 as well: uniforms only, no storage buffers, explicit
// LOD texture sampling (allowed in loops / non-uniform control flow).
//
// Beam space: `z` runs along `axis` from the lens (`origin`), the lateral
// position is measured along `right`/`up`. A point belongs to a facet when
// its lateral offset, divided by the facet radius at that `z`, lies in the
// unit disc (`q` below).

struct BeamUniform {
    // rgb: color of the beam (or of the "from" side of a color split),
    // w: overall gain (intensity × haze × opacity).
    color_a: vec4<f32>,
    // rgb: "to" color of a color split, w: split position 0..1 (< 0: none).
    color_b: vec4<f32>,
    // rgb: blended color the spot light uses, w: haze density 0..1.
    color_mix: vec4<f32>,
    // xyz: lens center (world), w: lens radius (m).
    origin: vec4<f32>,
    // xyz: beam direction (unit), w: length of the drawn cone (m).
    axis: vec4<f32>,
    // xyz: lateral axis 1 (unit), w: tan(half beam angle) of one facet.
    right: vec4<f32>,
    // xyz: lateral axis 2 (unit), w: tan(half angle) of the bounding cone.
    up: vec4<f32>,
    // x: edge softness 0..1, y: hotspot (center boost), z: prism facets
    // (0/1 = none), w: tan(prism facet deviation).
    shape: vec4<f32>,
    // x: gobo rotation (rad), y: 1 = gobo in, z: gobo blur (mip level),
    // w: prism rotation (rad).
    gobo: vec4<f32>,
    // Receiving surface: xyz normal, w offset; dot(n, p) + w >= 0 is lit
    // space (the beam ends where it crosses the plane).
    plane: vec4<f32>,
    // x: ray-march steps (0 = single analytic sample), y: time (s),
    // z: haze noise strength 0..1, w: scattering anisotropy g.
    misc: vec4<f32>,
    // x: cos(outer), y: cos(inner) of the fixture's spot light,
    // z: gain of the projected gobo, w: unused.
    spot: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> beam: BeamUniform;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var gobo_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var gobo_sampler: sampler;

const TAU: f32 = 6.28318530718;

fn rotate2(p: vec2<f32>, a: f32) -> vec2<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

// Light passing one facet at normalized facet coordinates `q` (unit disc =
// beam edge), as linear RGB relative to the beam color.
fn facet_light(q: vec2<f32>, lod_bias: f32) -> vec3<f32> {
    let r2 = dot(q, q);
    let soft = max(beam.shape.x, 0.02);
    if r2 >= 1.0 {
        return vec3<f32>(0.0);
    }
    let r = sqrt(r2);
    var t = 1.0 - smoothstep(1.0 - soft, 1.0, r);
    // Field vs. beam angle: brighter center.
    t *= 1.0 - beam.shape.y * r2;
    if beam.gobo.y > 0.5 {
        let g = rotate2(q, -beam.gobo.x);
        let uv = g * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
        t *= textureSampleLevel(gobo_texture, gobo_sampler, uv, beam.gobo.z + lod_bias).r;
    }
    var col = beam.color_a.rgb;
    if beam.color_b.w >= 0.0 {
        // The wheel moves in from +x: the fraction `position` of the beam
        // shows color_b.
        let edge = 1.0 - 2.0 * beam.color_b.w;
        let s = smoothstep(edge - 0.04 - soft * 0.3, edge + 0.04 + soft * 0.3, q.x);
        col = mix(beam.color_a.rgb, beam.color_b.rgb, s);
    }
    return col * t;
}

// Beam coordinates of a world point: (lateral x, lateral y, z).
fn beam_coords(p: vec3<f32>) -> vec3<f32> {
    let d = p - beam.origin.xyz;
    return vec3<f32>(dot(d, beam.right.xyz), dot(d, beam.up.xyz), dot(d, beam.axis.xyz));
}

// Light of all facets at beam coordinates `b` (see `beam_coords`), linear
// RGB relative to the beam color, averaged over the facets.
fn beam_light(b: vec3<f32>, lod_bias: f32) -> vec3<f32> {
    let z = b.z;
    if z <= 0.0 {
        return vec3<f32>(0.0);
    }
    let radius = beam.origin.w + z * beam.right.w;
    let facets = i32(max(beam.shape.z, 1.0));
    if facets <= 1 {
        return facet_light(b.xy / radius, lod_bias);
    }
    var sum = vec3<f32>(0.0);
    let dphi = TAU / f32(facets);
    for (var k = 0; k < facets; k++) {
        let phi = beam.gobo.w + f32(k) * dphi;
        let c = vec2<f32>(cos(phi), sin(phi)) * (beam.shape.w * z);
        sum += facet_light((b.xy - c) / radius, lod_bias);
    }
    return sum / f32(facets);
}
