//! Shows a photo and applies the slider settings on the GPU.

use eframe::{
    egui::{PaintCallback, PaintCallbackInfo, Rect, Vec2, pos2, vec2},
    egui_wgpu::{
        Callback, CallbackResources, CallbackTrait, RenderState, RendererOptions, ScreenDescriptor,
        WgpuConfiguration,
    },
    wgpu,
};
use half::f16;
use rawler::imgop::matrix::pseudo_inverse;
use rayon::prelude::*;

use std::{
    sync::{
        Arc, LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use crate::{
    brush::{Raster, Strokes},
    color_editor::{MAX_EDITS, RANGE_VALUES, SHADER_TABLE, SHADER_VALUES},
    curve::{self, STEPS},
    denoise::{Image, Method},
    heal::{History, Pixels},
    histogram::Clipping,
    layers::{BACKGROUND, Layer, LayerId, MAX_COLORS, MAX_LAYERS, Shape, Stack},
    lens::{IDENTITY, KNOTS, Lens, Manual},
    local::{self, GAINS, Haze, Surroundings},
    lut::{LutName, Luts},
    picker::Area,
    preview::Large,
    profile::ToneCurve,
    raw::Photo,
    resize::{Picture, to_linear},
    theme,
    tools::{
        DENOISE, DISTORTION_OFF, FRINGES_OFF, GRAIN, LUT_STRENGTH, MANUAL_BLUE, MANUAL_DISTORTION,
        MANUAL_RED, SETTINGS, SHARPENING, UNEDITED, Values, shader_values,
    },
};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The shader gets linear light from this one, too.
const PREVIEW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Space for the settings in the shader.
const MAX_SETTINGS: usize = 88;
const _: () = assert!(SETTINGS.len() <= MAX_SETTINGS);
/// Orientation, visible part, background, frame, haze, what else there is to draw, the size of
/// the frame, and the curve of the camera.
const PLACE: usize = 36;
/// Where that size is in `Input::params`.
const FRAME_SIZE: usize = MAX_SETTINGS + 32;
/// Two matrices, whose rows are filled up to four values.
const MATRICES: usize = 24;
/// Those, and the table.
const LENS: usize = MATRICES + 4 * KNOTS;
/// Settings, mask, and what else there is to know about a layer.
const LAYER: usize = MAX_SETTINGS + 12;
/// All of that, the settings, the tone curves, the color edits, the haze, how many
/// layers there are, and the layers.
const PARAMS: usize =
    MAX_SETTINGS + PLACE + LENS + 4 * STEPS + SHADER_TABLE + GAINS + 4 + MAX_LAYERS * LAYER;
/// OpenGL allows no more, in bytes.
const _: () = assert!(PARAMS * 4 <= 16 << 10);
/// The tone curves, color edits and mask colors of the layers would be too much for that, so
/// they are in a texture with this many pixels per layer.
const TABLE_WIDTH: usize = STEPS + SHADER_TABLE / 4 + MASK_COLORS / 4;
/// The colors of a mask there.
const MASK_COLORS: usize = MAX_COLORS * RANGE_VALUES;
/// Long edge of the painted masks in pixels, which need one byte each. Brushes are soft,
/// so more would hardly be visible.
pub const MASK_SIZE: usize = 2048;
const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
const TABLE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
const _: () = assert!(SHADER_VALUES == 16 && SHADER_TABLE == MAX_EDITS * SHADER_VALUES);
const _: () = assert!(MAX_COLORS == 8 && RANGE_VALUES == 8);
/// Size of the small copy that is read back for the histogram. If it was much smaller, small
/// white areas would be mixed with what is around them. Its rows need no filling up, see
/// `row_bytes`.
const READBACK: [u32; 2] = [1024, 768];
const READBACK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// LUTs that stay in GPU memory. Pointing at one in the list already loads it.
const MAX_LUTS: usize = 12;
/// Rows uploaded at once, to keep the temporary buffers small.
const ROWS_PER_UPLOAD: usize = 512;
/// The same for the way back.
const ROWS_PER_DOWNLOAD: u32 = 512;
/// Exact enough for files with 16 bits.
const EXPORT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
/// A working graphics card is much faster.
const TIMEOUT: Duration = Duration::from_secs(60);

/// Size of the area whose average is the picked color. Its rows need no filling up.
pub const PICKED: [u32; 2] = [16, 16];
/// Size of the small copy for `Renderer::measure`. Its rows need no filling up either.
pub const MEASURED: [u32; 2] = [64, 48];

/// What to draw. The numbers are also in `develop.wgsl`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Output {
    Photo,
    /// Only the colors of this color edit of a layer, and the others in gray.
    Selection(LayerId, usize),
    /// The colors that the color edits of a layer get, as linear light.
    Picked(LayerId),
    /// The colors before the white balance of a layer, as linear light.
    Unbalanced(LayerId),
    /// The colors that masks of colors depend on, as linear light.
    MaskColors,
    /// The photo, with the mask of a layer in red, or what is not in it dark for a mask of
    /// colors.
    Mask(LayerId),
    /// Only what is brighter or darker than its surroundings, much more visible.
    Spots,
    /// The photo, with lost areas in blue and red.
    Clipping(Clipping),
}

impl Output {
    fn layer(self) -> LayerId {
        match self {
            Self::Photo | Self::MaskColors | Self::Spots | Self::Clipping(_) => BACKGROUND,
            Self::Selection(layer, _)
            | Self::Picked(layer)
            | Self::Unbalanced(layer)
            | Self::Mask(layer) => layer,
        }
    }
}

/// The places in the photo of the top left, top right and bottom left corner of what is drawn.
/// The first two values, from 0 to 1, still have to be divided by the third one. It is always 1
/// unless the perspective is corrected.
pub type Corners = [[f32; 3]; 3];

type NewPipeline = Box<dyn FnOnce() -> wgpu::RenderPipeline + Send>;

/// The same shader without and with layers. It is faster without. The other one takes a
/// moment to prepare, so that only happens once there are layers.
#[derive(Clone)]
struct Pipelines {
    plain: wgpu::RenderPipeline,
    layered: Arc<LazyLock<wgpu::RenderPipeline, NewPipeline>>,
}

impl Pipelines {
    fn get(&self, input: &Input) -> &wgpu::RenderPipeline {
        match input.tables.is_empty() {
            true => &self.plain,
            false => &self.layered,
        }
    }
}

/// What the shader needs to draw a photo.
struct Input {
    params: [f32; PARAMS],
    /// One row for each layer.
    tables: Vec<f32>,
    /// The painted ones.
    masks: wgpu::BindGroup,
    lut: wgpu::BindGroup,
}

/// Creates GPU photos; can be used from any thread.
#[derive(Clone)]
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    mask_layout: wgpu::BindGroupLayout,
    /// Used if there are no painted masks.
    no_masks: wgpu::BindGroup,
    luts: Arc<LutTextures>,
    sampler: wgpu::Sampler,
    develop: Pipelines,
    develop_small: Pipelines,
    develop_exact: Pipelines,
    downsample: wgpu::RenderPipeline,
    downsample_preview: wgpu::RenderPipeline,
}

impl Renderer {
    /// Without a window.
    pub fn headless(options: &WgpuConfiguration) -> Result<Self, String> {
        let create = async {
            let instance = options.wgpu_setup.new_instance().await;
            RenderState::create(options, &instance, None, RendererOptions::default()).await
        };
        match pollster::block_on(create) {
            Ok(state) => Ok(Self::new(&state)),
            Err(error) => Err(format!("The graphics card cannot be used: {error}")),
        }
    }

