struct Params {
    // One value per setting, in the order of `SETTINGS` in tools.rs.
    values: array<vec4f, 22>,
    // Orientation: transpose, flip x, flip y; and 1 if the camera has
    // already applied its curve.
    flips: vec4f,
    // Place in the upright photo, from 0 to 1, of the viewport's top left corner,
    // and the ways from there to the top right and bottom left corners.
    corner_and_right: vec4f,
    // The last two values are the power and middle of the tone curve.
    down: vec4f,
    // Shown outside of the photo.
    background: vec4f,
    // The viewport's top left corner and size, relative to the cropped photo.
    frame: vec4f,
    // Square roots of the colour of the haze in Rec. 2020, and how bright the brightest areas
    // are, in stops from 1. See local.rs.
    haze: vec4f,
    // 1 if there is a tone curve of the user, the number of color edits, what to
    // draw (see below), and the edit whose colours are shown.
    extras: vec4f,
    // What the place in the photo has to be divided by, in the same three parts. Always 1
    // unless the perspective is corrected. See perspective.rs.
    depths: vec4f,
    // Width and height of the whole cropped photo, in pixels of the result. Then the power and
    // middle of the curve that the camera has applied, if it has.
    frame_size: vec4f,
    // Between linear sRGB and the colours of the sensor. The rows are stored as
    // columns, so the colour has to come first when multiplying.
    to_camera: mat3x3f,
    from_camera: mat3x3f,
    // For distances from the middle to the corner: the distortion and the places of red and
    // blue, as the user wants them, and the brightness that the lens needs. See lens.rs.
    lens: array<vec4f, LENS_KNOTS>,
    // The user's tone curves for all colours, red, green and blue. See curve.rs.
    curves: array<vec4f, CURVE_STEPS>,
    // The color edits. See color_editor.rs.
    color_edits: array<ColorEdit, MAX_COLOR_EDITS>,
    // How much brighter the photo has to be when haze is removed. See local.rs.
    haze_gains: array<vec4f, HAZE_GAINS / 4u>,
    // The number of layers; 1 if the version without noise is used anywhere, and 1 if
    // there is any sharpening; and the layer that `extras` is about.
    layering: vec4f,
    // From the lowest to the highest, without the background. See layers.rs.
    layers: array<Layer, MAX_LAYERS>,
}

struct Layer {
    // The same as those of the background, which are in `Params`.
    values: array<vec4f, 22>,
    // The place in the photo becomes a distance from the middle, which is 1 at the end
    // of the mask: factors for x and y for both parts of it, and what to add. For a
    // painted mask, the first one is its place in `brushes`, and then come the middle of the
    // face, and how far it reaches to the right and down, which is 0 if there is none. For a
    // mask of colours, the first two are the places of its strokes there, once on an empty
    // and once on a full mask, and then follow the number of colours, and 1 if there are any
    // strokes.
    factors: vec4f,
    // For a painted mask, the second one is 1 if it is for dark circles below the eyes.
    // The last two are where the mask starts to fade out, and its kind: 0 for a radial
    // one, 1 for a linear one, which only has the first part, 2 for a painted one, and 3
    // for one of colours.
    offsets: vec4f,
    // Opacity, 1 if the mask is inverted, the number of color edits, and 1 if there is
    // a tone curve.
    extras: vec4f,
}

struct ColorEdit {
    // In degrees: the middle of the hues, and how far they reach from there. Then the
    // lowest and highest saturation.
    range: vec4f,
    // How far the hues and the saturation fade out, and 1 to change all other colours. Then
    // the picked hue in degrees.
    feather: vec4f,
    // Turn of the hue in radians, saturation and lightness. Then how strong the picked colour
    // is, compared with its brightness in Oklab.
    change: vec4f,
    // How much the hue, the saturation and the lightness become like the picked colour. Then
    // how bright that is, in stops from middle grey.
    even: vec4f,
}

const TAU = 6.283185;
const LENS_KNOTS = 61u;
const CURVE_STEPS = 256u;
const MAX_COLOR_EDITS = 30u;
const MAX_MASK_COLORS = 8u;
const HAZE_GAINS = 20u;
const MAX_LAYERS = 15u;
// Masks of colours see no finer details than a photo with this long edge has.
const MASK_DETAIL = 3000.0;
// How many steps around a pixel they look for similar colours, and how similar these are.
const MASK_REACH = 2;
const MASK_TOLERANCE = 0.1;

// Whether there are layers above the background. Without them, the shader is faster.
override LAYERED: bool = false;
// Whether the result gets 8 bits per colour, and needs fine noise against bands in the sky.
override DITHER: bool = false;

// What to draw instead of the photo: only the colours of one color edit, with the
// others in grey, the colours that the color edits get, or the photo with the mask
// of a layer in red. The same as in gpu.rs.
const SELECTION = 1.0;
const PICKED = 2.0;
const MASK = 3.0;
// Or what is brighter or darker than its surroundings, to see dust.
const SPOTS = 4.0;
// The photo, with lost shadows in blue, lost highlights in red, or both.
const LOST_SHADOWS = 5.0;
const LOST_HIGHLIGHTS = 6.0;
const LOST_BOTH = 7.0;
// The colours before the white balance of a layer, as linear light.
const UNBALANCED = 8.0;
// The colours that masks of colours depend on, as linear light.
const MASK_COLORS = 9.0;

const EXPOSURE = 0u; // In stops; all others range from -1 to 1.
const BRIGHTNESS = 1u;
const CONTRAST = 2u;
const HIGHLIGHTS = 3u;
const SHADOWS = 4u;
const TEMPERATURE = 5u;
const TINT = 6u;
const VIBRANCE = 7u;
const SATURATION = 8u;
const WHITES = 9u;
const BLACKS = 10u;
const VIGNETTE = 11u;
// 1 turns off the correction of the lens.
const CORNERS_OFF = 13u;
const DENOISE = 15u;
// Hue, saturation and lightness for each of the colours below.
const MIXER = 16u;
const SHARPENING = 40u;
const CLARITY = 41u;
const DEHAZE = 42u;
const BLACK_WHITE = 43u;
// A number in `FILTERS`.
const FILTER = 44u;
// Brightness in black and white for each of the colours below.
const BRIGHTNESSES = 45u;
// Hue in degrees, strength and lightness for each wheel of the color grading:
// shadows, midtones, highlights and the whole photo.
const GRADING = 53u;
const GRADING_BLENDING = 65u;
const GRADING_BALANCE = 66u;
const VIGNETTE_SIZE = 67u;
const VIGNETTE_SOFTNESS = 68u;
const GRAIN = 69u;
const GRAIN_SIZE = 70u;
const LUT_STRENGTH = 71u;
const TEXTURE = 72u;
const GLOW = 73u;
const TONE_MAPPING = 74u;
const TONE_DETAIL = 75u;
const SMOOTHNESS = 76u;
const SMOOTH_SIZE = 77u;
const WRINKLES = 78u;
const DEFRINGE = 79u;
const REDNESS = 80u;
const DARK_CIRCLES = 82u;
// The manual correction of the distortion and the fringes is already in `params.lens`.
const MANUAL_CORNERS = 84u;
const MANUAL_CORNERS_SIZE = 85u;

// How much more visible structures become for each stop that highlights are darkened.
const HIGHLIGHT_STRUCTURE = 0.6;
// How much the tone mapping brightens dark areas, for each stop below middle grey.
const SHADOW_MAPPING = 0.4;

const MIXER_COLORS = 8u;
// Hues in Oklab, in degrees: red, orange, yellow, green, aqua, blue, purple and
// magenta. The same as the colours in tools.rs.
const MIXER_HUES = array<f32, MIXER_COLORS>(25.0, 59.0, 100.0, 144.0, 198.0, 264.0, 301.0, 341.0);

// How bright red, green and blue become in black and white: without a filter, and
// with a yellow, orange, red, green and blue one. The same order as in tools.rs.
// Each adds up to 1, which keeps the brightness of grey.
const FILTERS = array<vec3f, 6>(
    vec3f(0.2126, 0.7152, 0.0722),
    vec3f(0.35, 0.65, 0.0),
    vec3f(0.6, 0.4, 0.0),
    vec3f(0.9, 0.1, 0.0),
    vec3f(0.0, 0.95, 0.05),
    vec3f(0.0, 0.25, 0.75),
);

@group(0) @binding(0) var photo: texture_2d<f32>;
@group(0) @binding(1) var photo_sampler: sampler;
@group(0) @binding(2) var<uniform> params: Params;
// The same as `photo` until the noise has been removed.
@group(0) @binding(3) var denoised: texture_2d<f32>;
// The surroundings of each pixel, see local.rs.
@group(0) @binding(4) var guides: texture_2d<f32>;
// A row for each layer, with its tone curves, its color edits, and the colours of its mask.
@group(0) @binding(5) var tables: texture_2d<f32>;
// Closer surroundings, for texture, and those for highlights, which ignore coarse texture.
@group(0) @binding(6) var fine_guides: texture_2d<f32>;
// The light that bright areas scatter to each place, in Rec. 2020.
@group(0) @binding(7) var glow: texture_2d<f32>;
// The masks that are painted with a brush. See brush.rs.
@group(1) @binding(0) var brushes: texture_2d_array<f32>;
// The LUT of the user, for sRGB colours. See lut.rs.
@group(2) @binding(0) var lut: texture_3d<f32>;

// The layer that `value` is about; 0 is the background.
var<private> current: u32 = 0u;
// How much it changes this pixel, from 0 to 1.
var<private> part: f32 = 1.0;

// Some effects are calculated once, as they depend on the pixels around. All layers
// together have these values.
struct Sums {
    denoise: f32,
    sharpening: f32,
    defringe: f32,
    clarity: f32,
    texture: f32,
    dehaze: f32,
    exposure: f32,
    // Whether highlights, shadows or the tone mapping are used.
    ranges: f32,
}
var<private> sums: Sums;
// How many stops brighter this pixel is than its surroundings. Highlights and shadows depend
// on those, which keeps the details in clouds and dark areas.
var<private> detail: f32 = 0.0;
// The same for highlights, whose surroundings ignore coarse texture such as stones.
var<private> bright_detail: f32 = 0.0;
// The same without noise and the finest details, and how many stops those add to this pixel.
var<private> structure: f32 = 0.0;
var<private> bright_structure: f32 = 0.0;
var<private> finest: f32 = 0.0;
// How bright the brightest areas are by now, in stops from 1.
var<private> white: f32 = 0.0;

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

