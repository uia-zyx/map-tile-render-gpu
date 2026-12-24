use crate::{
    geometry::Vertex,
    spatial_mask::{Coverage, MAX_MASKS},
    tile::SIZE,
};
use anyhow::{anyhow, Result};
use image::{codecs::png::PngEncoder, ColorType, ImageEncoder};

const SHADER: &str = r#"
@group(0) @binding(0) var mask_texture: texture_2d_array<f32>;
struct Output {
 @builtin(position) position:vec4<f32>,
 @location(0) color:vec4<f32>,
 @location(1) inside:vec4<f32>,
 @location(2) @interpolate(flat) mask_id:u32,
};
@vertex fn vs_main(@location(0) pos:vec2<f32>,@location(1) color:vec4<f32>,
 @location(2) inside:vec4<f32>, @location(3) mask_id:u32)->Output {
 var o:Output;o.position=vec4<f32>(pos,0.,1.);o.color=vec4<f32>(color.rgb*color.a,color.a);
 let a=color.a*inside.a; o.inside=vec4<f32>(inside.rgb*a,a); o.mask_id=mask_id; return o;
}
@fragment fn fs_main(i:Output)->@location(0) vec4<f32>{
 if i.mask_id==0u {return i.color;}
 let xy=clamp(vec2<i32>(i.position.xy),vec2<i32>(0),vec2<i32>(255));
 let a=textureLoad(mask_texture,xy,i32(i.mask_id)-1,0).r;
 return mix(i.color,i.inside,a);
}
"#;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const STRIDE: u32 = SIZE * 4;
pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    target: wgpu::Texture,
    mask_texture: wgpu::Texture,
    mask_bind: wgpu::BindGroup,
    msaa: wgpu::Texture,
    readback: wgpu::Buffer,
    vertices: wgpu::Buffer,
    vertex_capacity: u64,
    pub adapter: wgpu::AdapterInfo,
}
/// WGPU reports CPU adapters and, for GL, may report an unknown device type.
/// Keep the strict hardware boundary: never promote a software or unknown
/// adapter to a physical GPU on the basis of its vendor name.
pub fn is_software(info: &wgpu::AdapterInfo) -> bool {
    if info.device_type == wgpu::DeviceType::Cpu {
        return true;
    }
    let description =
        format!("{} {} {}", info.name, info.driver, info.driver_info).to_ascii_lowercase();
    [
        "llvmpipe",
        "lavapipe",
        "softpipe",
        "swiftshader",
        "software rasterizer",
        "mesa offscreen",
        "microsoft basic render driver",
        "warp adapter",
    ]
    .iter()
    .any(|name| description.contains(name))
}
pub fn is_hardware(info: &wgpu::AdapterInfo) -> bool {
    !is_software(info)
        && matches!(
            info.device_type,
            wgpu::DeviceType::DiscreteGpu
                | wgpu::DeviceType::IntegratedGpu
                | wgpu::DeviceType::VirtualGpu
        )
}
pub fn hardware_required() -> Result<bool> {
    match std::env::var("MAP_REQUIRE_HARDWARE_GPU").as_deref() {
        Ok("1") => Ok(true),
        Ok("0") | Err(_) => Ok(false),
        _ => Err(anyhow!("MAP_REQUIRE_HARDWARE_GPU must be 0 or 1")),
    }
}
fn eligible(info: &wgpu::AdapterInfo, vendor: Option<u32>, strict: bool) -> bool {
    vendor.is_none_or(|v| info.vendor == v) && (!strict || is_hardware(info))
}
fn adapter_rank(info: &wgpu::AdapterInfo) -> (u8, bool) {
    // GPU type takes precedence; prefer Vulkan for equally ranked adapters.
    let rank = if is_software(info) {
        0
    } else {
        match info.device_type {
            wgpu::DeviceType::DiscreteGpu => 4,
            wgpu::DeviceType::IntegratedGpu => 3,
            wgpu::DeviceType::VirtualGpu => 2,
            _ => 1,
        }
    };
    (rank, info.backend == wgpu::Backend::Vulkan)
}
fn adapter_description(info: &wgpu::AdapterInfo) -> String {
    format!("{:?} vendor=0x{:04x} device=0x{:04x} type={:?} name={:?} driver={:?} driver_info={:?} software={} hardware_confirmed={}",
        info.backend, info.vendor, info.device, info.device_type, info.name,
        info.driver, info.driver_info, is_software(info), is_hardware(info))
}

