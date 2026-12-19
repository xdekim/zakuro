#version 450

// a pixel's motion, from where it is to where it was the frame b4 (MetalFX's way), in the image's pixels, a step a pixel:
// x from 128 in red (-128 to 127), y down in green and up in blue (up to 255), alpha 1
// the HUD drawn over it scales all four by one less its alpha (see fx.rs), alpha says how much it covers,
// and the rest divided by alpha is the motion again
// a draw that didn't move, or one w/o a frame b4, writes none

layout(constant_id = 0) const uint MOVING = 0u;

layout(location = 0) noperspective in vec2 in_now;
layout(location = 1) in vec3 in_previous;
layout(location = 2) flat in vec2 in_half;

layout(location = 0) out vec4 out_motion;


void main() {
    vec2 motion = vec2(0.0);
    if (MOVING != 0u && in_previous.z > 0.0) {
        motion = (in_previous.xy / in_previous.z - in_now) * in_half;
    }
    motion = round(motion);
    out_motion = vec4((clamp(motion.x, -128.0, 127.0) + 128.0) / 255.0, max(motion.y, 0.0) / 255.0, max(-motion.y, 0.0) / 255.0, 1.0);
}