    pub fn new(state: &RenderState) -> Self {
        let device = &state.device;
        let shader = device.create_shader_module(wgpu::include_wgsl!("develop.wgsl"));
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let texture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("photo"),
            entries: &[
                entry(0, texture),
                entry(
                    1,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(
                    2,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(3, texture),
                entry(4, texture),
                entry(
                    5,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(6, texture),
                entry(7, texture),
            ],
        });
        let mask_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("masks"),
            entries: &[entry(
                0,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
            )],
        });
        let lut_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("LUT"),
            entries: &[entry(
                0,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D3,
                    multisampled: false,
                },
            )],
        });
        let pipeline_layout = |groups| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("photo"),
                bind_group_layouts: groups,
                push_constant_ranges: &[],
            })
        };
        let groups = [&layout, &mask_layout, &lut_layout];
        let develop_layout = pipeline_layout(&groups);
        let downsample_layout = pipeline_layout(&groups[..1]);
        let pipeline_device = device.clone();
        let pipeline =
            move |entry_point, format: wgpu::TextureFormat, layered: bool, dither: bool| {
                let layout = match entry_point {
                    "fs_develop" => &develop_layout,
                    _ => &downsample_layout,
                };
                pipeline_device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(entry_point),
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry_point),
                        compilation_options: wgpu::PipelineCompilationOptions {
                            constants: &[
                                ("LAYERED", f64::from(u8::from(layered))),
                                ("DITHER", f64::from(u8::from(dither))),
                            ],
                            ..Default::default()
                        },
                        targets: &[Some(format.into())],
                    }),
                    multiview: None,
                    cache: None,
                })
            };
        let has_8_bits = matches!(
            state.target_format.remove_srgb_suffix(),
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
        );
        let develop = |format, dither| {
            let pipeline = pipeline.clone();
            Pipelines {
                plain: pipeline("fs_develop", format, false, dither),
                layered: Arc::new(LazyLock::new(Box::new(move || {
                    pipeline("fs_develop", format, true, dither)
                }))),
            }
        };
        Self {
            // The shader applies the sRGB curve itself, as egui picks a target
            // format without one wherever it can.
            develop: develop(state.target_format, has_8_bits),
            // To be measured, or shown to others in a small size.
            develop_small: develop(READBACK_FORMAT, false),
            develop_exact: develop(EXPORT_FORMAT, false),
            downsample: pipeline("fs_downsample", FORMAT, false, false),
            downsample_preview: pipeline("fs_downsample", PREVIEW_FORMAT, false, false),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            layout,
            no_masks: mask_group(device, &mask_layout, &mask_texture(device, [1; 2], 1)),
            mask_layout,
            luts: Arc::new(LutTextures::new(device, &state.queue, lut_layout)),
            device: device.clone(),
            queue: state.queue.clone(),
        }
    }

    /// The LUTs that photos are developed with.
    pub fn luts(&self) -> &Luts {
        &self.luts.luts
    }

    /// Another number once photos with a LUT look different, as it was loaded or removed.
    pub fn lut_changes(&self) -> u64 {
        self.luts.loaded.load(Ordering::Relaxed) + self.luts.luts.changes()
    }

    /// `denoised` is the same as `view` until there is a version without noise.
    fn bind_group(
        &self,
        view: &wgpu::TextureView,
        denoised: &wgpu::TextureView,
        [guides, fine_guides, glow]: &[wgpu::TextureView; 3],
        settings: &Settings,
    ) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("photo"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: settings.params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(denoised),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(guides),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(
                        &settings.tables.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(fine_guides),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(glow),
                },
            ],
        })
    }

    pub fn upload(&self, photo: &Photo) -> Result<GpuPhoto, String> {
        let (width, height) = (photo.width as u32, photo.height as u32);
        let limit = self.device.limits().max_texture_dimension_2d;
        if width.max(height) > limit {
            return Err(format!(
                "This photo is {width}×{height}, but the graphics card only supports {limit} pixels per side."
            ));
        }

        let texture = self.upload_pixels(&photo.pixels, photo.width);
        let size = vec2(width as f32, height as f32);
        let curve = (photo.curve, photo.has_curve, photo.is_raw);
        let flips = photo.orientation.to_flips();
        let lens = photo.lens.clone();
        let light = Light {
            curve: photo.has_curve.then_some(photo.curve),
            corners: lens.as_ref().ok().and_then(|lens| lens.corners),
        };
        let around = light.measure([photo.width, photo.height], |i| photo.pixels[i]);
        let textures = (&texture, &around);
        Ok(GpuPhoto {
            kelvin: photo.kelvin,
            matrices: Arc::new(matrices(photo.to_camera)),
            ..self.finish(textures, flips, size, curve, lens, photo.can_denoise)
        })
    }

    /// Returns once the graphics card has done a tiny job, like the next picture of a window.
    #[cfg(test)]
    pub fn wait_for_nothing(&self) {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 1024,
            usage: wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.clear_buffer(&buffer, 0, None);
        let job = self.queue.submit([encoder.finish()]);
        let wait = wgpu::PollType::Wait {
            submission_index: Some(job),
            timeout: None,
        };
        self.device.poll(wait).unwrap();
    }

    /// Reads a photo back in its full size. Not for the thread of the user interface.
    pub fn download(&self, plane: &Plane) -> Result<Pixels, String> {
        let texture = plane.view.texture();
        let (width, height) = (texture.width(), texture.height());
        let bytes_per_row = (width * 8).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let mut colors = Vec::with_capacity(width as usize * height as usize);
        for first in (0..height).step_by(ROWS_PER_DOWNLOAD as usize) {
            let rows = ROWS_PER_DOWNLOAD.min(height - first);
            let size = wgpu::Extent3d {
                width,
                height: rows,
                depth_or_array_layers: 1,
            };
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("photo pixels"),
                size: u64::from(bytes_per_row) * u64::from(rows),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = self.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: first,
                        z: 0,
                    },
                    ..texture.as_image_copy()
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: None,
                    },
                },
                size,
            );
            self.queue.submit([encoder.finish()]);
            if !self.wait(&map(&buffer)) {
                return Err("The graphics card could not send back the photo".to_owned());
            }
            let bytes = buffer.get_mapped_range(..);
            let rows: Vec<&[u8]> = bytes.chunks_exact(bytes_per_row as usize).collect();
            colors.par_extend(rows.par_iter().flat_map_iter(|row| {
                row.chunks_exact(8)
                    .take(width as usize)
                    .map(|pixel| [0, 2, 4].map(|i| f16::from_le_bytes([pixel[i], pixel[i + 1]])))
            }));
        }
        Ok(Pixels {
            width: width as usize,
            height: height as usize,
            colors,
        })
    }

    /// Replaces parts of a photo: first column and row, width and height of each.
    pub fn replace(&self, plane: &Plane, pixels: &Pixels, areas: &[[usize; 4]]) {
        let texture = plane.view.texture();
        for [left, top, width, height] in areas {
            let mut bytes = Vec::with_capacity(width * height * 8);
            for y in *top..top + height {
                for [r, g, b] in &pixels.colors[y * pixels.width + left..][..*width] {
                    for value in [*r, *g, *b, f16::ONE] {
                        bytes.extend_from_slice(&value.to_le_bytes());
                    }
                }
            }
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    origin: wgpu::Origin3d {
                        x: *left as u32,
                        y: *top as u32,
                        z: 0,
                    },
                    ..texture.as_image_copy()
                },
                &bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(*width as u32 * 8),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: *width as u32,
                    height: *height as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.build_mipmaps(texture, &self.settings("unused settings"));
    }

    /// Lets the photo use what was measured again after replacing parts of it.
    pub fn use_surroundings(&self, photo: &mut GpuPhoto, around: &Surroundings) {
        photo.guides = self.upload_guides(around);
        photo.haze = around.haze;
        photo.white = around.white;
        let denoised = photo.denoised.as_ref().unwrap_or(&photo.plane);
        for target in [&mut photo.main, &mut photo.small] {
            target.bind_group = self.bind_group(
                &photo.plane.view,
                &denoised.view,
                &photo.guides,
                &target.settings,
            );
        }
        photo.changed();
    }

    /// For `add_denoised`. The original must have been uploaded before, so the
    /// graphics card supports the size.
    pub fn upload_denoised(&self, image: &Image) -> wgpu::TextureView {
        let texture = self.upload_pixels(&image.pixels, image.width);
        self.build_mipmaps(&texture, &self.settings("unused settings"));
        texture.create_view(&Default::default())
    }

    /// Lets the photo use its version without noise.
    pub fn add_denoised(&self, photo: &mut GpuPhoto, denoised: wgpu::TextureView, method: Method) {
        for target in [&mut photo.main, &mut photo.small] {
            target.bind_group = self.bind_group(
                &photo.plane.view,
                &denoised,
                &photo.guides,
                &target.settings,
            );
        }
        photo.denoised = Some(Plane::new(denoised));
        photo.denoised_with = Some(method);
        photo.changed();
    }

    /// Without the smaller copies.
    fn upload_pixels(&self, pixels: &[[f32; 3]], width: usize) -> wgpu::Texture {
        let height = pixels.len() / width;
        let texture = self.texture(width as u32, height as u32, FORMAT);
        for (i, rows) in pixels.chunks(width * ROWS_PER_UPLOAD).enumerate() {
            let bytes: Vec<[u8; 8]> = rows
                .par_iter()
                .map(|&[r, g, b]| {
                    let [r, g, b] = [r, g, b].map(|v| f16::from_f32(v).to_le_bytes());
                    let a = f16::ONE.to_le_bytes();
                    [r[0], r[1], g[0], g[1], b[0], b[1], a[0], a[1]]
                })
                .collect();
            let first = (i * ROWS_PER_UPLOAD) as u32;
            self.write_rows(&texture, first, bytes.as_flattened());
        }
        texture
    }

    fn settings(&self, label: &str) -> Settings {
        Settings {
            params: self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (PARAMS * 4) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            tables: self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: TABLE_WIDTH as u32,
                    height: MAX_LAYERS as u32,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TABLE_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            }),
        }
    }

    /// Prepares an upright preview, which is shown as if it had the `size` of
    /// the photo.
    pub fn upload_preview(&self, preview: &Large) -> GpuPhoto {
        let Large { image, curve, .. } = preview;
        let size = preview.size;
        let texture = self.texture(image.width(), image.height(), PREVIEW_FORMAT);
        self.write_rows(&texture, 0, image.as_raw());
        let size = vec2(size[0] as f32, size[1] as f32);
        let flips = (false, false, false);
        // The camera has usually corrected it.
        let lens = Err("Loading…");
        let pixels = [image.width() as usize, image.height() as usize];
        let light: [f32; 256] = std::array::from_fn(|value| to_linear(value as f32 / 255.0));
        let average = |[left, top]: [usize; 2], [right, bottom]: [usize; 2]| {
            let mut sum = [0.0; 3];
            for y in top..bottom {
                let row = &image.as_raw()[4 * y * pixels[0]..];
                for pixel in row[4 * left..4 * right].chunks_exact(4) {
                    for (sum, value) in sum.iter_mut().zip(pixel) {
                        *sum += light[usize::from(*value)];
                    }
                }
            }
            sum.map(|sum| curve.invert(sum / ((right - left) * (bottom - top)) as f32))
        };
        let around = local::measure(pixels, average, None);
        let textures = (&texture, &around);
        let photo = self.finish(
            textures,
            flips,
            size,
            (*curve, true, preview.is_raw),
            lens,
            Ok(()),
        );
        GpuPhoto {
            is_preview: true,
            ..photo
        }
    }

    /// Draws a small copy of the edited photo and sends it back from the GPU.
    /// The receiver gets whether that worked, after calls to `poll`.
    pub fn read_back(
        &self,
        photo: &GpuPhoto,
        corners: Corners,
        stack: &Stack,
    ) -> (Readback, mpsc::Receiver<bool>) {
        let place = InFrame::whole(READBACK);
        let input = photo.input(corners, place, stack, Output::Photo, photo.lut(stack));
        self.draw(
            photo,
            &self.develop_small,
            READBACK_FORMAT,
            READBACK,
            &input,
        )
    }

    /// The same for the whole photo without its crop, in this size.
    pub fn copy(
        &self,
        photo: &GpuPhoto,
        stack: &Stack,
        size: [u32; 2],
    ) -> (Readback, mpsc::Receiver<bool>) {
        let corners = [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]];
        let place = InFrame::whole(size);
        let input = photo.input(corners, place, stack, Output::Photo, photo.lut(stack));
        self.draw(photo, &self.develop_small, READBACK_FORMAT, size, &input)
    }

    /// Draws the photo in this size, and waits for its pixels: red, green, blue and alpha. Not
    /// for the thread of the user interface.
    pub fn picture(
        &self,
        photo: &GpuPhoto,
        corners: Corners,
        stack: &Stack,
        size: [u32; 2],
    ) -> Result<Vec<u8>, String> {
        self.picture_of(photo, corners, stack, size, Output::Photo)
    }

    /// The same for another output.
    pub fn picture_of(
        &self,
        photo: &GpuPhoto,
        corners: Corners,
        stack: &Stack,
        [width, height]: [u32; 2],
        output: Output,
    ) -> Result<Vec<u8>, String> {
        let size = [width, height];
        // Without a missing one, as in the app.
        let lut = photo.loaded_lut(stack).unwrap_or(None);
        let place = InFrame::whole(size);
        let input = photo.input(corners, place, stack, output, lut);
        let (readback, done) = self.draw(photo, &self.develop_small, READBACK_FORMAT, size, &input);
        if !self.wait(&done) {
            return Err("The graphics card could not develop the photo".to_owned());
        }
        let bytes = readback.0.get_mapped_range(..);
        let rows = bytes.chunks_exact(row_bytes(width, READBACK_FORMAT) as usize);
        let rows = rows.flat_map(|row| &row[..width as usize * 4]);
        Ok(rows.copied().collect())
    }

    /// The same for a small part of the photo, with exact colors.
    pub fn pick(&self, area: &Area) -> (Readback, mpsc::Receiver<bool>) {
        let place = InFrame::new(area.in_frame, PICKED);
        let lut = area.photo.lut(area.stack);
        let input = (area.photo).input(area.corners, place, area.stack, area.output, lut);
        self.draw(
            area.photo,
            &self.develop_exact,
            EXPORT_FORMAT,
            PICKED,
            &input,
        )
    }

    /// The same for the whole photo, after the light tools of the background and before all
    /// others.
    pub fn measure(
        &self,
        photo: &GpuPhoto,
        corners: Corners,
        stack: &Stack,
    ) -> (Readback, mpsc::Receiver<bool>) {
        let place = InFrame::whole(MEASURED);
        let input = photo.input(corners, place, stack, Output::Picked(BACKGROUND), None);
        self.draw(photo, &self.develop_exact, EXPORT_FORMAT, MEASURED, &input)
    }

    /// Develops a photo of this size in pixels, and waits for the result.
    /// `to_photo` finds the place in the photo for one in the result, which is from 0
    /// to 1, in the form of `Corners`. The grain is left out, see `Picture::add_grain`. Not for
    /// the thread of the user interface.
    pub fn export(
        &self,
        photo: &GpuPhoto,
        [width, height]: [u32; 2],
        to_photo: impl Fn(Vec2) -> [f32; 3],
        stack: &Stack,
    ) -> Result<Picture, String> {
        let lut = photo.loaded_lut(stack)?;
        let mut stack = stack.clone();
        stack.background[GRAIN] = 0.0;
        let mut pixels = Vec::with_capacity(width as usize * height as usize);
        for first in (0..height).step_by(ROWS_PER_DOWNLOAD as usize) {
            let rows = ROWS_PER_DOWNLOAD.min(height - first);
            let part = |y: u32| y as f32 / height as f32;
            let (top, bottom) = (part(first), part(first + rows));
            let corners = [vec2(0.0, top), vec2(1.0, top), vec2(0.0, bottom)].map(&to_photo);
            let in_frame = Rect::from_min_max(pos2(0.0, top), pos2(1.0, bottom));
            let (pipelines, size) = (&self.develop_exact, [width, rows]);
            let place = InFrame::new(in_frame, size);
            let input = photo.input(corners, place, &stack, Output::Photo, lut.clone());
            let (readback, done) = self.draw(photo, pipelines, EXPORT_FORMAT, size, &input);
            if !self.wait(&done) {
                return Err("The graphics card could not develop the photo".to_owned());
            }
            let bytes = readback.0.get_mapped_range(..);
            for row in bytes.chunks_exact(row_bytes(width, EXPORT_FORMAT) as usize) {
                pixels.extend(row.chunks_exact(16).take(width as usize).map(|pixel| {
                    [0, 4, 8].map(|i| {
                        let value = [pixel[i], pixel[i + 1], pixel[i + 2], pixel[i + 3]];
                        f32::from_ne_bytes(value)
                    })
                }));
            }
        }
        Ok(Picture {
            width: width as usize,
            height: height as usize,
            pixels,
        })
    }

    /// Whether something that was started before has worked.
    pub fn wait(&self, done: &mpsc::Receiver<bool>) -> bool {
        let start = Instant::now();
        // Waiting inside of wgpu could block the user interface.
        loop {
            self.poll();
            match done.recv_timeout(Duration::from_millis(1)) {
                Err(mpsc::RecvTimeoutError::Timeout) if start.elapsed() < TIMEOUT => {}
                result => return result == Ok(true),
            }
        }
    }

    /// Draws to a new texture, and copies that to a buffer. Its rows are filled up
    /// to `row_bytes`.
    fn draw(
        &self,
        photo: &GpuPhoto,
        pipelines: &Pipelines,
        format: wgpu::TextureFormat,
        [width, height]: [u32; 2],
        input: &Input,
    ) -> (Readback, mpsc::Receiver<bool>) {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("result"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        // Not those of the photo, which is about to be painted as well.
        let settings = self.settings("result settings");
        settings.write(&self.queue, input);
        let bytes_per_row = row_bytes(width, format);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("result pixels"),
            size: u64::from(bytes_per_row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let denoised = photo.denoised.as_ref().unwrap_or(&photo.plane);
        let views = [&photo.plane.view, &denoised.view];
        let bind_group = self.bind_group(views[0], views[1], &photo.guides, &settings);
        let view = target.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: Default::default(),
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipelines.get(input));
        pass.set_bind_group(0, &bind_group, &[]);
        pass.set_bind_group(1, &input.masks, &[]);
        pass.set_bind_group(2, &input.lut, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: None,
                },
            },
            size,
        );
        self.queue.submit([encoder.finish()]);

        let done = map(&buffer);
        (Readback(buffer), done)
    }

    /// Lets `read_back` and `export` make progress, without waiting for it.
    pub fn poll(&self) {
        // Errors only concern waiting.
        let _ = self.device.poll(wgpu::PollType::Poll);
    }

    fn texture(&self, width: u32, height: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("photo"),
            size,
            mip_level_count: size.max_mips(wgpu::TextureDimension::D2),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
    }

    fn write_rows(&self, texture: &wgpu::Texture, first: u32, bytes: &[u8]) {
        let pixel = if texture.format() == FORMAT { 8 } else { 4 };
        let bytes_per_row = texture.width() * pixel;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: first,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: texture.width(),
                height: bytes.len() as u32 / bytes_per_row,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([]);
    }

    /// `size` is the one before rotation. The curve comes with whether the camera
    /// has already applied it, and whether this is a RAW photo.
    fn finish(
        &self,
        (texture, around): (&wgpu::Texture, &Surroundings),
        flips: (bool, bool, bool),
        size: Vec2,
        (curve, has_curve, is_raw): (ToneCurve, bool, bool),
        lens: Result<Lens, &'static str>,
        can_denoise: Result<(), &'static str>,
    ) -> GpuPhoto {
        let settings = self.settings("settings");
        self.build_mipmaps(texture, &settings);
        let small_settings = self.settings("navigator settings");

        let view = texture.create_view(&Default::default());
        let guides = self.upload_guides(around);
        let target = |settings: Settings| Target {
            bind_group: self.bind_group(&view, &view, &guides, &settings),
            settings,
        };
        let (transpose, flip_x, flip_y) = flips;
        GpuPhoto {
            pipelines: self.develop.clone(),
            luts: self.luts.clone(),
            masks: Arc::new(Masks {
                device: self.device.clone(),
                queue: self.queue.clone(),
                layout: self.mask_layout.clone(),
                none: self.no_masks.clone(),
                state: Mutex::default(),
            }),
            main: target(settings),
            small: target(small_settings),
            plane: Plane::new(view),
            guides,
            haze: around.haze,
            white: around.white,
            denoised: None,
            denoised_with: None,
            can_denoise,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            flips: [transpose, flip_x, flip_y],
            curve,
            has_curve,
            is_raw,
            is_preview: false,
            kelvin: None,
            matrices: Arc::new(matrices(IDENTITY)),
            lens: lens.map(Arc::new),
            size: if transpose { size.yx() } else { size },
        }
    }

    fn upload_guides(&self, around: &Surroundings) -> [wgpu::TextureView; 3] {
        let upload = |values: &[f32], [width, height]: [usize; 2], format| {
            let texture = self.texture(width as u32, height as u32, format);
            let bytes: Vec<[u8; 2]> = (values.iter())
                .map(|value| f16::from_f32(*value).to_le_bytes())
                .collect();
            self.write_rows(&texture, 0, bytes.as_flattened());
            // The smaller copies stay empty.
            texture.create_view(&wgpu::TextureViewDescriptor {
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let size = [around.width, around.height];
        let glow: Vec<[f32; 4]> = (around.glow.iter())
            .map(|[r, g, b]| [*r, *g, *b, 1.0])
            .collect();
        let width = around.fine_width;
        let fine_size = [width, around.fine_guides.len() / width];
        [
            upload(around.guides.as_flattened(), size, FORMAT),
            upload(around.fine_guides.as_flattened(), fine_size, FORMAT),
            upload(glow.as_flattened(), size, FORMAT),
        ]
    }

    /// Smaller copies of the photo, so it stays smooth when scaled down.
    fn build_mipmaps(&self, texture: &wgpu::Texture, settings: &Settings) {
        let pipeline = if texture.format() == FORMAT {
            &self.downsample
        } else {
            &self.downsample_preview
        };
        let level_view = |level| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        for level in 1..texture.mip_level_count() {
            let source = level_view(level - 1);
            let guides = [source.clone(), source.clone(), source.clone()];
            let source = self.bind_group(&source, &source, &guides, settings);
            let target = level_view(level);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Default::default(),
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &source, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
    }
}

/// What a row takes up in a buffer; copying needs a multiple of 256 bytes.
fn row_bytes(width: u32, format: wgpu::TextureFormat) -> u32 {
    let pixel = if format == EXPORT_FORMAT { 16 } else { 4 };
    (width * pixel).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

/// Makes a buffer readable. The receiver gets whether that worked.
fn map(buffer: &wgpu::Buffer) -> mpsc::Receiver<bool> {
    let (sender, receiver) = mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
        // Nobody listens any more if the photo was closed.
        let _ = sender.send(result.is_ok());
    });
    receiver
}

/// The pixels of a photo in GPU memory, with or without noise.
pub struct Plane {
    view: wgpu::TextureView,
    /// Which spots have been replaced in it. Only `retoucher` uses it.
    pub history: Mutex<History>,
}

impl Plane {
    fn new(view: wgpu::TextureView) -> Arc<Self> {
        Arc::new(Self {
            view,
            history: Mutex::default(),
        })
    }
}

/// How to get from the pixels of a photo to the light that the lens has let through.
#[derive(Clone)]
pub struct Light {
    /// Set if the camera has already applied it.
    curve: Option<ToneCurve>,
    corners: Option<[f32; KNOTS]>,
}

impl Light {
    /// `color` returns the one of a pixel.
    pub fn measure(
        &self,
        [width, height]: [usize; 2],
        color: impl Fn(usize) -> [f32; 3] + Sync,
    ) -> Surroundings {
        let average = |[left, top]: [usize; 2], [right, bottom]: [usize; 2]| {
            let mut sum = [0.0; 3];
            for y in top..bottom {
                for x in left..right {
                    for (sum, value) in sum.iter_mut().zip(color(y * width + x)) {
                        *sum += value;
                    }
                }
            }
            let light = sum.map(|sum| sum / ((right - left) * (bottom - top)) as f32);
            match self.curve {
                Some(curve) => light.map(|v| curve.invert(v)),
                None => light,
            }
        };
        local::measure([width, height], average, self.corners.as_ref())
    }
}

/// Pixels on their way back from the GPU.
pub struct Readback(wgpu::Buffer);

impl Readback {
    /// Red, green, blue and alpha as bytes; only once they have arrived.
    pub fn pixels(&self) -> Vec<u8> {
        self.0.get_mapped_range(..).to_vec()
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn mask_texture(device: &wgpu::Device, size: [usize; 2], count: usize) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("masks"),
        size: wgpu::Extent3d {
            width: size[0] as u32,
            height: size[1] as u32,
            depth_or_array_layers: count as u32,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: MASK_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn mask_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    texture: &wgpu::Texture,
) -> wgpu::BindGroup {
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        // Also if there is only one.
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("masks"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        }],
    })
}

/// The painted masks of a photo in GPU memory. They stay there, so that only what has
/// just been painted has to be drawn and uploaded.
struct Masks {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    none: wgpu::BindGroup,
    state: Mutex<MaskState>,
}

/// The strokes of a layer, and what they are painted on: 0 or 255. Masks of colors have
/// both, see `color_mask` in `develop.wgsl`.
type Drawing = (LayerId, u8);

#[derive(Default)]
struct MaskState {
    /// What is at each place in the texture. Free places are kept.
    slots: Vec<Option<(Drawing, Raster)>>,
    /// With as many places.
    texture: Option<(wgpu::Texture, wgpu::BindGroup)>,
}

impl Masks {
    /// Brings the masks of the `needed` layers up to date. Also returns where each one is.
    fn update(
        &self,
        stack: &Stack,
        needed: &[&Layer],
        photo: Vec2,
    ) -> (wgpu::BindGroup, Vec<(Drawing, usize)>) {
        let painted: Vec<(Drawing, &Strokes)> = (needed.iter())
            .flat_map(|layer| {
                let (strokes, starts) = match &layer.mask.shape {
                    Shape::Brush(strokes) => (Some(strokes), &[0][..]),
                    Shape::Color { strokes, .. } if !strokes.is_empty() => {
                        (Some(strokes), &[0, 255][..])
                    }
                    _ => (None, &[][..]),
                };
                let drawing = |start: &u8| Some(((layer.id, *start), strokes?));
                starts.iter().filter_map(drawing).collect::<Vec<_>>()
            })
            .collect();
        if painted.is_empty() {
            return (self.none.clone(), Vec::new());
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let MaskState { slots, texture } = &mut *state;
        // Not those that are just not needed here, as another place on the screen may
        // show them in the same frame.
        for slot in slots.iter_mut() {
            slot.take_if(|((id, _), _)| stack.layers.find(*id).is_none());
        }
        let mut fresh = Vec::new();
        let mut places = Vec::new();
        for (id, _) in &painted {
            let own = |slot: &Option<(Drawing, Raster)>| {
                slot.as_ref().is_some_and(|(owner, _)| owner == id)
            };
            let place = slots.iter().position(own).unwrap_or_else(|| {
                let place = slots.iter().position(Option::is_none);
                let place = place.unwrap_or_else(|| {
                    slots.push(None);
                    slots.len() - 1
                });
                slots[place] = Some((*id, Raster::starting_with(id.1, photo, MASK_SIZE)));
                fresh.push(place);
                place
            });
            places.push((*id, place));
        }
        let size = Raster::new(photo, MASK_SIZE).size();
        let has_room =
            |texture: &wgpu::Texture| texture.depth_or_array_layers() as usize >= slots.len();
        let (texture, group) = match texture {
            Some(current) if has_room(&current.0) => current,
            _ => {
                fresh = (0..slots.len()).collect();
                let new = mask_texture(&self.device, size, slots.len());
                let group = mask_group(&self.device, &self.layout, &new);
                texture.insert((new, group))
            }
        };
        for (place, slot) in slots.iter_mut().enumerate() {
            let Some((id, raster)) = slot else {
                continue;
            };
            let strokes = painted.iter().find(|(painted, _)| painted == id);
            let changed = strokes.and_then(|(_, strokes)| raster.update(strokes));
            let area = match fresh.contains(&place) {
                true => Some(raster.whole()),
                false => changed,
            };
            let Some(area) = area else {
                continue;
            };
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: area.min[0] as u32,
                        y: area.min[1] as u32,
                        z: place as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &raster.pixels(area),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(area.width() as u32),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: area.width() as u32,
                    height: area.height() as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        (group.clone(), places)
    }
}

/// The LUTs in GPU memory.
struct LutTextures {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    /// Used without a LUT.
    none: wgpu::BindGroup,
    luts: Luts,
    cache: Mutex<LutCache>,
    /// How many times `cache` has changed what photos look like.
    loaded: AtomicU64,
}

#[derive(Default)]
struct LutCache {
    /// Of `Luts` when the entries were made.
    changes: u64,
    /// `None` while it is loading, or if it cannot be loaded. The last one was used last.
    entries: Vec<(LutName, Option<wgpu::BindGroup>)>,
}

impl LutCache {
    /// Forgets all of them once some were imported or removed.
    fn update(&mut self, changes: u64) {
        if self.changes != changes {
            *self = Self {
                changes,
                entries: Vec::new(),
            };
        }
    }
}

impl LutTextures {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, layout: wgpu::BindGroupLayout) -> Self {
        Self {
            none: lut_group(device, &layout, &lut_texture(device, 1)),
            device: device.clone(),
            queue: queue.clone(),
            layout,
            luts: Luts::default(),
            cache: Mutex::default(),
            loaded: AtomicU64::new(0),
        }
    }

    /// Never waits: `None` until it is loaded in the background.
    fn get(self: &Arc<Self>, name: LutName) -> Option<wgpu::BindGroup> {
        let changes = self.luts.changes();
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache.update(changes);
        if let Some(i) = cache.entries.iter().position(|(other, _)| *other == name) {
            cache.entries[i..].rotate_left(1);
            return cache.entries.last()?.1.clone();
        }
        if cache.entries.len() >= MAX_LUTS {
            cache.entries.remove(0);
        }
        cache.entries.push((name, None));
        let textures = self.clone();
        std::thread::spawn(move || {
            // The panel already tells which ones are missing.
            let Ok(group) = textures.load(name) else {
                return;
            };
            let mut cache = (textures.cache.lock()).unwrap_or_else(PoisonError::into_inner);
            if cache.changes == changes
                && let Some(entry) = cache.entries.iter_mut().find(|(other, _)| *other == name)
            {
                entry.1 = Some(group);
            }
            drop(cache);
            textures.loaded.fetch_add(1, Ordering::Relaxed);
            textures.luts.repaint();
        });
        None
    }

    /// Waits for it, unless it is loaded already.
    fn get_now(&self, name: LutName) -> Result<wgpu::BindGroup, String> {
        let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let is_current = cache.changes == self.luts.changes();
        let entry = cache.entries.iter().find(|(other, _)| *other == name);
        if let Some((_, Some(group))) = entry.filter(|_| is_current) {
            return Ok(group.clone());
        }
        drop(cache);
        self.load(name)
    }

    /// Reads it now.
    fn load(&self, name: LutName) -> Result<wgpu::BindGroup, String> {
        let lut = self.luts.load(name)?;
        let texture = lut_texture(&self.device, lut.size);
        let bytes: Vec<u8> = (lut.colors.iter())
            .flat_map(|[r, g, b]| [*r, *g, *b, 1.0])
            .flat_map(|value| f16::from_f32(value).to_le_bytes())
            .collect();
        self.queue.write_texture(
            texture.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(lut.size as u32 * 8),
                rows_per_image: Some(lut.size as u32),
            },
            texture.size(),
        );
        Ok(lut_group(&self.device, &self.layout, &texture))
    }
}

fn lut_texture(device: &wgpu::Device, size: usize) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("LUT"),
        size: wgpu::Extent3d {
            width: size as u32,
            height: size as u32,
            depth_or_array_layers: size as u32,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn lut_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    texture: &wgpu::Texture,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("LUT"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
        }],
    })
}

