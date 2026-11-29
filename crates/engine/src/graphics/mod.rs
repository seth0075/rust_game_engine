use std::sync::Arc;

use wgpu::util::DeviceExt;
use winit::dpi::PhysicalSize;
use winit::window::Window;

use crate::sprite::renderer::SpriteRenderer;
use crate::{Sprite, SpriteError};

/// Failures while initializing the GPU or presenting a frame.
#[derive(Debug, thiserror::Error)]
pub enum GraphicsError {
    /// The window could not be used as a graphics surface.
    #[error("failed to create graphics surface: {0}")]
    CreateSurface(#[from] wgpu::CreateSurfaceError),
    /// No available GPU can present to this window.
    #[error("no compatible graphics adapter was found")]
    NoAdapter,
    /// The selected adapter could not create a device.
    #[error("failed to request graphics device: {0}")]
    RequestDevice(#[from] wgpu::RequestDeviceError),
    /// The selected adapter does not support a configuration for this surface.
    #[error("graphics surface has no supported configuration")]
    UnsupportedSurface,
    /// A frame could not be acquired and cannot be recovered automatically.
    #[error("failed to acquire graphics frame: {0}")]
    Surface(#[from] wgpu::SurfaceError),
    /// Rectangle coordinates and rotation must be finite, and its size positive.
    #[error(
        "rectangle position and rotation must be finite and dimensions must be finite and positive"
    )]
    InvalidRectangle,
    /// The decoded image is larger than the device supports.
    #[error("texture size {size:?} exceeds the device's maximum dimension {max}")]
    TextureTooLarge { size: [u32; 2], max: u32 },
}

/// A rectangle in normalized device coordinates, rotated around its center.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rectangle {
    /// Center position: x increases right, y increases up.
    pub position: [f32; 2],
    /// Width and height before rotation, in normalized device coordinates.
    pub size: [f32; 2],
    /// Counterclockwise rotation in radians.
    pub rotation: f32,
}

/// Geometry requested for one frame.
///
/// This initial renderer supports one built-in triangle, one rectangle, and
/// multiple sprites. A new empty scene is supplied to each render callback.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RenderScene {
    triangle: bool,
    rectangle: Option<Rectangle>,
    sprites: Vec<Sprite>,
}

impl RenderScene {
    /// Requests the built-in colored triangle.
    pub fn draw_triangle(&mut self) {
        self.triangle = true;
    }

    /// Sets the rectangle for this frame, replacing any previous rectangle.
    pub fn draw_rectangle(&mut self, rectangle: Rectangle) -> Result<(), GraphicsError> {
        if !rectangle.position.iter().all(|value| value.is_finite())
            || !rectangle
                .size
                .iter()
                .all(|value| value.is_finite() && *value > 0.0)
            || !rectangle.rotation.is_finite()
        {
            return Err(GraphicsError::InvalidRectangle);
        }
        self.rectangle = Some(rectangle);
        Ok(())
    }

    /// Appends a sprite to this frame, drawn after the triangle and rectangle.
    pub fn draw_sprite(&mut self, sprite: Sprite) -> Result<(), SpriteError> {
        sprite.validate()?;
        self.sprites.push(sprite);
        Ok(())
    }
}

// repr(C) gives the fields a predictable memory layout. Pod guarantees that
// these values can be safely viewed as bytes for upload to the GPU.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    position: [f32; 2],
    color: [f32; 3],
}

impl Vertex {
    fn layout() -> wgpu::VertexBufferLayout<'static> {
        const ATTRIBUTES: [wgpu::VertexAttribute; 2] =
            wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x3];
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &ATTRIBUTES,
        }
    }
}

const TRIANGLE: [Vertex; 3] = [
    Vertex {
        position: [-0.85, -0.5],
        color: [1.0, 0.1, 0.1],
    },
    Vertex {
        position: [-0.15, -0.5],
        color: [0.1, 1.0, 0.1],
    },
    Vertex {
        position: [-0.5, 0.5],
        color: [0.1, 0.2, 1.0],
    },
];

const RECTANGLE: [Vertex; 4] = [
    Vertex {
        position: [-0.5, -0.5],
        color: [1.0, 0.25, 0.1],
    },
    Vertex {
        position: [0.5, -0.5],
        color: [1.0, 0.85, 0.1],
    },
    Vertex {
        position: [0.5, 0.5],
        color: [0.1, 0.85, 0.8],
    },
    Vertex {
        position: [-0.5, 0.5],
        color: [0.5, 0.2, 1.0],
    },
];
const RECTANGLE_INDICES: [u16; 6] = [0, 1, 2, 0, 2, 3];

