use std::collections::HashMap;
use std::sync::{Arc, Weak};

use wgpu::util::DeviceExt;

use crate::sprite::TextureData;
use crate::{GraphicsError, Sprite, TextureFilter};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    position: [f32; 2],
    uv: [f32; 2],
}

// Local coordinates are bottom-left based; PNG pixel coordinates start at the top.
const VERTICES: [Vertex; 4] = [
    Vertex {
        position: [0.0, 0.0],
        uv: [0.0, 1.0],
    },
    Vertex {
        position: [1.0, 0.0],
        uv: [1.0, 1.0],
    },
    Vertex {
        position: [1.0, 1.0],
        uv: [1.0, 0.0],
    },
    Vertex {
        position: [0.0, 1.0],
        uv: [0.0, 0.0],
    },
];
const INDICES: [u16; 6] = [0, 1, 2, 0, 2, 3];

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SpriteUniform {
    matrix: [[f32; 4]; 4],
    uv_rect: [f32; 4],
    uv_limits: [f32; 4],
    tint: [f32; 4],
}

impl SpriteUniform {
    fn new(sprite: &Sprite) -> Self {
        let (mut uv_rect, uv_limits) = sprite.region.uv(sprite.texture.size());
        if sprite.flip_x {
            uv_rect.swap(0, 2);
        }
        if sprite.flip_y {
            uv_rect.swap(1, 3);
        }
        Self {
            matrix: sprite.matrix(),
            uv_rect,
            uv_limits,
            tint: [
                sprite.tint[0],
                sprite.tint[1],
                sprite.tint[2],
                sprite.opacity,
            ],
        }
    }
}

struct CachedTexture {
    // Weak lets the cache discard GPU resources when the application drops the texture.
    source: Weak<TextureData>,
    nearest: wgpu::BindGroup,
    linear: wgpu::BindGroup,
}