/// Which part of the cropped photo is drawn, and in which size.
#[derive(Clone, Copy)]
struct InFrame {
    /// The whole one is from 0 to 1.
    part: Rect,
    /// Of the whole cropped photo, in pixels of the result.
    size: Vec2,
}

impl InFrame {
    /// `size` is that of the part.
    fn new(part: Rect, [width, height]: [u32; 2]) -> Self {
        let size = vec2(width as f32, height as f32) / part.size();
        Self { part, size }
    }

    fn whole(size: [u32; 2]) -> Self {
        let part = Rect::from_min_size(Default::default(), vec2(1.0, 1.0));
        Self::new(part, size)
    }
}

/// Where the `Input` is in GPU memory.
#[derive(Clone)]
struct Settings {
    params: wgpu::Buffer,
    tables: wgpu::Texture,
}

impl Settings {
    fn write(&self, queue: &wgpu::Queue, input: &Input) {
        let bytes = input.params.map(f32::to_ne_bytes);
        queue.write_buffer(&self.params, 0, bytes.as_flattened());
        if input.tables.is_empty() {
            return;
        }
        let row = TABLE_WIDTH * 4;
        let bytes: Vec<u8> = (input.tables.iter())
            .flat_map(|value| value.to_ne_bytes())
            .collect();
        queue.write_texture(
            self.tables.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some((row * 4) as u32),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: TABLE_WIDTH as u32,
                height: (input.tables.len() / row) as u32,
                depth_or_array_layers: 1,
            },
        );
    }
}

