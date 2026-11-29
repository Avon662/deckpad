//! The wgpu side: a window surface (or an offscreen texture for `--shot`),
//! cleared each frame, with the GUI pass drawn on top. The output is written
//! through a non-sRGB view so blending happens in gamma space, as the GUI
//! pass expects.

use std::sync::Arc;

use deckpad::gui::text::CurveAtlas;
use winit::window::Window;

use crate::ui::frame::GuiFrame;
use crate::ui::pass::GuiPass;

const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Behind everything: black, like the screen itself.
const CLEAR: wgpu::Color = wgpu::Color::BLACK;

enum Output {
    Window {
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
    },
    Offscreen {
        texture: wgpu::Texture,
    },
}

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    output: Output,
    view_format: wgpu::TextureFormat,
    gui: GuiPass,
    size: (u32, u32),
}

async fn device(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            // The Deck has one GPU; elsewhere, don't wake a discrete one for a menu.
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: surface,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        })
        .await
        .map_err(|e| format!("no GPU adapter: {e}"))?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("deckpad"),
            required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                .using_resolution(adapter.limits()),
            ..Default::default()
        })
        .await
        .map_err(|e| format!("no GPU device: {e}"))?;
    Ok((adapter, device, queue))
}

impl Gpu {
    pub async fn window(window: Arc<Window>) -> Result<Gpu, String> {
        let size = window.inner_size();
        let (width, height) = (size.width.max(1), size.height.max(1));
        let instance = wgpu::Instance::new(
            wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(window.clone())),
        );
        let surface = instance
            .create_surface(window)
            .map_err(|e| format!("could not create surface: {e}"))?;
        let (adapter, device, queue) = device(&instance, Some(&surface)).await?;
        let mut config = surface
            .get_default_config(&adapter, width, height)
            .ok_or("surface not supported by adapter")?;
        let formats = surface.get_capabilities(&adapter).formats;
        // Prefer a non-sRGB format; otherwise write through a non-sRGB view of an sRGB one.
        config.format = formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(config.format);
        // Vsync: presenting blocks until the next refresh, so the menu draws
        // at the display's rate (60 Hz on the Deck) instead of as fast as the
        // GPU can go. Fifo is the one mode every surface supports.
        config.present_mode = wgpu::PresentMode::Fifo;
        let view_format = config.format.remove_srgb_suffix();
        if view_format != config.format {
            config.view_formats = vec![view_format];
        }
        surface.configure(&device, &config);
        let gui = GuiPass::new(&device, &queue, view_format);
        Ok(Gpu {
            device,
            queue,
            output: Output::Window { surface, config },
            view_format,
            gui,
            size: (width, height),
        })
    }

    pub async fn headless(width: u32, height: u32) -> Result<Gpu, String> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let (_, device, queue) = device(&instance, None).await?;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen output"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let gui = GuiPass::new(&device, &queue, OFFSCREEN_FORMAT);
        Ok(Gpu {
            device,
            queue,
            output: Output::Offscreen { texture },
            view_format: OFFSCREEN_FORMAT,
            gui,
            size: (width, height),
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let (width, height) = (width.max(1), height.max(1));
        self.size = (width, height);
        if let Output::Window { surface, config } = &mut self.output {
            config.width = width;
            config.height = height;
            surface.configure(&self.device, config);
        }
    }

    /// Draws one frame. Returns false, without drawing, when the window
    /// can't present right now (hidden, minimised): then nothing waits for
    /// vsync, so the caller should pause instead of spinning.
    pub fn render(&mut self, frame: &GuiFrame, atlas: &CurveAtlas) -> Result<bool, String> {
        let (surface_texture, reconfigure) = match &self.output {
            Output::Window { surface, config } => match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(t) => (Some(t), false),
                wgpu::CurrentSurfaceTexture::Suboptimal(t) => (Some(t), true),
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                    return Ok(false);
                }
                wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                    surface.configure(&self.device, config);
                    return Ok(false);
                }
                wgpu::CurrentSurfaceTexture::Validation => {
                    return Err("validation error acquiring the surface texture".into());
                }
            },
            Output::Offscreen { .. } => (None, false),
        };
        let view = match (&surface_texture, &self.output) {
            (Some(t), _) => t.texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(self.view_format),
                ..Default::default()
            }),
            (None, Output::Offscreen { texture }) => texture.create_view(&Default::default()),
            (None, Output::Window { .. }) => unreachable!(),
        };

        self.gui.upload_glyphs(&self.device, &self.queue, atlas);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(CLEAR),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        let (width, height) = self.size;
        self.gui.record(
            &self.device,
            &self.queue,
            &mut encoder,
            &view,
            width,
            height,
            frame,
        );
        self.queue.submit([encoder.finish()]);

        if let Some(t) = surface_texture {
            self.queue.present(t);
        }
        if reconfigure && let Output::Window { surface, config } = &self.output {
            surface.configure(&self.device, config);
        }
        Ok(true)
    }

    /// The offscreen frame as RGBA8 rows from the top. `None` for a window.
    pub fn read_pixels(&self) -> Option<Vec<u8>> {
        let Output::Offscreen { texture } = &self.output else {
            return None;
        };
        let (width, height) = self.size;
        let row = width * 4;
        let padded =
            row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.expect("readback map failed"));
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("readback poll failed");
        let data = buffer.slice(..).get_mapped_range().expect("readback range");
        let mut pixels = Vec::with_capacity((row * height) as usize);
        for y in 0..height {
            let start = (y * padded) as usize;
            pixels.extend_from_slice(&data[start..start + row as usize]);
        }
        Some(pixels)
    }
}
