@group(0) @binding(0)
var sprite_texture: texture_2d<f32>;
@group(0) @binding(1)
var sprite_sampler: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) uv_limits: vec4<f32>,
    @location(2) tint: vec4<f32>,
    @location(3) water: vec4<f32>,
}

@vertex
fn vs_main(
    @location(0) position: vec2<f32>, @location(1) uv: vec2<f32>,
    @location(2) col0: vec4<f32>, @location(3) col1: vec4<f32>,
    @location(4) col2: vec4<f32>, @location(5) col3: vec4<f32>,
    @location(6) uv_rect: vec4<f32>, @location(7) uv_limits: vec4<f32>,
    @location(8) tint: vec4<f32>, @location(9) diagonal: vec4<f32>
) -> VertexOutput {
    var output: VertexOutput;
    output.position = mat4x4<f32>(col0, col1, col2, col3) * vec4<f32>(position, 0.0, 1.0);
    var local_uv = uv;
    if diagonal.x > 0.5 {
        local_uv = local_uv.yx;
    }
    output.uv = mix(uv_rect.xy, uv_rect.zw, local_uv);
    output.uv_limits = uv_limits;
    output.tint = tint;
    output.water = vec4<f32>(diagonal.yzw, local_uv.y);
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Keep bilinear samples within the selected atlas region, not its neighbors.
    let wave = sin((input.water.w * input.water.y + input.water.z) * 6.28318530718) * input.water.x;
    let uv = clamp(input.uv + vec2<f32>(wave, 0.0), input.uv_limits.xy, input.uv_limits.zw);
    return textureSample(sprite_texture, sprite_sampler, uv) * input.tint;
}