struct UniformSlot {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

pub(crate) struct SpriteRenderer {
    pipeline: wgpu::RenderPipeline,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    uniform_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    nearest: wgpu::Sampler,
    linear: wgpu::Sampler,
    textures: HashMap<usize, CachedTexture>,
    uniforms: Vec<UniformSlot>,
}

impl SpriteRenderer {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sprite uniform layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sprite texture layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sprite pipeline layout"),
            bind_group_layouts: &[&uniform_layout, &texture_layout],
            push_constant_ranges: &[],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sprite shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("sprite.wgsl").into()),
        });
        const ATTRIBUTES: [wgpu::VertexAttribute; 2] =
            wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sprite pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &ATTRIBUTES,
                }],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("sprite vertices"),
            contents: bytemuck::cast_slice(&VERTICES),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("sprite indices"),
            contents: bytemuck::cast_slice(&INDICES),
            usage: wgpu::BufferUsages::INDEX,
        });
        let sampler = |filter| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("sprite sampler"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        Self {
            pipeline,
            vertices,
            indices,
            uniform_layout,
            texture_layout,
            nearest: sampler(wgpu::FilterMode::Nearest),
            linear: sampler(wgpu::FilterMode::Linear),
            textures: HashMap::new(),
            uniforms: Vec::new(),
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sprites: &[Sprite],
    ) -> Result<(), GraphicsError> {
        self.textures
            .retain(|_, texture| texture.source.strong_count() > 0);
        self.uniforms.truncate(sprites.len());
        for (index, sprite) in sprites.iter().enumerate() {
            let key = Arc::as_ptr(&sprite.texture.data) as usize;
            if !self.textures.contains_key(&key) {
                let [width, height] = sprite.texture.size();
                let max = device.limits().max_texture_dimension_2d;
                if width > max || height > max {
                    return Err(GraphicsError::TextureTooLarge {
                        size: [width, height],
                        max,
                    });
                }
                let size = wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                };
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("sprite texture"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                queue.write_texture(
                    texture.as_image_copy(),
                    &sprite.texture.data.pixels,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * 4),
                        rows_per_image: Some(height),
                    },
                    size,
                );
                let view = texture.create_view(&Default::default());
                let bind = |sampler| {
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("sprite texture bind group"),
                        layout: &self.texture_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(&view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(sampler),
                            },
                        ],
                    })
                };
                self.textures.insert(
                    key,
                    CachedTexture {
                        source: Arc::downgrade(&sprite.texture.data),
                        nearest: bind(&self.nearest),
                        linear: bind(&self.linear),
                    },
                );
            }
            if index == self.uniforms.len() {
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("sprite uniform"),
                    size: std::mem::size_of::<SpriteUniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sprite uniform bind group"),
                    layout: &self.uniform_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    }],
                });
                self.uniforms.push(UniformSlot { buffer, bind_group });
            }
            queue.write_buffer(
                &self.uniforms[index].buffer,
                0,
                bytemuck::bytes_of(&SpriteUniform::new(sprite)),
            );
        }
        Ok(())
    }

    pub(crate) fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, sprites: &[Sprite]) {
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
        for (index, sprite) in sprites.iter().enumerate() {
            let key = Arc::as_ptr(&sprite.texture.data) as usize;
            let texture = &self.textures[&key];
            let bind_group = match sprite.filter {
                TextureFilter::Nearest => &texture.nearest,
                TextureFilter::Linear => &texture.linear,
            };
            pass.set_bind_group(0, &self.uniforms[index].bind_group, &[]);
            pass.set_bind_group(1, bind_group, &[]);
            pass.draw_indexed(0..INDICES.len() as u32, 0, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Texture, TextureRegion};

    #[test]
    fn flipping_swaps_uv_edges_without_changing_atlas_limits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("image.png");
        image::RgbaImage::new(8, 4).save(&path).unwrap();
        let mut sprite = Sprite::new(Texture::load_png(path).unwrap());
        sprite.region = TextureRegion {
            x: 2,
            y: 1,
            width: 2,
            height: 2,
        };
        sprite.flip_x = true;
        sprite.flip_y = true;
        sprite.tint = [0.5, 0.25, 1.0];
        sprite.opacity = 0.4;
        let uniform = SpriteUniform::new(&sprite);
        assert_eq!(uniform.uv_rect, [0.5, 0.75, 0.25, 0.25]);
        assert_eq!(uniform.uv_limits, [0.3125, 0.375, 0.4375, 0.625]);
        assert_eq!(uniform.tint, [0.5, 0.25, 1.0, 0.4]);
    }

    #[test]
    #[ignore = "requires a working GPU adapter"]
    fn gpu_renders_rgba_blending_flips_and_isolated_linear_atlas_regions() {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .expect("a GPU adapter is required for this test");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
                .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sheet.png");
        let mut image = image::RgbaImage::new(3, 1);
        image.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        image.put_pixel(1, 0, image::Rgba([255, 0, 0, 255]));
        image.put_pixel(2, 0, image::Rgba([0, 255, 0, 128]));
        image.save(&path).unwrap();
        let mut sprite = Sprite::new(Texture::load_png(path).unwrap());
        sprite.size = [2.0, 2.0];
        sprite.region = TextureRegion {
            x: 1,
            y: 0,
            width: 2,
            height: 1,
        };
        let mut renderer = SpriteRenderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);

        let render = |renderer: &mut SpriteRenderer, sprites: Vec<Sprite>| {
            let size = wgpu::Extent3d {
                width: 64,
                height: 32,
                depth_or_array_layers: 1,
            };
            let target = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("sprite test target"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = target.create_view(&Default::default());
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sprite test readback"),
                size: 256 * 32,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            renderer.prepare(&device, &queue, &sprites).unwrap();
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("sprite test pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLUE),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                renderer.draw(&mut pass, &sprites);
            }
            encoder.copy_texture_to_buffer(
                target.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: Some(32),
                    },
                },
                size,
            );
            queue.submit(Some(encoder.finish()));
            let slice = buffer.slice(..);
            let (sender, receiver) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |result| {
                sender.send(result).unwrap()
            });
            device.poll(wgpu::Maintain::Wait);
            receiver.recv().unwrap().unwrap();
            let pixels = slice.get_mapped_range().to_vec();
            buffer.unmap();
            pixels
        };
        fn pixel(pixels: &[u8], x: usize) -> &[u8] {
            &pixels[16 * 256 + x * 4..16 * 256 + x * 4 + 4]
        }
        let normal = render(&mut renderer, vec![sprite.clone()]);
        assert_eq!(pixel(&normal, 16), &[255, 0, 0, 255]);
        let blended = pixel(&normal, 48);
        assert_eq!(blended[0], 0);
        assert!((180..=195).contains(&blended[1]) && (180..=195).contains(&blended[2]));
        sprite.flip_x = true;
        let flipped = render(&mut renderer, vec![sprite.clone()]);
        assert_eq!(pixel(&flipped, 48), &[255, 0, 0, 255]);
        assert_eq!(pixel(&flipped, 16), blended);
        sprite.flip_x = false;
        sprite.filter = TextureFilter::Linear;
        sprite.region = TextureRegion {
            x: 0,
            y: 0,
            width: 2,
            height: 1,
        };
        let region = render(&mut renderer, vec![sprite.clone()]);
        assert_eq!(pixel(&region, 0), &[255, 0, 0, 255]);
        assert_eq!(pixel(&region, 63), &[255, 0, 0, 255]);

        let mut red = sprite.clone();
        red.position = [-0.5, 0.0];
        red.size = [1.0, 2.0];
        let mut green = sprite;
        green.position = [0.5, 0.0];
        green.size = [1.0, 2.0];
        green.region = TextureRegion {
            x: 2,
            y: 0,
            width: 1,
            height: 1,
        };
        green.tint = [1.0, 0.5, 1.0];
        green.opacity = 0.5;
        let two = render(&mut renderer, vec![red, green]);
        assert_eq!(pixel(&two, 16), &[255, 0, 0, 255]);
        let tinted = pixel(&two, 48);
        assert!((90..=105).contains(&tinted[1]) && (220..=230).contains(&tinted[2]));
    }
}
