//! wgpu drawing for the canvas (feature `gpu`). Uploads the [`Prim`]s and [`Label`]s a frame
//! realized ([`crate::canvas::Canvas::realize`]); owns no scene logic. Proven on Windows by the ADR 0004 spike.

use wgpu_text::glyph_brush::ab_glyph::FontArc;
use wgpu_text::glyph_brush::{HorizontalAlign, Layout, Section, Text};
use wgpu_text::{BrushBuilder, TextBrush};

use crate::canvas::{Camera, Label, Prim};

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    viewport: [f32; 2],
    offset: [f32; 2],
    scale: f32,
    _pad: [f32; 3],
}

const SHADER: &str = r#"
struct U { viewport: vec2<f32>, offset: vec2<f32>, scale: f32, p0: f32, p1: f32, p2: f32 };
@group(0) @binding(0) var<uniform> u: U;

struct I {
  @location(0) a: vec2<f32>,
  @location(1) b: vec2<f32>,
  @location(2) color: vec4<f32>,
  @location(3) size: f32,
  @location(4) kind: u32,
};
struct O {
  @builtin(position) pos: vec4<f32>,
  @location(0) local: vec2<f32>,
  @location(1) color: vec4<f32>,
  @location(2) @interpolate(flat) kind: u32,
  @location(3) @interpolate(flat) radius: f32,
  @location(4) @interpolate(flat) half: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32, inst: I) -> O {
  var corners = array<vec2<f32>, 6>(
    vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0),
    vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
  let c = corners[vi];
  var o: O;
  var px: vec2<f32>;
  if (inst.kind == 0u) {
    let center = inst.a * u.scale + u.offset;
    let r = inst.size + 1.5;
    px = center + c * r;
    o.local = c * r;
  } else if (inst.kind == 1u || inst.kind == 3u) {
    // Line (size = width) or arrowhead (a = base centre, b = tip, size = half-width).
    let p0 = inst.a * u.scale + u.offset;
    let p1 = inst.b * u.scale + u.offset;
    let d = p1 - p0;
    let len = max(length(d), 0.001);
    let n = vec2(-d.y, d.x) / len;
    let half = select(inst.size * 0.5, inst.size + 1.0, inst.kind == 3u);
    px = p0 + d * (c.x * 0.5 + 0.5) + n * c.y * half;
    o.local = c;
  } else if (inst.kind == 4u || inst.kind == 5u) {
    // A pill: `local` in px from its centre.
    let half = (inst.b - inst.a) * 0.5;
    px = (inst.a + inst.b) * 0.5 + c * half;
    o.local = c * half;
    o.half = half;
  } else {
    px = mix(inst.a, inst.b, c * 0.5 + 0.5);
    o.local = c;
  }
  let ndc = px / u.viewport * 2.0 - 1.0;
  o.pos = vec4(ndc.x, -ndc.y, 0.0, 1.0);
  o.color = inst.color;
  o.kind = inst.kind;
  o.radius = inst.size;
  return o;
}

@fragment
fn fs(i: O) -> @location(0) vec4<f32> {
  if (i.kind == 0u) {
    let d = length(i.local);
    let a = clamp(i.radius - d + 0.5, 0.0, 1.0);
    return vec4(i.color.rgb, i.color.a * a);
  }
  if (i.kind == 3u) {
    // Inside the triangle when |y| <= (1 - x) / 2 in the quad's (base -1 → tip +1) frame; the
    // quad is a pixel wider than the triangle for anti-aliasing.
    let w = (i.radius + 1.0) / i.radius;
    let edge = (1.0 - i.local.x) * 0.5 - abs(i.local.y) * w;
    let a = clamp(edge * i.radius + 0.5, 0.0, 1.0);
    return vec4(i.color.rgb, i.color.a * a);
  }
  if (i.kind == 4u || i.kind == 5u) {
    // Distance to the pill's edge; an outline keeps the band inside it.
    let r = i.half.y;
    let q = vec2(max(abs(i.local.x) - (i.half.x - r), 0.0), i.local.y);
    let d = length(q) - r;
    var a = clamp(0.5 - d, 0.0, 1.0);
    if (i.radius > 0.0) {
      a = a * clamp(d + i.radius + 0.5, 0.0, 1.0);
    }
    if (i.kind == 5u && fract((i.local.x + i.half.x) / 5.0) > 0.55) {
      a = 0.0;
    }
    return vec4(i.color.rgb, i.color.a * a);
  }
  return i.color;
}
"#;

/// A font for labels: the first readable system UI font, or `None` (labels are then skipped).
pub fn system_font() -> Option<Vec<u8>> {
    const CANDIDATES: &[&str] = &[
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
    ];
    CANDIDATES.iter().find_map(|p| std::fs::read(p).ok())
}

pub struct Gpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    capacity: usize,
    text: Option<TextBrush>,
    /// The size the text brush projects onto (the last viewport drawn).
    text_view: (u32, u32),
    /// `adapter | backend | format | present mode`.
    pub info: String,
}

/// Where a frame goes on the surface: `[x, y, width, height]` in surface pixels. The render
/// window draws the graph into the render lane of a window-sized surface (overlay mode, ADR
/// 0015); everything outside it is only cleared, for the page above to cover.
pub type Viewport = [u32; 4];

