//! The blur behind backdrops (`gpui::Backdrop`, from `Style::backdrop`).
//!
//! When a frame reaches a batch of backdrops, the render pass ends, what was
//! drawn so far is copied out of the target, and that copy is blurred with
//! the dual Kawase filter (`shaders_blur.wgsl`) into a chain of textures, each
//! half the size of the one before. The pass then starts again and each
//! backdrop is drawn from the half-size result (`shaders_backdrop.wgsl`).

/// The most steps down the chain: a sixty-fourth of the frame's size.
const MAX_LEVELS: usize = 6;

/// How many steps down and up give a blur of about `sigma` device pixels.
/// Each step roughly doubles the spread; one alone spreads about two.
pub(crate) fn levels_for(sigma: f32) -> usize {
    if sigma <= 0. {
        return 0;
    }
    ((sigma / 1.25).max(1.).log2().round() as usize).clamp(1, MAX_LEVELS)
}

struct Level {
    view: wgpu::TextureView,
    /// Samples this level.
    group: wgpu::BindGroup,
}

/// The copy of the frame and the textures it is blurred through, made for
/// one size of frame.
struct Targets {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    copy: wgpu::Texture,
    copy_group: wgpu::BindGroup,
    levels: Vec<Level>,
}

pub(crate) struct BackdropBlur {
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    targets: Option<Targets>,
}

impl BackdropBlur {
    /// `texture_layout` binds a texture and a filtering sampler, as the
    /// sprites' does; the blur reads each level through it.
    pub(crate) fn new(
        device: &wgpu::Device,
        texture_layout: &wgpu::BindGroupLayout,
        format: wgpu::TextureFormat,
    ) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpui_blur_shaders"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders_blur.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("blur_layout"),
            bind_group_layouts: &[Some(texture_layout)],
            immediate_size: 0,
        });
        let pipeline = |name: &str, fs_entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_blur"),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs_entry),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            down: pipeline("blur_down", "fs_blur_down"),
            up: pipeline("blur_up", "fs_blur_up"),
            format,
            targets: None,
        }
    }

    /// Copies what `frame` holds and blurs it by about `sigma` device
    /// pixels, recording the work in `encoder`. Returns the bind group that
    /// samples the result, at half the frame's size, or `None` when `frame`
    /// can't be copied or there's nothing to blur.
    pub(crate) fn blur(
        &mut self,
        device: &wgpu::Device,
        texture_layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        encoder: &mut wgpu::CommandEncoder,
        frame: &wgpu::Texture,
        sigma: f32,
    ) -> Option<&wgpu::BindGroup> {
        let levels = levels_for(sigma);
        if levels == 0
            || !frame.usage().contains(wgpu::TextureUsages::COPY_SRC)
            || frame.format() != self.format
        {
            return None;
        }
        let (width, height) = (frame.width(), frame.height());
        let stale = self.targets.as_ref().is_none_or(|targets| {
            targets.width != width || targets.height != height || targets.format != self.format
        });
        if stale {
            self.targets = Some(Targets::new(
                device,
                texture_layout,
                sampler,
                self.format,
                width,
                height,
            ));
        }
        let targets = self.targets.as_ref()?;
        let levels = levels.min(targets.levels.len());

        encoder.copy_texture_to_texture(
            frame.as_image_copy(),
            targets.copy.as_image_copy(),
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        let step = |encoder: &mut wgpu::CommandEncoder,
                    pipeline: &wgpu::RenderPipeline,
                    source: &wgpu::BindGroup,
                    target: &wgpu::TextureView| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blur_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, source, &[]);
            pass.draw(0..3, 0..1);
        };

        // Down: the copy to the first level, then each level to the next.
        step(encoder, &self.down, &targets.copy_group, &targets.levels[0].view);
        for i in 1..levels {
            step(
                encoder,
                &self.down,
                &targets.levels[i - 1].group,
                &targets.levels[i].view,
            );
        }
        // Up: back to the first level, which is what backdrops sample.
        for i in (1..levels).rev() {
            step(
                encoder,
                &self.up,
                &targets.levels[i].group,
                &targets.levels[i - 1].view,
            );
        }
        Some(&targets.levels[0].group)
    }
}

impl Targets {
    fn new(
        device: &wgpu::Device,
        texture_layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let texture = |label: &str, width: u32, height: u32, usage: wgpu::TextureUsages| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let group = |view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blur_source"),
                layout: texture_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            })
        };

        let copy = texture(
            "backdrop_copy",
            width,
            height,
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let copy_group = group(&copy.create_view(&wgpu::TextureViewDescriptor::default()));
        let mut levels = Vec::new();
        let (mut w, mut h) = (width, height);
        while levels.len() < MAX_LEVELS && (w > 1 || h > 1) {
            w = (w / 2).max(1);
            h = (h / 2).max(1);
            let level = texture(
                "backdrop_blur",
                w,
                h,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            );
            let view = level.create_view(&wgpu::TextureViewDescriptor::default());
            levels.push(Level {
                group: group(&view),
                view,
            });
        }
        Self {
            width,
            height,
            format,
            copy,
            copy_group,
            levels,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::levels_for;

    #[test]
    fn wider_blurs_take_more_steps() {
        assert_eq!(levels_for(0.), 0);
        assert_eq!(levels_for(1.), 1);
        assert_eq!(levels_for(5.), 2);
        assert_eq!(levels_for(22.), 4);
        assert_eq!(levels_for(1000.), 6);
    }
}
