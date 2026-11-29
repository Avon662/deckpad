//! Loads the output and blends GUI triangles and distance-field shapes on
//! top with premultiplied alpha, in gamma space, in submission order. When HDR output exists, the GUI is scaled to
//! paper white here.

use deckpad::gui::text::{ATLAS_WIDTH, CurveAtlas};

use crate::ui::frame::{GuiBatch, GuiFrame, GuiShape, GuiTextureId, GuiVertex};

pub(crate) struct GuiPass {
    pipeline: wgpu::RenderPipeline,
    shape_pipeline: wgpu::RenderPipeline,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    textures: Vec<wgpu::BindGroup>,
    screen_buffer: wgpu::Buffer,
    screen_bind_group: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    shapes: wgpu::Buffer,
    glyph_layout: wgpu::BindGroupLayout,
    glyph_bind_group: wgpu::BindGroup,
    /// Version of the uploaded curve atlas; `None` until the first upload.
    glyph_version: Option<u64>,
}

/// Creates a texture `ATLAS_WIDTH` wide holding `texels`, padded to whole rows.
fn atlas_texture<T: bytemuck::Pod + Default>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    texels: &[T],
) -> wgpu::TextureView {
    let rows = (texels.len() as u32).div_ceil(ATLAS_WIDTH).max(1);
    let mut data = texels.to_vec();
    data.resize((rows * ATLAS_WIDTH) as usize, T::default());
    let size = wgpu::Extent3d {
        width: ATLAS_WIDTH,
        height: rows,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("glyph curves"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let texel_bytes = std::mem::size_of::<T>() as u32;
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&data),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(ATLAS_WIDTH * texel_bytes),
            rows_per_image: Some(rows),
        },
        size,
    );
    texture.create_view(&Default::default())
}

fn glyph_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    atlas: &CurveAtlas,
) -> wgpu::BindGroup {
    let curves = atlas_texture(
        device,
        queue,
        wgpu::TextureFormat::Rgba32Float,
        &atlas.curves,
    );
    let bands = atlas_texture(device, queue, wgpu::TextureFormat::Rg32Uint, &atlas.bands);
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("glyph curves"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&curves),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&bands),
            },
        ],
    })
}

fn grow(device: &wgpu::Device, buffer: &mut wgpu::Buffer, needed: u64, usage: wgpu::BufferUsages) {
    if buffer.size() < needed {
        *buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gui geometry"),
            size: needed.next_power_of_two(),
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
    }
}

