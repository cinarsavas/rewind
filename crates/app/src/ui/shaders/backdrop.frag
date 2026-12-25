// The page behind the glass when the theme has no background of its own: soft folds of the
// theme's colours, with a few clear edges for the glass to bend. It never moves, so it costs
// nothing while the window is idle. Every pixel is a mix of the page colour and `hue`, which
// keeps text placed straight on it readable (rewind_core::glass::backdrop_colors).
uniform vec3 page;
uniform vec3 hue[3];
uniform vec2 screen;
out vec4 color;

float fold(float x, float soft) {
    float f = fract(x);
    return smoothstep(0.0, soft, f) * (1.0 - smoothstep(0.15, 1.0, f));
}

void main() {
    vec2 p = vec2(gl_FragCoord.x, screen.y - gl_FragCoord.y) / max(screen.y, 1.0);
    vec2 q = p + 0.16 * vec2(sin(p.y * 3.1 + 0.6), cos(p.x * 2.3 + 1.2));
    q += 0.05 * vec2(sin(q.y * 6.3 + 2.0), cos(q.x * 5.2));
    vec3 c = page;
    c = mix(c, hue[1], 0.85 * fold(q.x * 0.62 - q.y * 0.48 + 0.34, 0.20));
    c = mix(c, hue[0], 0.95 * fold(q.x * 0.70 + q.y * 0.55 - 0.10, 0.05));
    c = mix(c, hue[2], 0.80 * fold(q.y * 0.85 - q.x * 0.33 + 0.12, 0.08));
    c += (fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) - 0.5) / 255.0;
    color = vec4(c, 1.0);
}
