struct Params { a: vec4<f32>, b: vec4<f32> };
@group(0) @binding(0) var samp: sampler;
@group(0) @binding(1) var tex_a: texture_2d<f32>;
@group(0) @binding(2) var tex_b: texture_2d<f32>;
@group(0) @binding(3) var<uniform> params: Params;

struct Full { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex fn full(@builtin(vertex_index) i: u32) -> Full {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: Full;
    o.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}

// An input to the mixer's own format.
// a: mode (0 BGRx, 1 NV12), Y offset, Y scale, chroma scale; b: the matrix's
// coefficients for R from V, G from U, G from V and B from U.
@fragment fn convert(i: Full) -> @location(0) vec4<f32> {
    let t = textureSampleLevel(tex_a, samp, i.uv, 0.0);
    if (params.a.x < 0.5) {
        return vec4<f32>(t.rgb, 1.0);
    }
    let c = textureSampleLevel(tex_b, samp, i.uv, 0.0);
    let y = (t.r - params.a.y) * params.a.z;
    let u = (c.r - 128.0 / 255.0) * params.a.w;
    let v = (c.g - 128.0 / 255.0) * params.a.w;
    let rgb = vec3<f32>(y + params.b.x * v, y + params.b.y * u + params.b.z * v, y + params.b.w * u);
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

// Program: from A to B. a: position, effect, fade to black, width / height.
@fragment fn mixer(i: Full) -> @location(0) vec4<f32> {
    let from_ = textureSampleLevel(tex_a, samp, i.uv, 0.0).rgb;
    let to = textureSampleLevel(tex_b, samp, i.uv, 0.0).rgb;
    let p = params.a.x;
    let effect = i32(params.a.y + 0.5);
    let soft = 0.01;
    var rgb: vec3<f32>;
    if (effect == 4) {
        if (p < 0.5) { rgb = from_ * (1.0 - p * 2.0); } else { rgb = to * (p * 2.0 - 1.0); }
    } else {
        var m = p;
        var d = -1.0;
        if (effect == 1) { d = i.uv.x; }
        if (effect == 2) { d = i.uv.y; }
        if (effect == 3) {
            let r = vec2<f32>((i.uv.x - 0.5) * params.a.w, i.uv.y - 0.5);
            d = length(r) / length(vec2<f32>(0.5 * params.a.w, 0.5));
        }
        if (d >= 0.0) { m = clamp((p * (1.0 + soft) - d) / soft, 0.0, 1.0); }
        rgb = mix(from_, to, m);
    }
    return vec4<f32>(rgb * (1.0 - params.a.z), 1.0);
}

struct In { @location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>, @location(3) key: vec4<f32>, @location(4) spill: f32 };
struct Quad { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) color: vec4<f32>, @location(2) @interpolate(flat) key: vec4<f32>, @location(3) @interpolate(flat) spill: f32 };

@vertex fn quad(i: In) -> Quad {
    var o: Quad;
    o.pos = vec4<f32>(i.pos, 0.0, 1.0);
    o.uv = i.uv;
    o.color = i.color;
    o.key = i.key;
    o.spill = i.spill;
    return o;
}

// Without the colour of the key, if there is one. Only the colour is looked at, and not
// the light, so that shadows on the cloth go too. What is at more than 45 degrees from
// the key in the colour wheel (skin, yellow, white, black) has nothing of it.
fn cut(t: vec4<f32>, key: vec4<f32>, spill: f32) -> vec4<f32> {
    if (key.w <= 0.0) { return t; }
    let y = dot(t.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    var c = vec2<f32>((t.b - y) / 1.8556, (t.r - y) / 1.5748);
    let much = max(dot(c, key.xy) - abs(c.x * key.y - c.y * key.x), 0.0);
    c -= key.xy / dot(key.xy, key.xy) * much * spill;
    let r = y + 1.5748 * c.y;
    let b = y + 1.8556 * c.x;
    var rgb = vec3<f32>(r, (y - 0.2126 * r - 0.0722 * b) / 0.7152, b);
    // At the edge of skin the mixture with the cloth is out of those 45 degrees: nothing
    // is left greener (or bluer) than its other colours.
    if (key.x < 0.0 && key.y < 0.0) {
        rgb.g = mix(rgb.g, min(rgb.g, max(rgb.r, rgb.b)), spill);
    } else if (key.x > 0.0 && key.x > key.y) {
        rgb.b = mix(rgb.b, min(rgb.b, max(rgb.r, rgb.g)), spill);
    }
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), t.a * (1.0 - smoothstep(key.z, key.w, much)));
}

