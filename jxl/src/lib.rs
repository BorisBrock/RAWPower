//! Writes JPEG XL files with libjxl.
//!
//! A crate of its own, so that libjxl is optimized while developing the app, too.

use std::{
    ffi::{c_char, c_int, c_void},
    ptr::null,
};

/// The declarations of libjxl that are needed here, from `jxl/encode.h` and the
/// files it includes.
#[allow(non_snake_case)]
mod ffi {
    use super::*;

    #[repr(C)]
    #[derive(Default)]
    pub struct BasicInfo {
        pub have_container: c_int,
        pub xsize: u32,
        pub ysize: u32,
        pub bits_per_sample: u32,
        pub exponent_bits_per_sample: u32,
        pub intensity_target: f32,
        pub min_nits: f32,
        pub relative_to_max_display: c_int,
        pub linear_below: f32,
        pub uses_original_profile: c_int,
        pub have_preview: c_int,
        pub have_animation: c_int,
        pub orientation: c_int,
        pub num_color_channels: u32,
        pub num_extra_channels: u32,
        pub alpha_bits: u32,
        pub alpha_exponent_bits: u32,
        pub alpha_premultiplied: c_int,
        pub preview: [u32; 2],
        pub animation: [u32; 4],
        pub intrinsic_xsize: u32,
        pub intrinsic_ysize: u32,
        pub padding: [[u8; 20]; 5],
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct ColorEncoding {
        pub color_space: c_int,
        pub white_point: c_int,
        pub white_point_xy: [f64; 2],
        pub primaries: c_int,
        pub primaries_xy: [[f64; 2]; 3],
        pub transfer_function: c_int,
        pub gamma: f64,
        pub rendering_intent: c_int,
    }

    #[repr(C)]
    pub struct PixelFormat {
        pub num_channels: u32,
        pub data_type: c_int,
        pub endianness: c_int,
        pub align: usize,
    }

    pub const SUCCESS: c_int = 0;
    pub const NEED_MORE_OUTPUT: c_int = 2;
    pub const TYPE_UINT16: c_int = 3;
    pub const NATIVE_ENDIAN: c_int = 0;
    pub const EFFORT: c_int = 0;

    pub type Runner = unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        *const c_void,
        *const c_void,
        u32,
        u32,
    ) -> c_int;

    unsafe extern "C" {
        pub fn JxlEncoderCreate(memory: *const c_void) -> *mut c_void;
        pub fn JxlEncoderDestroy(encoder: *mut c_void);
        pub fn JxlEncoderSetParallelRunner(
            encoder: *mut c_void,
            runner: Runner,
            opaque: *mut c_void,
        ) -> c_int;
        pub fn JxlEncoderInitBasicInfo(info: *mut BasicInfo);
        pub fn JxlEncoderSetBasicInfo(encoder: *mut c_void, info: *const BasicInfo) -> c_int;
        pub fn JxlColorEncodingSetToSRGB(color: *mut ColorEncoding, is_gray: c_int);
        pub fn JxlEncoderSetColorEncoding(
            encoder: *mut c_void,
            color: *const ColorEncoding,
        ) -> c_int;
        pub fn JxlEncoderFrameSettingsCreate(
            encoder: *mut c_void,
            source: *const c_void,
        ) -> *mut c_void;
        pub fn JxlEncoderFrameSettingsSetOption(
            settings: *mut c_void,
            option: c_int,
            value: i64,
        ) -> c_int;
        pub fn JxlEncoderDistanceFromQuality(quality: f32) -> f32;
        pub fn JxlEncoderSetFrameDistance(settings: *mut c_void, distance: f32) -> c_int;
        pub fn JxlEncoderUseBoxes(encoder: *mut c_void) -> c_int;
        pub fn JxlEncoderAddBox(
            encoder: *mut c_void,
            kind: *const c_char,
            contents: *const u8,
            size: usize,
            compress: c_int,
        ) -> c_int;
        pub fn JxlEncoderAddImageFrame(
            settings: *const c_void,
            format: *const PixelFormat,
            buffer: *const c_void,
            size: usize,
        ) -> c_int;
        pub fn JxlEncoderCloseInput(encoder: *mut c_void);
        pub fn JxlEncoderProcessOutput(
            encoder: *mut c_void,
            next_out: *mut *mut u8,
            avail_out: *mut usize,
        ) -> c_int;
        pub fn JxlEncoderGetError(encoder: *mut c_void) -> c_int;

        pub fn JxlThreadParallelRunner(
            opaque: *mut c_void,
            jxl: *mut c_void,
            init: *const c_void,
            run: *const c_void,
            start: u32,
            end: u32,
        ) -> c_int;
        pub fn JxlThreadParallelRunnerCreate(memory: *const c_void, threads: usize) -> *mut c_void;
        pub fn JxlThreadParallelRunnerDestroy(opaque: *mut c_void);
    }
}

