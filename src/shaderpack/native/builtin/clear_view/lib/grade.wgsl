#import "lib/common.wgsl"

const POST_SATURATION: f32 = 1.0;
const VIBRANCE: f32 = 0.0;

override strength: f32 = 1.0;
override tone: f32 = 1.0;
override contrast: f32 = 0.1;
override vibrance: f32 = 0.25;
override warmth: f32 = 0.3;
override vignette: f32 = 0.2;

fn grade(c: vec3<f32>) -> vec3<f32> {
    let light = max(c, vec3<f32>(0.0));
    let over = max(light - vec3<f32>(1.0), vec3<f32>(0.0));
    var g = pow(min(light, vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
    g = mix(g, g * 1.15 / (1.0 + 0.15 * g), tone);
    g = mix(g, g * g * (3.0 - 2.0 * g), contrast);
    let y = luminance(g);
    let chroma = max(g.r, max(g.g, g.b)) - min(g.r, min(g.g, g.b));
    g = mix(vec3<f32>(y), g, 1.0 + vibrance * (1.0 - chroma));
    let tint = mix(vec3<f32>(0.94, 0.99, 1.06), vec3<f32>(1.04, 1.0, 0.94), y);
    g *= mix(vec3<f32>(1.0), tint, warmth);
    let graded = pow(max(g, vec3<f32>(0.0)), vec3<f32>(2.2)) + over;
    return mix(light, graded, strength);
}

fn apply_vignette(c: vec3<f32>, uv: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let aspect = vec2<f32>(size.x / size.y, 1.0);
    let edge = length((uv - 0.5) * aspect) / length(aspect * 0.5);
    return c * (1.0 - smoothstep(0.5, 1.1, edge) * vignette * 0.5);
}

const WHITE_MIX: f32 = 0.6;

fn white_mix(top: f32) -> f32 {
    return WHITE_MIX * pow4(top);
}

fn curve(c: vec3<f32>) -> vec3<f32> {
    let linear = max(c, vec3<f32>(0.0));
    let top = max(linear.r, max(linear.g, linear.b));
    if top <= 1e-6 {
        return vec3<f32>(0.0);
    }
    let curved = 1.0 - exp(-top);
    let w = white_mix(curved);
    return curved * mix(linear / top, vec3<f32>(1.0), w);
}

fn uncurve(c: vec3<f32>) -> vec3<f32> {
    let display = max(c, vec3<f32>(0.0));
    let top = max(display.r, max(display.g, display.b));
    if top <= 1e-6 {
        return vec3<f32>(0.0);
    }
    let curved = min(top, 0.996);
    let w = white_mix(curved);
    let ratio = max((display / top - vec3<f32>(w)) / (1.0 - w), vec3<f32>(0.0));
    return ratio * -log(1.0 - curved);
}

fn recurve(c: vec3<f32>) -> vec3<f32> {
    let display = max(c, vec3<f32>(0.0));
    let top = max(display.r, max(display.g, display.b));
    return display * min(1.0, 0.996 / max(top, 1e-6));
}

fn post_saturate(c: vec3<f32>) -> vec3<f32> {
    let top = max(c.r, max(c.g, c.b));
    let chroma = (top - min(c.r, min(c.g, c.b))) / max(top, 1e-5);
    let amount = POST_SATURATION + VIBRANCE * (1.0 - chroma);
    return max(mix(vec3<f32>(luminance(c)), c, amount), vec3<f32>(0.0));
}

fn to_scene(c: vec4<f32>) -> vec4<f32> {
    if FORMAT_SCENE == 1u {
        return vec4<f32>(encode_display(curve(grade(c.rgb))), c.a);
    }
    return c;
}

fn from_scene(c: vec3<f32>) -> vec3<f32> {
    if FORMAT_SCENE == 1u {
        return uncurve(decode_display(c));
    }
    return c;
}

const BLOOM_THRESHOLD: f32 = 0.9;
const BLOOM_KNEE: f32 = 0.54;
const BLOOM_MIX: f32 = 0.22;

fn bright_part(c: vec3<f32>) -> vec3<f32> {
    let brightness = max(c.r, max(c.g, c.b));
    var soft = clamp(brightness - BLOOM_THRESHOLD + BLOOM_KNEE, 0.0, 2.0 * BLOOM_KNEE);
    soft = soft * soft / (4.0 * BLOOM_KNEE + 1e-5);
    let contribution = max(brightness - BLOOM_THRESHOLD, soft) / max(brightness, 1e-5);
    return c * contribution;
}

const GLOW_RANGE: f32 = 8.0;

fn encode_glow(c: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(sqrt(clamp(c / GLOW_RANGE, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
}

fn decode_glow(c: vec3<f32>) -> vec3<f32> {
    return c * c * GLOW_RANGE;
}