/// One place on the screen that shows a photo. Each has its own settings, as
/// those of all places are written before anything is drawn.
#[derive(Clone)]
struct Target {
    bind_group: wgpu::BindGroup,
    settings: Settings,
}

/// A photo in GPU memory.
#[derive(Clone)]
pub struct GpuPhoto {
    pipelines: Pipelines,
    masks: Arc<Masks>,
    luts: Arc<LutTextures>,
    main: Target,
    small: Target,
    plane: Arc<Plane>,
    /// See `Surroundings`.
    guides: [wgpu::TextureView; 3],
    haze: Haze,
    white: f32,
    denoised: Option<Arc<Plane>>,
    denoised_with: Option<Method>,
    can_denoise: Result<(), &'static str>,
    id: u64,
    flips: [bool; 3],
    /// That of the camera.
    curve: ToneCurve,
    /// The camera has already applied the curve.
    has_curve: bool,
    is_raw: bool,
    is_preview: bool,
    kelvin: Option<f32>,
    lens: Result<Arc<Lens>, &'static str>,
    /// To the colours of the sensor and back, in the form the shader needs.
    matrices: Arc<[f32; MATRICES]>,
    size: Vec2,
}

/// How places move when the distortion is corrected. See `GpuPhoto::bend`.
pub struct Bend(Option<[f32; KNOTS]>);