impl GuiPass {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output_format: wgpu::TextureFormat,
    ) -> GuiPass {
        let shader = device.create_shader_module(wgpu::include_wgsl!("../shaders/gui.wgsl"));
        let screen_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gui screen"),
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
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gui texture"),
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
            label: Some("gui"),
            bind_group_layouts: &[Some(&screen_layout), Some(&texture_layout)],
            ..Default::default()
        });
        let blend = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gui"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(GuiVertex::LAYOUT)],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: output_format,
                    blend: Some(wgpu::BlendState {
                        color: blend,
                        alpha: blend,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let shape_shader =
            device.create_shader_module(wgpu::include_wgsl!("../shaders/gui_shape.wgsl"));
        let atlas_entry = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let glyph_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glyph curves"),
            entries: &[
                atlas_entry(0, wgpu::TextureSampleType::Float { filterable: false }),
                atlas_entry(1, wgpu::TextureSampleType::Uint),
            ],
        });
        let shape_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gui shapes"),
            bind_group_layouts: &[Some(&screen_layout), Some(&glyph_layout)],
            ..Default::default()
        });
        let shape_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gui shapes"),
            layout: Some(&shape_layout),
            vertex: wgpu::VertexState {
                module: &shape_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(GuiShape::LAYOUT)],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shape_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: output_format,
                    blend: Some(wgpu::BlendState {
                        color: blend,
                        alpha: blend,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let screen_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gui screen"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let screen_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gui screen"),
            layout: &screen_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: screen_buffer.as_entire_binding(),
            }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gui"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let empty = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gui geometry"),
                size: 4096,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let mut pass = GuiPass {
            pipeline,
            shape_pipeline,
            texture_layout,
            sampler,
            textures: Vec::new(),
            screen_buffer,
            screen_bind_group,
            vertices: empty(wgpu::BufferUsages::VERTEX),
            indices: empty(wgpu::BufferUsages::INDEX),
            shapes: empty(wgpu::BufferUsages::VERTEX),
            glyph_bind_group: glyph_bind_group(
                device,
                queue,
                &glyph_layout,
                &CurveAtlas::default(),
            ),
            glyph_layout,
            glyph_version: None,
        };
        let white = pass.add_texture(device, queue, 1, 1, &[255; 4]);
        debug_assert_eq!(white, GuiTextureId::WHITE);
        pass
    }

    /// `rgba` is premultiplied, gamma-encoded, `width * height * 4` bytes.
    pub fn add_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> GuiTextureId {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gui texture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // Not sRGB: sampled values stay gamma-encoded to match the blend space.
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            size,
        );
        let view = texture.create_view(&Default::default());
        self.textures
            .push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gui texture"),
                layout: &self.texture_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            }));
        GuiTextureId(self.textures.len() as u32 - 1)
    }

    /// Uploads the glyph curve atlas if it changed since the last upload.
    pub fn upload_glyphs(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        atlas: &CurveAtlas,
    ) {
        if self.glyph_version != Some(atlas.version) {
            self.glyph_bind_group = glyph_bind_group(device, queue, &self.glyph_layout, atlas);
            self.glyph_version = Some(atlas.version);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        width: u32,
        height: u32,
        gui: &GuiFrame,
    ) {
        if gui.draws.is_empty() {
            return;
        }
        let vertex_bytes: &[u8] = bytemuck::cast_slice(&gui.vertices);
        let index_bytes: &[u8] = bytemuck::cast_slice(&gui.indices);
        grow(
            device,
            &mut self.vertices,
            vertex_bytes.len() as u64,
            wgpu::BufferUsages::VERTEX,
        );
        let shape_bytes: &[u8] = bytemuck::cast_slice(&gui.shapes);
        grow(
            device,
            &mut self.indices,
            index_bytes.len() as u64,
            wgpu::BufferUsages::INDEX,
        );
        grow(
            device,
            &mut self.shapes,
            shape_bytes.len() as u64,
            wgpu::BufferUsages::VERTEX,
        );
        queue.write_buffer(&self.vertices, 0, vertex_bytes);
        queue.write_buffer(&self.indices, 0, index_bytes);
        queue.write_buffer(&self.shapes, 0, shape_bytes);
        queue.write_buffer(
            &self.screen_buffer,
            0,
            bytemuck::cast_slice(&[width as f32, height as f32, 0.0, 0.0]),
        );

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("gui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_bind_group(0, &self.screen_bind_group, &[]);
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        // Both pipelines bind their geometry at slot 0; rebind on each switch.
        let mut bound_shapes = None;
        for draw in &gui.draws {
            let x = draw.clip.x.min(width);
            let y = draw.clip.y.min(height);
            let w = draw.clip.width.min(width - x);
            let h = draw.clip.height.min(height - y);
            if w == 0 || h == 0 {
                continue;
            }
            pass.set_scissor_rect(x, y, w, h);
            match &draw.batch {
                GuiBatch::Triangles { texture, indices } => {
                    if bound_shapes != Some(false) {
                        pass.set_pipeline(&self.pipeline);
                        pass.set_vertex_buffer(0, self.vertices.slice(..));
                        bound_shapes = Some(false);
                    }
                    pass.set_bind_group(1, &self.textures[texture.0 as usize], &[]);
                    pass.draw_indexed(indices.clone(), 0, 0..1);
                }
                GuiBatch::Shapes { instances } => {
                    if bound_shapes != Some(true) {
                        pass.set_pipeline(&self.shape_pipeline);
                        pass.set_vertex_buffer(0, self.shapes.slice(..));
                        pass.set_bind_group(1, &self.glyph_bind_group, &[]);
                        bound_shapes = Some(true);
                    }
                    pass.draw(0..6, instances.clone());
                }
            }
        }
    }
}