#[cfg(target_os = "linux")]
fn linux_diagnostics() {
    use std::{fs, path::Path};
    let names = |dir: &str, prefix: &str, suffix: &str| {
        let mut found: Vec<_> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.starts_with(prefix) && name.ends_with(suffix))
            .collect();
        found.sort();
        found.truncate(32);
        found
    };
    let wsl = fs::read_to_string("/proc/sys/kernel/osrelease")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .contains("microsoft");
    let dxg = Path::new("/dev/dxg").exists();
    let drm = names("/dev/dri", "renderD", "");
    let nvidia = Path::new("/dev/nvidiactl").exists();
    tracing::info!(
        wsl,
        dxg,
        nvidia,
        ?drm,
        "GPU device exposure (not proof of graphics support)"
    );
    for dir in [
        "/etc/vulkan/icd.d",
        "/usr/local/share/vulkan/icd.d",
        "/usr/share/vulkan/icd.d",
    ] {
        tracing::info!(dir, manifests=?names(dir, "", ".json"), "Vulkan ICD discovery");
    }
    // Never force an ICD or hide a host-provided override. A manifest is
    // not proof that the driver library or a hardware adapter is available.
    for variable in ["VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_ADD_DRIVER_FILES"] {
        if let Some(value) = std::env::var_os(variable) {
            tracing::info!(variable, paths=?value, "Vulkan loader override is set");
        }
    }
    if wsl || dxg {
        tracing::info!("WSL2/Docker Desktop: CUDA or nvidia-smi visibility is not evidence of Vulkan/OpenGL graphics exposure. Inspect the actual WGPU adapters (--gpu-info), Vulkan (--vulkan-info), and WSLg GLX (--gl-info). WSLg Mesa D3D12 can report a Microsoft/unknown PCI vendor and an unknown device type despite accelerated GLX; the renderer never substitutes a vendor ID or accepts unknown hardware in strict mode.");
    }
}