impl Bend {
    /// For a distance in the corrected photo, the one in the original, divided by it.
    fn at(&self, distance: f64) -> f64 {
        let Some(table) = &self.0 else {
            return 1.0;
        };
        let at = distance.clamp(0.0, 1.0) * (KNOTS - 1) as f64;
        let i = (at as usize).min(KNOTS - 2);
        let (a, b) = (f64::from(table[i]), f64::from(table[i + 1]));
        a + (b - a) * (at - i as f64)
    }
}

fn matrices(to_camera: [[f32; 3]; 3]) -> [f32; MATRICES] {
    let mut matrices = [0.0; MATRICES];
    let rows = to_camera.into_iter().chain(pseudo_inverse(to_camera));
    for (target, row) in matrices.chunks_exact_mut(4).zip(rows) {
        target[..3].copy_from_slice(&row);
    }
    matrices
}

/// The sliders for the lens.
fn manual(values: &Values) -> Manual {
    let value = |setting: usize| values[setting] / 100.0;
    Manual {
        distortion: value(MANUAL_DISTORTION),
        red: value(MANUAL_RED),
        blue: value(MANUAL_BLUE),
    }
}

impl GpuPhoto {
    /// Whether to swap both sides of the upright photo, and then to flip each of them, to get to
    /// the sensor.
    pub fn flips(&self) -> [bool; 3] {
        self.flips
    }

