use super::pixel::PixelRenderer;
use crate::sprite::renderer::SpriteRenderer;
use crate::{
    Camera2d, CameraRenderMode, DrawOptions, Rectangle, RenderScene, RenderSpace, Sprite, Texture,
    Vec2,
};

#[test]
fn ui_text_stays_pixel_aligned_after_scaling_and_alignment() {
    use crate::{Fonts, Placement, TextAlign, TextStyle, Ui, UiNode, UiScaling, UiText};

    let mut fonts = Fonts::new();
    let font = fonts
        .load(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("assets")
                .join("fonts")
                .join("PressStart2P-Regular.ttf"),
        )
        .unwrap();
    for scale in [1.0, 1.5] {
        for align in [TextAlign::Left, TextAlign::Center, TextAlign::Right] {
            for wrap in [false, true] {
                let mut ui = Ui::new();
                ui.set_scaling(UiScaling::Fixed(scale));
                let mut text = UiText::new("Pixel", TextStyle::new(font, 12.0)).aligned(align);
                text.wrap = wrap;
                ui.add(
                    None,
                    UiNode::new()
                        .with_placement(Placement::absolute(3.25, 2.25))
                        .with_fixed_size(101.0, 30.0)
                        .with_text(text),
                )
                .unwrap();
                let mut scene = RenderScene::default();
                scene.set_camera(Camera2d::new([200, 100]).unwrap());
                ui.draw(&mut scene, Some(&mut fonts)).unwrap();
                assert!(!scene.commands.commands.is_empty());
                for command in &scene.commands.commands {
                    assert_eq!(
                        command.sprite.position.map(f32::fract),
                        [0.0, 0.0],
                        "scale={scale}, align={align:?}, wrap={wrap}"
                    );
                    assert_eq!(command.sprite.filter, crate::TextureFilter::Linear);
                }
            }
        }
    }
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn gpu_ui_text_fractional_placement_does_not_add_filtering_blur() {
    use crate::{Fonts, OffscreenRenderer, Placement, TextStyle, Ui, UiNode, UiText};

    let adapter =
        pollster::block_on(wgpu::Instance::default().request_adapter(&Default::default()))
            .expect("a GPU adapter is required for this test");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut renderer = OffscreenRenderer::new(&device, format);
    let output = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("UI text test output"),
        size: wgpu::Extent3d {
            width: 64,
            height: 32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = output.create_view(&Default::default());
    let mut fonts = Fonts::new();
    let font = fonts
        .load(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("assets")
                .join("fonts")
                .join("PressStart2P-Regular.ttf"),
        )
        .unwrap();
    let mut render = |offset: f32| {
        let mut ui = Ui::new();
        ui.add(
            None,
            UiNode::new()
                .with_placement(Placement::absolute(10.0 + offset, 4.0 + offset))
                .with_fixed_size(40.0, 24.0)
                .with_text(UiText::new("A", TextStyle::new(font, 12.0))),
        )
        .unwrap();
        let mut scene = RenderScene::default();
        scene.set_camera(Camera2d::new([64, 32]).unwrap());
        ui.draw(&mut scene, Some(&mut fonts)).unwrap();
        renderer.render(&device, &queue, &view, &scene).unwrap();
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("UI text test readback"),
            size: 256 * 32,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(32),
                },
            },
            output.size(),
        );
        queue.submit(Some(encoder.finish()));
        let (sender, receiver) = std::sync::mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                sender.send(result).unwrap()
            });
        device.poll(wgpu::Maintain::Wait);
        receiver.recv().unwrap().unwrap();
        let pixels = buffer.slice(..).get_mapped_range().to_vec();
        buffer.unmap();
        pixels
    };
    let aligned = render(0.0);
    assert!(
        aligned
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[0] > 200)
    );
    assert!(
        render(0.25) == aligned,
        "fractional UI placement must not resample and blur the glyph bitmap"
    );
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn gpu_lightmap_composites_ambient_point_light_and_shadows() {
    use super::lighting::LightRenderer;
    use crate::{LightOccluder, LightSource, Lighting, PointLight};
    use std::time::Duration;

    let adapter =
        pollster::block_on(wgpu::Instance::default().request_adapter(&Default::default()))
            .expect("a GPU adapter is required for this test");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let renderer = LightRenderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, [8, 8]);
    let mut lighting = Lighting::new([0.1; 3]).unwrap();
    lighting
        .add_light(LightSource {
            position: Vec2::new(-0.75, 0.0),
            light: PointLight {
                radius: 2.0,
                intensity: 1.0,
                color: [1.0; 3],
                shadows: true,
                flicker: None,
            },
            time: Duration::ZERO,
        })
        .unwrap();
    lighting
        .add_occluder(LightOccluder {
            min: Vec2::new(0.0, -1.0),
            max: Vec2::new(0.25, 1.0),
        })
        .unwrap();
    renderer
        .prepare(&queue, Some(&lighting), crate::Mat4::IDENTITY, None)
        .unwrap();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lightmap test output"),
        size: wgpu::Extent3d {
            width: 8,
            height: 8,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let output = texture.create_view(&Default::default());
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("lightmap test readback"),
        size: 256 * 8,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("white world"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &renderer.world,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
    }
    renderer.composite(&mut encoder, &output);
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(8),
            },
        },
        wgpu::Extent3d {
            width: 8,
            height: 8,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let (sender, receiver) = std::sync::mpsc::channel();
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            sender.send(result).unwrap()
        });
    device.poll(wgpu::Maintain::Wait);
    receiver.recv().unwrap().unwrap();
    let data = buffer.slice(..).get_mapped_range();
    let lit = data[4 * 256 + 2 * 4];
    let shadow = data[4 * 256 + 6 * 4];
    assert!(lit > shadow + 40, "lit={lit}, shadow={shadow}");
    assert!(shadow > 0, "ambient light should remain visible");
    drop(data);
    buffer.unmap();

    renderer
        .prepare(
            &queue,
            None,
            crate::Mat4::IDENTITY,
            Some(crate::PostProcess::new([1.0; 3], 1.0, 0.0).unwrap()),
        )
        .unwrap();
    let mut scene = RenderScene::default();
    scene
        .draw_filled_rectangle(
            Rectangle {
                position: [-0.5, 0.0],
                size: [0.5, 0.5],
                rotation: 0.0,
            },
            [1.0, 0.0, 0.0, 1.0],
            DrawOptions {
                space: RenderSpace::Screen,
                ..DrawOptions::default()
            },
        )
        .unwrap();
    let mut screen_renderer = SpriteRenderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
    let (screen, _, _) = super::plan_draws_in_space(&scene, Some(RenderSpace::Screen));
    screen_renderer
        .prepare_draws(&device, &queue, &screen)
        .unwrap();
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("red world"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &renderer.world,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::RED),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
    }
    renderer.composite(&mut encoder, &output);
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("unprocessed screen-space UI"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &output,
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
        screen_renderer.draw(&mut pass);
    }
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(8),
            },
        },
        wgpu::Extent3d {
            width: 8,
            height: 8,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let (sender, receiver) = std::sync::mpsc::channel();
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            sender.send(result).unwrap()
        });
    device.poll(wgpu::Maintain::Wait);
    receiver.recv().unwrap().unwrap();
    let data = buffer.slice(..).get_mapped_range();
    let pixel = &data[4 * 256 + 4 * 4..4 * 256 + 4 * 4 + 4];
    assert!(
        pixel[0] > 0 && pixel[0] == pixel[1] && pixel[1] == pixel[2],
        "pixel={pixel:?}"
    );
    let ui = &data[4 * 256 + 2 * 4..4 * 256 + 2 * 4 + 4];
    assert!(ui[0] > 240 && ui[1] < 5 && ui[2] < 5, "ui={ui:?}");
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn gpu_water_shader_offsets_texture_sampling() {
    let adapter =
        pollster::block_on(wgpu::Instance::default().request_adapter(&Default::default()))
            .expect("a GPU adapter is required for this test");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("water.png");
    let mut image = image::RgbaImage::new(4, 1);
    for (x, color) in [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255; 4],
    ]
    .into_iter()
    .enumerate()
    {
        image.put_pixel(x as u32, 0, image::Rgba(color));
    }
    image.save(&path).unwrap();
    let mut sprite = Sprite::new(Texture::load_png(path).unwrap());
    sprite.size = [4.0, 4.0];
    let camera = Camera2d::new([4, 4]).unwrap();
    let mut renderer = SpriteRenderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
    let render = |renderer: &mut SpriteRenderer, sprite: &Sprite| {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("water test output"),
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water readback"),
            size: 256 * 4,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        renderer
            .prepare(
                &device,
                &queue,
                std::slice::from_ref(sprite),
                camera.view_projection(),
            )
            .unwrap();
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("water sprite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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
            renderer.draw(&mut pass);
        }
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(4),
                },
            },
            wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));
        let (sender, receiver) = std::sync::mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                sender.send(result).unwrap()
            });
        device.poll(wgpu::Maintain::Wait);
        receiver.recv().unwrap().unwrap();
        let data = buffer.slice(..).get_mapped_range().to_vec();
        buffer.unmap();
        data
    };
    let before = render(&mut renderer, &sprite);
    sprite.water = Some(crate::WaterEffect {
        amplitude: 0.25,
        frequency: 0.0,
        phase: 0.25,
    });
    let after = render(&mut renderer, &sprite);
    assert_eq!(&before[0..4], &[255, 0, 0, 255]);
    assert_eq!(&after[0..4], &[0, 255, 0, 255]);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn gpu_virtual_rendering_scales_pixels_letterboxes_and_snaps_camera() {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
        .expect("a GPU adapter is required for this test");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
            .unwrap();
    let too_large = device.limits().max_texture_dimension_2d + 1;
    assert!(matches!(
        PixelRenderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, [too_large, 1]),
        Err(crate::GraphicsError::TextureTooLarge { .. })
    ));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pixels.png");
    let mut image = image::RgbaImage::new(2, 2);
    image.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    image.put_pixel(1, 0, image::Rgba([0, 255, 0, 255]));
    image.put_pixel(0, 1, image::Rgba([0, 0, 255, 255]));
    image.put_pixel(1, 1, image::Rgba([255, 255, 0, 255]));
    image.save(&path).unwrap();
    let mut sprite = Sprite::new(Texture::load_png(path).unwrap());
    sprite.size = [2.0, 2.0];
    let sprites = [sprite];
    let mut camera = Camera2d::new([2, 2]).unwrap();
    let mut renderer = SpriteRenderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
    let pixel = PixelRenderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, [2, 2]).unwrap();

    let render = |renderer: &mut SpriteRenderer, camera: &Camera2d| {
        let size = wgpu::Extent3d {
            width: 8,
            height: 6,
            depth_or_array_layers: 1,
        };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("virtual presentation test target"),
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
            label: Some("virtual presentation readback"),
            size: 256 * 6,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        renderer
            .prepare(&device, &queue, &sprites, camera.view_projection())
            .unwrap();
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("virtual world test pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &pixel.view,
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
            renderer.draw(&mut pass);
        }

        pixel.present(&mut encoder, &view, camera.viewport([8, 6]).unwrap());
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(6),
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

    fn at(pixels: &[u8], x: usize, y: usize) -> &[u8] {
        &pixels[y * 256 + x * 4..y * 256 + x * 4 + 4]
    }

    let original = render(&mut renderer, &camera);
    for y in 0..6 {
        assert_eq!(at(&original, 0, y), &[0, 0, 0, 255]);
        assert_eq!(at(&original, 7, y), &[0, 0, 0, 255]);
        for x in 1..7 {
            let expected: &[u8] = match (x < 4, y < 3) {
                (true, true) => &[255, 0, 0, 255],
                (false, true) => &[0, 255, 0, 255],
                (true, false) => &[0, 0, 255, 255],
                (false, false) => &[255, 255, 0, 255],
            };
            assert_eq!(at(&original, x, y), expected);
        }
    }
    camera.set_position(Vec2::new(0.49, 0.0)).unwrap();
    assert_eq!(render(&mut renderer, &camera), original);
    camera.set_position(Vec2::new(0.51, 0.0)).unwrap();
    let shifted = render(&mut renderer, &camera);
    assert_eq!(at(&shifted, 2, 1), &[0, 255, 0, 255]);
    assert_eq!(at(&shifted, 5, 1), &[0, 0, 0, 255]);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn gpu_smooth_camera_rasterizes_finer_edges_and_subpixel_movement() {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
        .expect("a GPU adapter is required for this test");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
            .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("white.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([255; 4]))
        .save(&path)
        .unwrap();
    let mut sprite = Sprite::new(Texture::load_png(path).unwrap());
    sprite.size = [3.0, 0.5];
    sprite.rotation = std::f32::consts::FRAC_PI_4;
    let mut renderer = SpriteRenderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
    let mut camera = Camera2d::new([4, 4]).unwrap();

    let render = |renderer: &mut SpriteRenderer, camera: &Camera2d| {
        let pixel = PixelRenderer::new(
            &device,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            camera.render_resolution(),
        )
        .unwrap();
        let size = wgpu::Extent3d {
            width: 16,
            height: 16,
            depth_or_array_layers: 1,
        };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("smooth camera test target"),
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
            label: Some("smooth camera readback"),
            size: 256 * 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        renderer
            .prepare(
                &device,
                &queue,
                std::slice::from_ref(&sprite),
                camera.view_projection(),
            )
            .unwrap();
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("smooth camera world pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &pixel.view,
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
            renderer.draw(&mut pass);
        }
        pixel.present(&mut encoder, &view, camera.viewport([16, 16]).unwrap());
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(16),
                },
            },
            size,
        );
        queue.submit(Some(encoder.finish()));
        let slice = buffer.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            sender.send(result).unwrap();
        });
        device.poll(wgpu::Maintain::Wait);
        receiver.recv().unwrap().unwrap();
        let pixels = slice.get_mapped_range().to_vec();
        buffer.unmap();
        pixels
    };

    let pixel_perfect = render(&mut renderer, &camera);
    camera.set_position(Vec2::new(0.25, 0.0)).unwrap();
    assert_eq!(render(&mut renderer, &camera), pixel_perfect);
    camera.set_position(Vec2::ZERO).unwrap();
    camera.set_render_mode(CameraRenderMode::Smooth).unwrap();
    let smooth = render(&mut renderer, &camera);
    // At 4x presentation, every original virtual pixel forms a uniform 4x4 block.
    let mixed_block = |pixels: &[u8]| {
        (0..4).any(|by| {
            (0..4).any(|bx| {
                let first = pixels[(by * 4) * 256 + bx * 4 * 4];
                (0..4)
                    .any(|y| (0..4).any(|x| pixels[(by * 4 + y) * 256 + (bx * 4 + x) * 4] != first))
            })
        })
    };
    assert!(!mixed_block(&pixel_perfect));
    assert!(
        mixed_block(&smooth),
        "smooth mode should resolve detail inside a virtual pixel"
    );
    camera.set_position(Vec2::new(0.25, 0.0)).unwrap();
    assert_ne!(render(&mut renderer, &camera), smooth);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn gpu_queued_primitives_and_screen_sprites_preserve_order_and_cull_world_sprites() {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
        .expect("a GPU adapter is required for this test");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
            .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("white.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([255; 4]))
        .save(&path)
        .unwrap();
    let mut sprite = Sprite::new(Texture::load_png(path).unwrap());
    sprite.size = [2.0, 2.0];
    let mut camera = Camera2d::new([4, 4]).unwrap();
    camera.set_position(Vec2::splat(100.0)).unwrap();
    let mut scene = RenderScene::default();
    scene.set_camera(camera);
    scene.draw_sprite(sprite.clone()).unwrap();
    sprite.position = [100.0, 100.0];
    scene.draw_sprite(sprite.clone()).unwrap();
    let hud = DrawOptions {
        space: RenderSpace::Screen,
        ..DrawOptions::default()
    };
    scene
        .draw_filled_rectangle(
            Rectangle {
                position: [2.0, 2.0],
                size: [4.0, 4.0],
                rotation: 0.0,
            },
            [1.0, 0.0, 0.0, 1.0],
            hud,
        )
        .unwrap();
    sprite.position = [1.0, 3.0];
    sprite.tint = [0.0, 1.0, 0.0];
    sprite.opacity = 0.5;
    scene
        .submit_sprite(crate::SpriteDrawCommand {
            sprite,
            options: hud,
        })
        .unwrap();
    let (draws, rendered, culled) = super::plan_draws(&scene);
    assert_eq!((rendered, culled), (2, 1));
    let mut renderer = SpriteRenderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
    renderer.prepare_draws(&device, &queue, &draws).unwrap();
    assert_eq!(renderer.draw_calls(), 3);

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("queued rendering target"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("queued rendering readback"),
        size: 256 * 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("queued rendering pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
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
        renderer.draw(&mut pass);
    }
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(4),
            },
        },
        wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        sender.send(result).unwrap()
    });
    device.poll(wgpu::Maintain::Wait);
    receiver.recv().unwrap().unwrap();
    let pixels = slice.get_mapped_range();
    let blended = &pixels[0..4];
    assert!((180..=195).contains(&blended[0]) && (180..=195).contains(&blended[1]));
    assert_eq!(&pixels[3 * 256..3 * 256 + 4], &[255, 0, 0, 255]);
    drop(pixels);
    buffer.unmap();
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn gpu_tilemap_renders_atlas_regions_and_layer_visibility() {
    use crate::{
        ChunkTile, ChunkedTilemap, Grid, GridCoord, TextureFilter, TextureRegion, TileDefinition,
        TileId, TileProperties, Tilemap, Tileset, Transform2d, World,
    };
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
        .expect("a GPU adapter is required for this test");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
            .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tiles.png");
    let mut image = image::RgbaImage::new(2, 1);
    image.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    image.put_pixel(1, 0, image::Rgba([0, 255, 0, 255]));
    image.save(&path).unwrap();
    let texture = Texture::load_png(path).unwrap();
    let mut tileset = Tileset::default();
    for (id, x) in [(TileId(1), 0), (TileId(2), 1)] {
        tileset
            .register(
                id,
                TileDefinition {
                    texture: texture.clone(),
                    region: TextureRegion {
                        x,
                        y: 0,
                        width: 1,
                        height: 1,
                    },
                    filter: TextureFilter::Nearest,
                    properties: TileProperties::default(),
                },
            )
            .unwrap();
    }
    let grid = Grid::new(GridCoord::new(0, 0), 2, 1, Vec2::ONE).unwrap();
    let mut chunks = ChunkedTilemap::new(Vec2::ONE, None, tileset.clone()).unwrap();
    let chunk_layer = chunks.add_layer(0);
    chunks
        .set_tile(
            chunk_layer,
            GridCoord::new(0, 0),
            Some(ChunkTile::new(TileId(1))),
        )
        .unwrap();
    chunks
        .set_tile(
            chunk_layer,
            GridCoord::new(1, 0),
            Some(ChunkTile::new(TileId(2))),
        )
        .unwrap();
    let mut map = Tilemap::new(grid, tileset);
    let ground = map.add_layer(0).unwrap();
    let overlay = map.add_layer(1).unwrap();
    map.set_tile(ground, GridCoord::new(0, 0), TileId(1))
        .unwrap();
    map.set_tile(ground, GridCoord::new(1, 0), TileId(2))
        .unwrap();
    map.set_tile(overlay, GridCoord::new(0, 0), TileId(2))
        .unwrap();
    let mut camera = Camera2d::new([2, 2]).unwrap();
    camera.set_position(Vec2::new(1.0, 0.0)).unwrap();
    let mut renderer = SpriteRenderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
    let render = |scene: &RenderScene, renderer: &mut SpriteRenderer| {
        let (draws, _, _) = super::plan_draws(scene);
        renderer.prepare_draws(&device, &queue, &draws).unwrap();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tilemap test target"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tilemap readback"),
            size: 512,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tilemap test pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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
            renderer.draw(&mut pass);
        }
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(2),
                },
            },
            wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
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
    let mut scene = RenderScene::default();
    scene.set_camera(camera.clone());
    map.draw_visible(&mut scene).unwrap();
    let visible = render(&scene, &mut renderer);
    assert_eq!(&visible[0..8], &[0, 255, 0, 255, 0, 255, 0, 255]);
    assert_eq!(renderer.draw_calls(), 1);
    map.set_layer_visible(overlay, false).unwrap();
    let mut scene = RenderScene::default();
    scene.set_camera(camera.clone());
    map.draw_visible(&mut scene).unwrap();
    let hidden = render(&scene, &mut renderer);
    assert_eq!(&hidden[0..8], &[255, 0, 0, 255, 0, 255, 0, 255]);
    assert_eq!(&hidden[256..264], &[0, 0, 0, 255, 0, 0, 0, 255]);
    let mut scene = RenderScene::default();
    scene.set_camera(camera.clone());
    chunks
        .draw_visible(&mut scene, std::time::Duration::ZERO)
        .unwrap();
    let cached = render(&scene, &mut renderer);
    assert_eq!(cached, hidden);

    let mut objects = World::new();
    let parent = objects
        .spawn_object(Transform2d {
            position: Vec2::new(1.0, 0.0),
            scale: Vec2::new(2.0, 1.0),
            ..Transform2d::default()
        })
        .unwrap();
    for (offset, x) in [(-0.5, 0), (0.0, 1)] {
        let child = objects
            .spawn_object(Transform2d {
                position: Vec2::new(offset, 0.0),
                ..Transform2d::default()
            })
            .unwrap();
        let mut sprite = Sprite::new(texture.clone());
        sprite.region = TextureRegion {
            x,
            y: 0,
            width: 1,
            height: 1,
        };
        sprite.size = [0.5, 1.0];
        sprite.origin = [0.0, 0.0];
        objects.set_sprite(child, sprite).unwrap();
        objects.set_parent(child, Some(parent)).unwrap();
    }
    let mut scene = RenderScene::default();
    scene.set_camera(camera.clone());
    objects.draw_sprites(&mut scene).unwrap();
    assert_eq!(render(&scene, &mut renderer), hidden);
}
#[test]
#[ignore = "requires a working GPU adapter"]
fn gpu_offscreen_renderer_draws_and_rejects_unsupported_geometry() {
    let adapter =
        pollster::block_on(wgpu::Instance::default().request_adapter(&Default::default()))
            .expect("a GPU adapter is required for this test");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen test"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let mut scene = super::RenderScene::default();
    scene
        .draw_filled_rectangle(
            super::Rectangle {
                position: [0.0, 0.0],
                size: [1.0, 1.0],
                rotation: 0.0,
            },
            [1.0, 0.0, 0.0, 1.0],
            super::DrawOptions::default(),
        )
        .unwrap();
    let mut renderer = super::OffscreenRenderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
    renderer.render(&device, &queue, &view, &scene).unwrap();
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("offscreen readback"),
        size: 256 * 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(4),
            },
        },
        wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        sender.send(result).unwrap()
    });
    device.poll(wgpu::Maintain::Wait);
    receiver.recv().unwrap().unwrap();
    let pixels = slice.get_mapped_range();
    assert_eq!(&pixels[2 * 256 + 2 * 4..2 * 256 + 3 * 4], &[255, 0, 0, 255]);
    drop(pixels);
    buffer.unmap();
    scene.draw_triangle();
    assert!(matches!(
        renderer.render(&device, &queue, &view, &scene),
        Err(super::GraphicsError::UnsupportedOffscreenScene)
    ));
}
