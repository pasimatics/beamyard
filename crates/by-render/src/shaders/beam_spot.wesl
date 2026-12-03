// Projected gobo / prism / color split on the surface a beam lands on.
//
// Bevy's own spot light cookies (`SpotLightTexture`) need clustered decals
// (storage buffers, binding arrays), which WebGL2 lacks. Instead the
// fixture's spot light lights its whole (bounding) cone evenly and this
// quad, lying on the receiving surface, multiplies the framebuffer by
// `wanted light / spot light` (multiply blending): it cuts the gobo
// pattern out of the light, splits it into prism facets and tints the
// halves of a color split. The light's own shading and shadows stay.

import package::shaders::beam_common::{beam, beam_coords, beam_light};
import bevy_pbr::render::forward_io::VertexOutput;

@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let p = input.world_position.xyz;
    let b = beam_coords(p);
    if b.z <= 0.0 {
        return vec4<f32>(1.0);
    }
    // Spot light attenuation exactly as Bevy computes it.
    let cd = b.z / max(length(p - beam.origin.xyz), 1.0e-4);
    let cos_outer = beam.spot.x;
    let cos_inner = beam.spot.y;
    let a = clamp((cd - cos_outer) / max(cos_inner - cos_outer, 1.0e-4), 0.0, 1.0);
    let spot = a * a;
    if spot < 0.02 {
        return vec4<f32>(1.0);
    }
    let wanted = beam_light(b, 0.0) * beam.spot.z;
    let ratio = wanted / (spot * max(beam.color_mix.rgb, vec3<f32>(0.03)));
    return vec4<f32>(clamp(ratio, vec3<f32>(0.0), vec3<f32>(8.0)), 1.0);
}