// A picture at any size. Made much smaller, it is averaged so that thin lines do not
// flicker in the multiview.
@fragment fn paint(i: Quad) -> @location(0) vec4<f32> {
    let dx = dpdx(i.uv);
    let dy = dpdy(i.uv);
    let size = vec2<f32>(textureDimensions(tex_a));
    let shrink = max(abs(dx.x) * size.x, abs(dy.y) * size.y);
    if (shrink < 1.5) {
        return cut(textureSampleLevel(tex_a, samp, i.uv, 0.0), i.key, i.spill) * i.color;
    }
    // Each sample is already the average of four pixels: two by two are enough up to a quarter
    // of the size, the smallest in the multiview, which is the most expensive to draw.
    // Two loops and not one of either length, which DirectX takes long to compile.
    var sum = vec4<f32>(0.0);
    if (shrink < 4.5) {
        for (var x = 0; x < 2; x++) {
            for (var y = 0; y < 2; y++) {
                sum += textureSampleLevel(tex_a, samp, i.uv + dx * (f32(x) - 0.5) / 2.0 + dy * (f32(y) - 0.5) / 2.0, 0.0) / 4.0;
            }
        }
    } else {
        for (var x = 0; x < 3; x++) {
            for (var y = 0; y < 3; y++) {
                sum += textureSampleLevel(tex_a, samp, i.uv + dx * (f32(x) - 1.0) / 3.0 + dy * (f32(y) - 1.0) / 3.0, 0.0) / 9.0;
            }
        }
    }
    return cut(sum, i.key, i.spill) * i.color;
}

// The program as video, BT.709 in its usual range: first the light…
@fragment fn luma(i: Full) -> @location(0) vec4<f32> {
    let y = dot(textureSampleLevel(tex_a, samp, i.uv, 0.0).rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    return vec4<f32>((16.0 + 219.0 * y) / 255.0, 0.0, 0.0, 1.0);
}

// …and then the colour, at half the size and in line with the even columns. a: half a pixel.
@fragment fn chroma(i: Full) -> @location(0) vec4<f32> {
    let left = textureSampleLevel(tex_a, samp, i.uv - vec2<f32>(params.a.x * 2.0, 0.0), 0.0).rgb;
    let right = textureSampleLevel(tex_a, samp, i.uv, 0.0).rgb;
    let rgb = (left + right) * 0.5;
    let y = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    return vec4<f32>((128.0 + 224.0 * (rgb.b - y) / 1.8556) / 255.0, (128.0 + 224.0 * (rgb.r - y) / 1.5748) / 255.0, 0.0, 1.0);
}

// The same as UYVY: the colour of the two pixels, in line with the first, and the light of
// each.
@fragment fn pack(i: Full) -> @location(0) vec4<f32> {
    let to_y = vec3<f32>(0.2126, 0.7152, 0.0722);
    let last = vec2<i32>(textureDimensions(tex_a)) - 1;
    let at = vec2<i32>(i32(i.pos.x) * 2, i32(i.pos.y));
    let before = textureLoad(tex_a, vec2<i32>(max(at.x - 1, 0), min(at.y, last.y)), 0).rgb;
    let first = textureLoad(tex_a, min(at, last), 0).rgb;
    let second = textureLoad(tex_a, min(at + vec2<i32>(1, 0), last), 0).rgb;
    let rgb = (before + first * 2.0 + second) * 0.25;
    let y = dot(rgb, to_y);
    let u = 128.0 + 224.0 * (rgb.b - y) / 1.8556;
    let v = 128.0 + 224.0 * (rgb.r - y) / 1.5748;
    return vec4<f32>(u, 16.0 + 219.0 * dot(first, to_y), v, 16.0 + 219.0 * dot(second, to_y)) / 255.0;
}