// As the user has set it, for switches and choices.
fn full_value(setting: u32) -> f32 {
    if LAYERED && current > 0u {
        return params.layers[current - 1u].values[setting / 4u][setting % 4u];
    }
    return params.values[setting / 4u][setting % 4u];
}

// Weaker where the mask of the layer fades out.
fn value(setting: u32) -> f32 {
    return full_value(setting) * part;
}

fn layer_count() -> u32 {
    if LAYERED {
        return min(u32(params.layering.x), MAX_LAYERS);
    }
    return 0u;
}

// How much a place in the upright photo belongs to a layer. Also in layers.rs. `seen` is
// its colour for masks of colours.
fn mask(layer: u32, place: vec2f, seen: Seen) -> f32 {
    let factors = params.layers[layer - 1u].factors;
    let offsets = params.layers[layer - 1u].offsets;
    var weight = 0.0;
    if offsets.w > 2.5 {
        weight = color_mask(layer, u32(factors.z), seen);
        if factors.w > 0.5 {
            // Each stroke multiplies the mask and adds something, so these two are enough
            // for all that can be below the strokes.
            let empty = textureSampleLevel(brushes, photo_sampler, place, i32(factors.x), 0.0).r;
            let full = textureSampleLevel(brushes, photo_sampler, place, i32(factors.y), 0.0).r;
            weight = mix(empty, full, weight);
        }
    } else if offsets.w > 1.5 {
        weight = textureSampleLevel(brushes, photo_sampler, place, i32(factors.x), 0.0).r;
    } else {
        let parts = vec2f(dot(factors.xy, place), dot(factors.zw, place)) + offsets.xy;
        let away = select(length(parts), parts.x, offsets.w > 0.5);
        weight = 1.0 - smoothstep(offsets.z, 1.0, away);
    }
    return select(weight, 1.0 - weight, params.layers[layer - 1u].extras.y > 0.5);
}

// How much a colour belongs to those of a mask.
fn color_mask(layer: u32, count: u32, seen: Seen) -> f32 {
    var weight = 0.0;
    for (var i = 0u; i < min(count, MAX_MASK_COLORS); i++) {
        let at = vec2u(CURVE_STEPS + 4u * MAX_COLOR_EDITS + 2u * i, layer - 1u);
        let range = textureLoad(tables, at, 0);
        let feather = textureLoad(tables, at + vec2u(1u, 0u), 0);
        weight = max(weight, in_range(range, feather, seen).y);
    }
    return weight;
}

// The colour that masks of colours depend on: that of the photo before all edits, so that
// these do not move the mask. `step` is how many pixels of the photo there are for each
// one on the screen.
fn mask_color(uv: vec2f, step: f32) -> vec3f {
    let size = vec2f(textureDimensions(photo));
    // The same for the screen and a file.
    let scale = max(max(size.x, size.y) / MASK_DETAIL, 1.0);
    let own = textureSampleLevel(photo, photo_sampler, uv, log2(max(scale, step))).rgb;
    // The average of similar colours around it: without noise, but with sharp edges. The
    // square root makes the noise of dark and bright areas about the same.
    let root = sqrt(max(own, vec3f(0.0)));
    let level = log2(max(2.0 * scale, step));
    var sum = vec4f(0.0);
    for (var y = -MASK_REACH; y <= MASK_REACH; y++) {
        for (var x = -MASK_REACH; x <= MASK_REACH; x++) {
            let at = uv + 2.0 * scale * vec2f(f32(x), f32(y)) / size;
            let other = max(textureSampleLevel(photo, photo_sampler, at, level).rgb, vec3f(0.0));
            let away = (sqrt(other) - root) / MASK_TOLERANCE;
            sum += vec4f(other, 1.0) * exp(-dot(away, away));
        }
    }
    // Something tiny may have nothing similar around it.
    let color = (sum.rgb + 0.01 * max(own, vec3f(0.0))) / (sum.a + 0.01);
    if params.flips.w > 0.5 {
        return inverse_tone_curve(color);
    }
    return color;
}

fn add_to_sums() {
    sums.denoise += value(DENOISE);
    sums.sharpening += value(SHARPENING);
    sums.defringe += value(DEFRINGE);
    sums.clarity += value(CLARITY);
    sums.texture += value(TEXTURE);
    sums.dehaze += value(DEHAZE);
    sums.exposure += value(EXPOSURE);
    sums.ranges += abs(value(HIGHLIGHTS)) + abs(value(SHADOWS)) + value(TONE_MAPPING);
}

fn whole_lens(distance: f32) -> vec4f {
    let at = clamp(distance, 0.0, 1.0) * f32(LENS_KNOTS - 1u);
    let i = min(u32(at), LENS_KNOTS - 2u);
    return mix(params.lens[i], params.lens[i + 1u], at - f32(i));
}

// How much brighter the corners are at most, in stops.
const MAX_CORNERS = 2.0;

// What `params.lens` has for a distance from the middle, which is 1 in the
// corners, but with the brightness that the user wants.
fn lens(distance: f32) -> vec4f {
    var correction = whole_lens(distance);
    if value(CORNERS_OFF) > 0.5 {
        correction.w = 1.0;
    }
    let stops = MAX_CORNERS * value(MANUAL_CORNERS);
    if stops != 0.0 {
        // The larger the corners, the earlier it starts.
        let power = 3.0 * exp2(-1.2 * value(MANUAL_CORNERS_SIZE));
        correction.w *= exp2(stops * pow(clamp(distance, 0.0, 1.0), power));
    }
    return correction;
}

// How many pixels of the photo there are for one of the screen.
var<private> zoom: f32 = 1.0;

// The average of four places around `uv`, this many pixels of the screen away in both directions.
fn around(image: texture_2d<f32>, uv: vec2f, distance: f32, level: f32) -> vec3f {
    let a = distance * zoom / vec2f(textureDimensions(image));
    let b = vec2f(a.x, -a.y);
    return 0.25 * (
        textureSampleLevel(image, photo_sampler, uv + a, level).rgb
        + textureSampleLevel(image, photo_sampler, uv - a, level).rgb
        + textureSampleLevel(image, photo_sampler, uv + b, level).rgb
        + textureSampleLevel(image, photo_sampler, uv - b, level).rgb
    );
}

// The colour at a place, scaled down if needed. Just one sample of the smaller copies would be
// blurred: this takes more of a larger copy, and has negative weights further away, like the
// Lanczos filter of the export. Both fade in when zooming out from 100%.
fn scaled(image: texture_2d<f32>, uv: vec2f) -> vec3f {
    if zoom <= 1.001 {
        return textureSampleLevel(image, photo_sampler, uv, 0.0).rgb;
    }
    let level = max(log2(zoom) - 1.0, 0.0);
    let reduced = 1.0 - 1.0 / (zoom * zoom);
    let near = around(image, uv, 0.25 * sqrt(reduced), level);
    let sharp = near + 0.25 * reduced * (near - around(image, uv, 0.75, level));
    // No dark lines around lamps.
    return clamp(sharp, min(0.5 * near, near), max(1.5 * near, near));
}

// For `level`, if the colour has to be as sharp as possible.
const SHARP = -1.0;

// Colour of the photo at a place in it, without some or all of its noise. `level` is the smaller
// copy to take it from, which is quick, and enough for averages.
fn source(uv: vec2f, level: f32) -> vec3f {
    var original: vec3f;
    if level == SHARP {
        original = scaled(photo, uv);
    } else {
        original = textureSampleLevel(photo, photo_sampler, uv, level).rgb;
    }
    if params.layering.y < 0.5 || sums.denoise <= 0.0 {
        return original;
    }
    var clean: vec3f;
    if level == SHARP {
        clean = scaled(denoised, uv);
    } else {
        clean = textureSampleLevel(denoised, photo_sampler, uv, level).rgb;
    }
    return mix(original, clean, sums.denoise);
}

// The same limit as in resize.rs.
const MAX_SHARPENING = 0.15;

// Colour of the photo with a corrected lens, and sharpened. `place` is relative to
// the middle of the original, and `correction` what `lens` has for it.
fn corrected(place: vec2f, correction: vec4f) -> vec3f {
    let color = color_at(place, correction, SHARP);
    if params.layering.z < 0.5 {
        return color;
    }

    // Not the finest pattern, from one pixel to the next: that is mostly noise and what is left
    // of the sensor's colour filter, seen as dotted edges. Both averages are free of it.
    let pixel = max(zoom, 1.0) / vec2f(textureDimensions(photo));
    let level = max(log2(zoom) - 1.0, 0.0);
    let detail = lightness_around(place, correction, 0.5 * pixel, level)
        - lightness_around(place, correction, 1.5 * pixel, level);
    // Tiny differences are mostly noise, and big ones would get bright seams.
    let wanted = 1.5 * sums.sharpening * detail * smoothstep(0.0, 0.01, abs(detail));
    // The export sharpens at 100% and then scales down, which leaves less and less of it. This is
    // measured from real photos, as the pixels of the screen are all there is here.
    let left = 1.0 / (1.0 + pow(max(zoom - 1.0, 0.0) / 3.3, 2.5));
    let change = left * clamp(wanted, -MAX_SHARPENING, MAX_SHARPENING);
    // Changes only the brightness, and black pixels not by much.
    return color * pow(clamp(1.0 + change / lightness(color), 0.5, 2.0), 2.2);
}

// How far to look around for the bright area that causes a purple fringe, and for what it covers,
// as parts of the long edge.
const FRINGE_RINGS = array<f32, 3>(0.0007, 0.0016, 0.0032);
const FRINGE_PLACES = 8u;
// The same for all smaller photos, as fringes are at least a few pixels wide.
const FRINGE_EDGE = 2200.0;
// How much brighter that area is, in stops.
const FRINGE_CONTRAST = vec2f(0.4, 1.4);
// Hues in Oklab, in degrees: where fringes start, are certain, and end.
const FRINGE_HUES = vec4f(262.0, 282.0, 335.0, 358.0);
// Weaker colours are left alone.
const FRINGE_LEAST = vec2f(0.01, 0.04);

// How much a colour in Oklab looks like a purple fringe, from 0 to 1.
fn purple(lab: vec3f) -> f32 {
    let hue = (degrees(atan2(lab.z, lab.y + 1e-9)) + 360.0) % 360.0;
    return smoothstep(FRINGE_HUES.x, FRINGE_HUES.y, hue)
        * (1.0 - smoothstep(FRINGE_HUES.z, FRINGE_HUES.w, hue))
        * smoothstep(FRINGE_LEAST.x, FRINGE_LEAST.y, length(lab.yz) / max(lab.x, 1e-3));
}

