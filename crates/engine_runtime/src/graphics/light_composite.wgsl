@group(0) @binding(0) var world_texture: texture_2d<f32>;
@group(0) @binding(1) var light_texture: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;

struct PostData {
    tint: vec4<f32>,
    settings: vec4<f32>,
}

@group(0) @binding(3) var<uniform> post: PostData;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0)
    );
    var uvs = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 1.0), vec2<f32>(2.0, 1.0), vec2<f32>(0.0, -1.0)
    );
    var output: VertexOutput;
    output.position = vec4<f32>(positions[index], 0.0, 1.0);
    output.uv = uvs[index];
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let world = textureSample(world_texture, linear_sampler, input.uv);
    let light = textureSample(light_texture, linear_sampler, input.uv).rgb;
    var color = world.rgb * light * post.tint.rgb;
    let gray = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
    color = mix(color, vec3<f32>(gray), post.settings.x);
    let distance_from_center = length((input.uv - vec2<f32>(0.5)) * 2.0);
    color *= 1.0 - post.settings.y * clamp(distance_from_center, 0.0, 1.0);
    return vec4<f32>(color, world.a);
}
