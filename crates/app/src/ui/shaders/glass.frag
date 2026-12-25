// Liquid Glass for one rounded rectangle. A GLSL port of the glass shader of rust-glass
// (https://github.com/MasterKPG/rust-glass), Copyright (c) 2026 Mohammad Amara, MIT license.
// Left out because Rewind doesn't use them: merging shapes, magnification and the tab-bar
// blob. Coordinates are physical pixels, y down.
//
// Optics: the surface is flat in the middle and curves down near its outline. A ray through
// the curved part is bent towards the middle, so pixels near the edge show the backdrop from
// further inside; a thin opposite ring at the outline pulls in light from outside.

uniform vec4 u[13];
uniform sampler2D backdrop;
out vec4 color;

#define CENTER u[1].xy
#define HALF u[1].zw
#define RADIUS u[2].xy
#define POWER u[2].z
#define DARK u[2].w
#define TINT u[3]
#define INNER_AMOUNT u[4].x
#define INNER_HEIGHT u[4].y
#define OUTER_AMOUNT u[4].z
#define OUTER_HEIGHT u[4].w
#define DISPERSION u[5].x
#define BLUR u[5].y
#define OPACITY u[5].z
#define SATURATION u[5].w
#define LO u[6].x
#define HI u[6].y
#define SLOPE u[6].z
#define LIGHT_SPILL u[6].w
#define RIM u[7].x
#define RIM_WIDTH u[7].y
#define RIM_BASE u[7].z
#define DARK_EDGE u[7].w
#define EDGE_SIDES u[8].x
#define INNER_GLOW u[8].y
#define INNER_SHADOW u[8].z
#define TINT_FOLLOW u[8].w
#define SHADOW u[9].x
#define SHADOW_RADIUS u[9].y
#define SHADOW_Y u[9].z
#define SHADOW_TINT u[9].w
#define SHADOW_HOLLOW u[10].x
#define PPP u[10].y
#define GLOW u[10].z
#define GLOW_RADIUS u[10].w
#define SCREEN u[11].xy
#define GLOW_POS u[11].zw

const vec2 LIGHT = vec2(0.0, -1.0);

float sq(float x) { return x * x; }
float luma(vec3 c) { return dot(c, vec3(0.299, 0.587, 0.114)); }
float gauss(float x) { return exp(-x * x); }
float edge_aa(float d) { return 1.0 - smoothstep(-0.72, 0.72, d); }

// Signed distance (x) and outward normal (yz) of a rounded rectangle with continuous
// curvature corners, a superellipse of exponent POWER.
vec3 shape(vec2 p) {
    vec2 r = max(min(RADIUS, HALF), vec2(0.001));
    vec2 s = vec2(p.x >= 0.0 ? 1.0 : -1.0, p.y >= 0.0 ? 1.0 : -1.0);
    vec2 q = abs(p) - (HALF - r);
    if (q.x > 0.0 && q.y > 0.0) {
        vec2 v = q / r;
        float n = POWER;
        float l = pow(pow(v.x, n) + pow(v.y, n), 1.0 / n);
        vec2 g = vec2(pow(v.x, n - 1.0), pow(v.y, n - 1.0)) * pow(l, 1.0 - n) / r;
        float gl = max(length(g), 1e-5);
        return vec3((l - 1.0) / gl, s * g / gl);
    }
    vec2 e = q - r;
    return e.x > e.y ? vec3(e.x, s.x, 0.0) : vec3(e.y, 0.0, s.y);
}

// Quarter circle bevel: 1 at the rim, falling steeply to 0 where the curved part ends.
float bevel(float t) {
    return 1.0 - sqrt(max(1.0 - sq(1.0 - clamp(t, 0.0, 1.0)), 0.0));
}

// Displacement along the outward normal, `depth` pixels below the outline.
float lens(float depth) {
    return OUTER_AMOUNT * bevel(depth / max(OUTER_HEIGHT, 0.5))
        - INNER_AMOUNT * bevel(depth / max(INNER_HEIGHT, 0.5));
}