impl Gpu {
    pub fn new(
        instance: &wgpu::Instance,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
        font: Option<Vec<u8>>,
    ) -> Result<Self, String> {
        let adapter = pollster_block(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("adapter: {e}"))?;
        let (device, queue) =
            pollster_block(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(|e| format!("device: {e}"))?;
        let mut config = surface
            .get_default_config(&adapter, width.max(1), height.max(1))
            .ok_or("surface not supported by adapter")?;
        config.present_mode = wgpu::PresentMode::Fifo;
        // Colours are authored in sRGB (Nif Kit tokens); write them as-is.
        config.format = config.format.remove_srgb_suffix();
        surface.configure(&device, &config);
        let ai = adapter.get_info();
        let info = format!(
            "{} | {:?} | {:?} | {:?}",
            ai.name, ai.backend, config.format, config.present_mode
        );

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pw-render"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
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
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl)],
            ..Default::default()
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32, 4 => Uint32];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("prims"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Prim>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attrs,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let text = font.and_then(|bytes| {
            FontArc::try_from_vec(bytes).ok().map(|font| {
                BrushBuilder::using_font(font).build(
                    &device,
                    config.width,
                    config.height,
                    config.format,
                )
            })
        });
        let capacity = 1024;
        let instances = Self::instance_buffer(&device, capacity);
        let text_view = (config.width, config.height);
        Ok(Gpu {
            surface,
            device,
            queue,
            config,
            pipeline,
            uniforms,
            bind_group,
            instances,
            capacity,
            text,
            text_view,
            info,
        })
    }

    fn instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: (capacity * std::mem::size_of::<Prim>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    pub fn has_text(&self) -> bool {
        self.text.is_some()
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 && (width, height) != self.size() {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// Clear the whole surface to `clear` and draw `prims` and `labels` (viewport pixels) into
    /// `viewport`, clipped to the surface; `None` draws over the whole surface.
    pub fn draw(
        &mut self,
        prims: &[Prim],
        labels: &[Label],
        cam: Camera,
        clear: [f64; 3],
        viewport: Option<Viewport>,
    ) -> Result<(), String> {
        let (sw, sh) = self.size();
        let [vx, vy, vw, vh] = viewport.unwrap_or([0, 0, sw, sh]);
        let (vx, vy) = (vx.min(sw), vy.min(sh));
        let (vw, vh) = (vw.min(sw - vx), vh.min(sh - vy));
        if prims.len() > self.capacity {
            self.capacity = prims.len().next_power_of_two();
            self.instances = Self::instance_buffer(&self.device, self.capacity);
        }
        if !prims.is_empty() {
            self.queue
                .write_buffer(&self.instances, 0, bytemuck::cast_slice(prims));
        }
        let u = Uniforms {
            viewport: [vw.max(1) as f32, vh.max(1) as f32],
            offset: cam.offset,
            scale: cam.scale,
            _pad: [0.0; 3],
        };
        self.queue
            .write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
        if let Some(brush) = &mut self.text {
            if self.text_view != (vw, vh) && vw > 0 && vh > 0 {
                brush.resize_view(vw as f32, vh as f32, &self.queue);
                self.text_view = (vw, vh);
            }
            let sections: Vec<Section> = labels
                .iter()
                .map(|l| {
                    let layout = if l.centered {
                        Layout::default().h_align(HorizontalAlign::Center)
                    } else {
                        Layout::default()
                    };
                    Section::default()
                        .add_text(Text::new(&l.text).with_scale(l.size).with_color(l.color))
                        .with_screen_position((l.pos[0], l.pos[1]))
                        .with_layout(layout)
                })
                .collect();
            brush
                .queue(&self.device, &self.queue, &sections)
                .map_err(|e| format!("text: {e}"))?;
        }

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => f,
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => {
                self.surface.configure(&self.device, &self.config);
                f
            }
            wgpu::CurrentSurfaceTexture::Occluded | wgpu::CurrentSurfaceTexture::Timeout => {
                return Err("skipped: occluded or timed out".into());
            }
            _ => {
                self.surface.configure(&self.device, &self.config);
                return Err("skipped: surface outdated or lost; reconfigured".into());
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear[0],
                            g: clear[1],
                            b: clear[2],
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            if vw == 0 || vh == 0 {
                // Nothing to draw into: the clear is the whole frame.
                drop(pass);
                self.queue.submit([enc.finish()]);
                self.queue.present(frame);
                return Ok(());
            }
            pass.set_viewport(vx as f32, vy as f32, vw as f32, vh as f32, 0.0, 1.0);
            pass.set_scissor_rect(vx, vy, vw, vh);
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            pass.draw(0..6, 0..prims.len() as u32);
            if let Some(brush) = &self.text {
                brush.draw(&mut pass);
            }
        }
        self.queue.submit([enc.finish()]);
        self.queue.present(frame);
        Ok(())
    }
}

/// Minimal executor for wgpu's setup futures (they complete without a real reactor on native).
fn pollster_block<F: std::future::Future>(f: F) -> F::Output {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};
    struct Thread(std::thread::Thread);
    impl Wake for Thread {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Thread(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut f = std::pin::pin!(f);
    loop {
        match f.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::park(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SHADER;

    /// The shader parses and validates (it would otherwise fail only when the app creates its
    /// pipeline): circles, lines, overlay rects and arrowheads.
    #[test]
    fn the_shader_validates() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(SHADER).expect("WGSL parses");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("WGSL validates");
    }
}