struct Threads(*mut c_void);

impl Drop for Threads {
    fn drop(&mut self) {
        // SAFETY: created by `JxlThreadParallelRunnerCreate`, and not used any more.
        unsafe { ffi::JxlThreadParallelRunnerDestroy(self.0) }
    }
}

struct Encoder(*mut c_void);

impl Encoder {
    fn check(&self, status: c_int) -> Result<(), String> {
        if status == ffi::SUCCESS {
            return Ok(());
        }
        // SAFETY: the encoder is valid until it is dropped.
        let error = unsafe { ffi::JxlEncoderGetError(self.0) };
        Err(format!("JPEG XL error {error}"))
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: created by `JxlEncoderCreate`, and not used any more.
        unsafe { ffi::JxlEncoderDestroy(self.0) }
    }
}

/// Compresses sRGB pixels, row by row. A `quality` of 90 looks like the original,
/// and 100 is almost exact. `exif` is a TIFF structure, or empty.
pub fn encode(
    pixels: &[[u16; 3]],
    width: u32,
    height: u32,
    quality: f32,
    exif: &[u8],
) -> Result<Vec<u8>, String> {
    assert_eq!(pixels.len(), width as usize * height as usize);
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    // SAFETY: without a memory manager, libjxl uses the one of the system.
    let (threads, encoder) = unsafe {
        (
            Threads(ffi::JxlThreadParallelRunnerCreate(null(), threads)),
            // Declared last, so that it is dropped first.
            Encoder(ffi::JxlEncoderCreate(null())),
        )
    };
    if threads.0.is_null() || encoder.0.is_null() {
        return Err("Not enough memory".to_owned());
    }
    let e = encoder.0;
    // SAFETY: all pointers are valid during the calls, and libjxl copies what it
    // needs later. The settings belong to the encoder.
    unsafe {
        encoder.check(ffi::JxlEncoderSetParallelRunner(
            e,
            ffi::JxlThreadParallelRunner,
            threads.0,
        ))?;
        let mut info = ffi::BasicInfo::default();
        ffi::JxlEncoderInitBasicInfo(&mut info);
        (info.xsize, info.ysize) = (width, height);
        info.bits_per_sample = 16;
        encoder.check(ffi::JxlEncoderSetBasicInfo(e, &info))?;
        let mut color = ffi::ColorEncoding::default();
        ffi::JxlColorEncodingSetToSRGB(&mut color, 0);
        encoder.check(ffi::JxlEncoderSetColorEncoding(e, &color))?;

        let settings = ffi::JxlEncoderFrameSettingsCreate(e, null());
        // From 1 to 10; more takes much longer, for hardly smaller files.
        encoder.check(ffi::JxlEncoderFrameSettingsSetOption(
            settings,
            ffi::EFFORT,
            7,
        ))?;
        // 0 would be lossless, which does not work with these colors.
        let distance = ffi::JxlEncoderDistanceFromQuality(quality).max(0.05);
        encoder.check(ffi::JxlEncoderSetFrameDistance(settings, distance))?;

        if !exif.is_empty() {
            // Starts with the position of the TIFF structure after this number.
            let contents = [&[0; 4], exif].concat();
            encoder.check(ffi::JxlEncoderUseBoxes(e))?;
            encoder.check(ffi::JxlEncoderAddBox(
                e,
                c"Exif".as_ptr(),
                contents.as_ptr(),
                contents.len(),
                0,
            ))?;
        }
        let format = ffi::PixelFormat {
            num_channels: 3,
            data_type: ffi::TYPE_UINT16,
            endianness: ffi::NATIVE_ENDIAN,
            align: 0,
        };
        encoder.check(ffi::JxlEncoderAddImageFrame(
            settings,
            &format,
            pixels.as_ptr().cast(),
            size_of_val(pixels),
        ))?;
        ffi::JxlEncoderCloseInput(e);
    }

    let mut output = Vec::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let (mut next, mut left) = (buffer.as_mut_ptr(), buffer.len());
        // SAFETY: `left` is the size of the buffer.
        let status = unsafe { ffi::JxlEncoderProcessOutput(e, &mut next, &mut left) };
        output.extend_from_slice(&buffer[..buffer.len() - left]);
        if status != ffi::NEED_MORE_OUTPUT {
            encoder.check(status)?;
            return Ok(output);
        }
    }
}