vec2 to_uv(vec2 p) {
    vec2 q = clamp(p, vec2(0.5), SCREEN - 0.5);
    return vec2(q.x, SCREEN.y - q.y) / SCREEN;
}

vec3 bicubic(vec2 uv, float lod) {
    vec2 dim = vec2(textureSize(backdrop, int(lod)));
    vec2 x = uv * dim - 0.5;
    vec2 f = fract(x);
    vec2 i = floor(x);
    vec2 w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
    vec2 w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    vec2 w3 = f * f * f / 6.0;
    vec2 w2 = 1.0 - w0 - w1 - w3;
    vec2 g0 = w0 + w1;
    vec2 g1 = w2 + w3;
    vec2 h0 = (i - 0.5 + w1 / g0) / dim;
    vec2 h1 = (i + 1.5 + w3 / g1) / dim;
    vec3 a = textureLod(backdrop, h0, lod).rgb;
    vec3 b = textureLod(backdrop, vec2(h1.x, h0.y), lod).rgb;
    vec3 c = textureLod(backdrop, vec2(h0.x, h1.y), lod).rgb;
    vec3 d = textureLod(backdrop, h1, lod).rgb;
    return mix(mix(d, c, g0.x), mix(b, a, g0.x), g0.y);
}

// The backdrop at pixel `p`, blurred with a radius of about `r` pixels.
vec3 sample_bg(vec2 p, float r) {
    vec2 uv = to_uv(p);
    if (r < 0.35) {
        return textureLod(backdrop, uv, 0.0).rgb;
    }
    float lod = clamp(log2(1.0 + r * 0.75), 0.0, MAX_LOD);
    float l0 = floor(lod);
    vec3 a = l0 < 0.5 ? textureLod(backdrop, uv, 0.0).rgb : bicubic(uv, l0);
    if (lod - l0 < 0.02) {
        return a;
    }
    return mix(a, bicubic(uv, min(l0 + 1.0, MAX_LOD)), lod - l0);
}

// Cheaper, for very soft lookups: one level only.
vec3 sample_wide(vec2 p, float r) {
    return bicubic(to_uv(p), clamp(floor(log2(1.0 + r * 0.75) + 0.5), 0.0, MAX_LOD));
}

float tone(float l) {
    float range = max(HI - LO, 0.001);
    if (SLOPE < range) {
        return LO + SLOPE * l + (range - SLOPE) * l * l;
    }
    float r = SLOPE / range;
    return LO + SLOPE * l / pow(1.0 + (r * r * r - 1.0) * l * l * l, 1.0 / 3.0);
}

vec3 vibrance(vec3 c, float s) {
    return max(mix(vec3(luma(c)), c, s), vec3(0.0));
}

