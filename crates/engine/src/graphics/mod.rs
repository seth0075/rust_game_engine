use std::sync::Arc;

use wgpu::util::DeviceExt;
use winit::dpi::PhysicalSize;
use winit::window::Window;

mod commands;
mod lighting;
mod pixel;
#[cfg(test)]
mod pixel_tests;

use crate::sprite::renderer::SpriteRenderer;
use crate::{Camera2d, Mat4, Sprite, SpriteError};
pub(crate) use commands::visible as sprite_visible;
pub(crate) use commands::visible_with_model as model_visible;
use commands::{Command, CommandQueue};
pub use commands::{DrawOptions, RenderSpace, SpriteDrawCommand};
use lighting::LightRenderer;
use pixel::PixelRenderer;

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
    /// Primitive coordinates, thickness, or color are invalid.
    #[error(
        "primitive coordinates and color must be finite; dimensions and thickness must be positive, and color components must be between 0 and 1"
    )]
    InvalidPrimitive,
    /// GPU buffer limits cannot hold one sprite instance.
    #[error("GPU buffer limit is too small for one sprite instance")]
    InstanceBufferTooSmall,
    /// The decoded image is larger than the device supports.
    #[error("texture size {size:?} exceeds the device's maximum dimension {max}")]
    TextureTooLarge { size: [u32; 2], max: u32 },
    /// The camera cannot be inverted for the lightmap.
    #[error("camera projection cannot be inverted for lighting")]
    InvalidLightingProjection,
    /// The offscreen sprite renderer cannot draw the requested effects or legacy geometry.
    #[error(
        "offscreen sprite rendering does not support lighting, post-processing, or legacy geometry"
    )]
    UnsupportedOffscreenScene,
}

/// A rectangle rotated around its center.
///
/// Coordinates are normalized device coordinates without a camera, and world
/// units when a camera is set on the scene.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rectangle {
    /// Center position: x increases right, y increases up.
    pub position: [f32; 2],
    /// Width and height before rotation, in scene coordinates.
    pub size: [f32; 2],
    /// Counterclockwise rotation in radians.
    pub rotation: f32,
}

/// Measurements for the most recently presented frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderStats {
    /// GPU draw calls, including legacy geometry and the presentation pass.
    pub draw_calls: usize,
    /// Number of submitted sprites actually rendered (excluding primitives).
    pub rendered_sprites: usize,
    /// Number of world sprites skipped because they are outside the camera.
    pub culled_sprites: usize,
    /// CPU time spent preparing, submitting, and presenting the frame.
    /// This does not measure asynchronous GPU execution time.
    pub cpu_time: std::time::Duration,
}

/// Geometry requested for one frame.
///
/// A new empty scene is supplied to each render callback.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RenderScene {
    triangle: bool,
    rectangle: Option<Rectangle>,
    commands: CommandQueue,
    camera: Option<Camera2d>,
    lighting: Option<crate::Lighting>,
    post_process: Option<crate::PostProcess>,
}

impl RenderScene {
    /// Enables lighting for this frame; screen-space UI remains unlit.
    pub fn set_lighting(&mut self, lighting: crate::Lighting) {
        self.lighting = Some(lighting);
    }

    /// Returns lighting configured for this frame, if any.
    pub fn lighting(&self) -> Option<&crate::Lighting> {
        self.lighting.as_ref()
    }

    /// Enables world-only color grading for this frame.
    pub fn set_post_process(&mut self, post_process: crate::PostProcess) {
        self.post_process = Some(post_process);
    }

    /// Requests the built-in colored triangle.
    ///
    /// With a camera, its normalized coordinates are scaled by half the
    /// virtual resolution to place it in world space at zoom 1.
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

    /// Appends a world sprite on layer zero, after the legacy geometry.
    pub fn draw_sprite(&mut self, sprite: Sprite) -> Result<(), SpriteError> {
        self.submit_sprite(SpriteDrawCommand {
            sprite,
            options: DrawOptions::default(),
        })
    }

