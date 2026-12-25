// A rectangle in physical pixels, y down, from the vertex number alone.
uniform vec4 area;
uniform vec2 screen;

void main() {
    vec2 c = vec2(float(gl_VertexID & 1), float((gl_VertexID >> 1) & 1));
    vec2 p = mix(area.xy, area.zw, c) / screen * 2.0 - 1.0;
    gl_Position = vec4(p.x, -p.y, 0.0, 1.0);
}