// WGSL matrices are column-major: each inner array is one matrix column.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Transform {
    matrix: [[f32; 4]; 4],
}

impl Transform {
    fn identity() -> Self {
        Self {
            matrix: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    fn rectangle(rectangle: Rectangle) -> Self {
        let (sin, cos) = rectangle.rotation.sin_cos();
        let [width, height] = rectangle.size;
        let [x, y] = rectangle.position;
        Self {
            matrix: [
                [cos * width, sin * width, 0.0, 0.0],
                [-sin * height, cos * height, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [x, y, 0.0, 1.0],
            ],
        }
    }
}

// Keep the window alive for the lifetime of the surface. Arc is shared
// ownership: both the platform and wgpu hold a reference to the same window.
pub(crate) struct Graphics {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    size: PhysicalSize<u32>,
    pipeline: wgpu::RenderPipeline,
    triangle_vertices: wgpu::Buffer,
    rectangle_vertices: wgpu::Buffer,
    rectangle_indices: wgpu::Buffer,
    triangle_bind_group: wgpu::BindGroup,
    rectangle_bind_group: wgpu::BindGroup,
    rectangle_uniform: wgpu::Buffer,
    sprites: SpriteRenderer,
}

impl Graphics {
    pub(crate) async fn new(window: Arc<Window>) -> Result<Self, GraphicsError> {
        let size = window.inner_size();
        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(window)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .ok_or(GraphicsError::NoAdapter)?;
        log::info!("Graphics adapter: {:?}", adapter.get_info());
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default(), None)
            .await?;
        // wgpu requires nonzero dimensions even for the initial configuration.
        // Defer configuring the surface if the window currently has zero area.
        let config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or(GraphicsError::UnsupportedSurface)?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("geometry shader"),
            // include_str! embeds the WGSL file at compile time.
            source: wgpu::ShaderSource::Wgsl(include_str!("geometry.wgsl").into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("transform layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("geometry pipeline layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("geometry pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Vertex::layout()],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        let triangle_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("triangle vertices"),
            contents: bytemuck::cast_slice(&TRIANGLE),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let rectangle_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("rectangle vertices"),
            contents: bytemuck::cast_slice(&RECTANGLE),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let rectangle_indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("rectangle indices"),
            contents: bytemuck::cast_slice(&RECTANGLE_INDICES),
            usage: wgpu::BufferUsages::INDEX,
        });
        let make_uniform = |label| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytemuck::bytes_of(&Transform::identity()),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            })
        };
        let triangle_uniform = make_uniform("triangle transform");
        let rectangle_uniform = make_uniform("rectangle transform");
        let make_bind_group = |buffer: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("transform bind group"),
                layout: &bind_group_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            })
        };
        let triangle_bind_group = make_bind_group(&triangle_uniform);
        let rectangle_bind_group = make_bind_group(&rectangle_uniform);
        let sprites = SpriteRenderer::new(&device, config.format);
        let mut graphics = Self {
            surface,
            device,
            queue,
            config,
            size,
            pipeline,
            triangle_vertices,
            rectangle_vertices,
            rectangle_indices,
            triangle_bind_group,
            rectangle_bind_group,
            rectangle_uniform,
            sprites,
        };
        graphics.resize(size);
        Ok(graphics)
    }

    pub(crate) fn resize(&mut self, size: PhysicalSize<u32>) {
        self.size = size;
        if has_area(size) {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface.configure(&self.device, &self.config);
        }
    }

    pub(crate) fn render(&mut self, scene: &RenderScene) -> Result<(), GraphicsError> {
        if !has_area(self.size) {
            return Ok(());
        }

        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(error) => {
                match surface_error_action(&error) {
                    SurfaceErrorAction::Reconfigure => {
                        log::warn!("Graphics surface needs reconfiguration: {error}");
                        self.resize(self.size);
                    }
                    SurfaceErrorAction::Retry => log::warn!("Skipping graphics frame: {error}"),
                    SurfaceErrorAction::Fail => return Err(error.into()),
                }
                return Ok(());
            }
        };
        let suboptimal = frame.suboptimal;
        self.sprites
            .prepare(&self.device, &self.queue, &scene.sprites)?;
        if let Some(rectangle) = scene.rectangle {
            // Queue writes are applied before the following submission.
            self.queue.write_buffer(
                &self.rectangle_uniform,
                0,
                bytemuck::bytes_of(&Transform::rectangle(rectangle)),
            );
        }
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("clear encoder"),
            });
        {
            // The render pass records commands; dropping it finishes the pass
            // so the encoder can be submitted to the GPU.
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("geometry pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.1,
                            g: 0.2,
                            b: 0.3,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline);
            if scene.triangle {
                pass.set_bind_group(0, &self.triangle_bind_group, &[]);
                pass.set_vertex_buffer(0, self.triangle_vertices.slice(..));
                pass.draw(0..TRIANGLE.len() as u32, 0..1);
            }
            if scene.rectangle.is_some() {
                pass.set_bind_group(0, &self.rectangle_bind_group, &[]);
                pass.set_vertex_buffer(0, self.rectangle_vertices.slice(..));
                pass.set_index_buffer(self.rectangle_indices.slice(..), wgpu::IndexFormat::Uint16);
                pass.draw_indexed(0..RECTANGLE_INDICES.len() as u32, 0, 0..1);
            }
            self.sprites.draw(&mut pass, &scene.sprites);
        }
        self.queue.submit(Some(encoder.finish()));
        frame.present();
        if suboptimal {
            self.resize(self.size);
        }
        Ok(())
    }
}