    /// Queues a sprite without executing GPU commands immediately.
    pub fn submit_sprite(&mut self, command: SpriteDrawCommand) -> Result<(), SpriteError> {
        self.commands
            .commands
            .push(Command::new(command.sprite, command.options, false)?);
        Ok(())
    }

    pub(crate) fn submit_sprites(
        &mut self,
        commands: Vec<SpriteDrawCommand>,
    ) -> Result<(), SpriteError> {
        let commands = commands
            .into_iter()
            .map(|command| Command::new(command.sprite, command.options, false))
            .collect::<Result<Vec<_>, _>>()?;
        self.commands.commands.extend(commands);
        Ok(())
    }

    pub(crate) fn submit_cached_sprites(
        &mut self,
        commands: Vec<(SpriteDrawCommand, Mat4)>,
    ) -> Result<(), SpriteError> {
        let commands = commands
            .into_iter()
            .map(|(command, model)| {
                let mut command = Command::new(command.sprite, command.options, false)?;
                command.cached_model = Some(model);
                Ok(command)
            })
            .collect::<Result<Vec<_>, SpriteError>>()?;
        self.commands.commands.extend(commands);
        Ok(())
    }

    pub(crate) fn submit_object_sprites(
        &mut self,
        commands: Vec<(SpriteDrawCommand, Mat4, f32)>,
    ) -> Result<(), SpriteError> {
        let commands = commands
            .into_iter()
            .map(|(command, model, sort_y)| {
                if !model.is_finite() || !sort_y.is_finite() {
                    return Err(SpriteError::InvalidSprite);
                }
                let mut command = Command::new(command.sprite, command.options, false)?;
                command.cached_model = Some(model);
                command.sort_y_override = Some(sort_y);
                Ok(command)
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.commands.commands.extend(commands);
        Ok(())
    }

    /// Enables or disables Y sorting for a layer in both coordinate spaces.
    pub fn set_y_sort(&mut self, layer: i32, enabled: bool) {
        if enabled {
            self.commands.y_sorted_layers.insert(layer);
        } else {
            self.commands.y_sorted_layers.remove(&layer);
        }
    }

    /// Queues a solid-color rectangle, rotated around its center.
    pub fn draw_filled_rectangle(
        &mut self,
        rectangle: Rectangle,
        color: [f32; 4],
        options: DrawOptions,
    ) -> Result<(), GraphicsError> {
        let command = primitive_command(rectangle, color, options)?;
        self.commands.commands.push(command);
        Ok(())
    }

    /// Queues an outline inside the rectangle's bounds.
    pub fn draw_rectangle_outline(
        &mut self,
        rectangle: Rectangle,
        thickness: f32,
        color: [f32; 4],
        options: DrawOptions,
    ) -> Result<(), GraphicsError> {
        if !thickness.is_finite() || thickness <= 0.0 {
            return Err(GraphicsError::InvalidPrimitive);
        }
        // Validate the entire rectangle before generating the four sides.
        let outline_y = primitive_command(rectangle, color, options)?.sort_y();
        let [w, h] = rectangle.size;
        if thickness * 2.0 >= w.min(h) {
            return self.draw_filled_rectangle(rectangle, color, options);
        }
        let (sin, cos) = rectangle.rotation.sin_cos();
        let side = |offset: [f32; 2], size| Rectangle {
            position: [
                rectangle.position[0] + cos * offset[0] - sin * offset[1],
                rectangle.position[1] + sin * offset[0] + cos * offset[1],
            ],
            size,
            rotation: rectangle.rotation,
        };
        let half_x = (w - thickness) * 0.5;
        let half_y = (h - thickness) * 0.5;
        let sides = [
            side([0.0, -half_y], [w, thickness]),
            side([0.0, half_y], [w, thickness]),
            side([-half_x, 0.0], [thickness, h - 2.0 * thickness]),
            side([half_x, 0.0], [thickness, h - 2.0 * thickness]),
        ];
        let commands = sides
            .into_iter()
            .map(|side| -> Result<_, GraphicsError> {
                let mut command = primitive_command(side, color, options)?;
                command.sort_y_override = Some(outline_y);
                Ok(command)
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.commands.commands.extend(commands);
        Ok(())
    }

    /// Queues a thick line between two points, with flat ends.
    pub fn draw_line(
        &mut self,
        from: [f32; 2],
        to: [f32; 2],
        thickness: f32,
        color: [f32; 4],
        options: DrawOptions,
    ) -> Result<(), GraphicsError> {
        let delta = glam::Vec2::from_array(to) - glam::Vec2::from_array(from);
        let length = delta.length();
        let center = glam::Vec2::from_array(from) * 0.5 + glam::Vec2::from_array(to) * 0.5;
        self.draw_filled_rectangle(
            Rectangle {
                position: center.to_array(),
                size: [length, thickness],
                rotation: delta.y.atan2(delta.x),
            },
            color,
            options,
        )
    }

    /// Enables camera rendering at the camera's selected resolution for this frame.
    ///
    /// Without a camera, existing normalized-device-coordinate rendering is unchanged.
    pub fn set_camera(&mut self, camera: Camera2d) {
        self.camera = Some(camera);
    }

    /// Camera used by this scene, if one has been set.
    pub fn camera(&self) -> Option<&Camera2d> {
        self.camera.as_ref()
    }
}

fn primitive_command(
    rectangle: Rectangle,
    color: [f32; 4],
    options: DrawOptions,
) -> Result<Command, GraphicsError> {
    use std::sync::OnceLock;
    static WHITE: OnceLock<crate::Texture> = OnceLock::new();
    let texture = WHITE.get_or_init(|| crate::Texture {
        data: Arc::new(crate::sprite::TextureData {
            size: [1, 1],
            pixels: vec![255; 4],
        }),
    });
    let mut sprite = Sprite::new(texture.clone());
    sprite.position = rectangle.position;
    sprite.size = rectangle.size;
    sprite.rotation = rectangle.rotation;
    sprite.tint = [color[0], color[1], color[2]];
    sprite.opacity = color[3];
    Command::new(sprite, options, true).map_err(|_| GraphicsError::InvalidPrimitive)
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

fn triangle_transform(camera: Option<&Camera2d>) -> Mat4 {
    match camera {
        Some(camera) => {
            let [width, height] = camera.resolution();
            // Convert the triangle's normalized coordinates into world units
            // before applying the camera, so it moves and zooms with the world.
            camera.view_projection()
                * Mat4::from_scale(glam::Vec3::new(
                    width as f32 * 0.5,
                    height as f32 * 0.5,
                    1.0,
                ))
        }
        None => Mat4::IDENTITY,
    }
}

type PlannedDraw<'a> = (&'a Sprite, Mat4, Option<Mat4>);

fn plan_draws(scene: &RenderScene) -> (Vec<PlannedDraw<'_>>, usize, usize) {
    plan_draws_in_space(scene, None)
}

/// Renders the engine's sprite and primitive commands into a host-owned GPU view.
///
/// The caller owns the texture, device, and queue. Lighting, post-processing,
/// and the legacy triangle and rectangle are not supported by this renderer.
pub struct OffscreenRenderer {
    sprites: SpriteRenderer,
}

impl OffscreenRenderer {
    /// Creates a renderer for a texture view with the supplied format.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self {
            sprites: SpriteRenderer::new(device, format),
        }
    }

    /// Draws a scene into `view`, clearing its previous contents.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        scene: &RenderScene,
    ) -> Result<(), GraphicsError> {
        if scene.triangle
            || scene.rectangle.is_some()
            || scene.lighting.is_some()
            || scene.post_process.is_some()
        {
            return Err(GraphicsError::UnsupportedOffscreenScene);
        }
        let (draws, _, _) = plan_draws(scene);
        self.sprites.prepare_draws(device, queue, &draws)?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("offscreen scene"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("offscreen scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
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
            self.sprites.draw(&mut pass);
        }
        queue.submit(Some(encoder.finish()));
        Ok(())
    }
}

fn plan_draws_in_space(
    scene: &RenderScene,
    space: Option<RenderSpace>,
) -> (Vec<PlannedDraw<'_>>, usize, usize) {
    let view_projection = scene
        .camera
        .as_ref()
        .map_or(Mat4::IDENTITY, Camera2d::view_projection);
    let screen_projection = commands::screen_projection(scene.camera.as_ref());
    let mut draws = Vec::new();
    let mut rendered_sprites = 0;
    let mut culled_sprites = 0;
    for command in scene.commands.ordered() {
        if space.is_some_and(|space| space != command.options.space) {
            continue;
        }
        if command.options.space == RenderSpace::World
            && let Some(camera) = &scene.camera
            && !commands::visible_with_model(
                command
                    .cached_model
                    .unwrap_or_else(|| Mat4::from_cols_array_2d(&command.sprite.matrix())),
                camera,
            )
        {
            if !command.primitive {
                culled_sprites += 1;
            }
            continue;
        }
        if !command.primitive {
            rendered_sprites += 1;
        }
        let projection = match command.options.space {
            RenderSpace::World => view_projection,
            RenderSpace::Screen => screen_projection,
        };
        draws.push((&command.sprite, projection, command.cached_model));
    }
    (draws, rendered_sprites, culled_sprites)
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
    triangle_uniform: wgpu::Buffer,
    rectangle_bind_group: wgpu::BindGroup,
    rectangle_uniform: wgpu::Buffer,
    sprites: SpriteRenderer,
    screen_sprites: SpriteRenderer,
    pixel: Option<PixelRenderer>,
    lighting: Option<LightRenderer>,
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
        let screen_sprites = SpriteRenderer::new(&device, config.format);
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
            triangle_uniform,
            rectangle_bind_group,
            rectangle_uniform,
            sprites,
            screen_sprites,
            pixel: None,
            lighting: None,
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

    pub(crate) fn render(
        &mut self,
        scene: &RenderScene,
    ) -> Result<Option<RenderStats>, GraphicsError> {
        if !has_area(self.size) {
            return Ok(None);
        }

        let started = std::time::Instant::now();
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
                return Ok(None);
            }
        };
        let suboptimal = frame.suboptimal;
        let effects_active = scene.lighting.is_some() || scene.post_process.is_some();
        let resolution = scene
            .camera
            .as_ref()
            .map(Camera2d::render_resolution)
            .or_else(|| effects_active.then_some([self.size.width, self.size.height]));
        if let Some(resolution) = resolution
            && self
                .pixel
                .as_ref()
                .is_none_or(|pixel| pixel.resolution != resolution)
        {
            self.pixel = Some(PixelRenderer::new(
                &self.device,
                self.config.format,
                resolution,
            )?);
        }
        if let Some(resolution) = resolution
            && effects_active
            && self
                .lighting
                .as_ref()
                .is_none_or(|lighting| lighting.resolution != resolution)
        {
            self.lighting = Some(LightRenderer::new(
                &self.device,
                self.config.format,
                resolution,
            ));
        }
        let view_projection = scene
            .camera
            .as_ref()
            .map_or(Mat4::IDENTITY, Camera2d::view_projection);
        let (draws, rendered_sprites, culled_sprites) = if effects_active {
            plan_draws_in_space(scene, Some(RenderSpace::World))
        } else {
            plan_draws(scene)
        };
        self.sprites
            .prepare_draws(&self.device, &self.queue, &draws)?;
        let (screen_rendered, screen_culled) = if effects_active {
            let (screen, rendered, culled) = plan_draws_in_space(scene, Some(RenderSpace::Screen));
            self.screen_sprites
                .prepare_draws(&self.device, &self.queue, &screen)?;
            (rendered, culled)
        } else {
            (0, 0)
        };
        if effects_active {
            self.lighting
                .as_ref()
                .expect("effects target was created")
                .prepare(
                    &self.queue,
                    scene.lighting.as_ref(),
                    view_projection,
                    scene.post_process,
                )?;
        }
        if scene.triangle {
            self.queue.write_buffer(
                &self.triangle_uniform,
                0,
                bytemuck::bytes_of(&Transform {
                    matrix: triangle_transform(scene.camera.as_ref()).to_cols_array_2d(),
                }),
            );
        }
        if let Some(rectangle) = scene.rectangle {
            // Queue writes are applied before the following submission.
            self.queue.write_buffer(
                &self.rectangle_uniform,
                0,
                bytemuck::bytes_of(&Transform {
                    matrix: (view_projection
                        * Mat4::from_cols_array_2d(&Transform::rectangle(rectangle).matrix))
                    .to_cols_array_2d(),
                }),
            );
        }
        let view = frame.texture.create_view(&Default::default());
        let world_view = if effects_active {
            &self
                .lighting
                .as_ref()
                .expect("lighting target was created")
                .world
        } else if scene.camera.is_some() {
            &self.pixel.as_ref().expect("camera target was created").view
        } else {
            &view
        };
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
                    view: world_view,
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
            self.sprites.draw(&mut pass);
        }
        if let (true, Some(lighting), Some(pixel)) = (effects_active, &self.lighting, &self.pixel) {
            lighting.composite(&mut encoder, &pixel.view);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("unlit screen-space pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &pixel.view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            self.screen_sprites.draw(&mut pass);
        }
        if let (Some(resolution), Some(pixel)) = (resolution, &self.pixel) {
            let viewport = if let Some(camera) = &scene.camera {
                camera.viewport([self.size.width, self.size.height])
            } else {
                Some(crate::Viewport {
                    x: 0,
                    y: 0,
                    width: resolution[0],
                    height: resolution[1],
                })
            };
            if let Some(viewport) = viewport {
                pixel.present(&mut encoder, &view, viewport);
            }
        }
        self.queue.submit(Some(encoder.finish()));
        frame.present();
        if suboptimal {
            self.resize(self.size);
        }
        Ok(Some(RenderStats {
            draw_calls: usize::from(scene.triangle)
                + usize::from(scene.rectangle.is_some())
                + self.sprites.draw_calls()
                + if effects_active {
                    self.screen_sprites.draw_calls() + 2
                } else {
                    0
                }
                + usize::from(resolution.is_some()),
            rendered_sprites: rendered_sprites + screen_rendered,
            culled_sprites: culled_sprites + screen_culled,
            cpu_time: started.elapsed(),
        }))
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
    fn object_sprites_use_composed_matrices_and_world_y_sorting() {
        use crate::{Transform2d, Vec2, World};
        let mut world = World::new();
        let parent = world.spawn_object(Transform2d::default()).unwrap();
        let child = world.spawn_object(Transform2d::default()).unwrap();
        let other = world.spawn_object(Transform2d::default()).unwrap();
        world
            .set_transform(
                parent,
                Transform2d {
                    position: Vec2::new(0.0, 5.0),
                    rotation: std::f32::consts::FRAC_PI_2,
                    scale: Vec2::new(2.0, 1.0),
                },
            )
            .unwrap();
        world
            .set_transform(
                child,
                Transform2d {
                    position: Vec2::new(2.0, 0.0),
                    ..Transform2d::default()
                },
            )
            .unwrap();
        world.set_parent(child, Some(parent)).unwrap();
        let mut sprite =
            primitive_command(test_rectangle(0.0, 0.0), [1.0; 4], DrawOptions::default())
                .unwrap()
                .sprite;
        sprite.position = [1.0, 0.0];
        sprite.size = [1.0, 1.0];
        sprite.origin = [0.0, 0.0];
        world.set_sprite(child, sprite.clone()).unwrap();
        world
            .set_transform(
                other,
                Transform2d {
                    position: Vec2::new(0.0, 10.0),
                    ..Transform2d::default()
                },
            )
            .unwrap();
        world.set_sprite(other, sprite).unwrap();

        let mut scene = RenderScene::default();
        assert_eq!(world.draw_sprites(&mut scene).unwrap(), 2);
        assert!((scene.commands.commands[0].sort_y() - 10.0).abs() < 0.0001);
        assert!((scene.commands.commands[1].sort_y() - 9.0).abs() < 0.0001);
        let model = scene.commands.commands[1].cached_model.unwrap();
        let point = model.transform_point3(glam::Vec3::ZERO);
        assert!(point.truncate().abs_diff_eq(Vec2::new(0.0, 11.0), 0.0001));

        scene
            .draw_filled_rectangle(test_rectangle(0.0, 9.5), [1.0; 4], DrawOptions::default())
            .unwrap();
        scene.set_y_sort(0, true);
        let sorted = scene.commands.ordered();
        assert!((sorted[0].sort_y() - 10.0).abs() < 0.0001);
        assert!((sorted[1].sort_y() - 9.5).abs() < 0.0001);
        assert!((sorted[2].sort_y() - 9.0).abs() < 0.0001);
        let mut camera = Camera2d::new([2, 2]).unwrap();
        camera.set_position(Vec2::new(0.0, 11.0)).unwrap();
        assert!(commands::visible_with_model(model, &camera));
    }

    #[test]
    fn object_layer_and_equal_depth_order_are_stable() {
        use crate::{Transform2d, Vec2, World};
        let mut world = World::new();
        for (marker, layer, y) in [(0.1, 2, 8.0), (0.2, 1, 3.0), (0.3, 1, 3.0), (0.4, 1, 7.0)] {
            let object = world
                .spawn_object(Transform2d {
                    position: Vec2::new(0.0, y),
                    ..Transform2d::default()
                })
                .unwrap();
            world.set_layer(object, layer).unwrap();
            let mut sprite =
                primitive_command(test_rectangle(0.0, 0.0), [1.0; 4], DrawOptions::default())
                    .unwrap()
                    .sprite;
            sprite.tint[0] = marker;
            world.set_sprite(object, sprite).unwrap();
        }
        let mut scene = RenderScene::default();
        world.draw_sprites(&mut scene).unwrap();
        let order: Vec<_> = scene
            .commands
            .ordered()
            .iter()
            .map(|command| command.sprite.tint[0])
            .collect();
        assert_eq!(order, [0.4, 0.2, 0.3, 0.1]);
    }

    fn test_rectangle(x: f32, y: f32) -> Rectangle {
        Rectangle {
            position: [x, y],
            size: [10.0, 10.0],
            rotation: 0.0,
        }
    }

    #[test]
    fn effects_separate_world_and_screen_draws_without_changing_default_order() {
        let mut scene = RenderScene::default();
        for (x, layer, space) in [
            (1.0, 1, RenderSpace::World),
            (2.0, -1, RenderSpace::Screen),
            (3.0, 0, RenderSpace::World),
        ] {
            scene
                .draw_filled_rectangle(
                    test_rectangle(x, 0.0),
                    [1.0; 4],
                    DrawOptions {
                        layer,
                        space,
                        ..DrawOptions::default()
                    },
                )
                .unwrap();
        }
        let positions = |draws: Vec<PlannedDraw<'_>>| {
            draws
                .iter()
                .map(|(sprite, _, _)| sprite.position[0])
                .collect::<Vec<_>>()
        };
        assert_eq!(positions(plan_draws(&scene).0), [3.0, 1.0, 2.0]);
        assert_eq!(
            positions(plan_draws_in_space(&scene, Some(RenderSpace::World)).0),
            [3.0, 1.0]
        );
        assert_eq!(
            positions(plan_draws_in_space(&scene, Some(RenderSpace::Screen)).0),
            [2.0]
        );
    }

