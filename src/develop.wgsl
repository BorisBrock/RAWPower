struct Params {
    // One value per tool, in the order of `TOOLS` in tools.rs.
    values: array<vec4f, 4>,
    // Orientation: transpose, flip x, flip y; and 1 for previews by the camera.
    flips: vec4f,
    // Place in the upright photo, from 0 to 1, of the viewport's top left corner,
    // and the ways from there to the top right and bottom left corners.
    corner_and_right: vec4f,
    down: vec4f,
    // Shown outside of the photo.
    background: vec4f,
}

const EXPOSURE = 0u; // In stops; all others range from -1 to 1.
const BRIGHTNESS = 1u;
const CONTRAST = 2u;
const HIGHLIGHTS = 3u;
const SHADOWS = 4u;
const TEMPERATURE = 5u;
const TINT = 6u;
const VIBRANCE = 7u;
const SATURATION = 8u;

@group(0) @binding(0) var photo: texture_2d<f32>;
@group(0) @binding(1) var photo_sampler: sampler;
@group(0) @binding(2) var<uniform> params: Params;

struct VertexOutput {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}

// One triangle that covers the whole viewport.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let uv = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return VertexOutput(vec4f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}

// Halves the resolution, to build the mipmaps.
@fragment
fn fs_downsample(in: VertexOutput) -> @location(0) vec4f {
    return textureSampleLevel(photo, photo_sampler, in.uv, 0.0);
}

fn value(tool: u32) -> f32 {
    return params.values[tool / 4u][tool % 4u];
}

fn luminance(color: vec3f) -> f32 {
    return max(dot(color, vec3f(0.2126, 0.7152, 0.0722)), 1e-5);
}

fn srgb_curve(color: vec3f) -> vec3f {
    let c = clamp(color, vec3f(0.0), vec3f(1.0));
    return select(1.055 * pow(c, vec3f(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3f(0.0031308));
}

// Brightens the midtones and softens the highlights, like cameras do for their
// JPEGs; fitted to those of a Sony A7 III. Black and white stay as they are.
// Also in gpu.rs.
const CURVE_POWER = 1.55;
const CURVE_MIDDLE = 0.1;

fn tone_curve(color: vec3f) -> vec3f {
    let c = pow(max(color, vec3f(0.0)), vec3f(CURVE_POWER));
    return (1.0 + CURVE_MIDDLE) * c / (c + CURVE_MIDDLE);
}

fn inverse_tone_curve(color: vec3f) -> vec3f {
    let c = clamp(color, vec3f(0.0), vec3f(1.0));
    return pow(CURVE_MIDDLE * c / (1.0 + CURVE_MIDDLE - c), vec3f(1.0 / CURVE_POWER));
}

@fragment
fn fs_develop(in: VertexOutput) -> @location(0) vec4f {
    let position = params.corner_and_right.xy
        + in.uv.x * params.corner_and_right.zw
        + in.uv.y * params.down.xy;
    // How much of this pixel is inside the photo, for smooth slanted edges.
    let inside = min(position, 1.0 - position) / max(fwidth(position), vec2f(1e-9)) + 0.5;
    let coverage = clamp(min(inside.x, inside.y), 0.0, 1.0);
    var uv = select(position, position.yx, params.flips.x > 0.5);
    uv = select(uv, 1.0 - uv, params.flips.yz > vec2f(0.5));
    var color = textureSample(photo, photo_sampler, uv).rgb;
    if params.flips.w > 0.5 {
        // The camera has already applied its curve.
        color = inverse_tone_curve(color);
    }

    // White balance; dividing by the luminance keeps grey equally bright.
    let warmth = 0.4 * value(TEMPERATURE);
    let gains = exp2(vec3f(warmth, -0.4 * value(TINT), -warmth));
    color *= gains / luminance(gains);

    // The light tools scale the whole colour, which keeps its hue.
    color *= exp2(value(EXPOSURE));

    // Highlights and shadows: up to 1.5 stops, on their part of the tones only,
    // as they appear on the screen.
    let tone = pow(tone_curve(vec3f(luminance(color))).x, 1.0 / 2.2);
    let highlight_mask = smoothstep(0.4, 1.0, tone);
    let shadow_mask = 1.0 - smoothstep(0.0, 0.6, tone);
    color *= exp2(1.5 * (value(HIGHLIGHTS) * highlight_mask + value(SHADOWS) * shadow_mask));

    // Brightness: bends the midtones, but leaves black and white unchanged.
    color *= pow(luminance(color), exp2(-0.7 * value(BRIGHTNESS)) - 1.0);

    // Contrast: a power curve that leaves middle grey (18 %) unchanged.
    color *= pow(luminance(color) / 0.18, exp2(0.6 * value(CONTRAST)) - 1.0);

    // Vibrance mostly affects colours that are not saturated yet.
    let high = max(color.r, max(color.g, color.b));
    let low = min(color.r, min(color.g, color.b));
    let saturation = clamp((high - low) / max(high, 1e-5), 0.0, 1.0);
    let amount = (1.0 + value(SATURATION)) * (1.0 + value(VIBRANCE) * (1.0 - saturation));
    color = max(mix(vec3f(luminance(color)), color, amount), vec3f(0.0));

    return vec4f(mix(params.background.rgb, srgb_curve(tone_curve(color)), coverage), 1.0);
}
