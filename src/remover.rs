//! Lets a neural network invent what is behind an object.
//!
//! OSOR (Zhou et al., 2026) is Stable Diffusion XL, trained to remove things together with their
//! shadows and reflections in a single step. It consists of three parts: one makes a very small
//! picture with four channels, the main one works on that, and the last one makes a normal picture
//! again. The main part also tells which places belong to the object.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use ort::{session::Session, value::Tensor};

use crate::{
    fill::{Fill, Marked, SIDE, View},
    heal::Pixels,
    network::{Engine, Runner, Source},
    smart::enlarge,
    strips::{self, field, whole},
};

const ENCODER_FILE: &str = "osor-sdxl/osor_sdxl_encoder_fp16.onnx";
const MAIN_FILE: &str = "osor-sdxl/osor_sdxl_unet_q8.onnx";
const DECODER_FILE: &str = "osor-sdxl/osor_sdxl_decoder_fp16.onnx";
/// Made from the main one, see `repair`.
const REPAIRED_FILE: &str = "osor-sdxl/osor_sdxl_unet_q8_repaired.onnx";
/// These too, see `strips`.
const SPLIT_ENCODER_FILE: &str = "osor-sdxl/osor_sdxl_encoder_fp16_strips.onnx";
const SPLIT_DECODER_FILE: &str = "osor-sdxl/osor_sdxl_decoder_fp16_strips.onnx";

/// The name of the file with the weights is also in the other file.
pub const FILES: [(&str, Source); 4] = [
    (
        ENCODER_FILE,
        Source {
            name: ENCODER_FILE,
            url: "https://huggingface.co/CyberTimon/RapidRAW-Models/resolve/16c1e0f0a03839bfba2fae0553400440500df561/osor-sdxl/osor_sdxl_encoder_fp16.onnx",
            bytes: 68_380_097,
            sha256: "2cf9377bd72dfc58f3a2b66e749f4358999ee7ef4fb7d89106d658cb155197f2",
        },
    ),
    (
        MAIN_FILE,
        Source {
            name: MAIN_FILE,
            url: "https://huggingface.co/CyberTimon/RapidRAW-Models/resolve/16c1e0f0a03839bfba2fae0553400440500df561/osor-sdxl/osor_sdxl_unet_q8.onnx",
            bytes: 1_002_507,
            sha256: "9659c72c62113eb33b9579b98f2d7c00fee099002a04a72f21fd132499aaf532",
        },
    ),
    (
        "osor-sdxl/osor_sdxl_unet_q8.onnx.data",
        Source {
            name: "osor-sdxl/osor_sdxl_unet_q8.onnx.data",
            url: "https://huggingface.co/CyberTimon/RapidRAW-Models/resolve/16c1e0f0a03839bfba2fae0553400440500df561/osor-sdxl/osor_sdxl_unet_q8.onnx.data",
            bytes: 2_573_455_616,
            sha256: "0b3eb2bf1dfc0edb2555077ed6b6c0cbcdee7fcc775d828f5efe1be9b062e087",
        },
    ),
    (
        DECODER_FILE,
        Source {
            name: DECODER_FILE,
            url: "https://huggingface.co/CyberTimon/RapidRAW-Models/resolve/16c1e0f0a03839bfba2fae0553400440500df561/osor-sdxl/osor_sdxl_decoder_fp16.onnx",
            bytes: 99_041_142,
            sha256: "413db671e5f4b598797e08878436ea16e38142cba8448efefba70e8a95073fce",
        },
    ),
];

/// Width and height of the very small picture.
const SMALL: usize = SIDE / 8;
const CHANNELS: usize = 4;
/// Stable Diffusion XL expects its numbers to be multiplied with this.
const RANGE: f32 = 0.13025;
/// How much of 1000 steps of noise the network was trained to take away at once.
const NOISE_STEP: usize = 400;

/// What to remove.
#[derive(Clone)]
pub struct Order {
    pub id: u64,
    /// The photo as it is now, without what a new result replaces.
    pub pixels: Arc<Pixels>,
    pub target: Target,
}

impl PartialEq for Order {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl std::fmt::Debug for Order {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Order({}, {:?})", self.id, self.target)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Two corners around it in the upright photo, from 0 to 1. The same place twice if it was
    /// clicked.
    Object([[f64; 2]; 2]),
    /// A painted line and its radius on the sensor, in parts of the long edge.
    Path(Vec<[f64; 2]>, f64),
    /// The same place again, for another result.
    Again(Arc<Fill>),
}

pub struct Remover {
    folder: PathBuf,
    runners: [Runner; 3],
}

impl Remover {
    pub fn new(engine: &Engine, folder: &Path) -> Self {
        Self {
            folder: folder.to_owned(),
            runners: [(); 3].map(|()| Runner::new(engine.clone(), false)),
        }
    }

