struct Globals {
    size: vec2f,
    // 0 blends as the screen stores colours, 1 as light adds up.
    linear: f32,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var masks: texture_2d<f32>;
@group(0) @binding(2) var colors: texture_2d<f32>;

struct Quad {
    @location(0) at: vec2i,
    @location(1) size: vec2u,
    @location(2) texel: vec2u,
    @location(3) fill: u32,
    @location(4) color: vec4f,
    @location(5) under: vec4f,
}

struct Corner {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) offset: vec2i,
    @location(1) @interpolate(flat) fill: u32,
    @location(2) @interpolate(flat) color: vec4f,
    @location(3) @interpolate(flat) under: vec4f,
}

@vertex
fn corner(@builtin(vertex_index) index: u32, quad: Quad) -> Corner {
    let unit = vec2f(f32(index & 1u), f32(index >> 1u));
    let pixel = vec2f(quad.at) + unit * vec2f(quad.size);
    var out: Corner;
    out.position = vec4f(pixel.x / globals.size.x * 2.0 - 1.0, 1.0 - pixel.y / globals.size.y * 2.0, 0.0, 1.0);
    out.offset = vec2i(quad.texel) - quad.at;
    out.fill = quad.fill;
    out.color = quad.color;
    out.under = quad.under;
    return out;
}

fn to_light(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

fn to_screen(c: vec3f) -> vec3f {
    return select(1.055 * pow(c, vec3f(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3f(0.0031308));
}

// The coverage that, blended as stored, gives what blending light would.
fn corrected(coverage: vec3f, color: vec3f, under: vec3f) -> vec3f {
    let wanted = to_screen(mix(to_light(under), to_light(color), coverage));
    let span = color - under;
    let exact = clamp((wanted - under) / select(span, vec3f(1.0), abs(span) < vec3f(0.004)), vec3f(0.0), vec3f(1.0));
    return mix(coverage, select(exact, coverage, abs(span) < vec3f(0.004)), globals.linear);
}

struct Paint {
    // Already multiplied by `share`.
    color: vec4f,
    share: vec4f,
}

fn paint(in: Corner) -> Paint {
    let texel = vec2i(in.position.xy) + in.offset;
    var coverage = vec3f(1.0);
    switch in.fill {
        case 1u: { coverage = vec3f(textureLoad(masks, texel, 0).r); }
        case 2u: { coverage = textureLoad(colors, texel, 0).rgb; }
        // A picture is bound in place of the atlas.
        case 3u, 4u: {
            let image = textureLoad(colors, texel, 0);
            let share = image.a * in.color.a;
            return Paint(vec4f(image.rgb * share, share), vec4f(share));
        }
        default: {}
    }
    if in.fill != 0u && globals.linear > 0.0 {
        coverage = corrected(coverage, in.color.rgb, in.under.rgb);
    }
    let share = vec4f(coverage, max(coverage.r, max(coverage.g, coverage.b))) * in.color.a;
    return Paint(vec4f(in.color.rgb, 1.0) * share, share);
}