// Takes the purple away that lenses add to dark things in front of bright ones. What is purple
// itself stays, as it is also purple further away from the edge.
fn defringe(color: vec3f, place: vec2f, correction: vec4f) -> vec3f {
    if sums.defringe <= 0.0 {
        return color;
    }
    let lab = to_oklab(color);
    let likely = purple(lab);
    if likely <= 0.0 {
        return color;
    }
    let size = vec2f(textureDimensions(photo));
    let own = log2(luminance(color));
    let strength = length(lab.yz) / max(lab.x, 1e-3);
    var edge = 0.0;
    // The colours around it, for a brightness of 1: of areas as dark as this, and of all.
    var similar = vec3f(0.0);
    var all = vec3f(0.0);
    for (var ring = 0u; ring < 3u; ring++) {
        let reach = FRINGE_RINGS[ring] * max(max(size.x, size.y), FRINGE_EDGE);
        // Each place stands for its part of the ring.
        let level = max(log2(max(0.4 * reach, zoom)), 0.0);
        for (var i = 0u; i < FRINGE_PLACES; i++) {
            let angle = TAU * (f32(i) + 0.5 * f32(ring & 1u)) / f32(FRINGE_PLACES);
            let offset = reach * vec2f(cos(angle), sin(angle)) / size;
            let other = color_at(place + offset, correction, level);
            let light = log2(luminance(other));
            let other_lab = to_oklab(other);
            let tint = other_lab.yz / max(other_lab.x, 1e-3);
            let other_purple = purple(other_lab);
            // The bright side of something purple is no reason for a fringe.
            let same = other_purple * smoothstep(0.3, 0.6, length(tint) / strength);
            let brighter = smoothstep(FRINGE_CONTRAST.x, FRINGE_CONTRAST.y, light - own);
            edge = max(edge, brighter * (1.0 - same));
            if ring == 0u {
                continue;
            }
            // Other fringes are close, so what is not purple tells more.
            let weight = 1.0 - 0.8 * other_purple;
            all += weight * vec3f(tint, 1.0);
            similar += weight * (1.0 - smoothstep(0.3, 1.3, light - own)) * vec3f(tint, 1.0);
        }
    }
    let sum = similar + 0.01 * all;
    var tint = lab.x * sum.xy / max(sum.z, 1e-4);
    // Never stronger than before.
    tint *= min(1.0, length(lab.yz) / max(length(tint), 1e-5));
    let amount = min(sums.defringe, 1.0) * likely * edge;
    let changed = max(from_oklab(vec3f(lab.x, mix(lab.yz, tint, amount))), vec3f(0.0));
    return changed * luminance(color) / luminance(changed);
}

// How bright a colour is to the eye, once it is exposed.
fn lightness(color: vec3f) -> f32 {
    return pow(luminance(color) * exp2(sums.exposure), 1.0 / 2.2);
}

// The average of four places between the pixels, where the sampler blends four
// pixels each.
fn lightness_around(place: vec2f, correction: vec4f, offset: vec2f, level: f32) -> f32 {
    let mirrored = vec2f(offset.x, -offset.y);
    return 0.25 * (
        lightness(color_at(place + offset, correction, level))
        + lightness(color_at(place - offset, correction, level))
        + lightness(color_at(place + mirrored, correction, level))
        + lightness(color_at(place - mirrored, correction, level))
    );
}

// The long edge of the copy of the photo that has no noise and no finest details.
const SMOOTH_EDGE = 1000.0;

// The luminance of the photo without those. `step` is how many pixels of the photo there are
// for one of the screen; more details than that would flicker.
fn smooth_light(place: vec2f, correction: vec4f, step: f32) -> f32 {
    let size = vec2f(textureDimensions(photo));
    let level = max(log2(max(max(size.x, size.y) / SMOOTH_EDGE, step)), 0.0);
    let offset = 0.5 * exp2(level) / size;
    var sum = 0.0;
    // Between the pixels, or they would be visible as squares.
    for (var i = 0u; i < 4u; i++) {
        let side = vec2f(vec2u(i & 1u, i >> 1u)) * 2.0 - 1.0;
        let at = 0.5 + place + side * offset;
        var color = textureSampleLevel(photo, photo_sampler, at, level).rgb;
        if params.layering.y > 0.5 {
            let clean = textureSampleLevel(denoised, photo_sampler, at, level).rgb;
            color = mix(color, clean, sums.denoise);
        }
        let light = max(color, vec3f(0.0));
        let linear = select(light, inverse_tone_curve(light), params.flips.w > 0.5);
        sum += 0.25 * luminance(linear * correction.w);
    }
    return sum;
}

// The size of a face without `SMOOTH_SIZE`, as a part of the long edge, and how many times
// larger it is at the end of the slider. Also in tools.rs.
const FACE = 0.25;
const FACE_RANGE = 8.0;

// The size of the face that the current layer is for, in pixels of the photo.
fn face_pixels() -> f32 {
    let size = vec2f(textureDimensions(photo));
    return FACE * pow(FACE_RANGE, full_value(SMOOTH_SIZE)) * max(size.x, size.y);
}

// The mask of a layer for dark circles is at least this where there is skin below the eyes, and more
// where it is darker than the cheek: 1 stands for this many stops. Also in brush.rs and smart.rs.
const BELOW_EYES = 0.5;
const DARKEST_CIRCLES = 0.8;

fn has_dark_circles(layer: u32) -> bool {
    let offsets = params.layers[layer - 1u].offsets;
    return offsets.w > 1.5 && offsets.w < 2.5 && offsets.y > 0.5;
}

// How much skin a layer covers, if its mask is this.
fn covered_skin(layer: u32, weight: f32) -> f32 {
    return select(weight, min(weight / BELOW_EYES, 1.0), has_dark_circles(layer));
}

fn skin_mask(layer: u32, place: vec2f, seen: Seen) -> f32 {
    return covered_skin(layer, mask(layer, place, seen));
}

// Like `value`, for the tools for skin.
fn skin_value(setting: u32, weight: f32) -> f32 {
    if LAYERED && current > 0u {
        let opacity = params.layers[current - 1u].extras.x;
        return full_value(setting) * opacity * covered_skin(current, weight);
    }
    return full_value(setting);
}

// How many stops brighter dark circles get in the current layer.
fn brighten_circles(weight: f32) -> f32 {
    if !LAYERED || current == 0u || !has_dark_circles(current) {
        return 0.0;
    }
    let darker = DARKEST_CIRCLES * max(weight - BELOW_EYES, 0.0) / (1.0 - BELOW_EYES);
    return full_value(DARK_CIRCLES) * params.layers[current - 1u].extras.x * darker;
}

// Sizes of what is smoothed, as parts of a face: from just above the pores to small shadows.
const SKIN_SIZES = array<f32, 4>(0.004, 0.009, 0.02, 0.045);
// How strong shapes of these sizes are, in stops, if they are wrinkles or folds, which stay.
// The first one is for pores.
const SKIN_FOLDS = array<f32, 4>(0.8, 0.45, 0.4, 0.35);
// The same for colours.
const SKIN_COLORS = 0.5;
// How much of each size goes away at most. Some of all has to stay, or skin looks like plastic.
const SKIN_REMOVED = array<f32, 4>(0.1, 0.5, 0.8, 0.85);
const COLORS_EVENED = 0.6;
const SKIN_PLACES = 12u;

// Factors for the colour of a pixel in the current layer, which make blotches weaker but keep
// pores, wrinkles and the form of a face.
fn smooth_skin(
    color: vec3f,
    amount: f32,
    place: vec2f,
    position: vec2f,
    correction: vec4f,
    step: f32,
) -> vec3f {
    let face = face_pixels();
    var sizes = SKIN_SIZES;
    var folds = SKIN_FOLDS;
    var removed = SKIN_REMOVED;
    var finer = log2(luminance(color));
    var first = vec3f(0.0);
    var last = vec3f(0.0);
    var change = 0.0;
    for (var i = 0u; i < 4u; i++) {
        last = skin_around(color, sizes[i] * face, place, position, correction, step);
        let light = log2(luminance(last));
        let shape = (finer - light) / folds[i];
        change -= removed[i] * amount * (finer - light) * exp(-shape * shape);
        finer = light;
        if i == 0u {
            first = last;
        }
    }
    let darkest = vec3f(1e-5);
    let tint = log2(max(last, darkest) / luminance(last))
        - log2(max(first, darkest) / luminance(first));
    let blotch = tint / SKIN_COLORS;
    let factors = exp2(COLORS_EVENED * amount * tint * exp(-blotch * blotch));
    // The colours do not change the brightness.
    return factors * exp2(change) * luminance(color) / luminance(color * factors);
}

// The average colour around a pixel, like a Gaussian blur with a standard deviation of `reach`
// pixels of the photo. Only from what the layer covers, so that hair and eyes do not shine in.
fn skin_around(
    color: vec3f,
    reach: f32,
    place: vec2f,
    position: vec2f,
    correction: vec4f,
    step: f32,
) -> vec3f {
    let size = vec2f(textureDimensions(photo));
    let level = max(log2(max(0.7 * reach, step)), 0.0);
    // A little of the pixel itself, in case that nothing else is covered.
    var sum = 0.001 * vec4f(color, 1.0);
    for (var i = 0u; i < SKIN_PLACES; i++) {
        // A spiral whose places are closer together in the middle.
        let away = sqrt(-2.0 * log(1.0 - (f32(i) + 0.5) / f32(SKIN_PLACES)));
        let angle = 2.39996 * f32(i);
        let toward = reach * vec2f(cos(angle), sin(angle)) / size;
        let way = away * toward;
        let there = skin_at(0.5 + place + way, level, correction);
        var weight = 1.0;
        if LAYERED && current > 0u {
            let seen = see(there, to_oklab(there));
            // Also a bit further away, as each place is already an average of what is around it.
            weight = skin_mask(current, position + away * upright(toward), seen)
                * skin_mask(current, position + (away + 0.7) * upright(toward), seen);
        }
        sum += weight * vec4f(there, 1.0);
    }
    return sum.rgb / sum.w;
}

