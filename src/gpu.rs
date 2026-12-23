use crate::{geometry::Vertex, tile::SIZE};
use anyhow::{anyhow, Result};
use image::{codecs::png::PngEncoder, ColorType, ImageEncoder};

const SHADER: &str = r#"
struct Output { @builtin(position) position:vec4<f32>, @location(0) color:vec4<f32> };
@vertex fn vs_main(@location(0) pos:vec2<f32>,@location(1) color:vec4<f32>)->Output {
 var o:Output;o.position=vec4<f32>(pos,0.,1.);o.color=vec4<f32>(color.rgb*color.a,color.a);return o;
}
@fragment fn fs_main(i:Output)->@location(0) vec4<f32>{return i.color;}
"#;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const STRIDE: u32 = SIZE * 4;
pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    target: wgpu::Texture,
    msaa: wgpu::Texture,
    readback: wgpu::Buffer,
    vertices: wgpu::Buffer,
    vertex_capacity: u64,
    pub adapter: wgpu::AdapterInfo,
}
impl Gpu {
    pub async fn new() -> Result<Self> {
        let backends = match std::env::var("MAP_GPU_BACKEND").as_deref() {
            Ok("vulkan") => wgpu::Backends::VULKAN,
            Ok("gl") => wgpu::Backends::GL,
            Ok("auto") | Err(_) => wgpu::Backends::VULKAN | wgpu::Backends::GL,
            Ok(_) => return Err(anyhow!("MAP_GPU_BACKEND must be auto, vulkan or gl")),
        };
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
            })
            .await
            .ok_or_else(|| anyhow!("no compatible GPU adapter"))?;
        let info = adapter.get_info();
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("tile renderer"),
                    required_features: wgpu::Features::empty(),
                    required_limits: wgpu::Limits::downlevel_defaults(),
                    memory_hints: wgpu::MemoryHints::Performance,
                },
                None,
            )
            .await?;
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vector tile"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vector tile"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0=>Float32x2,1=>Float32x4],
                }],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: 4,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        let texture = |label, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: SIZE,
                    height: SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage,
                view_formats: &[],
            })
        };
        let target = texture(
            "tile",
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let msaa = texture("tile MSAA", 4, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("RGBA readback"),
            size: (STRIDE * SIZE) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let vertex_capacity = 65536;
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("reused vertex buffer"),
            size: vertex_capacity,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if let Some(err) = device.pop_error_scope().await {
            return Err(anyhow!("GPU pipeline validation: {err}"));
        }
        Ok(Self {
            device,
            queue,
            pipeline,
            target,
            msaa,
            readback,
            vertices,
            vertex_capacity,
            adapter: info,
        })
    }
    pub fn render(&mut self, vertices: &[Vertex]) -> Result<Vec<u8>> {
        let data = bytemuck::cast_slice::<Vertex, u8>(vertices);
        if !data.is_empty() {
            let size = data.len() as u64;
            if size > self.vertex_capacity {
                self.vertex_capacity = size.next_power_of_two();
                self.vertices = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("reused vertex buffer"),
                    size: self.vertex_capacity,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            self.queue.write_buffer(&self.vertices, 0, data);
        }
        let target = self.target.create_view(&Default::default());
        let msaa = self.msaa.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("4x antialias tile"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &msaa,
                    resolve_target: Some(&target),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            if !vertices.is_empty() {
                pass.set_pipeline(&self.pipeline);
                pass.set_vertex_buffer(0, self.vertices.slice(..data.len() as u64));
                pass.draw(0..vertices.len() as u32, 0..1);
            }
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(STRIDE),
                    rows_per_image: Some(SIZE),
                },
            },
            wgpu::Extent3d {
                width: SIZE,
                height: SIZE,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(enc.finish()));
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let slice = self.readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|_| anyhow!("GPU readback channel closed"))??;
        let mut rgba = slice.get_mapped_range().to_vec();
        self.readback.unmap();
        unpremultiply(&mut rgba);
        Ok(rgba)
    }
}
pub fn unpremultiply(rgba: &mut [u8]) {
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = (((*c as u32) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}
pub fn png(rgba: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out).write_image(rgba, SIZE, SIZE, ColorType::Rgba8.into())?;
    Ok(out)
}
// Independent CPU rasterizer using four samples per pixel and premultiplied source-over.
// Top-left edge rule avoids dark seams between triangles in one polygon.
pub fn cpu(vertices: &[Vertex]) -> Vec<u8> {
    let mut image = vec![[0f32; 4]; SIZE as usize * SIZE as usize * 4];
    let edge = |a: [f32; 2], b: [f32; 2], p: [f32; 2]| {
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
    };
    let top_left = |a: [f32; 2], b: [f32; 2]| b[1] < a[1] || (a[1] == b[1] && b[0] > a[0]);
    for t in vertices.chunks_exact(3) {
        let px = |v: &Vertex| {
            [
                (v.pos[0] + 1.) * SIZE as f32 / 2.,
                (1. - v.pos[1]) * SIZE as f32 / 2.,
            ]
        };
        let a = px(&t[0]);
        let mut b = px(&t[1]);
        let mut c = px(&t[2]);
        let area = edge(a, b, c);
        if area.abs() < 1e-8 {
            continue;
        }
        if area < 0. {
            std::mem::swap(&mut b, &mut c)
        }
        let mnx = a[0].min(b[0]).min(c[0]).floor().clamp(0., SIZE as f32) as usize;
        let mxx = a[0].max(b[0]).max(c[0]).ceil().clamp(0., SIZE as f32) as usize;
        let mny = a[1].min(b[1]).min(c[1]).floor().clamp(0., SIZE as f32) as usize;
        let mxy = a[1].max(b[1]).max(c[1]).ceil().clamp(0., SIZE as f32) as usize;
        let test = |a, b, p| {
            let e = edge(a, b, p);
            e > 0. || (e == 0. && top_left(a, b))
        };
        let alpha = t[0].color[3];
        let src = [
            t[0].color[0] * alpha,
            t[0].color[1] * alpha,
            t[0].color[2] * alpha,
            alpha,
        ];
        for y in mny..mxy {
            for x in mnx..mxx {
                for (k, (dx, dy)) in [
                    (0.375, 0.125),
                    (0.875, 0.375),
                    (0.125, 0.625),
                    (0.625, 0.875),
                ]
                .into_iter()
                .enumerate()
                {
                    let p = [x as f32 + dx, y as f32 + dy];
                    if test(a, b, p) && test(b, c, p) && test(c, a, p) {
                        let dst = &mut image[(y * SIZE as usize + x) * 4 + k];
                        for j in 0..4 {
                            dst[j] = src[j] + dst[j] * (1. - alpha)
                        }
                    }
                }
            }
        }
    }
    let mut rgba = Vec::with_capacity(SIZE as usize * SIZE as usize * 4);
    for samples in image.chunks_exact(4) {
        for i in 0..4 {
            let x = samples.iter().map(|p| p[i]).sum::<f32>() * 0.25;
            rgba.push((x.clamp(0., 1.) * 255.).round() as u8)
        }
    }
    unpremultiply(&mut rgba);
    rgba
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_alpha() {
        let v = |p| Vertex {
            pos: p,
            color: [0.8, 0.2, 0.1, 0.5],
        };
        let mesh = [
            v([-1., -1.]),
            v([1., -1.]),
            v([-1., 1.]),
            v([1., -1.]),
            v([1., 1.]),
            v([-1., 1.]),
        ];
        let pixels = cpu(&mesh);
        assert!(pixels
            .chunks_exact(4)
            .all(|p| p[3] == 128 && p[0] >= 202 && p[0] <= 205));
    }
}
