shader_type spatial;
render_mode cull_disabled;
uniform vec3 base_color : source_color = vec3(0.057, 0.076, 0.098);
varying vec3 world_position;
void vertex() { world_position = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz; }
void fragment() {
	vec2 grid_position = world_position.xz;
	vec2 derivative = max(fwidth(grid_position), vec2(0.0001));
	vec2 grid = abs(fract(grid_position - 0.5) - 0.5) / derivative;
	float line = 1.0 - min(min(grid.x, grid.y), 1.0);
	float fade = 1.0 - smoothstep(15.0, 80.0, length(VERTEX));
	ALBEDO = base_color + vec3(0.011, 0.019, 0.024) * line * fade;
	ROUGHNESS = 0.8;
	METALLIC = 0.15;
}