// A way in the photo as the camera has stored it, in the upright one.
fn upright(way: vec2f) -> vec2f {
    let flipped = select(way, -way, params.flips.yz > vec2f(0.5));
    return select(flipped, flipped.yx, params.flips.x > 0.5);
}

// The linear colour at a place in a smaller copy of the photo.
fn skin_at(at: vec2f, level: f32, correction: vec4f) -> vec3f {
    var color = textureSampleLevel(photo, photo_sampler, at, level).rgb;
    if params.layering.y > 0.5 {
        let clean = textureSampleLevel(denoised, photo_sampler, at, level).rgb;
        color = mix(color, clean, sums.denoise);
    }
    let light = max(color, vec3f(0.0));
    return select(light, inverse_tone_curve(light), params.flips.w > 0.5) * correction.w;
}

// Blood takes away green light and some blue, but hardly any red. So skin is red where there is less
// green than in most of the skin around it, and more green makes it normal again.
const REDNESS_PLACES = 32u;
// How far around a pixel the skin counts, as a part of a face.
const REDNESS_REACH = 0.45;
// How much redder than usual is normal, in stops of red compared with green.
const REDNESS_LEAST = 0.03;
const REDNESS_BLUE = 0.7;
const REDNESS_REMOVED = 0.85;

// Factors for the colour of a pixel in the current layer.
fn less_red(
    color: vec3f,
    amount: f32,
    place: vec2f,
    position: vec2f,
    correction: vec4f,
    step: f32,
) -> vec3f {
    let size = vec2f(textureDimensions(photo));
    let reach = REDNESS_REACH * face_pixels();
    let level = max(log2(max(0.06 * reach, step)), 0.0);
    var reds: array<vec2f, REDNESS_PLACES>;
    var sum = vec2f(0.0);
    for (var i = 0u; i < REDNESS_PLACES; i++) {
        let away = sqrt((f32(i) + 0.5) / f32(REDNESS_PLACES)) * 1.6;
        let angle = 2.39996 * f32(i);
        let way = away * reach * vec2f(cos(angle), sin(angle)) / size;
        let there = max(skin_at(0.5 + place + way, level, correction), vec3f(1e-5));
        var weight = 1.0;
        if LAYERED && current > 0u {
            let seen = see(there, to_oklab(there));
            // Also around it, as clothes and hair would shine in.
            let close = 0.1 * reach * vec2f(cos(angle), sin(angle));
            let middle = position + upright(way);
            let ahead = upright(close / size);
            let aside = upright(vec2f(-close.y, close.x) / size);
            weight = skin_mask(current, middle, seen)
                * skin_mask(current, middle + ahead, seen)
                * skin_mask(current, middle - ahead, seen)
                * skin_mask(current, middle + aside, seen)
                * skin_mask(current, middle - aside, seen);
        }
        // Less for a beard, which is darker than skin and grey, and less at the end, so that
        // nothing appears suddenly.
        weight = weight * luminance(there) * (1.0 - smoothstep(0.8, 1.6, away)) + 1e-6;
        reds[i] = vec2f(log2(there.r / there.g), weight);
        sum += weight * vec2f(reds[i].x, 1.0);
    }
    // Rather like the skin that is less red than the average.
    let average = sum.x / sum.y;
    var usual = vec2f(0.0);
    for (var i = 0u; i < REDNESS_PLACES; i++) {
        let weight = reds[i].y * (1.0 - 0.95 * smoothstep(-0.1, 0.15, reds[i].x - average))
            // But not like something that is no skin.
            * smoothstep(-0.35, -0.2, reds[i].x - average) + 1e-7;
        usual += weight * vec2f(reds[i].x, 1.0);
    }
    let safe = max(color, vec3f(1e-5));
    let excess = log2(safe.r / safe.g) - usual.x / usual.y - REDNESS_LEAST;
    // Grows slowly at first. Much redder things are no skin.
    let soft = max(excess, 0.0) * smoothstep(0.0, 0.1, excess);
    let change = REDNESS_REMOVED * amount * soft * (1.0 - smoothstep(1.2, 2.0, excess));
    return exp2(change * vec3f(0.0, 1.0, REDNESS_BLUE));
}

// How wide wrinkles are, as parts of a face. The first ones are only for the thin skin below the
// eyes, as they would be pores elsewhere.
const WRINKLE_SIZES = array<f32, 6>(0.001, 0.002, 0.004, 0.008, 0.016, 0.03);
const FIRST_WRINKLE = 2u;
// How much of each size is evened out. They overlap, so these are more than 1 together.
const WRINKLE_PARTS = array<f32, 6>(0.45, 0.5, 0.45, 0.5, 0.5, 0.35);
// Deeper lines of these sizes are the form of the face, such as the nose, in stops.
const WRINKLE_FORMS = array<f32, 6>(2.0, 2.0, 2.0, 1.2, 0.5, 0.2);
// Below the eyes, there is no such form, so deeper lines are wrinkles as well.
const FORMS_BELOW_EYES = 2.0;
const WRINKLE_WAYS = 8u;
// Shallower lines are the texture of the skin, in stops.
const WRINKLE_LEAST = vec2f(0.01, 0.04);
// If something close is darker than the skin by more than this, it is hair, a nostril or the frame
// of glasses, and would get a bright edge.
const WRINKLE_MOST = vec2f(1.0, 1.6);
// The same if its colour differs: how much red there is compared with green, in stops. Folds are
// as red as the skin around them.
const WRINKLE_COLORS = vec2f(0.4, 0.8);

// How much a place belongs to the face, if the layer knows where it is.
fn in_face(position: vec2f) -> f32 {
    if !LAYERED || current == 0u {
        return 1.0;
    }
    let factors = params.layers[current - 1u].factors;
    let offsets = params.layers[current - 1u].offsets;
    let reach = vec2f(factors.w, offsets.x);
    if offsets.w < 1.5 || offsets.w > 2.5 || reach.x <= 0.0 || reach.y <= 0.0 {
        return 1.0;
    }
    return 1.0 - smoothstep(0.95, 1.1, length((position - factors.yz) / reach));
}

// How much brighter each colour of a pixel in the current layer gets, in stops, to make wrinkles less deep. A
// wrinkle is a dark line between two bright ones: across it, both sides differ in the same way, but
// along it nothing changes. So moles and pores are none, which differ in all directions, and edges
// neither, where only one side does.
fn soften_wrinkles(place: vec2f, position: vec2f, correction: vec4f, step: f32) -> vec3f {
    let size = vec2f(textureDimensions(photo));
    let face = face_pixels();
    var sizes = WRINKLE_SIZES;
    var parts = WRINKLE_PARTS;
    var forms = WRINKLE_FORMS;
    var change = vec3f(0.0);
    var darkest = 100.0;
    var brightest = -100.0;
    var reddest = -100.0;
    var palest = 100.0;
    let below_eyes = LAYERED && current > 0u && has_dark_circles(current);
    let deeper = select(1.0, FORMS_BELOW_EYES, below_eyes);
    for (var i = select(FIRST_WRINKLE, 0u, below_eyes); i < 6u; i++) {
        let reach = sizes[i] * face;
        // Nothing that is too fine to be seen.
        if i < FIRST_WRINKLE && reach < 0.5 * step {
            continue;
        }
        let level = max(log2(max(0.8 * reach, step)), 0.0);
        let middle = max(skin_at(0.5 + place, level, correction), vec3f(1e-5));
        let own = log2(luminance(middle));
        var sides: array<f32, WRINKLE_WAYS>;
        var across = 0u;
        for (var way = 0u; way < WRINKLE_WAYS; way++) {
            let angle = 0.5 * TAU * f32(way) / f32(WRINKLE_WAYS);
            let toward = 2.0 * reach * vec2f(cos(angle), sin(angle)) / size;
            let a = beside_wrinkle(own, toward, level, place, position, correction);
            let b = beside_wrinkle(own, -toward, level, place, position, correction);
            // What both sides have in common.
            sides[way] = max(min(a.x, b.x), 0.0) + min(max(a.x, b.x), 0.0);
            if abs(sides[way]) > abs(sides[across]) {
                across = way;
            }
            if i == FIRST_WRINKLE || i == FIRST_WRINKLE + 1u {
                darkest = min(darkest, own + min(0.0, min(a.y, b.y)));
                brightest = max(brightest, own + max(0.0, max(a.x, b.x)));
                let red = log2(middle.r / middle.g);
                reddest = max(reddest, max(red, max(a.z, b.z)));
                palest = min(palest, min(red, min(a.z, b.z)));
            }
        }
        let line = sides[across];
        // The same way along it is a spot.
        let along = sides[(across + WRINKLE_WAYS / 2u) % WRINKLE_WAYS];
        let spot = max(along * sign(line), 0.0);
        let depth = max(abs(line) - 1.5 * spot, 0.0);
        if depth <= WRINKLE_LEAST.x {
            continue;
        }
        // Also the colour of both sides, as wrinkles are redder.
        let angle = 0.5 * TAU * f32(across) / f32(WRINKLE_WAYS);
        let toward = 2.0 * reach * vec2f(cos(angle), sin(angle)) / size;
        let a = max(skin_at(0.5 + place + toward, level, correction), vec3f(1e-5));
        let b = max(skin_at(0.5 + place - toward, level, correction), vec3f(1e-5));
        let tint = 0.5 * log2(a / luminance(a) * b / luminance(b))
            - log2(middle / luminance(middle));
        let form = depth / (deeper * forms[i]);
        change += parts[i] * smoothstep(WRINKLE_LEAST.x, WRINKLE_LEAST.y, depth)
            * exp(-form * form)
            * (sign(line) * depth + clamp(tint, vec3f(-0.3), vec3f(0.3)) * depth / abs(line));
    }
    return change
        * (1.0 - smoothstep(WRINKLE_MOST.x, WRINKLE_MOST.y, brightest - darkest))
        * (1.0 - smoothstep(WRINKLE_COLORS.x, WRINKLE_COLORS.y, reddest - palest));
}

// How much brighter than `own` it is there, in stops: first only what the layer covers, then all.
// The last one is how much red there is compared with green.
fn beside_wrinkle(
    own: f32,
    toward: vec2f,
    level: f32,
    place: vec2f,
    position: vec2f,
    correction: vec4f,
) -> vec3f {
    let color = max(skin_at(0.5 + place + toward, level, correction), vec3f(1e-5));
    var weight = 1.0;
    if LAYERED && current > 0u {
        let seen = see(color, to_oklab(color));
        weight = skin_mask(current, position + upright(toward), seen)
            * skin_mask(current, position + 1.5 * upright(toward), seen);
    }
    let brighter = log2(luminance(color)) - own;
    return vec3f(weight * brighter, brighter, log2(color.r / color.g));
}

