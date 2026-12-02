use crate::{Lighting, MAX_LIGHT_OCCLUDERS, MAX_POINT_LIGHTS, Mat4, PostProcess};
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct GpuLight {
    position_radius_intensity: [f32; 4],
    color_shadow: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LightUniform {
    inverse_view_projection: [[f32; 4]; 4],
    ambient: [f32; 4],
    counts: [u32; 4],
    lights: [GpuLight; MAX_POINT_LIGHTS],
    occluders: [[f32; 4]; MAX_LIGHT_OCCLUDERS],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PostUniform {
    tint: [f32; 4],
    settings: [f32; 4],
}

/// Intermediate world and lightmap textures, plus the lighting composite.
pub(super) struct LightRenderer {
    pub(super) resolution: [u32; 2],
    pub(super) world: wgpu::TextureView,
    lightmap: wgpu::TextureView,
    uniform: wgpu::Buffer,
    post_uniform: wgpu::Buffer,
    light_bind_group: wgpu::BindGroup,
    composite_bind_group: wgpu::BindGroup,
    light_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
}

impl LightRenderer {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        resolution: [u32; 2],
    ) -> Self {
        let texture = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: resolution[0],
                        height: resolution[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let world = texture("lighting world texture", format);
        let lightmap = texture("lightmap texture", wgpu::TextureFormat::Rgba8Unorm);
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("lightmap uniform"),
            contents: bytemuck::bytes_of(&<LightUniform as bytemuck::Zeroable>::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let post_uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("post-processing uniform"),
            contents: bytemuck::bytes_of(&PostUniform {
                tint: [1.0; 4],
                settings: [0.0; 4],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let light_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lightmap layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let light_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lightmap bind group"),
            layout: &light_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lightmap sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lighting composite layout"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let composite_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lighting composite bind group"),
            layout: &composite_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&world),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&lightmap),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: post_uniform.as_entire_binding(),
                },
            ],
        });
        let pipeline =
            |label: &str, source: &'static str, layout: &wgpu::BindGroupLayout, output_format| {
                let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(source.into()),
                });
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(label),
                    bind_group_layouts: &[layout],
                    push_constant_ranges: &[],
                });
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs_main"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: output_format,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview: None,
                    cache: None,
                })
            };
        let light_pipeline = pipeline(
            "lightmap pipeline",
            include_str!("lightmap.wgsl"),
            &light_layout,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let composite_pipeline = pipeline(
            "lighting composite pipeline",
            include_str!("light_composite.wgsl"),
            &composite_layout,
            format,
        );
        Self {
            resolution,
            world,
            lightmap,
            uniform,
            post_uniform,
            light_bind_group,
            composite_bind_group,
            light_pipeline,
            composite_pipeline,
        }
    }

    pub(super) fn prepare(
        &self,
        queue: &wgpu::Queue,
        lighting: Option<&Lighting>,
        projection: Mat4,
        post: Option<PostProcess>,
    ) -> Result<(), crate::GraphicsError> {
        let inverse = projection.inverse();
        if !inverse.is_finite() {
            return Err(crate::GraphicsError::InvalidLightingProjection);
        }
        let mut data = <LightUniform as bytemuck::Zeroable>::zeroed();
        data.inverse_view_projection = inverse.to_cols_array_2d();
        if let Some(lighting) = lighting {
            let ambient = lighting.ambient();
            data.ambient = [ambient[0], ambient[1], ambient[2], 1.0];
            data.counts = [
                lighting.lights().len() as u32,
                lighting.occluders().len() as u32,
                0,
                0,
            ];
            for (slot, (position, radius, intensity, color, shadow)) in
                data.lights.iter_mut().zip(lighting.sampled_lights())
            {
                slot.position_radius_intensity = [position.x, position.y, radius, intensity];
                slot.color_shadow = [color[0], color[1], color[2], f32::from(shadow)];
            }
            for (slot, occluder) in data.occluders.iter_mut().zip(lighting.occluders()) {
                *slot = [
                    occluder.min.x,
                    occluder.min.y,
                    occluder.max.x,
                    occluder.max.y,
                ];
            }
        } else {
            data.ambient = [1.0; 4];
        }
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&data));
        let post = post.map_or(
            PostUniform {
                tint: [1.0; 4],
                settings: [0.0; 4],
            },
            |post| PostUniform {
                tint: [post.tint[0], post.tint[1], post.tint[2], 1.0],
                settings: [post.grayscale, post.vignette, 0.0, 0.0],
            },
        );
        queue.write_buffer(&self.post_uniform, 0, bytemuck::bytes_of(&post));
        Ok(())
    }

    pub(super) fn composite(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        let render = |encoder: &mut wgpu::CommandEncoder,
                      view: &wgpu::TextureView,
                      pipeline: &wgpu::RenderPipeline,
                      bind_group: &wgpu::BindGroup| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lighting pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        };
        render(
            encoder,
            &self.lightmap,
            &self.light_pipeline,
            &self.light_bind_group,
        );
        render(
            encoder,
            target,
            &self.composite_pipeline,
            &self.composite_bind_group,
        );
    }
}
