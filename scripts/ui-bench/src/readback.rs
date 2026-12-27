//! The same endpoint as GPUI's Windows render_to_image: render to BGRA,
//! copy to fresh staging memory, wait for the GPU and return owned RGBA.
use egui::epaint::{ClippedPrimitive, textures::TexturesDelta};
use egui_wgpu::{Renderer, ScreenDescriptor, WgpuConfiguration, WgpuSetup, wgpu};
use image::RgbaImage;
use std::time::Instant;

use crate::{
    Capture,
    scene::{HEIGHT, WIDTH},
};

pub struct Target {
    pub backend: wgpu::Backend,
    device: wgpu::Device,
    queue: wgpu::Queue,
    texture: wgpu::Texture,
    screen: ScreenDescriptor,
    renderer: Renderer,
}

impl Target {
    pub async fn new(scale: f32, expected: &str) -> Self {
        let mut setup = WgpuConfiguration::default().wgpu_setup;
        let WgpuSetup::CreateNew(config) = &mut setup else {
            unreachable!()
        };
        config
            .instance_descriptor
            .backends
            .remove(wgpu::Backends::GL);
        let power_preference = config.power_preference;
        let device_descriptor = config.device_descriptor.clone();
        let instance = setup.new_instance().await;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference,
                ..Default::default()
            })
            .await
            .unwrap();
        let info = adapter.get_info();
        eprintln!("egui adapter {info:?}");
        assert_eq!(
            info.name, expected,
            "the two renderers must use the same GPU"
        );
        let (device, queue) = adapter
            .request_device(&device_descriptor(&adapter))
            .await
            .unwrap();
        let [width, height] = [WIDTH, HEIGHT].map(|v| (v as f32 * scale).round() as u32);
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let screen = ScreenDescriptor {
            size_in_pixels: [width, height],
            pixels_per_point: scale,
        };
        let renderer = Renderer::new(&device, format, Default::default());
        Self {
            backend: info.backend,
            device,
            queue,
            texture,
            screen,
            renderer,
        }
    }

    pub fn read(&mut self, jobs: &[ClippedPrimitive], textures: &TexturesDelta) -> Capture {
        let Self {
            backend: _,
            device,
            queue,
            texture,
            screen,
            renderer,
        } = self;
        for (id, deltas) in &textures.set {
            for delta in deltas {
                renderer.update_texture(device, queue, *id, delta);
            }
        }
        let staged = Instant::now();
        let mut encoder = device.create_command_encoder(&Default::default());
        let commands = renderer.update_buffers(device, queue, &mut encoder, jobs, screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &texture.create_view(&Default::default()),
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            renderer.render(&mut pass.forget_lifetime(), jobs, screen);
        }
        let [width, height] = screen.size_in_pixels;
        let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(stride) * u64::from(height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    bytes_per_row: Some(stride),
                    ..Default::default()
                },
            },
            texture.size(),
        );
        queue.submit(commands.into_iter().chain([encoder.finish()]));
        for id in &textures.free {
            renderer.free_texture(id);
        }
        let slice = staging.slice(..);
        slice.map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let mut pixels = RgbaImage::new(width, height);
        {
            let src = slice.get_mapped_range().unwrap();
            let rows = pixels.chunks_exact_mut(width as usize * 4);
            for (dst, row) in rows.zip(src.chunks_exact(stride as usize)) {
                dst.copy_from_slice(&row[..dst.len()]);
            }
        }
        staging.unmap();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Capture {
            staged,
            image: pixels,
        }
    }
}