// Linear light at a place relative to the middle, with what `lens` has for it. `level` is for
// `source`.
fn color_at(place: vec2f, correction: vec4f, level: f32) -> vec3f {
    let red = source(0.5 + place * correction.y, level);
    let green = source(0.5 + place, level);
    let blue = source(0.5 + place * correction.z, level);
    // The lens has shifted the colours of the sensor, not those of the screen.
    let camera = vec3f(
        dot(red, params.to_camera[0]),
        dot(green, params.to_camera[1]),
        dot(blue, params.to_camera[2]),
    );
    let color = max(camera * params.from_camera, vec3f(0.0));
    if params.flips.w > 0.5 {
        return inverse_tone_curve(color) * correction.w;
    }
    return color * correction.w;
}

fn luminance(color: vec3f) -> f32 {
    return max(dot(color, vec3f(0.2126, 0.7152, 0.0722)), 1e-5);
}

// The brightness as it appears on the screen, from 0 to 1.
fn tone(color: vec3f) -> f32 {
    return pow(tone_curve(vec3f(luminance(color))).x, 1.0 / 2.2);
}

fn srgb_curve(color: vec3f) -> vec3f {
    let c = clamp(color, vec3f(0.0), vec3f(1.0));
    return select(1.055 * pow(c, vec3f(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3f(0.0031308));
}

// Brightens the midtones and softens the highlights, like cameras do for their
// JPEGs. Black and white stay as they are. Also in profile.rs, with the values
// for each camera.
fn tone_curve(color: vec3f) -> vec3f {
    let middle = params.down.w;
    let c = pow(max(color, vec3f(0.0)), vec3f(params.down.z));
    return (1.0 + middle) * c / (c + middle);
}

fn curves_at(tone: f32) -> vec4f {
    let at = clamp(tone, 0.0, 1.0) * f32(CURVE_STEPS - 1u);
    let i = min(u32(at), CURVE_STEPS - 2u);
    if LAYERED && current > 0u {
        let row = current - 1u;
        let before = textureLoad(tables, vec2u(i, row), 0);
        return mix(before, textureLoad(tables, vec2u(i + 1u, row), 0), at - f32(i));
    }
    return mix(params.curves[i], params.curves[i + 1u], at - f32(i));
}

// The curves of the user, for a colour as it is on the screen.
fn apply_curves(color: vec3f) -> vec3f {
    var has_curve = params.extras.x;
    if LAYERED && current > 0u {
        has_curve = params.layers[current - 1u].extras.w;
    }
    if has_curve < 0.5 {
        return color;
    }
    // The one for all colours changes the highest and lowest part. The other one
    // keeps its place between them, and with that the hue.
    let high = highest(color);
    let low = lowest(color);
    let place = (color - low) / max(high - low, 1e-6);
    let c = mix(vec3f(curves_at(low).x), vec3f(curves_at(high).x), place);
    return vec3f(curves_at(c.r).y, curves_at(c.g).z, curves_at(c.b).w);
}

// Removes the one that the camera has applied. The photo may be shown with another one.
fn inverse_tone_curve(color: vec3f) -> vec3f {
    let middle = params.frame_size.w;
    let c = clamp(color, vec3f(0.0), vec3f(1.0));
    return pow(middle * c / (1.0 + middle - c), vec3f(1.0 / params.frame_size.z));
}

// Oklab (https://bottosson.github.io/posts/oklab/), where colours that differ only
// in brightness or saturation have the same hue to the eye.
fn to_oklab(color: vec3f) -> vec3f {
    let cones = vec3f(
        dot(color, vec3f(0.4122214708, 0.5363325363, 0.0514459929)),
        dot(color, vec3f(0.2119034982, 0.6806995451, 0.1073969566)),
        dot(color, vec3f(0.0883024619, 0.2817188376, 0.6299787005)),
    );
    let c = pow(max(cones, vec3f(0.0)), vec3f(1.0 / 3.0));
    return vec3f(
        dot(c, vec3f(0.2104542553, 0.7936177850, -0.0040720468)),
        dot(c, vec3f(1.9779984951, -2.4285922050, 0.4505937099)),
        dot(c, vec3f(0.0259040371, 0.7827717662, -0.8086757660)),
    );
}

fn from_oklab(lab: vec3f) -> vec3f {
    let c = vec3f(
        dot(lab, vec3f(1.0, 0.3963377774, 0.2158037573)),
        dot(lab, vec3f(1.0, -0.1055613458, -0.0638541728)),
        dot(lab, vec3f(1.0, -0.0894841775, -1.2914855480)),
    );
    let cones = c * c * c;
    return vec3f(
        dot(cones, vec3f(4.0767416621, -3.3077115913, 0.2309699292)),
        dot(cones, vec3f(-1.2684380046, 2.6097574011, -0.3413193965)),
        dot(cones, vec3f(-0.0041960863, -0.7034186147, 1.7076147010)),
    );
}

// Makes colours that the screen cannot show paler. Just cutting off the negative
// values would change their hue.
fn without_negatives(color: vec3f) -> vec3f {
    let low = min(color.r, min(color.g, color.b));
    if low >= 0.0 {
        return color;
    }
    let grey = luminance(color);
    return max(mix(vec3f(grey), color, grey / (grey - low)), vec3f(0.0));
}

fn mixer(color: u32) -> vec3f {
    let first = MIXER + 3u * color;
    return vec3f(value(first), value(first + 1u), value(first + 2u));
}

// Two neighbours of the mixer's colours, how far apart they are in degrees, and where
// between them a hue is, from 0 to 1.
struct Between {
    color: u32,
    next: u32,
    gap: f32,
    at: f32,
}

fn between_colors(hue: f32) -> Between {
    var hues = MIXER_HUES;
    var i = MIXER_COLORS - 1u;
    for (var k = 0u; k < MIXER_COLORS - 1u; k++) {
        if fract((hue - hues[k]) / 360.0) * 360.0 < hues[k + 1u] - hues[k] {
            i = k;
        }
    }
    let next = (i + 1u) % MIXER_COLORS;
    let gap = fract((hues[next] - hues[i]) / 360.0) * 360.0;
    let at = clamp(fract((hue - hues[i]) / 360.0) * 360.0 / gap, 0.0, 1.0);
    return Between(i, next, gap, at);
}

fn black_and_white(color: vec3f) -> vec3f {
    var filters = FILTERS;
    let grey = max(dot(color, filters[u32(full_value(FILTER))]), 0.0);
    let lab = to_oklab(color);
    let chroma = length(lab.yz);
    if chroma <= 1e-5 {
        return vec3f(grey);
    }
    let place = between_colors(degrees(atan2(lab.z, lab.y)));
    let amount = mix(
        full_value(BRIGHTNESSES + place.color),
        full_value(BRIGHTNESSES + place.next),
        smoothstep(0.0, 1.0, place.at),
    );
    // The paler a colour, the less reliable is its hue. A softer limit than for the
    // mixer, as noise is easier to see without colours.
    let colorfulness = smoothstep(0.0, 0.2, chroma / max(lab.x, 1e-5));
    return vec3f(grey * exp2(2.0 * amount * colorfulness));
}

// Changes the hue, saturation and lightness of some colours only.
fn mix_colors(color: vec3f) -> vec3f {
    let lab = to_oklab(color);
    let chroma = length(lab.yz);
    if chroma <= 1e-5 {
        return color;
    }
    let place = between_colors(degrees(atan2(lab.z, lab.y)));
    let i = place.color;
    let next = place.next;
    let at = place.at;
    let gap = place.gap;
    var hues = MIXER_HUES;
    let before = hues[i] - hues[(i + MIXER_COLORS - 1u) % MIXER_COLORS];
    let after = hues[(next + 1u) % MIXER_COLORS] - hues[next];
    let a = mixer(i);
    let b = mixer(next);
    if all(a == vec3f(0.0)) && all(b == vec3f(0.0)) {
        return color;
    }

    // Up to halfway to the next colour. Together with the even blending, hues can
    // meet but never swap their order.
    let shift_a = 0.5 * a.x * select(fract(before / 360.0) * 360.0, gap, a.x > 0.0);
    let shift_b = 0.5 * b.x * select(gap, fract(after / 360.0) * 360.0, b.x > 0.0);
    let turn = radians(mix(shift_a, shift_b, at));
    // The others blend smoothly, as edges in the brightness would be visible.
    let amount = mix(a.yz, b.yz, smoothstep(0.0, 1.0, at));
    let turned = vec2f(
        lab.y * cos(turn) - lab.z * sin(turn),
        lab.y * sin(turn) + lab.z * cos(turn),
    );
    let mixed = without_negatives(from_oklab(vec3f(lab.x, turned * (1.0 + amount.x))));
    // Grey has no reliable hue; its noise would turn into bright and dark spots.
    let colorfulness = smoothstep(0.01, 0.08, chroma / max(lab.x, 1e-5));
    return mixed * exp2(1.5 * amount.y * colorfulness);
}

// How much a tone belongs to the shadows, midtones and highlights, which add up to 1.
// `softness` is how far they reach into each other.
fn tone_ranges(tone: f32, softness: f32) -> vec3f {
    let shadows = 1.0 - smoothstep(1.0 / 3.0 - softness, 1.0 / 3.0 + softness, tone);
    let highlights = smoothstep(2.0 / 3.0 - softness, 2.0 / 3.0 + softness, tone);
    return vec3f(shadows, 1.0 - shadows - highlights, highlights);
}

// Tints the shadows, midtones and highlights, and changes their brightness.
fn grade(color: vec3f) -> vec3f {
    var tints: array<vec2f, 4>;
    var lights: vec4f;
    var is_used = false;
    for (var i = 0u; i < 4u; i++) {
        let first = GRADING + 3u * i;
        let hue = radians(full_value(first));
        let strength = value(first + 1u);
        tints[i] = strength * vec2f(cos(hue), sin(hue));
        lights[i] = value(first + 2u);
        is_used = is_used || strength != 0.0 || lights[i] != 0.0;
    }
    if !is_used {
        return color;
    }

    // Moves the ranges, while black and white stay at their ends.
    let place = pow(clamp(tone(color), 0.0, 1.0), exp2(-full_value(GRADING_BALANCE)));
    let blending = full_value(GRADING_BLENDING);
    let softer = 0.3 + 0.2 * max(blending, 0.0);
    let ranges = tone_ranges(place, softer + 0.15 * min(blending, 0.0));
    let tint = tints[0] * ranges.x + tints[1] * ranges.y + tints[2] * ranges.z + tints[3];
    // Narrow ranges with opposite changes would make some tones darker than those
    // below them.
    let light = dot(lights, vec4f(tone_ranges(place, softer), 1.0));

    // In proportion to the brightness, which keeps black.
    let lab = to_oklab(color);
    let tinted = without_negatives(from_oklab(vec3f(lab.x, lab.yz + 0.1 * lab.x * tint)));
    return tinted * luminance(color) / luminance(tinted) * exp2(0.5 * light);
}

// How strong a colour is, from 0 to 1 at the edge of what the screen can show. Like
// the hue, it stays the same when the colour gets brighter.
fn color_depth(color: vec3f) -> f32 {
    let high = highest(color);
    if high < 1e-6 {
        return 0.0;
    }
    return 1.0 - pow(max(lowest(color), 0.0) / high, 1.0 / 2.2);
}

// What decides whether a colour is in a range.
struct Seen {
    // In degrees.
    hue: f32,
    depth: f32,
    // Grey has no reliable hue; its noise would turn into bright and dark spots.
    colorfulness: f32,
}

// `lab` is the same colour.
fn see(color: vec3f, lab: vec3f) -> Seen {
    let chroma = length(lab.yz);
    var hue = 0.0;
    if chroma > 1e-5 {
        hue = degrees(atan2(lab.z, lab.y));
    }
    return Seen(hue, color_depth(color), smoothstep(0.01, 0.08, chroma / max(lab.x, 1e-5)));
}

// How much a colour belongs to a range, see `ColorEdit`. The second one is for what would
// make noise visible: grey only belongs to ranges with all hues.
fn in_range(range: vec4f, feather: vec4f, seen: Seen) -> vec2f {
    let half = range.y;
    let away = abs(fract((seen.hue - range.x) / 360.0 + 0.5) * 360.0 - 180.0) - half;
    let outside = max(range.z - seen.depth, seen.depth - range.w);
    let hue_part = 1.0 - smoothstep(0.0, feather.x, away);
    let depth_part = 1.0 - smoothstep(0.0, feather.y, outside);
    let safe_part = mix(select(0.0, 1.0, half >= 179.9), hue_part, seen.colorfulness);
    return vec2f(hue_part, safe_part) * depth_part;
}

fn color_edit_count() -> u32 {
    if LAYERED && current > 0u {
        return min(u32(params.layers[current - 1u].extras.z), MAX_COLOR_EDITS);
    }
    return min(u32(params.extras.y), MAX_COLOR_EDITS);
}

fn color_edit(i: u32) -> ColorEdit {
    if LAYERED && current > 0u {
        let at = vec2u(CURVE_STEPS + 4u * i, current - 1u);
        return ColorEdit(
            textureLoad(tables, at, 0),
            textureLoad(tables, at + vec2u(1u, 0u), 0),
            textureLoad(tables, at + vec2u(2u, 0u), 0),
            textureLoad(tables, at + vec2u(3u, 0u), 0),
        );
    }
    return params.color_edits[i];
}

// Changes all colours in the ranges of the user. Each edit starts from the original
// colour, so that they do not depend on each other. Also returns how much the colour
// belongs to the edit that is shown.
fn edit_colors(color: vec3f) -> vec4f {
    let lab = to_oklab(color);
    let seen = see(color, lab);
    let chroma = length(lab.yz);

    var turn = 0.0;
    var paler = 1.0;
    var saturation = 0.0;
    var light = 0.0;
    var shown = 0.0;
    // How much stronger the colour gets, compared with its brightness in Oklab.
    var stronger = 0.0;
    let own_light = log2(max(luminance(color), 1e-5) / 0.18);
    for (var i = 0u; i < color_edit_count(); i++) {
        let edit = color_edit(i);
        // The brightness of grey only changes if the edit is for all hues.
        let parts = in_range(edit.range, edit.feather, seen);
        var part = parts.x;
        var light_part = parts.y;
        if edit.feather.z > 0.5 {
            part = 1.0 - part;
            light_part = 1.0 - light_part;
        }
        turn += part * edit.change.x;
        // Where a strong turn fades out, the colours in between are paler, as if both
        // were blended. Otherwise, there would be a rainbow.
        paler *= sqrt(max(1.0 - 2.0 * part * (1.0 - part) * (1.0 - cos(edit.change.x)), 0.0));
        saturation += part * edit.change.y;
        light += light_part * edit.change.z;
        // Towards the picked colour. The opposite hue could go either way, so it stays.
        let to_hue = (fract((edit.feather.w - seen.hue) / 360.0 + 0.5) - 0.5) * 360.0;
        turn += part * edit.even.x * radians(to_hue) * (1.0 - smoothstep(120.0, 180.0, abs(to_hue)));
        // Grey would get the colour of its noise.
        stronger += part * seen.colorfulness * edit.even.y
            * (edit.change.w - chroma / max(lab.x, 1e-5));
        light += light_part * edit.even.z * clamp(edit.even.w - own_light, -4.0, 4.0) / 1.5;
        if f32(i) == params.extras.w {
            shown = part;
        }
    }
    if turn == 0.0 && saturation == 0.0 && light == 0.0 && stronger == 0.0 {
        return vec4f(color, shown);
    }
    let turned = vec2f(
        lab.y * cos(turn) - lab.z * sin(turn),
        lab.y * sin(turn) + lab.z * cos(turn),
    );
    paler *= max(1.0 + stronger * lab.x / max(chroma, 1e-5), 0.0);
    let edited = from_oklab(vec3f(lab.x, turned * paler * max(1.0 + saturation, 0.0)));
    return vec4f(without_negatives(edited) * exp2(1.5 * light), shown);
}

fn to_rec2020(color: vec3f) -> vec3f {
    return vec3f(
        dot(color, vec3f(0.6274039, 0.3292830, 0.0433131)),
        dot(color, vec3f(0.0690973, 0.9195404, 0.0113623)),
        dot(color, vec3f(0.0163914, 0.0880133, 0.8955953)),
    );
}

fn from_rec2020(color: vec3f) -> vec3f {
    return without_negatives(vec3f(
        dot(color, vec3f(1.6604910, -0.5876411, -0.0728499)),
        dot(color, vec3f(-0.1245505, 1.1328999, -0.0083494)),
        dot(color, vec3f(-0.0181508, -0.1005789, 1.1187297)),
    ));
}

fn lowest(color: vec3f) -> f32 {
    return min(color.r, min(color.g, color.b));
}

fn highest(color: vec3f) -> f32 {
    return max(color.r, max(color.g, color.b));
}

fn haze_gain(strength: f32) -> f32 {
    let at = clamp(strength, 0.0, 1.0) * f32(HAZE_GAINS);
    let i = min(u32(at), HAZE_GAINS - 1u);
    var before = 1.0;
    if i > 0u {
        before = params.haze_gains[(i - 1u) / 4u][(i - 1u) % 4u];
    }
    return mix(before, params.haze_gains[i / 4u][i % 4u], at - f32(i));
}

// Removes haze, or adds it. `guide` turns the darkest colour into how much haze
// there is. The first half is also in local.rs.
fn change_haze(original: vec3f, guide: vec2f) -> vec3f {
    let slider = sums.dehaze;
    let color = to_rec2020(original);
    let root = sqrt(max(color, vec3f(0.0)));
    let haze_root = params.haze.rgb;
    let dark = min(lowest(root / haze_root), 1.5);
    let haze = clamp(guide.x * dark + guide.y, 0.0, 1.0);
    // Finer at the start of the slider.
    let strength = abs(slider) * (0.4 + 0.6 * abs(slider));
    let haze_color = haze_root * haze_root;

    if slider > 0.0 {
        // The sky often has the colour of haze, and would become dark and noisy.
        let distance = highest(abs(root - haze_root)) / highest(haze_root);
        let unlike = smoothstep(0.0, 0.3, distance);
        let transmission = max(1.0 - 0.95 * strength * haze * haze, mix(1.0, 0.35, strength));
        let removed = (1.0 - transmission) * unlike;
        // Never all of a colour, which keeps shadows from becoming black.
        let veil = min(removed / (transmission + removed), 0.9 * lowest(color / haze_color));
        let clear = max((color - haze_color * veil) / (1.0 - veil), vec3f(0.0));
        let result = from_rec2020(clear * mix(1.0, haze_gain(slider), unlike));
        // Half of the change in saturation is enough to look natural.
        return mix(result, original * luminance(result) / luminance(original), 0.5);
    }
    // Not brighter than white.
    let target_color = haze_color * min(1.0 / highest(haze_color), 1.0);
    let own = luminance(original) / luminance(from_rec2020(target_color));
    // Dark pixels next to bright haze stay dark.
    let amount = 0.45 * strength * min(haze, sqrt(min(own, 1.0)));
    let mixed = mix(root, sqrt(target_color), amount);
    return from_rec2020(mixed * mixed);
}

// Adds light that bright areas scatter to this place, like a mist filter on the lens.
fn add_glow(color: vec3f, scattered: vec3f) -> vec3f {
    // What this place scatters itself, so that even areas such as the sky do not get brighter.
    // The same as in local.rs. Not in Rec. 2020, where vivid colours have some of all three, and
    // would keep a seam around lamps.
    let light = luminance(color);
    let own = color * light / (light + 0.25 * exp2(params.haze.w));
    // More than 1 would make the edges of lamps brighter than their middle.
    return color + value(GLOW) * max(from_rec2020(scattered) - own, vec3f(0.0));
}

// How many stops a colour is brighter than its surroundings. `guide` turns its brightness
// into theirs. Edges stronger than `strongest` stops count less and less, or they would get a
// bright seam.
fn local_detail(light: f32, guide: vec2f, strongest: f32) -> f32 {
    let own = log2(light / 0.18);
    let above = own - (guide.x * own + guide.y);
    return above / (1.0 + above * above / (strongest * strongest));
}

// Differences from one pixel to the next below about this many stops are mostly noise.
const NOISE = 0.07;

// The brightness of a place, in stops from middle grey, for tools that make details stronger.
// Without the noise, which would become visible in the sky.
fn without_noise(own: f32) -> f32 {
    let square = finest * finest;
    return own - finest * NOISE * NOISE / (square + NOISE * NOISE);
}

// How many stops clarity makes a place brighter, which is this bright. `guide` turns that into
// the brightness of its surroundings.
fn clarity(light: f32, guide: vec2f) -> f32 {
    let own = select(light, without_noise(light), sums.clarity > 0.0);
    let around = guide.x * own + guide.y;
    // Mostly the midtones, as they are on the screen.
    let tone = (around + sums.exposure) / 3.2;
    let part = 0.35 + 0.65 * exp(-tone * tone);
    return 0.85 * sums.clarity * clamp(own - around, -2.5, 2.5) * part;
}

// The same for texture, which only changes fine details.
fn texture_change(light: f32, guide: vec2f) -> f32 {
    if sums.texture > 0.0 {
        let own = without_noise(light);
        let above = own - (guide.x * own + guide.y);
        // Strong edges count less, or they would get a bright seam.
        return 0.85 * sums.texture * above / (1.0 + above * above / 2.25);
    }
    // Clarity to the left also makes fine details weaker. Both together must not turn them
    // into their opposite.
    let left = 1.0 + min(sums.clarity, 0.0);
    return 0.85 * sums.texture * left * (light - (guide.x * light + guide.y));
}

// Makes `value` use a layer.
fn enter(layer: u32, mask: f32) {
    current = layer;
    part = 1.0;
    if LAYERED && layer > 0u {
        part = mask * params.layers[layer - 1u].extras.x;
    }
}

// Changes the colour of the light. Works on the three kinds of cones in the eye (Bradford),
// scaled so that white is 1 for each of them. In log2, the temperature changes them evenly.
// Also in tools.rs.
fn balance_light(color: vec3f) -> vec3f {
    let temperature = value(TEMPERATURE);
    let tint = value(TINT);
    if temperature == 0.0 && tint == 0.0 {
        return color;
    }
    let gains = exp2(temperature * vec3f(0.347009, -0.208994, -1.708345) - vec3f(0.0, 0.5 * tint, 0.0));
    let cones = vec3f(
        dot(color, vec3f(0.4490254, 0.5219146, 0.0290600)),
        dot(color, vec3f(0.0535360, 0.9241808, 0.0222832)),
        dot(color, vec3f(0.0196255, 0.0804399, 0.8999346)),
    );
    // Dividing by the luminance keeps grey equally bright.
    return without_negatives(from_cones(cones * gains) / luminance(from_cones(gains)));
}

fn from_cones(cones: vec3f) -> vec3f {
    return vec3f(
        dot(cones, vec3f(2.3893876, -1.3455482, -0.0438394)),
        dot(cones, vec3f(-0.1374524, 1.1617806, -0.0243282)),
        dot(cones, vec3f(-0.0398210, -0.0745014, 1.1143224)),
    );
}

// How many stops darker (or brighter) highlights make an area, which is this many stops
// brighter than 1.
fn highlight_change(area: f32) -> f32 {
    return 1.5 * value(HIGHLIGHTS) * smoothstep(0.55, 1.0, tone(vec3f(exp2(area))));
}

// The same for shadows. Brightens all dark tones evenly, like more light. Less for the darkest
// ones would make them look harsh, and would hide dark colours such as a red wall. Fitted to
// Capture One.
fn shadow_change(area: f32) -> f32 {
    let mask = 1.0 - smoothstep(0.05, 0.75, tone(vec3f(exp2(area))));
    return select(1.5, 2.0, value(SHADOWS) > 0.0) * value(SHADOWS) * mask;
}

// Highlights and shadows: up to 1.5 or 2 stops, on their part of the tones only, as they appear
// on the screen. The surroundings tell which part that is.
fn change_ranges(color: vec3f) -> vec3f {
    let own = log2(luminance(color));
    let shadows = shadow_change(own - detail);
    // After the shadows, as both together could make a tone darker than those below it.
    let highlights = highlight_change(own + shadows - bright_detail);
    white += highlight_change(white);
    // The curve of the camera has less contrast for brighter tones, and noise needs none.
    let clearer = HIGHLIGHT_STRUCTURE * max(-highlights, 0.0) * bright_structure;
    return color * exp2(highlights + shadows + clearer);
}

// How many stops the tone mapping changes an area that is this many stops brighter than 1.
fn tone_mapping_change(area: f32) -> f32 {
    let middle = log2(0.18);
    let away = area - middle;
    if away <= 0.0 {
        return -SHADOW_MAPPING * value(TONE_MAPPING) * away;
    }
    // Middle grey stays. The brightest areas get a bit darker than white, for the details in
    // them. Without anything brighter than white, bright areas stay as well.
    let above = max(white, 0.0);
    let brightest = above - middle;
    let wanted = -middle - min(0.5 * above, 1.2);
    let even = wanted / brightest;
    let more_at_the_top = 1.0 / (1.0 + away * (1.0 / wanted - 1.0 / brightest));
    return value(TONE_MAPPING) * away * (mix(even, more_at_the_top, 0.4) - 1.0);
}

// Brings very bright and very dark areas together. Only the surroundings decide, so that the
// contrast of details stays.
fn map_tones(color: vec3f) -> vec3f {
    let own = log2(luminance(color));
    var change = tone_mapping_change(own - detail);
    if change > 0.0 {
        // Black stays black, or it would look like grey haze.
        change *= smoothstep(-13.0, -8.0, own - finest);
    }
    white += tone_mapping_change(white);
    let clearer = value(TONE_DETAIL) * full_value(TONE_MAPPING) * structure;
    return color * exp2(change + 0.6 * clearer);
}

// The light tools and the white balance of the current layer.
fn change_light(original: vec3f, clearer: f32) -> vec3f {
    var color = balance_light(original);

    // The light tools scale the whole colour, which keeps its hue.
    color *= exp2(value(EXPOSURE) + clearer);
    white += value(EXPOSURE);
    if value(TONE_MAPPING) > 0.0 {
        color = map_tones(color);
    }
    if value(HIGHLIGHTS) != 0.0 || value(SHADOWS) != 0.0 {
        color = change_ranges(color);
    }

    // Whites and blacks: the same for the ends of the tones. Stronger effects
    // would make some tones darker than those below them.
    let after = tone(color);
    let white_mask = smoothstep(0.6, 1.0, after);
    let black_mask = 1.0 - smoothstep(0.0, 0.4, after);
    color *= exp2(value(WHITES) * white_mask + 1.5 * value(BLACKS) * black_mask);

    // Brightness: bends the midtones, but leaves black and white unchanged.
    color *= pow(luminance(color), exp2(-0.7 * value(BRIGHTNESS)) - 1.0);

    // Contrast: a power curve that leaves middle grey (18 %) unchanged.
    color *= pow(luminance(color) / 0.18, exp2(0.6 * value(CONTRAST)) - 1.0);
    return color;
}

// How much the hue is one that skin has, from 0 to 1.
fn skin(color: vec3f) -> f32 {
    let lab = to_oklab(color);
    let hue = degrees(atan2(lab.z, lab.y + 1e-9));
    return 1.0 - smoothstep(15.0, 40.0, abs(hue - 52.0));
}

// Its color tools. Also returns how much the colour belongs to the edit that is shown.
fn change_colors(original: vec3f) -> vec4f {
    var color = original;
    // Before the mixer, which would move colours out of the chosen ranges.
    var selected = 1.0;
    if color_edit_count() > 0u {
        let edited = edit_colors(color);
        color = mix(color, edited.rgb, part);
        selected = edited.a;
    }

    // Before the colours are removed, so that it also controls how bright each one gets
    // in black and white.
    color = mix_colors(color);

    // The colours of a color edit can only be shown in colour.
    if full_value(BLACK_WHITE) > 0.5 && params.extras.z != SELECTION {
        color = mix(color, black_and_white(color), part);
    } else {
        // Vibrance mostly affects colours that are not saturated yet.
        let high = highest(color);
        let saturation = clamp((high - lowest(color)) / max(high, 1e-5), 0.0, 1.0);
        var vibrance = value(VIBRANCE);
        if vibrance > 0.0 {
            vibrance *= 1.0 - 0.5 * skin(color);
        }
        let amount = (1.0 + value(SATURATION)) * (1.0 + vibrance * (1.0 - saturation));
        color = max(mix(vec3f(luminance(color)), color, amount), vec3f(0.0));
    }
    // After the colours are removed, so that it can tint black and white photos.
    return vec4f(grade(color), selected);
}

// How much brighter or darker a place is than its surroundings, as a grey. `scale` is how
// many pixels of the photo there are for each one on the screen.
fn spots(uv: vec2f, scale: f32) -> f32 {
    let size = vec2f(textureDimensions(photo));
    let long = max(size.x, size.y);
    // Without the noise of single pixels.
    let own = textureSampleLevel(photo, photo_sampler, uv, log2(max(scale, long / 3000.0))).rgb;
    let reach = 0.012 * long;
    let level = log2(0.5 * reach);
    var around = textureSampleLevel(photo, photo_sampler, uv, level).rgb;
    var count = 1.0;
    for (var ring = 1.0; ring < 2.5; ring += 1.0) {
        for (var i = 0.0; i < 8.0; i += 1.0) {
            let angle = (i + 0.5 * ring) * 0.785398;
            let way = ring * 0.6 * reach * vec2f(cos(angle), sin(angle)) / size;
            around += textureSampleLevel(photo, photo_sampler, uv + way, level).rgb;
            count += 1.0;
        }
    }
    let difference = log2(luminance(own) + 1.0 / 4096.0)
        - log2(luminance(around / count) + 1.0 / 4096.0);
    return clamp(0.5 + 3.5 * difference, 0.0, 1.0);
}

// From 0 to 1, different for each pixel. Also in encode.rs.
fn noise(place: vec2u) -> f32 {
    var n = place.x * 1597334677u + place.y * 3812015801u;
    n = (n ^ (n >> 15u)) * 2246822519u;
    n = (n ^ (n >> 13u)) * 3266489917u;
    return f32((n ^ (n >> 16u)) >> 8u) / 16777216.0;
}

// Grains that are this large, in pixels. The same as in grain.rs, which tells more.
fn grain_layer(place: vec2f, cell: f32, turn: vec2f, start: i32) -> f32 {
    let turned = vec2f(turn.x * place.x - turn.y * place.y, turn.y * place.x + turn.x * place.y);
    let at = turned / max(cell, 1.0);
    let whole = floor(at);
    // Added to whole numbers, as `at` would lose its precision.
    let corner = vec2u(vec2i(whole) + start);
    let part = smoothstep(vec2f(0.0), vec2f(1.0), at - whole);
    let weights = vec4f(
        (1.0 - part.x) * (1.0 - part.y),
        part.x * (1.0 - part.y),
        (1.0 - part.x) * part.y,
        part.x * part.y,
    );
    let values = vec4f(
        noise(corner),
        noise(corner + vec2u(1u, 0u)),
        noise(corner + vec2u(0u, 1u)),
        noise(corner + vec2u(1u, 1u)),
    ) - 0.5;
    return 3.4641 * dot(weights, values) / length(weights) * min(cell, 1.0);
}

fn add_grain(color: vec3f, in_frame: vec2f) -> vec3f {
    let size = params.frame_size.xy;
    let place = in_frame * size;
    let cell = max(size.x, size.y) / 2000.0 * exp2(1.5 * value(GRAIN_SIZE));
    let grain = 0.8 * grain_layer(place, cell, vec2f(0.8829, 0.4695), 10000)
        + 0.6 * grain_layer(place, 2.1 * cell, vec2f(0.6157, -0.7880), 30000);
    let light = clamp(dot(color, vec3f(0.2126, 0.7152, 0.0722)), 0.0, 1.0);
    let strength = 0.12 * value(GRAIN) * 4.0 * light * (1.0 - light);
    return clamp(color + strength * grain, vec3f(0.0), vec3f(1.0));
}

fn apply_lut(color: vec3f) -> vec3f {
    let size = f32(textureDimensions(lut).x);
    // From the middle of the first pixel to that of the last one.
    let at = (clamp(color, vec3f(0.0), vec3f(1.0)) * (size - 1.0) + 0.5) / size;
    return clamp(textureSampleLevel(lut, photo_sampler, at, 0.0).rgb, vec3f(0.0), vec3f(1.0));
}

@fragment
fn fs_develop(in: VertexOutput) -> @location(0) vec4f {
    let depth = dot(params.depths.xyz, vec3f(1.0, in.uv));
    let position = (params.corner_and_right.xy
        + in.uv.x * params.corner_and_right.zw
        + in.uv.y * params.down.xy) / max(depth, 1e-6);
    // How much of this pixel is inside the photo, for smooth slanted edges.
    let inside = min(position, 1.0 - position) / max(fwidth(position), vec2f(1e-9)) + 0.5;
    let coverage = select(0.0, clamp(min(inside.x, inside.y), 0.0, 1.0), depth > 1e-6);
    var uv = select(position, position.yx, params.flips.x > 0.5);
    uv = select(uv, 1.0 - uv, params.flips.yz > vec2f(0.5));
    let size = vec2f(textureDimensions(photo));
    let distance = length((uv - 0.5) * size) / (0.5 * length(size));
    let distortion = lens(distance).x;
    let correction = lens(distance * distortion);
    let place = (uv - 0.5) * distortion;
    let step = max(length(dpdx(uv * size)), length(dpdy(uv * size)));
    zoom = step;

    if params.extras.z == SPOTS {
        let shown = vec3f(spots(0.5 + place, step));
        return vec4f(mix(params.background.rgb, shown, coverage), 1.0);
    }

    if params.extras.z == MASK_COLORS {
        return vec4f(mask_color(0.5 + place, step), coverage);
    }

    var seen = Seen(0.0, 0.0, 0.0);
    for (var i = 1u; i <= layer_count(); i++) {
        if params.layers[i - 1u].offsets.w > 2.5 {
            let color = mask_color(0.5 + place, step);
            seen = see(color, to_oklab(color));
            break;
        }
    }
    var masks: array<f32, MAX_LAYERS + 1u>;
    masks[0] = 1.0;
    add_to_sums();
    for (var i = 1u; i <= layer_count(); i++) {
        masks[i] = mask(i, position, seen);
        enter(i, masks[i]);
        add_to_sums();
    }
    enter(0u, 1.0);
    if LAYERED {
        sums.denoise = clamp(sums.denoise, 0.0, 1.0);
        sums.dehaze = clamp(sums.dehaze, -1.0, 1.0);
        // Less would turn details into their opposite.
        sums.clarity = max(sums.clarity, -1.0);
        sums.texture = max(sums.texture, -1.0);
    }
    var color = defringe(corrected(place, correction), place, correction);

    // How much skin can still be smoothed, as layers may overlap.
    var rough = 1.0;
    var wrinkled = 1.0;
    var red = 1.0;
    let unsmoothed = color;
    for (var i = 0u; i <= layer_count(); i++) {
        enter(i, masks[i]);
        let amount = min(skin_value(SMOOTHNESS, masks[i]), rough);
        if amount > 0.0 {
            rough -= amount;
            color *= smooth_skin(unsmoothed, amount, place, position, correction, step);
        }
        let paler = min(skin_value(REDNESS, masks[i]), red);
        if paler > 0.0 {
            red -= paler;
            color *= less_red(color, paler, place, position, correction, step);
        }
        let softer = min(skin_value(WRINKLES, masks[i]) * in_face(position), wrinkled);
        if softer > 0.0 {
            wrinkled -= softer;
            color *= exp2(softer * soften_wrinkles(place, position, correction, step));
        }
        color *= exp2(brighten_circles(masks[i]));
    }
    enter(0u, 1.0);

    // Before everything else, as the haze was measured without any edits. The
    // corners were as bright as they should be, even if that is turned off.
    var clearer = 0.0;
    let details = abs(sums.clarity) + abs(sums.texture);
    if details != 0.0 || sums.dehaze != 0.0 || sums.ranges != 0.0 {
        let guide = textureSampleLevel(guides, photo_sampler, 0.5 + place, 0.0);
        let fine_guide = textureSampleLevel(fine_guides, photo_sampler, 0.5 + place, 0.0);
        let corners = whole_lens(distance * distortion).w / correction.w;
        let light = luminance(color * corners);
        if details != 0.0 || sums.ranges != 0.0 {
            let smooth_color = smooth_light(place, correction, step);
            finest = log2(luminance(color) / smooth_color);
            structure = local_detail(smooth_color * corners, guide.xy, 1.5);
            bright_structure = local_detail(smooth_color * corners, fine_guide.zw, 1.5);
        }
        if details != 0.0 {
            let own = log2(light / 0.18);
            clearer = clarity(own, guide.xy) + texture_change(own, fine_guide.xy);
        }
        detail = local_detail(light, guide.xy, 1.5) + clearer;
        bright_detail = local_detail(light, fine_guide.zw, 3.0) + clearer;
        if sums.dehaze != 0.0 {
            color = change_haze(color * corners, guide.zw) / corners;
        }
    }

    // Before the light tools, so that the glow gets the same exposure and white balance.
    if value(GLOW) > 0.0 {
        let corners = whole_lens(distance * distortion).w / correction.w;
        let scattered = textureSampleLevel(glow, photo_sampler, 0.5 + place, 0.0).rgb;
        color = add_glow(color * corners, scattered) / corners;
    }

    white = params.haze.w;
    let shown_layer = u32(params.layering.w);
    var selected = 1.0;
    for (var i = 0u; i <= layer_count(); i++) {
        enter(i, masks[i]);
        if part <= 0.0 && i != shown_layer {
            continue;
        }
        if params.extras.z == UNBALANCED && i == shown_layer {
            return vec4f(color, coverage);
        }
        color = change_light(color, select(0.0, clearer, i == 0u));
        if params.extras.z == PICKED && i == shown_layer {
            return vec4f(color, coverage);
        }
        let changed = change_colors(color);
        color = changed.rgb;
        if i == shown_layer {
            selected = changed.a * masks[i];
        }
    }
    enter(0u, 1.0);

    // Vignette: up to 2 stops in the corners of the cropped photo.
    let in_frame = params.frame.xy + in.uv * params.frame.zw;
    let from_center = 2.0 * in_frame - 1.0;
    let middle = 0.65 - 0.35 * value(VIGNETTE_SIZE);
    let softness = value(VIGNETTE_SOFTNESS);
    let reach = 0.35 * exp2(softness * select(2.5, 1.0, softness > 0.0));
    let edge = smoothstep(middle - reach, middle + reach, length(from_center) / sqrt(2.0));
    color *= exp2(2.0 * value(VIGNETTE) * edge);

    // The curves come after all of these, so that their graph has the tones seen on the screen,
    // and can also tint black and white photos.
    var shown = apply_curves(srgb_curve(tone_curve(color)));
    for (var i = 1u; i <= layer_count(); i++) {
        enter(i, masks[i]);
        if part > 0.0 {
            shown = mix(shown, apply_curves(shown), part);
        }
    }
    // For the finished colours, as LUTs are made for those. The grain is on top of everything.
    enter(0u, 1.0);
    if value(LUT_STRENGTH) > 0.0 {
        shown = mix(shown, apply_lut(shown), value(LUT_STRENGTH));
    }
    if value(GRAIN) > 0.0 {
        shown = add_grain(shown, in_frame);
    }
    if params.extras.z == SELECTION {
        let grey = dot(shown, vec3f(0.2126, 0.7152, 0.0722));
        shown = mix(vec3f(grey), shown, selected);
    }
    if LAYERED && params.extras.z == MASK {
        if params.layers[shown_layer - 1u].offsets.w > 2.5 {
            // Red would be invisible on something red.
            let rest = vec3f(0.35 * dot(shown, vec3f(0.2126, 0.7152, 0.0722)));
            shown = mix(rest, shown, masks[shown_layer]);
        } else {
            shown = mix(shown, vec3f(0.9, 0.1, 0.1), 0.55 * masks[shown_layer]);
        }
    }
    if params.extras.z >= LOST_SHADOWS {
        // What becomes 0 or 255 in a file with 8 bits; the same as in histogram.rs.
        if params.extras.z != LOST_SHADOWS && highest(shown) >= 254.5 / 255.0 {
            shown = vec3f(0.95, 0.1, 0.1);
        } else if params.extras.z != LOST_HIGHLIGHTS && highest(shown) < 0.5 / 255.0 {
            shown = vec3f(0.15, 0.35, 1.0);
        }
    }
    if DITHER {
        // Less than half a step, so that exact values stay as they are. The same for all
        // colours, which keeps grey.
        shown += 0.998 / 255.0 * (noise(vec2u(in.position.xy)) - 0.5);
    }
    return vec4f(mix(params.background.rgb, shown, coverage), 1.0);
}