void main() {
    vec2 p = vec2(gl_FragCoord.x, SCREEN.y - gl_FragCoord.y);
    vec3 f = shape(p - CENTER);
    float d = f.x;
    vec2 n = f.yz;
    float cov = edge_aa(d);
    float half_min = min(HALF.x, HALF.y);
    float op = OPACITY;

    // Shadow, under the glass and tinted by the light that passed through it.
    vec4 under = vec4(0.0);
    float ring = 0.0;
    if ((cov < 1.0 || SHADOW_HOLLOW > 0.0) && SHADOW > 0.001) {
        float ds = shape(p - CENTER - vec2(0.0, SHADOW_Y)).x;
        float x = (ds + 0.2 * SHADOW_RADIUS) / max(0.44 * SHADOW_RADIUS, 1.0);
        ring = exp(-0.5 * x * x) * (1.0 + 0.6 * DARK) * SHADOW_HOLLOW;
        float full = 1.0 / (1.0 + exp(clamp(ds / (SHADOW_RADIUS * 0.38), -40.0, 40.0)));
        float a = clamp(SHADOW * (full * (1.0 - SHADOW_HOLLOW) + ring), 0.0, 1.0);
        vec3 rgb = vec3(0.0);
        if (SHADOW_TINT > 0.0 && a > 0.004) {
            vec2 q = p - n * (max(d, 0.0) + half_min * 0.95);
            vec3 bg = vibrance(sample_wide(mix(q, CENTER, 0.55), max(half_min * 1.6, 10.0 * PPP)), 2.4);
            rgb = min(bg * bg * 1.05, vec3(1.0)) * SHADOW_TINT;
        }
        under = vec4(rgb * a, a);
    }
    // The dark line just outside the outline: most on the left and right.
    if (cov < 1.0 && EDGE_SIDES > 0.0 && DARK_EDGE > 0.0) {
        float line = exp(-pow(max(d, 0.0) / max(0.55 * PPP, 1.0), 2.6));
        float sides = mix(0.35 * (1.0 - DARK), 1.0, n.x * n.x);
        float amount = DARK_EDGE * mix(0.50, 0.19, DARK) * sides * line * op * EDGE_SIDES;
        if (amount > 0.002) {
            vec3 behind = sample_bg(p - n * (max(d, 0.0) + 2.0 * PPP), 2.0);
            float k = min(amount / max(luma(behind), 0.02), 0.95);
            under = vec4(under.rgb * (1.0 - k), 1.0 - (1.0 - under.a) * (1.0 - k));
        }
    }
    if (cov <= 0.0) {
        if (under.a <= 0.0) {
            discard;
        }
        color = under;
        return;
    }

    float inside = -d;
    float depth = max(inside, 0.0);
    float facing = dot(n, LIGHT);
    float near = max(facing, 0.0);
    float far = max(-facing, 0.0);

    // Lens. Dispersion flips on the far side, where light leaves the body.
    float dispersion = DISPERSION * mix(1.0, -0.55, smoothstep(0.0, 0.5, far));
    float shift = lens(depth);
    // How many backdrop pixels one screen pixel covers along the normal.
    float foot = abs(1.0 - lens(depth + 0.5) + lens(max(depth - 0.5, 0.0)));
    float blur = BLUR * mix(0.45, 1.0, smoothstep(0.0, max(INNER_HEIGHT, 1.0), depth));
    vec3 c;
    float spread = abs(shift * dispersion);
    if (blur < 3.0 && (spread > 0.35 || foot > 1.3)) {
        // Clear glass: supersampled along the bend, one wavelength per step.
        vec3 sum = vec3(0.0);
        vec3 wsum = vec3(0.0);
        float rr = max(blur < 1.2 ? 0.0 : blur, min(foot * 0.09, 2.0));
        for (int i = 0; i < 8; i++) {
            float t = (float(i) + 0.5) / 8.0;
            float sub = (float((i * 5 + 2) % 8) + 0.5) / 8.0 - 0.5;
            vec3 w = max(vec3(1.0) - abs(vec3(t) - vec3(0.0, 0.5, 1.0)) * 1.9, vec3(0.0));
            float k = lens(max(depth + sub, 0.0)) * (1.0 + dispersion * (1.0 - 2.0 * t)) - sub;
            sum += sample_bg(p + n * k, rr) * w;
            wsum += w;
        }
        c = sum / wsum;
    } else {
        blur = max(blur, min((foot - 1.0) * 0.4, 6.0));
        if (spread > 0.35) {
            c.r = sample_bg(p + n * shift * (1.0 + dispersion), blur).r;
            c.g = sample_bg(p + n * shift, blur).g;
            c.b = sample_bg(p + n * shift * (1.0 - dispersion), blur).b;
        } else {
            c = sample_bg(p + n * shift, blur);
        }
    }
    if (LIGHT_SPILL > 0.0) {
        float e = LIGHT_SPILL * (1.0 - 0.5 * DARK) * exp(-depth / max(INNER_HEIGHT * 0.8, 1.0));
        if (e > 0.008) {
            c = mix(c, vibrance(sample_wide(p + n * (INNER_HEIGHT * 0.8 + 6.0 * PPP), 14.0 * PPP), 1.5), e);
        }
    }

    // Face: only the brightness is remapped, so colour passes through. Then the tint.
    float lum = luma(c);
    c = mix(c, clamp(vec3(tone(lum)) + (c - vec3(lum)) * SATURATION, 0.0, 1.0), op);
    vec3 toned = TINT.rgb * (0.86 + 0.26 * lum) + vec3(0.05 * lum);
    c = mix(c, mix(TINT.rgb, toned, TINT_FOLLOW), TINT.a * op);

    // Shade on the side facing the light, glow on the other.
    float body = max(min(half_min * 0.95, 34.0 * PPP), 1.0);
    float e = 1.0 - smoothstep(0.0, body, depth);
    float shaded = e * e * near * (1.0 - EDGE_SIDES);
    if (INNER_SHADOW * EDGE_SIDES > 0.001) {
        // A soft ring that lies a little lower than the glass.
        float x = (shape(p - CENTER - vec2(0.0, 7.2 * PPP)).x / PPP + 3.0) / 5.2;
        shaded += exp(-0.5 * x * x) * EDGE_SIDES;
    }
    c *= 1.0 - INNER_SHADOW * shaded * op;
    c = mix(c, vec3(1.0), INNER_GLOW * e * e * far * op * (1.0 - EDGE_SIDES));
    c *= 1.0 - SHADOW * ring * op;

    // Dark line just inside the outline, on glass without the line around it.
    float edge = gauss(max(inside - 0.18 * PPP, 0.0) / max(0.40 * PPP, 0.7)) * (1.0 - EDGE_SIDES);
    if (edge > 0.01 && DARK_EDGE > 0.0) {
        vec2 q = mix(p - n * half_min, CENTER, 0.8);
        vec3 line_c = vibrance(sample_wide(q, max(half_min * 0.85, 6.0 * PPP)), 10.0) * 0.5;
        c = mix(c, line_c, DARK_EDGE * edge * op * (1.0 - 0.92 * smoothstep(0.1, 0.8, far)));
    }
    // The bright rim right on the outline.
    float line = gauss(inside / max(RIM_WIDTH, 0.9));
    float halo = exp(-depth / max(2.0 * PPP, 0.8)) * min(INNER_GLOW * 2.4, 0.6) * smoothstep(0.0, 0.5, far);
    float dir = min((1.0 - 0.9 * DARK_EDGE) * pow(near, 1.6) + pow(far, 1.2), 1.0);
    float by_light = (RIM_BASE + (1.0 - RIM_BASE) * dir) * line + dir * halo;
    vec3 rim_rgb = mix(vec3(1.0), min(vibrance(c, 1.4) * 1.5 + 0.15, vec3(1.0)), 0.25);
    c = mix(c, rim_rgb, clamp(RIM * by_light * (1.0 - EDGE_SIDES), 0.0, 1.0) * op);
    // Or, with the dark line on the sides, even light on the top and bottom edges.
    float by_level = n.y * n.y * (line + INNER_GLOW * exp(-depth / max(2.7 * PPP, 1.0)));
    c = min(c + vec3(RIM * by_level * mix(0.33, 0.72, DARK) * EDGE_SIDES * op), vec3(1.0));

    // The light of a press, strongest under the pointer.
    if (GLOW > 0.001) {
        vec2 q = (p - GLOW_POS) / max(GLOW_RADIUS, 1.0);
        float w = GLOW * (0.27 + 0.73 * exp(-dot(q, q) * 1.6));
        vec3 lit = (1.0 + w) * (c + 0.42 * w * (c - vec3(luma(c))));
        c = mix(c, clamp(mix(lit, mix(c, vec3(1.0), 0.25 * w), TINT.a), 0.0, 1.0), op);
    }

    // A little noise hides the steps between 8-bit colours in the soft gradients.
    c += (fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) - 0.5) / 255.0;

    float a = cov * smoothstep(0.0, 0.25, op);
    color = vec4(clamp(c, 0.0, 1.0) * a, a) + under * (1.0 - a);
}