    /// Whether the graphics card cannot be used.
    pub fn is_slow(&self) -> bool {
        self.runners.iter().any(|runner| runner.slow)
    }

    /// Returns `None` if `is_stopped`. Each `seed` gives another result.
    pub fn remove(
        &mut self,
        pixels: &Pixels,
        marked: &Marked,
        flips: [bool; 3],
        seed: u64,
        is_stopped: impl Fn() -> bool,
    ) -> Result<Option<Fill>, String> {
        let view = View::new(pixels, marked, flips)?;
        let (picture, hole) = view.input();
        let encoder = self.changed(ENCODER_FILE, SPLIT_ENCODER_FILE, |file| {
            strips::split(file, SIDE, strips::MOST_WORK)
        })?;
        let main = self.changed(MAIN_FILE, REPAIRED_FILE, repair)?;
        let decoder = self.changed(DECODER_FILE, SPLIT_DECODER_FILE, |file| {
            strips::split(file, SMALL, strips::MOST_WORK)
        })?;
        let known = self.run(0, &encoder, [3, SIDE], &picture)?;
        let count = CHANNELS * SMALL * SMALL;
        if known.len() != count {
            return Err("invalid result".to_owned());
        }
        if is_stopped() {
            return Ok(None);
        }

        let known: Vec<f32> = known.iter().map(|v| v * RANGE).collect();
        let (signal, noise) = strengths();
        let random = randoms(seed, count);
        let noisy: Vec<f32> = (known.iter().zip(random))
            .map(|(known, random)| signal * known + noise * random)
            .collect();
        let mut input = noisy.clone();
        input.extend((0..SMALL * SMALL).map(|i| {
            let (left, top) = (i % SMALL * 8, i / SMALL * 8);
            let mut rows = (top..top + 8).map(|y| &hole[y * SIDE + left..][..8]);
            f32::from(rows.any(|row| row.contains(&true)))
        }));
        input.extend(&known);
        let output = self.run(1, &main, [2 * CHANNELS + 1, SMALL], &input)?;
        if output.len() != count + SMALL * SMALL {
            return Err("invalid result".to_owned());
        }
        if is_stopped() {
            return Ok(None);
        }

        let likely: Vec<f32> = (output[count..].iter())
            .map(|v| 1.0 / (1.0 + (-v).exp()))
            .collect();
        // Takes away the noise, but only where something belongs to the object.
        let result: Vec<f32> = (0..count)
            .map(|i| {
                let clean = (noisy[i] - noise * output[i]) / signal;
                let part = likely[i % (SMALL * SMALL)];
                (known[i] + (clean - known[i]) * part) / RANGE
            })
            .collect();
        let picture = self.run(2, &decoder, [CHANNELS, SMALL], &result)?;
        if picture.len() != 3 * SIDE * SIDE {
            return Err("invalid result".to_owned());
        }
        let likely = enlarge(&likely, SMALL, [SIDE; 2]);
        view.finish(&picture, &likely).map(Some)
    }

    /// The changed copy of a downloaded file. It is made when it is needed for the first time.
    fn changed(
        &self,
        original: &str,
        name: &str,
        change: impl Fn(&[u8]) -> Option<Vec<u8>>,
    ) -> Result<PathBuf, String> {
        let file = self.folder.join(name);
        if !file.exists() {
            let original = fs::read(self.folder.join(original)).map_err(|e| e.to_string())?;
            let changed = change(&original).ok_or("The network is damaged")?;
            // Complete or not there at all.
            let temporary = file.with_extension("tmp");
            fs::write(&temporary, changed)
                .and_then(|()| fs::rename(&temporary, &file))
                .map_err(|e| format!("The network could not be saved: {e}"))?;
        }
        Ok(file)
    }