impl Gpu {
    pub async fn new() -> Result<Self> {
        let backends = match std::env::var("MAP_GPU_BACKEND").as_deref() {
            Ok("vulkan") => wgpu::Backends::VULKAN,
            Ok("gl") => wgpu::Backends::GL,
            Ok("auto") | Err(_) => wgpu::Backends::VULKAN | wgpu::Backends::GL,
            Ok(_) => return Err(anyhow!("MAP_GPU_BACKEND must be auto, vulkan or gl")),
        };
        let vendor = match std::env::var("MAP_GPU_VENDOR").as_deref() {
            Ok("nvidia") => Some(0x10de),
            Ok("amd") => Some(0x1002),
            Ok("intel") => Some(0x8086),
            Ok("any") | Err(_) => None,
            Ok(_) => return Err(anyhow!("MAP_GPU_VENDOR must be any, nvidia, amd or intel")),
        };
        let strict = hardware_required()?;
        #[cfg(target_os = "linux")]
        linux_diagnostics();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });
        let mut adapters: Vec<_> = instance
            .enumerate_adapters(backends)
            .into_iter()
            .map(|adapter| {
                let info = adapter.get_info();
                (adapter, info)
            })
            .collect();
        tracing::info!(?backends, vendor=?vendor.map(|id| format!("0x{id:04x}")), strict, count=adapters.len(), "WGPU adapter discovery");
        for (_, info) in &adapters {
            tracing::info!(adapter=%adapter_description(info), eligible=eligible(info, vendor, strict), "WGPU adapter");
        }
        let discovered = adapters
            .iter()
            .map(|(_, info)| adapter_description(info))
            .collect::<Vec<_>>()
            .join("; ");
        adapters.retain(|(_, info)| eligible(info, vendor, strict));
        adapters.sort_by_key(|(_, info)| std::cmp::Reverse(adapter_rank(info)));
        if adapters.is_empty() {
            return Err(anyhow!(
                "no eligible GPU adapter (requested vendor {:?}, backends {:?}, hardware required={}); discovered: {}. Check device exposure, host driver and Vulkan ICD with --gpu-info / --vulkan-info; on Docker Desktop WSL2 compute visibility does not guarantee graphics support. Software/unknown adapters cannot satisfy strict hardware mode.",
                vendor.map(|id| format!("0x{id:04x}")), backends, strict,
                if discovered.is_empty() { "none" } else { &discovered }
            ));
        }
        let mut errors = Vec::new();
        // A device can enumerate but fail usable device/pipeline creation.
        // Try only eligible adapters; never change vendor/backend/strictness.
        for (adapter, info) in adapters {
            match Self::from_adapter(adapter, info.clone()).await {
                Ok(gpu) => {
                    tracing::info!(adapter=%adapter_description(&info), "selected WGPU adapter");
                    return Ok(gpu);
                }
                Err(error) => {
                    tracing::warn!(adapter=%adapter_description(&info), %error, "WGPU adapter initialization failed");
                    errors.push(format!("{}: {error:#}", adapter_description(&info)));
                }
            }
        }
        Err(anyhow!(
            "eligible GPU adapters failed initialization: {}",
            errors.join("; ")
        ))
    }

    async fn from_adapter(adapter: wgpu::Adapter, info: wgpu::AdapterInfo) -> Result<Self> {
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
                    attributes: &wgpu::vertex_attr_array![0=>Float32x2,1=>Float32x4,2=>Unorm8x4,3=>Uint32],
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
        let mask_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("spatial mask atlas"),
            size: wgpu::Extent3d {
                width: SIZE,
                height: SIZE,
                depth_or_array_layers: MAX_MASKS as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mask_view = mask_texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let mask_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("spatial mask atlas"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&mask_view),
            }],
        });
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
            mask_texture,
            mask_bind,
            msaa,
            readback,
            vertices,
            vertex_capacity,
            adapter: info,
        })
    }
    pub fn render(&mut self, vertices: &[Vertex]) -> Result<Vec<u8>> {
        self.render_masked(vertices, &[])
    }
    pub fn render_masked(&mut self, vertices: &[Vertex], masks: &[Coverage]) -> Result<Vec<u8>> {
        anyhow::ensure!(
            masks.len() <= MAX_MASKS
                && masks.iter().all(|m| m.len() == (SIZE * SIZE) as usize)
                && vertices.iter().all(|v| v.mask_id as usize <= masks.len()),
            "invalid spatial mask atlas"
        );
        for (i, mask) in masks.iter().enumerate() {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.mask_texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: i as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                mask,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SIZE),
                    rows_per_image: Some(SIZE),
                },
                wgpu::Extent3d {
                    width: SIZE,
                    height: SIZE,
                    depth_or_array_layers: 1,
                },
            );
        }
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
                pass.set_bind_group(0, &self.mask_bind, &[]);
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
    cpu_masked(vertices, &[])
}
pub fn cpu_masked(vertices: &[Vertex], masks: &[Coverage]) -> Vec<u8> {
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
        let mask = t[0]
            .mask_id
            .checked_sub(1)
            .and_then(|i| masks.get(i as usize));
        let inside = t[0].inside_color.map(|c| c as f32 / 255.);
        let inside_alpha = alpha * inside[3];
        let inside = [
            inside[0] * inside_alpha,
            inside[1] * inside_alpha,
            inside[2] * inside_alpha,
            inside_alpha,
        ];
        for y in mny..mxy {
            for x in mnx..mxx {
                let src = if let Some(mask) = mask {
                    let f = mask[y * SIZE as usize + x] as f32 / 255.;
                    std::array::from_fn(|i| src[i] + (inside[i] - src[i]) * f)
                } else {
                    src
                };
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
                            dst[j] = src[j] + dst[j] * (1. - src[3])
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
/// Four-bit coverage of a union of polygon triangles. This deliberately
/// skips already covered samples, saving work for overlapping building buffers.
pub fn mask_samples(vertices: &[Vertex]) -> Result<Vec<u8>> {
    let size = SIZE as usize;
    let mut out = vec![0u8; size * size];
    let mut full = 0usize;
    let mut work = 0u64;
    let edge = |a: [f32; 2], b: [f32; 2], p: [f32; 2]| {
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
    };
    let top_left = |a: [f32; 2], b: [f32; 2]| b[1] < a[1] || (a[1] == b[1] && b[0] > a[0]);
    let px = |v: &Vertex| {
        [
            (v.pos[0] + 1.) * SIZE as f32 / 2.,
            (1. - v.pos[1]) * SIZE as f32 / 2.,
        ]
    };
    for t in vertices.chunks_exact(3) {
        let a = px(&t[0]);
        let mut b = px(&t[1]);
        let mut c = px(&t[2]);
        let area = edge(a, b, c);
        if area.abs() < 1e-8 {
            continue;
        }
        if area < 0. {
            std::mem::swap(&mut b, &mut c);
        }
        let mnx = a[0].min(b[0]).min(c[0]).floor().clamp(0., SIZE as f32) as usize;
        let mxx = a[0].max(b[0]).max(c[0]).ceil().clamp(0., SIZE as f32) as usize;
        let mny = a[1].min(b[1]).min(c[1]).floor().clamp(0., SIZE as f32) as usize;
        let mxy = a[1].max(b[1]).max(c[1]).ceil().clamp(0., SIZE as f32) as usize;
        let test = |a, b, p| {
            let v = edge(a, b, p);
            v > 0. || (v == 0. && top_left(a, b))
        };
        work += (mxx - mnx) as u64 * (mxy - mny) as u64;
        anyhow::ensure!(
            work <= 64_000_000,
            "spatial mask pixel-work budget exceeded"
        );
        for y in mny..mxy {
            for x in mnx..mxx {
                let at = &mut out[y * size + x];
                if *at == 15 {
                    continue;
                }
                for (k, (dx, dy)) in [
                    (0.375, 0.125),
                    (0.875, 0.375),
                    (0.125, 0.625),
                    (0.625, 0.875),
                ]
                .into_iter()
                .enumerate()
                {
                    if *at & (1 << k) != 0 {
                        continue;
                    }
                    let p = [x as f32 + dx, y as f32 + dy];
                    if test(a, b, p) && test(b, c, p) && test(c, a, p) {
                        *at |= 1 << k;
                    }
                }
                if *at == 15 {
                    full += 1;
                }
            }
        }
        if full == size * size {
            break;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_alpha() {
        let v = |p| Vertex {
            pos: p,
            color: [0.8, 0.2, 0.1, 0.5],
            inside_color: [0; 4],
            mask_id: 0,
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

#[cfg(test)]
mod adapter_selection_tests {
    use super::*;
    fn adapter(
        name: &str,
        vendor: u32,
        kind: wgpu::DeviceType,
        backend: wgpu::Backend,
    ) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo {
            name: name.into(),
            vendor,
            device: 1,
            device_type: kind,
            driver: String::new(),
            driver_info: String::new(),
            backend,
        }
    }
    #[test]
    fn strict_vendor_and_hardware_are_independent_gates() {
        let nvidia = adapter(
            "NVIDIA",
            0x10de,
            wgpu::DeviceType::DiscreteGpu,
            wgpu::Backend::Vulkan,
        );
        let amd = adapter(
            "AMD",
            0x1002,
            wgpu::DeviceType::DiscreteGpu,
            wgpu::Backend::Vulkan,
        );
        let intel = adapter(
            "Intel",
            0x8086,
            wgpu::DeviceType::IntegratedGpu,
            wgpu::Backend::Vulkan,
        );
        for (info, id) in [(&nvidia, 0x10de), (&amd, 0x1002), (&intel, 0x8086)] {
            assert!(eligible(info, Some(id), true));
            assert!(eligible(info, None, true));
            assert!(!eligible(info, Some(0x9999), true));
        }
        let unknown = adapter("NVIDIA", 0x10de, wgpu::DeviceType::Other, wgpu::Backend::Gl);
        assert!(eligible(&unknown, Some(0x10de), false));
        assert!(!eligible(&unknown, Some(0x10de), true));
        assert!(!is_hardware(&unknown));
    }
    #[test]
    fn known_software_cannot_be_mistaken_for_hardware() {
        for name in [
            "llvmpipe",
            "lavapipe",
            "softpipe",
            "SwiftShader",
            "Microsoft Basic Render Driver",
        ] {
            let info = adapter(
                name,
                0x10de,
                wgpu::DeviceType::VirtualGpu,
                wgpu::Backend::Vulkan,
            );
            assert!(is_software(&info));
            assert!(!eligible(&info, Some(0x10de), true));
        }
        let cpu = adapter(
            "unrecognized CPU",
            0,
            wgpu::DeviceType::Cpu,
            wgpu::Backend::Vulkan,
        );
        assert!(is_software(&cpu));
        assert!(!eligible(&cpu, None, true));
        assert!(eligible(&cpu, None, false));
    }
    #[test]
    fn wslg_microsoft_vendor_and_d3d12_renderer_are_not_pci_proof() {
        // Microsoft's WSLg docs show this GL renderer string and unknown PCI
        // vendor/device. WGPU 24 infers an Other device and vendor=0.
        let info = adapter(
            "D3D12 (NVIDIA GeForce RTX 3050 Ti Laptop GPU)",
            0,
            wgpu::DeviceType::Other,
            wgpu::Backend::Gl,
        );
        assert!(!is_software(&info));
        assert!(!is_hardware(&info));
        assert!(!eligible(&info, Some(0x10de), true));
        assert!(!eligible(&info, Some(0x10de), false));
        assert!(!eligible(&info, None, true));
        assert!(eligible(&info, None, false));
        assert!(adapter_description(&info).contains("vendor=0x0000"));
    }
    #[test]
    fn hardware_rank_precedes_backend_and_vulkan_wins_ties() {
        let discrete = adapter("D", 1, wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Gl);
        let integrated = adapter(
            "I",
            2,
            wgpu::DeviceType::IntegratedGpu,
            wgpu::Backend::Vulkan,
        );
        let discrete_vk = adapter("D", 1, wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan);
        let cpu = adapter("llvmpipe", 1, wgpu::DeviceType::Cpu, wgpu::Backend::Vulkan);
        assert!(adapter_rank(&discrete_vk) > adapter_rank(&discrete));
        assert!(adapter_rank(&discrete) > adapter_rank(&integrated));
        assert!(adapter_rank(&integrated) > adapter_rank(&cpu));
    }
}
