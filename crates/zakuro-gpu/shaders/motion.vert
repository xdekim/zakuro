#version 450

// frame generation's motion, a draw the CPU placed drawn again into its buffers' twins,
// w/ where each pixel was the frame b4 in place of its color

layout(location = 0) in vec4 position;
layout(location = 3) in vec4 texcoord2_depth;
// where the vertex was the frame b4, x and y in the target's clip space and that frame's w, a moving draw's only
layout(location = 4) in vec4 previous;
// half the viewport in the image's pixels, x and y, a moving draw's only
layout(location = 5) in vec4 half_size;

layout(location = 0) noperspective out vec2 out_now;
layout(location = 1) out vec3 out_previous;
layout(location = 2) flat out vec2 out_half;

void main() {
    gl_Position = vec4(position.xy, texcoord2_depth.z * position.w, position.w);
    out_now = position.xy / position.w;
    out_previous = previous.xyz;
    out_half = half_size.xy;
}