fn has_area(size: PhysicalSize<u32>) -> bool {
    size.width > 0 && size.height > 0
}

#[derive(Debug, PartialEq, Eq)]
enum SurfaceErrorAction {
    Reconfigure,
    Retry,
    Fail,
}

fn surface_error_action(error: &wgpu::SurfaceError) -> SurfaceErrorAction {
    match error {
        wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated => SurfaceErrorAction::Reconfigure,
        wgpu::SurfaceError::Timeout => SurfaceErrorAction::Retry,
        wgpu::SurfaceError::OutOfMemory | wgpu::SurfaceError::Other => SurfaceErrorAction::Fail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_transform_scales_then_rotates_about_center_and_translates() {
        let transform = Transform::rectangle(Rectangle {
            position: [0.3, -0.2],
            size: [0.8, 0.4],
            rotation: std::f32::consts::FRAC_PI_2,
        });
        // Transform the local top-right corner using WGSL's column-major order.
        let x =
            transform.matrix[0][0] * 0.5 + transform.matrix[1][0] * 0.5 + transform.matrix[3][0];
        let y =
            transform.matrix[0][1] * 0.5 + transform.matrix[1][1] * 0.5 + transform.matrix[3][1];
        assert!((x - 0.1).abs() < 0.00001);
        assert!((y - 0.2).abs() < 0.00001);
    }

    #[test]
    fn scene_rejects_invalid_rectangles_without_replacing_valid_ones() {
        let valid = Rectangle {
            position: [0.5, 0.0],
            size: [0.5, 1.0],
            rotation: 0.0,
        };
        let mut scene = RenderScene::default();
        scene.draw_rectangle(valid).unwrap();
        for invalid in [
            Rectangle {
                size: [0.0, 1.0],
                ..valid
            },
            Rectangle {
                size: [-1.0, 1.0],
                ..valid
            },
            Rectangle {
                position: [f32::NAN, 0.0],
                ..valid
            },
            Rectangle {
                rotation: f32::INFINITY,
                ..valid
            },
        ] {
            assert!(matches!(
                scene.draw_rectangle(invalid),
                Err(GraphicsError::InvalidRectangle)
            ));
            assert_eq!(scene.rectangle, Some(valid));
        }
    }

    #[test]
    fn zero_sized_windows_cannot_be_configured_or_rendered() {
        assert!(!has_area(PhysicalSize::new(0, 100)));
        assert!(!has_area(PhysicalSize::new(100, 0)));
        assert!(has_area(PhysicalSize::new(100, 100)));
    }

    #[test]
    fn recoverable_surface_errors_retry_and_fatal_errors_propagate() {
        use wgpu::SurfaceError;
        assert_eq!(
            surface_error_action(&SurfaceError::Lost),
            SurfaceErrorAction::Reconfigure
        );
        assert_eq!(
            surface_error_action(&SurfaceError::Outdated),
            SurfaceErrorAction::Reconfigure
        );
        assert_eq!(
            surface_error_action(&SurfaceError::Timeout),
            SurfaceErrorAction::Retry
        );
        assert_eq!(
            surface_error_action(&SurfaceError::OutOfMemory),
            SurfaceErrorAction::Fail
        );
        assert_eq!(
            surface_error_action(&SurfaceError::Other),
            SurfaceErrorAction::Fail
        );
    }
}