    #[test]
    fn commands_are_stable_and_y_sort_is_opt_in_per_layer() {
        let mut scene = RenderScene::default();
        let add = |scene: &mut RenderScene, x, y, layer, space| {
            scene
                .draw_filled_rectangle(
                    test_rectangle(x, y),
                    [1.0; 4],
                    DrawOptions {
                        layer,
                        space,
                        sort_origin: None,
                    },
                )
                .unwrap();
        };
        add(&mut scene, 1.0, 0.0, 0, RenderSpace::World);
        add(&mut scene, 2.0, 5.0, 0, RenderSpace::World);
        add(&mut scene, 3.0, 5.0, 0, RenderSpace::World);
        add(&mut scene, 4.0, 100.0, -1, RenderSpace::Screen);
        add(&mut scene, 5.0, 100.0, -1, RenderSpace::World);
        let positions = |scene: &RenderScene| {
            scene
                .commands
                .ordered()
                .iter()
                .map(|command| command.sprite.position[0])
                .collect::<Vec<_>>()
        };
        assert_eq!(positions(&scene), vec![5.0, 1.0, 2.0, 3.0, 4.0]);
        scene.set_y_sort(0, true);
        assert_eq!(positions(&scene), vec![5.0, 2.0, 3.0, 1.0, 4.0]);
        scene.set_y_sort(0, false);
        assert_eq!(positions(&scene), vec![5.0, 1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn sorting_origin_and_rotated_visibility_use_sprite_geometry() {
        let camera = Camera2d::new([100, 100]).unwrap();
        let mut command = primitive_command(
            test_rectangle(55.0, 0.0),
            [1.0; 4],
            DrawOptions {
                sort_origin: Some([0.0, 0.0]),
                ..DrawOptions::default()
            },
        )
        .unwrap();
        command.sprite.rotation = std::f32::consts::FRAC_PI_2;
        assert!((command.sort_y() + 5.0).abs() < 0.0001);
        assert!(commands::visible(&command.sprite, &camera));
        command.sprite.position[0] = 56.0;
        assert!(!commands::visible(&command.sprite, &camera));
        let (min, max) = camera.visibility_bounds();
        assert_eq!(min, crate::Vec2::splat(-50.0));
        assert_eq!(max, crate::Vec2::splat(50.0));
    }

    #[test]
    fn sprite_sort_origin_changes_order_without_changing_its_pivot() {
        let mut scene = RenderScene::default();
        let mut first =
            primitive_command(test_rectangle(1.0, 5.0), [1.0; 4], DrawOptions::default())
                .unwrap()
                .sprite;
        first.size = [2.0, 10.0];
        let mut second = first.clone();
        second.position = [2.0, 4.0];
        scene
            .submit_sprite(SpriteDrawCommand {
                sprite: first.clone(),
                options: DrawOptions {
                    sort_origin: Some([0.5, 0.0]),
                    ..DrawOptions::default()
                },
            })
            .unwrap();
        scene
            .submit_sprite(SpriteDrawCommand {
                sprite: second,
                options: DrawOptions::default(),
            })
            .unwrap();
        scene.set_y_sort(0, true);
        let ordered = scene.commands.ordered();
        assert_eq!(ordered[0].sprite.position[0], 2.0);
        assert_eq!(ordered[1].sprite, first);
    }

    #[test]
    fn primitives_are_validated_atomically_and_outlines_share_a_sort_key() {
        let mut scene = RenderScene::default();
        let options = DrawOptions::default();
        scene
            .draw_line([0.0, 0.0], [3.0, 4.0], 2.0, [1.0; 4], options)
            .unwrap();
        let line = &scene.commands.commands[0].sprite;
        assert_eq!(line.position, [1.5, 2.0]);
        assert_eq!(line.size, [5.0, 2.0]);
        assert!(
            scene
                .draw_line([0.0; 2], [0.0; 2], 1.0, [1.0; 4], options)
                .is_err()
        );
        assert!(
            scene
                .draw_filled_rectangle(test_rectangle(0.0, 0.0), [1.1; 4], options)
                .is_err()
        );
        assert_eq!(scene.commands.commands.len(), 1);
        scene
            .draw_rectangle_outline(test_rectangle(0.0, 2.0), 1.0, [1.0; 4], options)
            .unwrap();
        assert_eq!(scene.commands.commands.len(), 5);
        assert!(
            scene.commands.commands[1..]
                .iter()
                .all(|command| command.sort_y() == 2.0)
        );
    }

    #[test]
    fn screen_coordinates_use_virtual_pixels_and_ignore_camera_position() {
        let mut camera = Camera2d::new([320, 180]).unwrap();
        camera.set_position(crate::Vec2::new(50.0, 20.0)).unwrap();
        camera.set_zoom(2.0).unwrap();
        let projection = commands::screen_projection(Some(&camera));
        assert_eq!(
            projection.transform_point3(glam::Vec3::ZERO).truncate(),
            crate::Vec2::splat(-1.0)
        );
        assert_eq!(
            projection
                .transform_point3(glam::Vec3::new(320.0, 180.0, 0.0))
                .truncate(),
            crate::Vec2::ONE
        );
    }

    #[test]
    fn triangle_keeps_its_size_and_position_then_moves_with_camera() {
        let vertex = glam::Vec3::new(TRIANGLE[0].position[0], TRIANGLE[0].position[1], 0.0);
        assert_eq!(triangle_transform(None).transform_point3(vertex), vertex);

        let mut camera = Camera2d::new([320, 180]).unwrap();
        let initial = triangle_transform(Some(&camera)).transform_point3(vertex);
        assert!((initial - vertex).abs().max_element() < 0.00001);

        camera.set_position(crate::Vec2::new(16.0, 9.0)).unwrap();
        camera.set_zoom(2.0).unwrap();
        let moved = triangle_transform(Some(&camera)).transform_point3(vertex);
        assert!((moved.x - (-1.9)).abs() < 0.00001);
        assert!((moved.y - (-1.2)).abs() < 0.00001);
    }

    #[test]
    fn triangle_projection_keeps_world_view_and_uses_unsnapped_smooth_camera() {
        let mut camera = Camera2d::new([320, 180]).unwrap();
        let initial = triangle_transform(Some(&camera));
        camera
            .set_render_mode(crate::CameraRenderMode::Smooth)
            .unwrap();
        assert_eq!(triangle_transform(Some(&camera)), initial);
        camera.set_position(crate::Vec2::new(0.25, 0.0)).unwrap();
        let moved = triangle_transform(Some(&camera));
        let vertex = glam::Vec3::new(TRIANGLE[0].position[0], TRIANGLE[0].position[1], 0.0);
        let initial_x = initial.transform_point3(vertex).x;
        let moved_x = moved.transform_point3(vertex).x;
        assert!((initial_x - moved_x - 0.25 / 160.0).abs() < 0.00001);
    }

    #[test]
    fn camera_projection_moves_and_scales_rectangle_in_world_units() {
        let mut camera = Camera2d::new([100, 50]).unwrap();
        camera.set_position(crate::Vec2::new(10.0, 5.0)).unwrap();
        let rectangle = Rectangle {
            position: [20.0, 15.0],
            size: [10.0, 10.0],
            rotation: 0.0,
        };
        let model = Mat4::from_cols_array_2d(&Transform::rectangle(rectangle).matrix);
        let center = (camera.view_projection() * model).transform_point3(glam::Vec3::ZERO);
        assert!((center.x - 0.2).abs() < 0.00001);
        assert!((center.y - 0.4).abs() < 0.00001);
    }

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
