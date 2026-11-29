struct SpriteUniform {
    matrix: mat4x4<f32>,
    uv_rect: vec4<f32>,
    uv_limits: vec4<f32>,
    tint: vec4<f32>,
}

@group(0) @binding(0)
var<uniform> sprite: SpriteUniform;
@group(1) @binding(0)
var sprite_texture: texture_2d<f32>;
@group(1) @binding(1)
var sprite_sampler: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@location(0) position: vec2<f32>, @location(1) uv: vec2<f32>) -> VertexOutput {
    var output: VertexOutput;
    output.position = sprite.matrix * vec4<f32>(position, 0.0, 1.0);
    output.uv = mix(sprite.uv_rect.xy, sprite.uv_rect.zw, uv);
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Keep bilinear samples within the selected atlas region, not its neighbors.
    let uv = clamp(input.uv, sprite.uv_limits.xy, sprite.uv_limits.zw);
    return textureSample(sprite_texture, sprite_sampler, uv) * sprite.tint;
}