    /// Of one of the three parts, with an input of this many channels and pixels to each side.
    fn run(
        &mut self,
        part: usize,
        model: &Path,
        [channels, side]: [usize; 2],
        input: &[f32],
    ) -> Result<Vec<f32>, String> {
        let runner = &mut self.runners[part];
        let result = runner.run(model, |session| {
            run_session(session, [1, channels, side, side], input)
        });
        // Frees the memory of the graphics card, which may not have enough for all at once.
        runner.close();
        result
    }
}

fn run_session(
    session: &mut Session,
    shape: [usize; 4],
    input: &[f32],
) -> Result<Vec<f32>, String> {
    let input = Tensor::from_array((shape, input.to_vec())).map_err(|e| e.to_string())?;
    let output = session
        .run(ort::inputs!["input" => input])
        .map_err(|e| e.to_string())?;
    let (_, values) = output[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| e.to_string())?;
    match values.iter().all(|v| v.is_finite()) {
        true => Ok(values.to_vec()),
        false => Err("invalid result".to_owned()),
    }
}

/// How much of the picture and of the noise there is at `NOISE_STEP`. With the numbers that
/// Stable Diffusion was trained with.
fn strengths() -> (f32, f32) {
    let (first, last) = (0.000_85_f64.sqrt(), 0.012_f64.sqrt());
    let left: f64 = (0..=NOISE_STEP)
        .map(|step| 1.0 - (first + (last - first) * step as f64 / 999.0).powi(2))
        .product();
    (left.sqrt() as f32, (1.0 - left).sqrt() as f32)
}

/// Always the same for a seed, with a normal distribution.
fn randoms(seed: u64, count: usize) -> Vec<f32> {
    // SplitMix64.
    let mut state = seed.wrapping_mul(0x2545_f491_4f6c_dd1d);
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = state;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((value ^ (value >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
    };
    (0..count)
        .map(|_| {
            let (length, angle) = ((1.0 - next()).ln(), next() * std::f64::consts::TAU);
            ((-2.0 * length).sqrt() * angle.cos()) as f32
        })
        .collect()
}

/// ONNX Runtime calculates the first convolution wrongly on graphics cards, without any error, as
/// its 9 channels are not a multiple of 4. This adds 3 empty ones, which changes nothing else.
///
/// The file is a protocol buffer. There, a second graph at the end is merged with the first one.
/// The first convolution gets inputs with other names, which the additions define. Returns `None`
/// if it is not the expected file.
fn repair(file: &[u8]) -> Option<Vec<u8>> {
    /// The names of both inputs, each with its length before it.
    const INPUTS: &[u8] = b"\n\x01z\n\x10u.conv_in.weight";
    const NEW_INPUTS: &[u8] = b"\n\x01Z\n\x10U.conv_in.weight";
    let mut places = file.windows(INPUTS.len()).enumerate();
    let (at, _) = places.find(|(_, bytes)| *bytes == INPUTS)?;
    if places.any(|(_, bytes)| bytes == INPUTS) {
        return None;
    }

    // Zeros with half precision.
    let zeros = |name: &str, shape: [usize; 4]| {
        let shape_fields = shape.map(|size| whole(1, size)).concat();
        let count: usize = shape.iter().product();
        let content = [
            shape_fields,
            whole(2, 10),
            field(8, name.as_bytes()),
            field(9, &vec![0; 2 * count]),
        ];
        field(5, &content.concat())
    };
    let join = |inputs: [&str; 2], output: &str| {
        let axis = [field(1, b"axis"), whole(3, 1), whole(20, 2)].concat();
        let content = [
            field(1, inputs[0].as_bytes()),
            field(1, inputs[1].as_bytes()),
            field(2, output.as_bytes()),
            field(3, format!("join_{output}").as_bytes()),
            field(4, b"Concat"),
            field(5, &axis),
        ];
        field(1, &content.concat())
    };
    let additions = [
        zeros("empty_input", [1, 3, SMALL, SMALL]),
        zeros("empty_weight", [320, 3, 3, 3]),
        join(["z", "empty_input"], "Z"),
        join(["u.conv_in.weight", "empty_weight"], "U.conv_in.weight"),
    ];
    let mut result = file.to_vec();
    result[at..at + INPUTS.len()].copy_from_slice(NEW_INPUTS);
    result.extend(field(7, &additions.concat()));
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_normal_and_repeatable() {
        let values = randoms(1, 40_000);
        assert_eq!(values, randoms(1, 40_000));
        assert_ne!(values[..9], randoms(2, 9)[..]);
        let average = values.iter().sum::<f32>() / 40_000.0;
        let square = values.iter().map(|v| v * v).sum::<f32>() / 40_000.0;
        assert!(average.abs() < 0.02 && (square - 1.0).abs() < 0.03);
        let (signal, noise) = strengths();
        assert!((signal - 0.6515).abs() < 1e-3 && (noise - 0.7586).abs() < 1e-3);
    }

    #[test]
    fn only_the_expected_network_is_repaired() {
        assert!(repair(b"something else").is_none());
        let node = b"\n\x01z\n\x10u.conv_in.weight";
        assert!(repair(&[&node[..], node].concat()).is_none());
        let repaired = repair(&[b"ab", &node[..], b"cd"].concat()).unwrap();
        assert!(repaired.starts_with(b"ab\n\x01Z\n\x10U.conv_in.weightcd\x3a"));
    }

    /// The graphics card must calculate the same as the processor. Needs the network:
    /// `NETWORKS=~/.local/share/raw-power/models cargo test the_repaired -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn the_repaired_network_is_right_on_the_graphics_card() {
        let Some(folder) = std::env::var_os("NETWORKS") else {
            println!("NETWORKS not set, skipped");
            return;
        };
        let folder = PathBuf::from(folder);
        let original = folder.join(MAIN_FILE);
        let repaired = folder.join(REPAIRED_FILE);
        fs::write(&repaired, repair(&fs::read(&original).unwrap()).unwrap()).unwrap();
        let mut input = randoms(5, 9 * SMALL * SMALL);
        for (i, value) in input[4 * SMALL * SMALL..5 * SMALL * SMALL]
            .iter_mut()
            .enumerate()
        {
            *value = f32::from((30..60).contains(&(i % SMALL)) && (30..60).contains(&(i / SMALL)));
        }
        let engine = Engine::default();
        let run = |model: &Path, slow: bool| {
            let mut runner = Runner::new(engine.clone(), slow);
            let start = std::time::Instant::now();
            let shape = [1, 9, SMALL, SMALL];
            let result = runner.run(model, |session| run_session(session, shape, &input));
            assert_eq!(runner.slow, slow);
            println!("{model:?}, slow {slow}: {:.1?}", start.elapsed());
            result.unwrap()
        };
        let (expected, result) = (run(&original, true), run(&repaired, false));
        let size: f32 = expected.iter().map(|v| v * v).sum();
        let error: f32 = expected
            .iter()
            .zip(&result)
            .map(|(a, b)| (a - b).powi(2))
            .sum();
        println!("error: {}", (error / size).sqrt());
        assert!((error / size).sqrt() < 0.05);
    }

    /// With strips, the result must be the same, and the graphics card must have time for others.
    /// `NETWORKS=~/.local/share/raw-power/models cargo test strips_leave -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn strips_leave_time_for_other_things() {
        let Some(folder) = std::env::var_os("NETWORKS").map(PathBuf::from) else {
            println!("NETWORKS not set, skipped");
            return;
        };
        let remover = Remover::new(&Engine::default(), &folder);
        let renderer = crate::gpu::Renderer::headless(&crate::wgpu_options()).unwrap();
        for (file, name, channels, side) in [
            (ENCODER_FILE, SPLIT_ENCODER_FILE, 3, SIDE),
            (DECODER_FILE, SPLIT_DECODER_FILE, CHANNELS, SMALL),
        ] {
            let split = |file: &[u8]| strips::split(file, side, strips::MOST_WORK);
            let split = remover.changed(file, name, split).unwrap();
            let input = randoms(5, channels * side * side);
            let run = |model: &Path| {
                let mut runner = Runner::new(remover.runners[0].engine(), false);
                let is_done = std::sync::atomic::AtomicBool::new(false);
                let start = std::time::Instant::now();
                let (result, waits) = std::thread::scope(|scope| {
                    let waits = scope.spawn(|| {
                        let mut waits = Vec::new();
                        while !is_done.load(std::sync::atomic::Ordering::Relaxed) {
                            let start = std::time::Instant::now();
                            renderer.wait_for_nothing();
                            waits.push(start.elapsed());
                            std::thread::sleep(std::time::Duration::from_millis(8));
                        }
                        waits.sort();
                        waits
                    });
                    let shape = [1, channels, side, side];
                    let result = runner.run(model, |session| run_session(session, shape, &input));
                    is_done.store(true, std::sync::atomic::Ordering::Relaxed);
                    (result.unwrap(), waits.join().unwrap())
                });
                assert!(!runner.slow);
                let longest = waits[waits.len() - 1];
                println!(
                    "{model:?}: {:.1?}, {} waits, half of them over {:.1?}, longest {longest:.1?}",
                    start.elapsed(),
                    waits.len(),
                    waits[waits.len() / 2],
                );
                (result, longest)
            };
            let ((expected, _), (result, longest)) = (run(&folder.join(file)), run(&split));
            assert!(expected == result, "another result");
            assert!(longest < std::time::Duration::from_millis(600));
        }
    }
}
