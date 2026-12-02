struct Light {
    position_radius_intensity: vec4<f32>,
    color_shadow: vec4<f32>,
}

struct LightData {
    inverse_view_projection: mat4x4<f32>,
    ambient: vec4<f32>,
    counts: vec4<u32>,
    lights: array<Light, 16>,
    occluders: array<vec4<f32>, 32>,
}

@group(0) @binding(0) var<uniform> data: LightData;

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

fn intersects_box(start: vec2<f32>, end: vec2<f32>, bounds: vec4<f32>) -> bool {
    let direction = end - start;
    var low = 0.00001;
    var high = 0.99999;
    for (var axis = 0u; axis < 2u; axis = axis + 1u) {
        if abs(direction[axis]) < 0.000001 {
            if start[axis] < bounds[axis] || start[axis] > bounds[axis + 2u] {
                return false;
            }
        } else {
            let a = (bounds[axis] - start[axis]) / direction[axis];
            let b = (bounds[axis + 2u] - start[axis]) / direction[axis];
            low = max(low, min(a, b));
            high = min(high, max(a, b));
            if low > high {
                return false;
            }
        }
    }
    return true;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let ndc = vec2<f32>(input.uv.x * 2.0 - 1.0, 1.0 - input.uv.y * 2.0);
    let world = (data.inverse_view_projection * vec4<f32>(ndc, 0.0, 1.0)).xy;
    var color = data.ambient.rgb;
    for (var index = 0u; index < data.counts.x; index = index + 1u) {
        let light = data.lights[index];
        let center = light.position_radius_intensity.xy;
        let attenuation = max(0.0, 1.0 - distance(world, center) / light.position_radius_intensity.z);
        var blocked = false;
        if attenuation > 0.0 && light.color_shadow.w > 0.5 {
            for (var box = 0u; box < data.counts.y; box = box + 1u) {
                if intersects_box(center, world, data.occluders[box]) {
                    blocked = true;
                    break;
                }
            }
        }
        if !blocked {
            color += light.color_shadow.rgb * attenuation * light.position_radius_intensity.w;
        }
    }
    return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