    /// Size in pixels, after rotation.
    pub fn size(&self) -> Vec2 {
        self.size
    }

    /// How the lens is corrected, or why that is not possible.
    pub fn lens(&self) -> Result<&Lens, &'static str> {
        self.lens.as_deref().map_err(|reason| *reason)
    }

    /// Whether noise can be removed, or why not.
    pub fn can_denoise(&self) -> Result<(), &'static str> {
        self.can_denoise
    }

    /// What the photo is shown with.
    pub fn curve(&self) -> ToneCurve {
        match self.is_raw {
            true => self.curve.natural(),
            false => self.curve,
        }
    }

    /// See `Surroundings`.
    pub fn white(&self) -> f32 {
        self.white
    }

    /// The temperature of the light that the camera has assumed. `None` if it is unknown.
    pub fn kelvin(&self) -> Option<f32> {
        self.kelvin
    }

    /// Whether it has a version without noise, made with this method.
    pub fn is_denoised(&self, method: Method) -> bool {
        self.denoised_with == Some(method)
    }

    /// Different for each loaded photo, and once its pixels have changed.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The histogram has to be made again.
    pub fn changed(&mut self) {
        self.id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    }

    /// The photo itself, and the version without noise once there is one.
    pub fn planes(&self) -> Vec<Arc<Plane>> {
        let denoised = self.denoised.iter().cloned();
        std::iter::once(self.plane.clone())
            .chain(denoised)
            .collect()
    }

    pub fn light(&self) -> Light {
        let lens = self.lens.as_ref().ok();
        Light {
            curve: self.has_curve.then_some(self.curve),
            corners: lens.and_then(|lens| lens.corners),
        }
    }

    /// Size in pixels before rotation.
    pub fn sensor_size(&self) -> [usize; 2] {
        let texture = self.plane.view.texture();
        [texture.width() as usize, texture.height() as usize]
    }

    /// Finds the place on the sensor, as parts of its long edge, for one in the upright
    /// photo, from 0 to 1. Like in `fs_develop`.
    pub fn to_sensor(&self, place: [f64; 2], bend: &Bend) -> [f64; 2] {
        let [transpose, flip_x, flip_y] = self.flips;
        let [x, y] = if transpose {
            [place[1], place[0]]
        } else {
            place
        };
        let flip = |v: f64, flip: bool| if flip { 1.0 - v } else { v };
        let size = self.sensor_size().map(|v| v as f64);
        let long = size[0].max(size[1]);
        let way = [
            (flip(x, flip_x) - 0.5) * size[0] / long,
            (flip(y, flip_y) - 0.5) * size[1] / long,
        ];
        let corner = 0.5 * size[0].hypot(size[1]) / long;
        let scale = bend.at(way[0].hypot(way[1]) / corner);
        [0, 1].map(|i| way[i] * scale + 0.5 * size[i] / long)
    }

    /// The other way round: finds the place in the upright photo for one on the sensor.
    pub fn on_photo(&self, place: [f64; 2], bend: &Bend) -> [f64; 2] {
        let size = self.sensor_size().map(|v| v as f64);
        let long = size[0].max(size[1]);
        let way = [0, 1].map(|i| place[i] - 0.5 * size[i] / long);
        let corner = 0.5 * size[0].hypot(size[1]) / long;
        let wanted = way[0].hypot(way[1]) / corner;
        // The distortion is small, so this gets closer very quickly.
        let mut distance = wanted;
        for _ in 0..12 {
            distance = wanted / bend.at(distance);
        }
        let scale = bend.at(distance);
        let [transpose, flip_x, flip_y] = self.flips;
        let flip = |v: f64, flip: bool| if flip { 1.0 - v } else { v };
        let [x, y] = [0, 1].map(|i| way[i] / scale * long / size[i] + 0.5);
        let (x, y) = (flip(x, flip_x), flip(y, flip_y));
        if transpose { [y, x] } else { [x, y] }
    }

    /// What the lens and the user do about the distortion.
    pub fn bend(&self, values: &Values) -> Bend {
        let lens = (self.lens.as_ref().ok()).filter(|_| values[DISTORTION_OFF] == 0.0);
        let [width, height] = self.sensor_size().map(|v| v as f64);
        let own = lens.and_then(|lens| lens.distortion);
        Bend(manual(values).bend(own, (width, height)))
    }

    /// In the form the shader needs.
    fn write_lens(&self, values: &Values, params: &mut [f32]) {
        let (matrices, table) = params.split_at_mut(MATRICES);
        matrices.copy_from_slice(&*self.matrices);
        let lens = self.lens.as_ref().ok();
        let fringes = (lens.filter(|_| values[FRINGES_OFF] == 0.0)).and_then(|lens| lens.fringes);
        let corners = lens.and_then(|lens| lens.corners);
        let (bend, manual) = (self.bend(values).0, manual(values));
        for (i, target) in table.chunks_exact_mut(4).enumerate() {
            let [red, blue] = manual.fringes(fringes.map_or([1.0; 2], |table| table[i]));
            let distortion = bend.map_or(1.0, |table| table[i]);
            let corners = corners.map_or(1.0, |table| table[i]);
            target.copy_from_slice(&[distortion, red, blue, corners]);
        }
    }

    /// Draws a part of the photo into `rect`, which has these `corners`.
    /// `frame` is where the whole cropped photo is on the screen. Only once per
    /// frame, like `paint_small`.
    pub fn paint(
        &self,
        rect: Rect,
        corners: Corners,
        frame: Rect,
        stack: &Stack,
        output: Output,
    ) -> PaintCallback {
        self.paint_to(&self.main, rect, corners, frame, stack, output)
    }

    /// The same for the navigator, which is visible together with the main view.
    pub fn paint_small(
        &self,
        rect: Rect,
        corners: Corners,
        frame: Rect,
        stack: &Stack,
    ) -> PaintCallback {
        self.paint_to(&self.small, rect, corners, frame, stack, Output::Photo)
    }

    fn paint_to(
        &self,
        target: &Target,
        rect: Rect,
        corners: Corners,
        frame: Rect,
        stack: &Stack,
        output: Output,
    ) -> PaintCallback {
        let in_frame = Rect::from_min_size(
            ((rect.min - frame.min) / frame.size()).to_pos2(),
            rect.size() / frame.size(),
        );
        let place = InFrame {
            part: in_frame,
            // In points until `prepare`.
            size: frame.size(),
        };
        let input = self.input(corners, place, stack, output, self.lut(stack));
        let paint = PaintPhoto {
            pipeline: self.pipelines.get(&input).clone(),
            settings: target.settings.clone(),
            bind_group: target.bind_group.clone(),
            input,
        };
        Callback::new_paint_callback(rect, paint)
    }

    /// The LUT that has a visible effect.
    fn lut_name(stack: &Stack) -> Option<LutName> {
        let values = &stack.background;
        values.lut.filter(|_| values[LUT_STRENGTH] > 0.0)
    }

    /// `None` without one, or until it is loaded.
    fn lut(&self, stack: &Stack) -> Option<wgpu::BindGroup> {
        self.luts.get(Self::lut_name(stack)?)
    }

    /// Waits for it. Not for the thread of the user interface.
    fn loaded_lut(&self, stack: &Stack) -> Result<Option<wgpu::BindGroup>, String> {
        let name = Self::lut_name(stack);
        name.map(|name| self.luts.get_now(name)).transpose()
    }

    /// `lut` is that of the `stack`.
    fn input(
        &self,
        corners: Corners,
        in_frame: InFrame,
        stack: &Stack,
        output: Output,
        lut: Option<wgpu::BindGroup>,
    ) -> Input {
        let values = &stack.background;
        let [corner, right, down] = corners;
        let [right, down] = [right, down].map(|to| [0, 1, 2].map(|i| to[i] - corner[i]));
        let mut params = [0.0; PARAMS];
        params[..MAX_SETTINGS].copy_from_slice(&self.settings(values));
        if lut.is_none() {
            params[LUT_STRENGTH] = 0.0;
        }
        let [width, height] = in_frame.size.into();
        let own = [width, height, self.curve.power, self.curve.middle];
        params[FRAME_SIZE..][..4].copy_from_slice(&own);
        let rest = &mut params[MAX_SETTINGS..];
        rest[..3].copy_from_slice(&self.flips.map(f32::from));
        rest[3] = f32::from(self.has_curve);
        rest[4..10].copy_from_slice(&[corner[0], corner[1], right[0], right[1], down[0], down[1]]);
        let curve = self.curve();
        rest[10..12].copy_from_slice(&[curve.power, curve.middle]);
        let background = theme::canvas().to_array().map(|c| f32::from(c) / 255.0);
        rest[12..16].copy_from_slice(&background);
        let (min, size) = (in_frame.part.min, in_frame.part.size());
        rest[16..20].copy_from_slice(&[min.x, min.y, size.x, size.y]);
        rest[20..23].copy_from_slice(&self.haze.color);
        rest[23] = self.white;
        rest[28..31].copy_from_slice(&[corner[2], right[2], down[2]]);
        let (place, tables) = rest.split_at_mut(PLACE);
        let (lens, tables) = tables.split_at_mut(LENS);
        let (curves, tables) = tables.split_at_mut(4 * STEPS);
        let (color_edits, tables) = tables.split_at_mut(SHADER_TABLE);
        let (gains, tables) = tables.split_at_mut(GAINS);
        let (layering, layers) = tables.split_at_mut(4);
        gains.copy_from_slice(&self.haze.gains);
        self.write_lens(values, lens);
        if values.curves != curve::UNEDITED {
            place[24] = 1.0;
            curves.copy_from_slice(&curve::shader_table(&values.curves));
        }
        let selection = match output {
            Output::Selection(layer, index) => Some((layer, index)),
            _ => None,
        };
        let selected_in = |id: LayerId| {
            selection
                .filter(|(layer, _)| *layer == id)
                .map(|(_, index)| index)
        };
        let (table, count, mut selection) =
            (values.color_edits).shader_table(selected_in(BACKGROUND));
        color_edits.copy_from_slice(&table);
        place[25] = count as f32;
        place[26] = match output {
            Output::Photo => 0.0,
            Output::Selection(..) => 1.0,
            Output::Picked(_) => 2.0,
            Output::Unbalanced(_) => 8.0,
            Output::MaskColors => 9.0,
            Output::Mask(_) => 3.0,
            Output::Spots => 4.0,
            Output::Clipping(clipping) => match (clipping.shadows, clipping.highlights) {
                (false, false) => 0.0,
                (true, false) => 5.0,
                (false, true) => 6.0,
                (true, true) => 7.0,
            },
        };

        // Those that change something, and the one that matters for the output.
        let is_needed = |layer: &&Layer| {
            let is_shown = layer.visible && layer.opacity > 0.0 && layer.values != UNEDITED;
            is_shown || layer.id == output.layer()
        };
        let needed: Vec<&Layer> = stack.layers.get().iter().filter(is_needed).collect();
        let uses = |setting: usize| {
            values[setting] > 0.0 || needed.iter().any(|layer| layer.values[setting] > 0.0)
        };
        layering[1] = f32::from(uses(DENOISE));
        layering[2] = f32::from(uses(SHARPENING) && !self.is_preview);
        let (masks, places) = self.masks.update(stack, &needed, self.size);
        let mut tables = Vec::with_capacity(needed.len() * TABLE_WIDTH * 4);
        for (i, (layer, target)) in needed
            .iter()
            .zip(layers.chunks_exact_mut(LAYER))
            .enumerate()
        {
            let (table, count, selected) =
                (layer.values.color_edits).shader_table(selected_in(layer.id));
            if layer.id == output.layer() {
                layering[3] = (i + 1) as f32;
                selection = selected;
            }
            let has_curve = layer.values.curves != curve::UNEDITED;
            if has_curve {
                tables.extend_from_slice(&curve::shader_table(&layer.values.curves));
            } else {
                tables.resize(tables.len() + 4 * STEPS, 0.0);
            }
            tables.extend_from_slice(&table);
            let colors = layer.mask.shape.colors();
            for color in colors {
                tables.extend_from_slice(&color.range_values());
            }
            tables.resize((i + 1) * TABLE_WIDTH * 4, 0.0);

            target[..MAX_SETTINGS].copy_from_slice(&self.settings(&layer.values));
            let place = |start: u8| {
                let place = places.iter().find(|(id, _)| *id == (layer.id, start));
                place.map(|(_, place)| *place as f32)
            };
            let (x, y, start, kind) = match layer.mask.shape.distance(self.size) {
                None if matches!(layer.mask.shape, Shape::Color { .. }) => {
                    let strokes = place(0).zip(place(255));
                    let (empty, full) = strokes.unwrap_or_default();
                    let has_strokes = f32::from(strokes.is_some());
                    let count = colors.len() as f32;
                    ([empty, full, 0.0], [count, has_strokes, 0.0], 0.0, 3.0)
                }
                Some(distance) => {
                    let [x, y] = distance.rows.map(|row| row.map(|value| value as f32));
                    let kind = f32::from(!distance.is_radial);
                    (x, y, (1.0 - distance.feather) as f32, kind)
                }
                None => {
                    let place = place(0).unwrap_or(0.0);
                    let face = match &layer.mask.shape {
                        Shape::Brush(strokes) => strokes.face(),
                        _ => None,
                    };
                    let [middle, reach] = face.unwrap_or_default();
                    let circles = f32::from(layer.has_dark_circles() && !layer.mask.inverted);
                    // In the order of `factors` and `offsets`.
                    let (x, y) = ([place, middle[0], reach[1]], [middle[1], reach[0], circles]);
                    (x, y, 0.0, 2.0)
                }
            };
            let opacity = if layer.visible {
                layer.opacity as f32 / 100.0
            } else {
                0.0
            };
            target[MAX_SETTINGS..].copy_from_slice(&[
                x[0],
                x[1],
                y[0],
                y[1],
                x[2],
                y[2],
                start,
                kind,
                opacity,
                f32::from(layer.mask.inverted),
                count as f32,
                f32::from(has_curve),
            ]);
        }
        layering[0] = needed.len() as f32;
        place[27] = selection.map_or(-1.0, |index| index as f32);
        Input {
            params,
            tables,
            masks,
            lut: lut.unwrap_or_else(|| self.luts.none.clone()),
        }
    }

    fn settings(&self, values: &Values) -> [f32; MAX_SETTINGS] {
        let mut settings = [0.0; MAX_SETTINGS];
        settings[..SETTINGS.len()].copy_from_slice(&shader_values(values));
        if self.is_preview {
            // Its pixels are bigger, and the camera has already sharpened them.
            settings[SHARPENING] = 0.0;
        }
        settings
    }
}

struct PaintPhoto {
    pipeline: wgpu::RenderPipeline,
    settings: Settings,
    bind_group: wgpu::BindGroup,
    input: Input,
}

impl CallbackTrait for PaintPhoto {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        _resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        self.settings.write(queue, &self.input);
        let size = [0, 1].map(|i| self.input.params[FRAME_SIZE + i] * screen.pixels_per_point);
        let bytes = size.map(f32::to_ne_bytes);
        let place = (FRAME_SIZE * 4) as u64;
        queue.write_buffer(&self.settings.params, place, bytes.as_flattened());
        Vec::new()
    }

    fn paint(
        &self,
        _info: PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _resources: &CallbackResources,
    ) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_bind_group(1, &self.input.masks, &[]);
        pass.set_bind_group(2, &self.input.lut, &[]);
        pass.draw(0..3, 0..1);
    }
}
