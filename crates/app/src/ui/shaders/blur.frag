// One step of the chain of smaller, softer copies of the backdrop (a tent filter, from
// rust-glass). `source` is limited to the level being read.
uniform sampler2D source;
uniform vec2 screen;
out vec4 color;

void main() {
    vec2 uv = gl_FragCoord.xy / screen;
    vec2 px = 1.0 / vec2(textureSize(source, 0));
    vec3 c = textureLod(source, uv, 0.0).rgb * 4.0;
    c += textureLod(source, uv + px * vec2(-1.0, -1.0), 0.0).rgb;
    c += textureLod(source, uv + px * vec2(1.0, -1.0), 0.0).rgb;
    c += textureLod(source, uv + px * vec2(-1.0, 1.0), 0.0).rgb;
    c += textureLod(source, uv + px * vec2(1.0, 1.0), 0.0).rgb;
    color = vec4(c / 8.0, 1.0);
}
