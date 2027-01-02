//! Masks that neural networks find: the subject of a photo, its sky, or what the user clicks.
//!
//! BiRefNet finds the subject, and EfficientSAM3 the sky. For skin, see `people`. SAM first looks at the whole photo, and then finds the object
//! at a place or in a rectangle within a moment. Rectangles work much better for large things,
//! as a place could also mean a part of them. All work with small pictures, so the edges of their masks are
//! adapted to a larger one afterwards. The networks are downloaded once the user agrees.
//!
//! An object can also be removed from the photo, see `remover`.

use std::{
    collections::VecDeque,
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc},
    thread::{self, JoinHandle},
};

use eframe::egui::{Context, Vec2};
use ort::value::Tensor;
use rayon::prelude::*;

use crate::{
    blemishes::Blemish,
    brush::{BELOW_EYES, Found, Part, Raster},
    eyes,
    fill::{Fill, Marked},
    gpu::{Corners, GpuPhoto, MASK_SIZE, Renderer},
    heal::{self, Finding, Small, Spot, distance_to_path},
    layers::LayerId,
    local::blur,
    network::{Download, Engine, Model, Runner, Source},
    people::{self, Eyes, Face, People, Skin, Who},
    remover::{self, Order, Remover, Target},
    tools::{
        CLARITY, DARK_CIRCLES, DISTORTION_OFF, EXPOSURE, SATURATION, SMOOTH_SIZE, TEMPERATURE,
        TINT, UNEDITED, Values, balance, smooth_size,
    },
};

/// Width and height of the pictures for BiRefNet and SAM. They are stretched to it.
const INPUT: usize = 1024;
/// The networks were trained with colors around these averages, and with these ranges.
const AVERAGES: [f32; 3] = [0.485, 0.456, 0.406];
const RANGES: [f32; 3] = [0.229, 0.224, 0.225];
/// Width and height of the masks from SAM.
const COARSE: usize = 256;
/// The same for EfficientSAM3, and for its masks. One of their pixels is 3.5 of the picture.
const SKY_INPUT: usize = 1008;
const SKY_COARSE: usize = 288;
/// The network is unsure at the edges of a picture, so the photo is mirrored there. This is the
/// width of that border, in the picture and in the mask.
const BORDER: usize = 28;
const COARSE_BORDER: usize = 8;
/// Width and height of the mask without the border.
const SKY_INNER: usize = SKY_COARSE - 2 * COARSE_BORDER;
/// What the network is less sure about is not sky.
const SURE: f32 = 0.6;
/// How far from its edges the colors of the sky are compared, as a part of the long edge.
const SKY_REACH: f32 = 0.02;
/// With less contrast between the sky and what is in front of it, colors tell nothing, and with
/// more, they decide alone. As squared distances.
const SKY_CONTRAST: [f32; 2] = [0.01, 0.035];
/// The prompt is the word "sky", as the numbers that another network made of it: this many
/// tokens, and numbers for each of them.
const PROMPT: [usize; 2] = [16, 256];
/// The same for the word "trees". Made once with the text encoder of EfficientSAM3, which the app
/// does not need.
const TREES_PROMPT: &[u8] = include_bytes!("../assets/trees-prompt.bin");
/// How sure the network has to be that there are trees. It is rarely very sure.
const TREES: [f32; 2] = [0.18, 0.34];
/// The network sees neither the sky nor a tree right around the twigs. This is how wide that rim
/// may be, and how far from the trees it may reach, in pixels of the mask.
const RIM: usize = 9;
const RIM_REACH: usize = 14;
/// Around spires and masts, the network is unsure. From here on, the colors decide.
const UNSURE: [f32; 2] = [0.03, 0.25];
/// How the colors of the sky are averaged for the gaps in trees: how far, as a part of the long
/// edge, and how much it counts. So the sky nearby decides if there is any.
const SKY_COLORS: [(f32, f32); 3] = [(0.02, 1.0), (0.07, 0.03), (0.25, 0.001)];
/// Examples of the sky could also be given, which are not used.
const EXAMPLES: usize = 8;
/// The parts of a mask below and above are not in between any more. Otherwise, there would be
/// a faint veil over the rest of the photo.
const CLEAR: [f32; 2] = [0.1, 0.9];
/// Edges in the photo with less contrast than this do not count, as squared brightness.
const CONTRAST: f32 = 2e-4;
/// If less of the photo is covered, there is no subject or sky.
const LEAST: f32 = 2e-4;
/// The same for skin, as faces in groups can be small.
const LEAST_SKIN: f32 = 1e-5;
/// This much around a selected object is replaced as well, as a part of the long edge. The mask
/// is not more exact.
const MARGIN: f64 = 0.0065;
/// What is this likely belongs to the object. Rather too much, as rests would be visible.
const LIKELY: f32 = 0.3;
const WHOLE: Corners = [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]];

const SUBJECT_FILE: &str = "birefnet-v2-lite/model_fp16.onnx";
const ENCODER_FILE: &str = "sam-2.1-small/vision_encoder_fp16.onnx";
const DECODER_FILE: &str = "sam-2.1-small/prompt_encoder_mask_decoder_fp16.onnx";
const SKY_ENCODER_FILE: &str = "efficientsam3-ev-m/image_encoder.onnx";
const SKY_DECODER_FILE: &str = "efficientsam3-ev-m/decoder.onnx";
const SKY_PROMPT_FILE: &str = "efficientsam3-ev-m/sky_prompt.bin";

/// The names of the files with the weights are also in the other files.
const SUBJECT: [(&str, Source); 1] = [(
    SUBJECT_FILE,
    Source {
        name: SUBJECT_FILE,
        url: "https://huggingface.co/ZhengPeng7/BiRefNet-V2_lite-DIS5K/resolve/d7cd1a5619e74af544957590039dcc3268f68eab/onnx/model_fp16.onnx",
        bytes: 72_118_460,
        sha256: "e43369393a48ff4fd4d3ece9bc5fb42fab89a94777a2115787edae3b87891a31",
    },
)];
const OBJECT: [(&str, Source); 4] = [
    (
        ENCODER_FILE,
        Source {
            name: ENCODER_FILE,
            url: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80c8609ba2c7e53ef9666927653193fa/onnx/vision_encoder_fp16.onnx",
            bytes: 422_501,
            sha256: "f236074c31a7ba9d1e00362e8c29cb95bf9dcdd61e208048493902878d9dc4db",
        },
    ),
    (
        "sam-2.1-small/vision_encoder_fp16.onnx_data",
        Source {
            name: "sam-2.1-small/vision_encoder_fp16.onnx_data",
            url: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80c8609ba2c7e53ef9666927653193fa/onnx/vision_encoder_fp16.onnx_data",
            bytes: 81_182_784,
            sha256: "557e013522bace72a6b8441f66747f1c4b2a237d1e3c86f84dba86b6d814ec1f",
        },
    ),
    (
        DECODER_FILE,
        Source {
            name: DECODER_FILE,
            url: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80c8609ba2c7e53ef9666927653193fa/onnx/prompt_encoder_mask_decoder_fp16.onnx",
            bytes: 229_799,
            sha256: "b36b0f515864220402b18054e37f236e7ef33486a7716fb45d0df17c64332392",
        },
    ),
    (
        "sam-2.1-small/prompt_encoder_mask_decoder_fp16.onnx_data",
        Source {
            name: "sam-2.1-small/prompt_encoder_mask_decoder_fp16.onnx_data",
            url: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80c8609ba2c7e53ef9666927653193fa/onnx/prompt_encoder_mask_decoder_fp16.onnx_data",
            bytes: 10_454_016,
            sha256: "33fc89eb7fb87fd638c7232a5bb6f8a1743bd4eee1a4aadca88a141f5b35945f",
        },
    ),
];
const SKY: [(&str, Source); 3] = [
    (
        SKY_ENCODER_FILE,
        Source {
            name: SKY_ENCODER_FILE,
            url: "https://huggingface.co/CyberTimon/RapidRAW-Models/resolve/16c1e0f0a03839bfba2fae0553400440500df561/efficientsam3_ev_m_image_encoder.onnx",
            bytes: 85_436_582,
            sha256: "2ed08306579138120dbf9f1110fd31784d1c20fe1b67fa2187a0a2a6d7c82729",
        },
    ),
    (
        SKY_DECODER_FILE,
        Source {
            name: SKY_DECODER_FILE,
            url: "https://huggingface.co/CyberTimon/RapidRAW-Models/resolve/16c1e0f0a03839bfba2fae0553400440500df561/efficientsam3_ev_m_decoder.onnx",
            bytes: 129_858_624,
            sha256: "16accc22a07ee99c73ef8a14e286ec567f94c116e0d8efa1a3a6c0bc9a2596a8",
        },
    ),
    (
        SKY_PROMPT_FILE,
        Source {
            name: SKY_PROMPT_FILE,
            url: "https://huggingface.co/CyberTimon/RapidRAW-Models/resolve/16c1e0f0a03839bfba2fae0553400440500df561/efficientsam3_sky_prompt.bin",
            bytes: 16_448,
            sha256: "b8dc43661db640f2e3881466252d154906d90896eb3ed9dbc747bec87a97d180",
        },
    ),
];

/// What the user can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Smart {
    /// A layer for the subject.
    Subject,
    /// A layer for everything else.
    Surroundings,
    /// A layer for the sky.
    Sky,
    /// A layer for the skin of a person, whom the user may have to choose.
    Skin,
    /// Layers for the parts of the eyes, also of a person.
    Eyes,
    /// A layer for objects that the user clicks.
    Object,
    /// The same for the layer that is selected.
    Click,
    /// No layer, but for removing objects from the photo.
    Remove,
}

impl Smart {
    /// Those that add a layer.
    pub const LAYERS: [Self; 6] = [
        Self::Subject,
        Self::Surroundings,
        Self::Sky,
        Self::Skin,
        Self::Eyes,
        Self::Object,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Subject => "Subject",
            Self::Surroundings => "Surroundings",
            Self::Sky => "Sky",
            Self::Skin => "Skin",
            Self::Eyes => "Eyes",
            Self::Object | Self::Click => "Object",
            Self::Remove => "Remove",
        }
    }

    /// What the menu says, where it must be clear who does the work.
    pub fn title(self) -> &'static str {
        match self {
            Self::Subject => "Subject auto-detection",
            Self::Surroundings => "Surroundings auto-detection",
            Self::Sky => "Sky auto-detection",
            Self::Skin => "Skin auto-detection",
            Self::Eyes => "Eyes auto-detection",
            Self::Object | Self::Click => "Assisted object selection",
            Self::Remove => "Object removal",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Subject => "Find what is in the foreground",
            Self::Surroundings => "Find everything behind the subject",
            Self::Sky => "Find the sky, without what stands in front of it",
            Self::Skin => "Find the skin of a person, without eyes, brows and lips",
            Self::Eyes => "Brighten the irises, the white of the eyes, and dark circles below them",
            Self::Object | Self::Click => {
                "Click things in the photo, or drag a rectangle around them"
            }
            Self::Remove => "Invent what is behind an object",
        }
    }

    /// Without clicks.
    pub fn is_automatic(self) -> bool {
        matches!(
            self,
            Self::Subject | Self::Surroundings | Self::Sky | Self::Skin | Self::Eyes
        )
    }

    /// For the question before the download.
    pub fn network(self) -> &'static Network {
        match self {
            Self::Subject | Self::Surroundings => &Network {
                name: "BiRefNet-V2 lite",
                task: "Finding the subject",
                megabytes: 72,
                license: "MIT and DINOv3 License",
                page: "https://huggingface.co/ZhengPeng7/BiRefNet-V2_lite-DIS5K",
            },
            Self::Sky => &Network {
                name: "EfficientSAM3",
                task: "Finding the sky",
                megabytes: 215,
                license: "Apache 2.0 and SAM License",
                page: "https://huggingface.co/Simon7108528/EfficientSAM3",
            },
            Self::Skin | Self::Eyes => &Network {
                name: "MediaPipe, with YuNet for faces",
                task: "Finding skin and eyes",
                megabytes: 22,
                license: "Apache 2.0 and MIT",
                page: "https://github.com/google-ai-edge/mediapipe",
            },
            Self::Object | Self::Click => &Network {
                name: "SAM 2.1 small",
                task: "Selecting objects",
                megabytes: 92,
                license: "Apache 2.0",
                page: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX",
            },
            Self::Remove => &Network {
                name: "OSOR-SDXL",
                task: "Removing objects",
                megabytes: 2741,
                license: "CreativeML Open RAIL++-M",
                page: "https://github.com/Zhouqm-Git/osor",
            },
        }
    }
}

pub struct Network {
    pub name: &'static str,
    pub task: &'static str,
    pub megabytes: u32,
    pub license: &'static str,
    pub page: &'static str,
}

/// What is going on, for the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    /// From 0 to 1.
    Downloading(f32),
    /// Looking for the subject or the sky. Clicks on objects are shown in the photo instead.
    Working {
        smart: Smart,
        /// The graphics card cannot be used.
        slow: bool,
    },
}

/// A click on an object, or a rectangle around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    pub layer: LayerId,
    /// Two corners in the photo, from 0 to 1. The same place twice if it was a click.
    pub corners: [[f64; 2]; 2],
    /// Take it away.
    pub erase: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    /// The user will probably click soon.
    Prepare,
    /// A whole layer, for something that `is_automatic`.
    Layer(Smart),
    Object(Click),
    /// The skin of somebody, once `Smart::Skin` has found the faces.
    Skin(Who),
    /// The same for the eyes.
    Eyes(Who),
    /// Only the faces, to look for blemishes.
    Faces,
    /// Those of somebody, and what finds sources for them.
    Blemishes(Who, Arc<Small>),
    Remove(Order),
}

pub enum Outcome {
    Mask(Arc<Found>),
    Faces(Vec<Face>),
    /// The parts that were found, and whether they should be shown.
    /// Then `Skin::face_size`.
    Skin(Vec<(Part, Arc<Found>, bool)>, Option<f32>),
    /// From the lowest to the highest.
    Eyes(Vec<EyeLayer>),
    /// Spots that remove them, and how strong they are, the strongest first.
    Blemishes(Vec<(f32, Arc<Spot>)>),
    Fill(Arc<Fill>),
}

/// A layer for a part of the eyes, and what it does.
pub struct EyeLayer {
    pub name: &'static str,
    pub found: Arc<Found>,
    pub part: Option<Part>,
    pub values: Values,
    pub opacity: f64,
}

/// What these layers do is meant to be too strong, so that their opacity can go both ways. Dark
/// circles have a slider for it instead, as the other tools for skin need the full opacity.
pub const EYES_OPACITY: f64 = 50.0;
const IRISES: [(usize, f64); 3] = [(EXPOSURE, 0.9), (SATURATION, 40.0), (CLARITY, 30.0)];
const WHITES: [(usize, f64); 2] = [(EXPOSURE, 0.5), (SATURATION, -60.0)];
/// How dark the circles are, in stops: at least this, or there is nothing to see, and how much of
/// it is corrected at most. The last one is also in the shader.
const DARK: [f32; 2] = [0.06, 0.8];
/// How much of it is corrected at first, in percent, and how much of their color.
const CIRCLES_START: f64 = 50.0;
/// How much their color is corrected at most. In deep shadows, it is not exact.
const MOST_COLOR: f64 = 4.0;

struct Job {
    path: PathBuf,
    photo: GpuPhoto,
    /// The network sees the photo without edits, except for the correction of the lens.
    values: Values,
    wish: Wish,
    /// See `State`.
    round: u64,
}

/// A photo, what was wanted, and what was found, if anything.
pub type Answer = (PathBuf, Wish, Result<Option<Outcome>, String>);

#[derive(Default)]
struct State {
    /// The first one is being worked on.
    jobs: VecDeque<Job>,
    /// Changes when everything is cancelled.
    round: u64,
    slow: bool,
    slow_removal: bool,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct MaskFinder {
    ctx: Context,
    subject: Download,
    sky: Download,
    skin: Download,
    object: Download,
    removal: Download,
    shared: Arc<Shared>,
    answers: mpsc::Receiver<(u64, Answer)>,
    thread: Option<JoinHandle<()>>,
    /// The photo that was last prepared for clicks.
    prepared: Option<u64>,
}

impl MaskFinder {
    /// `folder` is where the networks are, once they are downloaded.
    pub fn new(ctx: &Context, renderer: Renderer, engine: Engine, folder: &Path) -> Self {
        let download = |files: &[(&str, Source)]| {
            Download::new(files.iter().map(|(n, s)| (*s, folder.join(n))).collect())
        };
        let shared = Arc::new(Shared::default());
        let (sender, answers) = mpsc::channel();
        let networks = Networks::new(engine, folder);
        let thread = thread::spawn({
            let (shared, ctx) = (shared.clone(), ctx.clone());
            move || work(&shared, &sender, &renderer, networks, &ctx)
        });
        Self {
            ctx: ctx.clone(),
            subject: download(&SUBJECT),
            sky: download(&SKY),
            skin: download(&people::FILES),
            object: download(&OBJECT),
            // Also needs the mask of the object.
            removal: download(&[&OBJECT[..], &remover::FILES].concat()),
            shared,
            answers,
            thread: Some(thread),
            prepared: None,
        }
    }

    fn download(&self, smart: Smart) -> &Download {
        match smart {
            Smart::Subject | Smart::Surroundings => &self.subject,
            Smart::Sky => &self.sky,
            Smart::Skin | Smart::Eyes => &self.skin,
            Smart::Object | Smart::Click => &self.object,
            Smart::Remove => &self.removal,
        }
    }

    pub fn model(&self, smart: Smart) -> Model {
        self.download(smart).model()
    }

    pub fn start_download(&self, smart: Smart) {
        let object = self.object.clone();
        (self.download(smart)).start(&self.ctx, move || object.refresh());
    }

    pub fn cancel_download(&self, smart: Smart) {
        self.download(smart).cancel();
    }

    /// Whether the graphics card cannot be used for removing objects.
    pub fn removes_slowly(&self) -> bool {
        self.shared.lock().slow_removal
    }

    pub fn is_removing(&self) -> bool {
        let state = self.shared.lock();
        (state.jobs.iter()).any(|job| matches!(job.wish, Wish::Remove(_)))
    }

    /// Without the removal of objects, which is not in this panel.
    pub fn status(&self) -> Status {
        for download in [&self.subject, &self.sky, &self.skin, &self.object] {
            if let Model::Downloading(progress) = download.model() {
                return Status::Downloading(progress);
            }
        }
        let state = self.shared.lock();
        let layer = |job: &Job| match job.wish {
            Wish::Layer(smart) => Some(smart),
            Wish::Skin(_) => Some(Smart::Skin),
            Wish::Eyes(_) => Some(Smart::Eyes),
            _ => None,
        };
        match state.jobs.iter().find_map(layer) {
            Some(smart) => Status::Working {
                smart,
                slow: state.slow,
            },
            None => Status::Idle,
        }
    }

    /// The clicks that have no answer yet.
    pub fn clicks(&self) -> Vec<Click> {
        let state = self.shared.lock();
        let click = |job: &Job| match job.wish {
            Wish::Object(click) => Some(click),
            _ => None,
        };
        state.jobs.iter().filter_map(click).collect()
    }

    pub fn add(&self, path: &Path, photo: &GpuPhoto, values: Values, wish: Wish) {
        let mut state = self.shared.lock();
        let round = state.round;
        state.jobs.push_back(Job {
            path: path.to_owned(),
            photo: photo.clone(),
            values,
            wish,
            round,
        });
        self.shared.wake.notify_all();
    }

    /// Lets the first click on a photo react sooner. Can be called on every frame.
    pub fn prepare(&mut self, path: &Path, photo: &GpuPhoto, values: Values) {
        if self.object.is_ready() && self.prepared != Some(photo.id()) {
            self.prepared = Some(photo.id());
            self.add(path, photo, values, Wish::Prepare);
        }
    }

    pub fn cancel(&mut self) {
        self.subject.cancel();
        self.sky.cancel();
        self.skin.cancel();
        self.object.cancel();
        self.leave_photo();
    }

    /// Downloads go on.
    pub fn leave_photo(&mut self) {
        self.prepared = None;
        let mut state = self.shared.lock();
        state.round += 1;
        state.jobs.clear();
    }

    pub fn answer(&self) -> Option<Answer> {
        loop {
            let (round, answer) = self.answers.try_recv().ok()?;
            if round == self.shared.lock().round {
                return Some(answer);
            }
        }
    }
}

impl Drop for MaskFinder {
    /// Waits for the network, as the app must not end while the graphics card is still
    /// working for it.
    fn drop(&mut self) {
        self.cancel();
        self.removal.cancel();
        self.shared.lock().closed = true;
        self.shared.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn work(
    shared: &Shared,
    sender: &mpsc::Sender<(u64, Answer)>,
    renderer: &Renderer,
    mut networks: Networks,
    ctx: &Context,
) {
    loop {
        let mut state = shared.lock();
        let (path, photo, values, wish, round) = loop {
            if state.closed {
                return;
            }
            if let Some(job) = state.jobs.front() {
                let photo = job.photo.clone();
                break (
                    job.path.clone(),
                    photo,
                    job.values,
                    job.wish.clone(),
                    job.round,
                );
            }
            state = (shared.wake.wait(state)).unwrap_or_else(PoisonError::into_inner);
        };
        drop(state);
        let result = catch_unwind(AssertUnwindSafe(|| {
            networks.find(renderer, &photo, values, &wish, || {
                shared.lock().round != round
            })
        }));
        let result = result.unwrap_or_else(|_| Err("internal error".to_owned()));
        let mut state = shared.lock();
        state.slow = networks.subject.slow || networks.encoder.slow || networks.sky.slow;
        state.slow_removal = networks.remover.is_slow();
        // It is not there any more if it was cancelled.
        if state.round == round {
            state.jobs.pop_front();
        }
        // Clicks report the same problem.
        let is_silent = wish == Wish::Prepare;
        if !is_silent && sender.send((round, (path, wish, result))).is_err() {
            return;
        }
        drop(state);
        ctx.request_repaint();
    }
}

/// What all networks need to know about a photo, and what they have found out.
struct View {
    /// Of the photo, and whether its lens is corrected.
    photo: (u64, Values),
    /// Of the final mask.
    size: [usize; 2],
    /// The brightness of the photo in that size, from 0 to 1.
    guide: Vec<f32>,
    subject: Option<Option<Arc<Found>>>,
    sky: Option<Option<Arc<Found>>>,
    faces: Option<Vec<Face>>,
    /// What SAM knows about it: three lists of numbers, and their shapes.
    features: Option<Vec<Feature>>,
}

struct Networks {
    folder: PathBuf,
    subject: Runner,
    encoder: Runner,
    /// Always on the processor, which is fast enough.
    decoder: Runner,
    /// Looks at the photo.
    sky: Runner,
    /// Finds the sky in what the other one has seen.
    sky_decoder: Runner,
    people: People,
    remover: Remover,
    /// The last photo.
    view: Option<View>,
}

impl Networks {
    fn new(engine: Engine, folder: &Path) -> Self {
        let runner = |slow| Runner::new(engine.clone(), slow);
        Self {
            folder: folder.to_owned(),
            subject: runner(false),
            encoder: runner(false),
            decoder: runner(true),
            sky: runner(false),
            sky_decoder: runner(false),
            people: People::new(&engine, folder),
            remover: Remover::new(&engine, folder),
            view: None,
        }
    }

    fn find(
        &mut self,
        renderer: &Renderer,
        photo: &GpuPhoto,
        values: Values,
        wish: &Wish,
        is_stopped: impl Fn() -> bool,
    ) -> Result<Option<Outcome>, String> {
        let order = match wish {
            Wish::Remove(order) => order,
            Wish::Layer(Smart::Skin | Smart::Eyes) | Wish::Faces => {
                let faces = self.faces(renderer, photo, values)?;
                return Ok(Some(Outcome::Faces(faces)));
            }
            Wish::Skin(who) => return self.skin(renderer, photo, values, *who),
            Wish::Eyes(who) => return self.eyes(renderer, photo, values, *who),
            Wish::Blemishes(who, small) => {
                let found = self.blemishes(renderer, photo, values, *who, small)?;
                return Ok(Some(Outcome::Blemishes(found)));
            }
            _ => {
                let found = self.find_mask(renderer, photo, values, wish)?;
                return Ok(found.map(Outcome::Mask));
            }
        };
        let pixels = &order.pixels;
        let size = [pixels.width, pixels.height];
        let marked = match &order.target {
            Target::Object(corners) => {
                let mask = self.object_mask(renderer, photo, values, *corners)?;
                let view = self.view.as_ref().ok_or("no photo")?;
                if !view.has_enough(&mask) {
                    return Ok(None);
                }
                let corrected = values[DISTORTION_OFF] == 0.0;
                Marked::new(size, MARGIN, |place| {
                    let at = photo.on_photo(place, corrected);
                    let is_there = at.iter().all(|v| (0.0..1.0).contains(v));
                    is_there && {
                        let [x, y] = [0, 1].map(|i| (at[i] * view.size[i] as f64) as usize);
                        mask[y * view.size[0] + x] > LIKELY
                    }
                })
            }
            Target::Path(points, radius) => {
                let limits = [0, 1].map(|i| {
                    let along = points.iter().map(|point| point[i]);
                    let low = along.clone().fold(f64::MAX, f64::min) - radius;
                    low..along.fold(f64::MIN, f64::max) + radius
                });
                Marked::new(size, 0.0, |place| {
                    (0..2).all(|i| limits[i].contains(&place[i]))
                        && distance_to_path(place, points) < *radius
                })
            }
            Target::Again(fill) => Marked::new(size, 0.0, |place| fill.is_inside(place)),
        };
        if is_stopped() {
            return Ok(None);
        }
        let fill = (self.remover).remove(pixels, &marked, photo.flips(), order.id, is_stopped)?;
        Ok(fill.map(|fill| Outcome::Fill(Arc::new(fill))))
    }

    fn faces(
        &mut self,
        renderer: &Renderer,
        photo: &GpuPhoto,
        values: Values,
    ) -> Result<Vec<Face>, String> {
        if let Some(faces) = &self.view(renderer, photo, values)?.faces {
            return Ok(faces.clone());
        }
        let picture = |corners: Corners, side: usize| {
            renderer.picture(photo, corners, &values.into(), [side as u32; 2])
        };
        let faces = self.people.faces(photo.size(), &picture)?;
        self.view(renderer, photo, values)?.faces = Some(faces.clone());
        Ok(faces)
    }

    fn skin(
        &mut self,
        renderer: &Renderer,
        photo: &GpuPhoto,
        values: Values,
        who: Who,
    ) -> Result<Option<Outcome>, String> {
        let faces = self.faces(renderer, photo, values)?;
        let size = self.view(renderer, photo, values)?.size;
        let picture = |corners: Corners, side: usize| {
            renderer.picture(photo, corners, &values.into(), [side as u32; 2])
        };
        let skin = (self.people).skin(photo.size(), &picture, &faces, who, size)?;
        let view = self.view(renderer, photo, values)?;
        Ok(skin.and_then(|skin| {
            let face_size = skin.face_size;
            Some(Outcome::Skin(view.skin(skin)?, face_size))
        }))
    }

    fn eyes(
        &mut self,
        renderer: &Renderer,
        photo: &GpuPhoto,
        values: Values,
        who: Who,
    ) -> Result<Option<Outcome>, String> {
        let faces = self.faces(renderer, photo, values)?;
        let size = self.view(renderer, photo, values)?.size;
        let picture = |corners: Corners, side: usize| {
            renderer.picture(photo, corners, &values.into(), [side as u32; 2])
        };
        let eyes = (self.people).eyes(photo.size(), &picture, &faces, who, size)?;
        let layers = eyes.map(|eyes| eye_layers(eyes, size)).unwrap_or_default();
        Ok((!layers.is_empty()).then_some(Outcome::Eyes(layers)))
    }

    fn blemishes(
        &mut self,
        renderer: &Renderer,
        photo: &GpuPhoto,
        values: Values,
        who: Who,
        small: &Small,
    ) -> Result<Vec<(f32, Arc<Spot>)>, String> {
        let faces = self.faces(renderer, photo, values)?;
        let picture = |corners: Corners, side: usize| {
            renderer.picture(photo, corners, &values.into(), [side as u32; 2])
        };
        let size = photo.size();
        let (mut found, searched) = (self.people).blemishes(size, &picture, &faces, who)?;
        found.sort_by(|a, b| b.strength.total_cmp(&a.strength));
        let corrected = values[DISTORTION_OFF] == 0.0;
        let place = |one: &Blemish| {
            let at = [one.place[0] / size.x, one.place[1] / size.y].map(f64::from);
            let radius = f64::from(one.radius / size.max_elem());
            (photo.to_sensor(at, corrected), radius)
        };
        let places: Vec<_> = found.iter().map(place).collect();
        // A fold or a nostril would be copied into the skin.
        let is_skin = |place: [f64; 2], radius: f64| {
            let at = photo.on_photo(place, corrected);
            let at = [at[0] as f32 * size.x, at[1] as f32 * size.y];
            let radius = radius as f32 * size.max_elem();
            searched.iter().any(|face| face.is_skin(at, radius))
        };
        let spots = heal::remove_places(&places, Finding::Blemish, small, is_skin);
        let strengths = found.iter().map(|one| one.strength);
        Ok((strengths.zip(spots))
            .filter_map(|(strength, spot)| Some((strength, spot?)))
            .collect())
    }

    fn picture(
        renderer: &Renderer,
        photo: &GpuPhoto,
        values: Values,
        [width, height]: [usize; 2],
    ) -> Result<Vec<u8>, String> {
        let size = [width as u32, height as u32];
        renderer.picture(photo, WHOLE, &values.into(), size)
    }

    fn view(
        &mut self,
        renderer: &Renderer,
        photo: &GpuPhoto,
        values: Values,
    ) -> Result<&mut View, String> {
        let key = (photo.id(), values);
        let view = match self.view.take().filter(|view| view.photo == key) {
            Some(view) => view,
            None => View::new(key, photo.size(), |size| {
                Self::picture(renderer, photo, values, size)
            })?,
        };
        Ok(self.view.insert(view))
    }

    /// What SAM has to know about the photo before it can find objects.
    fn look(
        &mut self,
        renderer: &Renderer,
        photo: &GpuPhoto,
        values: Values,
    ) -> Result<(), String> {
        if self.view(renderer, photo, values)?.features.is_some() {
            return Ok(());
        }
        let input = input(&Self::picture(renderer, photo, values, [INPUT; 2])?);
        let model = self.folder.join(ENCODER_FILE);
        let features = self.encoder.run(&model, |session| encode(session, &input));
        self.encoder.close();
        self.view(renderer, photo, values)?.features = Some(features?);
        Ok(())
    }

    /// How likely each pixel of the view belongs to the object.
    fn object_mask(
        &mut self,
        renderer: &Renderer,
        photo: &GpuPhoto,
        values: Values,
        corners: [[f64; 2]; 2],
    ) -> Result<Vec<f32>, String> {
        self.look(renderer, photo, values)?;
        let view = self.view.as_ref().ok_or("no photo")?;
        let features = view.features.as_ref().ok_or("no photo")?;
        let model = self.folder.join(DECODER_FILE);
        let mask = (self.decoder).run(&model, |s| decode(s, features, corners))?;
        Ok(view.mask(&mask, COARSE))
    }

    /// The sky, and how likely there are trees. Both are squares with `SKY_INNER` pixels on each
    /// side. Nothing if there is no sky.
    fn sky_mask(
        &mut self,
        renderer: &Renderer,
        photo: &GpuPhoto,
        values: Values,
    ) -> Result<Option<[Vec<f32>; 2]>, String> {
        let prompt = fs::read(self.folder.join(SKY_PROMPT_FILE)).map_err(|e| e.to_string())?;
        let (prompt, trees) = (read_prompt(&prompt)?, read_prompt(TREES_PROMPT)?);
        let inner = SKY_INPUT - 2 * BORDER;
        let input = sky_input(&Self::picture(renderer, photo, values, [inner; 2])?);
        let model = self.folder.join(SKY_ENCODER_FILE);
        let features = self.sky.run(&model, |session| encode_sky(session, &input));
        // Frees the memory of the graphics card.
        self.sky.close();
        let features = features?;
        let model = self.folder.join(SKY_DECODER_FILE);
        let mask = self.sky_decoder.run(&model, |session| {
            let Some(sky) = decode_word(session, &features, &prompt, join_sky)? else {
                return Ok(None);
            };
            let trees = decode_word(session, &features, &trees, join_trees)?;
            Ok(Some([sky, trees]))
        });
        self.sky_decoder.close();
        mask
    }

    fn find_mask(
        &mut self,
        renderer: &Renderer,
        photo: &GpuPhoto,
        values: Values,
        wish: &Wish,
    ) -> Result<Option<Arc<Found>>, String> {
        match wish {
            Wish::Layer(Smart::Sky) => {
                if let Some(found) = &self.view(renderer, photo, values)?.sky {
                    return Ok(found.clone());
                }
                let mask = self.sky_mask(renderer, photo, values)?;
                let view = self.view(renderer, photo, values)?;
                let found = match mask {
                    Some([sky, trees]) => {
                        let picture = Self::picture(renderer, photo, values, view.size)?;
                        view.finish(&view.sky_mask(&sky, &trees, &picture))
                    }
                    None => None,
                };
                view.sky = Some(found.clone());
                Ok(found)
            }
            Wish::Layer(_) => {
                if let Some(found) = &self.view(renderer, photo, values)?.subject {
                    return Ok(found.clone());
                }
                let input = input(&Self::picture(renderer, photo, values, [INPUT; 2])?);
                let model = self.folder.join(SUBJECT_FILE);
                let mask = self.subject.run(&model, |session| {
                    let input = Tensor::from_array(([1, 3, INPUT, INPUT], input.clone()));
                    let input = input.map_err(|e| e.to_string())?;
                    let output = session.run(ort::inputs!["input_image" => input]);
                    let output = output.map_err(|e| e.to_string())?;
                    let (_, values) = numbers(&output[0])?;
                    is_valid(values, INPUT * INPUT)?;
                    Ok(values.to_vec())
                });
                // Frees the memory of the graphics card.
                self.subject.close();
                let view = self.view(renderer, photo, values)?;
                let found = view.finish(&view.mask(&mask?, INPUT));
                view.subject = Some(found.clone());
                Ok(found)
            }
            Wish::Object(click) => {
                let mask = self.object_mask(renderer, photo, values, click.corners)?;
                Ok(self.view(renderer, photo, values)?.finish(&mask))
            }
            _ => {
                self.look(renderer, photo, values)?;
                Ok(None)
            }
        }
    }
}

/// Without those that would do nothing.
fn eye_layers(eyes: Eyes, size: [usize; 2]) -> Vec<EyeLayer> {
    let layer = |name: &'static str, mask: &[f32], values: Values| {
        let pixels: Vec<u8> = mask.iter().map(|v| (v * 255.0 + 0.5) as u8).collect();
        let found = Arc::new(Found::new(&pixels, size)?);
        Some(EyeLayer {
            name,
            found,
            part: None,
            values,
            opacity: EYES_OPACITY,
        })
    };
    let edited = |edits: &[(usize, f64)]| {
        let mut values = UNEDITED;
        edits.iter().for_each(|(i, value)| values[*i] = *value);
        values
    };
    let darkest = eyes::darkest(&eyes.circles);
    let circles = (darkest >= DARK[0]).then(|| {
        // The darker it is, the more the mask covers, so that all becomes as bright as the cheek.
        let mask = (eyes.below.iter().zip(&eyes.circles)).map(|(below, dark)| {
            BELOW_EYES * below + (1.0 - BELOW_EYES) * (dark / DARK[1]).min(1.0)
        });
        let mask: Vec<f32> = mask.collect();
        let mut values = edited(&[(DARK_CIRCLES, CIRCLES_START)]);
        if let Some(size) = eyes.face_size {
            values[SMOOTH_SIZE] = smooth_size(size);
        }
        // The color that the circles have on their own.
        if let Some(balance) = balance(eyes.tone.map(|v| 0.18 * v.exp2())) {
            balance.apply(&mut values);
            // Dark circles are bluish or purple. The other way round, the cheek is just red.
            let part = CIRCLES_START / 100.0;
            values[TEMPERATURE] = (part * values[TEMPERATURE]).round().clamp(0.0, MOST_COLOR);
            values[TINT] = (part * values[TINT]).round().clamp(-MOST_COLOR, 0.0);
        }
        Some(EyeLayer {
            part: Some(Part::BelowEyes),
            opacity: 100.0,
            ..layer("Dark circles", &mask, values)?
        })
    });
    let all = [
        circles.flatten(),
        layer("Eye whites", &eyes.whites, edited(&WHITES)),
        layer("Irises", &eyes.irises, edited(&IRISES)),
    ];
    all.into_iter().flatten().collect()
}

/// For the errors of ONNX Runtime.
pub fn numbers(value: &ort::value::DynValue) -> Result<(Vec<usize>, &[f32]), String> {
    let (shape, values) = value
        .try_extract_tensor::<f32>()
        .map_err(|e| e.to_string())?;
    Ok((shape.iter().map(|v| *v as usize).collect(), values))
}

pub fn is_valid(values: &[f32], count: usize) -> Result<(), String> {
    let is_valid = values.len() == count && values.iter().all(|v| v.is_finite());
    is_valid.then_some(()).ok_or("invalid result".to_owned())
}

/// From red, green, blue and alpha to one channel after the other.
fn input(picture: &[u8]) -> Vec<f32> {
    let channel = |i: usize| {
        let value = move |pixel: &[u8]| (f32::from(pixel[i]) / 255.0 - AVERAGES[i]) / RANGES[i];
        picture.chunks_exact(4).map(value)
    };
    (0..3).flat_map(channel).collect()
}

/// The same for EfficientSAM3, which was trained with other ranges. Mirrored at the edges.
fn sky_input(picture: &[u8]) -> Vec<f32> {
    let inner = SKY_INPUT - 2 * BORDER;
    let mirrored = |i: usize| match i.checked_sub(BORDER) {
        None => BORDER - i,
        Some(i) if i < inner => i,
        Some(i) => 2 * inner - 2 - i,
    };
    let places: Vec<usize> = (0..SKY_INPUT).map(mirrored).collect();
    let mut input = Vec::with_capacity(3 * SKY_INPUT * SKY_INPUT);
    for channel in 0..3 {
        for y in &places {
            let row = &picture[y * inner * 4..][..inner * 4];
            input.extend((places.iter()).map(|x| f32::from(row[x * 4 + channel]) / 127.5 - 1.0));
        }
    }
    input
}

/// The shape and the numbers of what a network has found out about a photo.
type Feature = (Vec<usize>, Vec<f32>);

fn encode(session: &mut ort::session::Session, input: &[f32]) -> Result<Vec<Feature>, String> {
    let input = Tensor::from_array(([1, 3, INPUT, INPUT], input.to_vec()));
    let input = input.map_err(|e| e.to_string())?;
    let output = session.run(ort::inputs!["pixel_values" => input]);
    let output = output.map_err(|e| e.to_string())?;
    let list = (0..3).map(|i| {
        let value = output.get(format!("image_embeddings.{i}"));
        let (shape, values) = numbers(value.ok_or("missing result")?)?;
        is_valid(values, shape.iter().product())?;
        Ok((shape, values.to_vec()))
    });
    list.collect()
}

/// The results of the encoder for the sky that its decoder needs.
const SKY_FEATURES: [&str; 4] = ["fpn_0", "fpn_1", "fpn_2", "pos_2"];

fn encode_sky(session: &mut ort::session::Session, input: &[f32]) -> Result<Vec<Feature>, String> {
    let input = Tensor::from_array(([1, 3, SKY_INPUT, SKY_INPUT], input.to_vec()));
    let input = input.map_err(|e| e.to_string())?;
    let output = session.run(ort::inputs!["image" => input]);
    let output = output.map_err(|e| e.to_string())?;
    let list = SKY_FEATURES.iter().map(|name| {
        let (shape, values) = numbers(output.get(name).ok_or("missing result")?)?;
        is_valid(values, shape.iter().product())?;
        Ok((shape, values.to_vec()))
    });
    list.collect()
}

fn read_prompt(bytes: &[u8]) -> Result<Vec<f32>, String> {
    let numbers = bytes.chunks_exact(4);
    let prompt: Vec<f32> = numbers
        .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        .collect();
    is_valid(&prompt, PROMPT[0] * PROMPT[1] + PROMPT[0])?;
    Ok(prompt)
}

/// Finds what a word means in the photo. `join` gets whether there is any, and for each mask,
/// whether it shows it.
fn decode_word<T>(
    session: &mut ort::session::Session,
    features: &[Feature],
    prompt: &[f32],
    join: fn(f32, &[f32], &[f32]) -> T,
) -> Result<T, String> {
    let error = |e: ort::Error| e.to_string();
    let feature = |i: usize| {
        let (shape, values) = &features[i];
        Tensor::from_array((shape.clone(), values.clone())).map_err(error)
    };
    let [tokens, width] = PROMPT;
    let (words, unused) = prompt.split_at(tokens * width);
    let words = Tensor::from_array(([tokens, 1, width], words.to_vec()));
    let unused = Tensor::from_array(([1, tokens], unused.to_vec()));
    let boxes = Tensor::from_array(([EXAMPLES, 1, 4], vec![0.0_f32; EXAMPLES * 4]));
    let labels = Tensor::from_array(([EXAMPLES, 1], vec![0_i64; EXAMPLES]));
    let no_examples = Tensor::from_array(([1, EXAMPLES], vec![1.0_f32; EXAMPLES]));
    let output = session
        .run(ort::inputs![
            SKY_FEATURES[0] => feature(0)?,
            SKY_FEATURES[1] => feature(1)?,
            SKY_FEATURES[2] => feature(2)?,
            SKY_FEATURES[3] => feature(3)?,
            "language_features" => words.map_err(error)?,
            "language_padding" => unused.map_err(error)?,
            "exemplar_boxes" => boxes.map_err(error)?,
            "exemplar_labels" => labels.map_err(error)?,
            "exemplar_mask" => no_examples.map_err(error)?,
        ])
        .map_err(error)?;
    let result = |name: &str| numbers(output.get(name).ok_or("missing result")?);
    let (_, presence) = result("presence_logit")?;
    let (_, scores) = result("pred_logits")?;
    let (_, masks) = result("pred_masks")?;
    is_valid(presence, 1)?;
    is_valid(scores, scores.len())?;
    is_valid(masks, scores.len() * SKY_COARSE * SKY_COARSE)?;
    Ok(join(presence[0], scores, masks))
}

/// Everything in a mask but the border.
fn without_border(mask: &[f32]) -> impl Iterator<Item = &f32> {
    let rows = mask.chunks_exact(SKY_COARSE).skip(COARSE_BORDER);
    rows.take(SKY_INNER)
        .flat_map(|row| &row[COARSE_BORDER..SKY_COARSE - COARSE_BORDER])
}

/// How likely there are trees, from 0 to 1. All masks count, but only as much as the network is
/// sure about them.
fn join_trees(presence: f32, scores: &[f32], masks: &[f32]) -> Vec<f32> {
    let mut joined = vec![0.0_f32; SKY_INNER * SKY_INNER];
    for (mask, score) in masks.chunks_exact(SKY_COARSE * SKY_COARSE).zip(scores) {
        let score = likely(*score) * likely(presence);
        // Cannot change anything.
        if score < TREES[0] {
            continue;
        }
        let pixels = joined.iter_mut().zip(without_border(mask));
        pixels.for_each(|(a, b)| *a = a.max(likely(*b) * score));
    }
    joined
}

/// Puts the masks together that the network is sure about, and cuts off the border.
fn join_sky(presence: f32, scores: &[f32], masks: &[f32]) -> Option<Vec<f32>> {
    let masks = masks.chunks_exact(SKY_COARSE * SKY_COARSE).zip(scores);
    let sure = masks.filter(|(_, score)| likely(**score) * likely(presence) > SURE);
    let mut joined: Option<Vec<f32>> = None;
    for (mask, _) in sure {
        let joined = joined.get_or_insert_with(|| vec![f32::MIN; SKY_INNER * SKY_INNER]);
        joined
            .iter_mut()
            .zip(without_border(mask))
            .for_each(|(a, b)| *a = a.max(*b));
    }
    joined
}

/// From what a network returns to a part from 0 to 1.
fn likely(value: f32) -> f32 {
    1.0 / (1.0 + (-value).exp())
}

/// From 0 at the first limit to 1 at the second one.
pub fn ramp(value: f32, [low, high]: [f32; 2]) -> f32 {
    ((value - low) / (high - low)).clamp(0.0, 1.0)
}

/// The least or most, depending on `choose`, of all pixels of a square within this distance.
fn around(values: &[f32], side: usize, reach: usize, choose: fn(f32, f32) -> f32) -> Vec<f32> {
    let near = |i: usize, reach: usize| i.saturating_sub(reach)..(i + reach + 1).min(side);
    let pixel = |i: usize| {
        let (x, y) = (i % side, i / side);
        near(y, reach).fold(values[i], |value, row| {
            let width = (reach * reach - row.abs_diff(y).pow(2)).isqrt();
            let row = &values[row * side..][near(x, width)];
            row.iter().copied().fold(value, choose)
        })
    };
    (0..side * side).into_par_iter().map(pixel).collect()
}

/// Where more of the sky is searched by its color: in trees, in the rim between them and the sky,
/// and where the network is unsure. All are squares from 0 to 1.
fn to_search(sky: &[f32], trees: &[f32]) -> Vec<f32> {
    let side = SKY_INNER;
    let trees: Vec<f32> = trees.iter().map(|v| ramp(*v, TREES)).collect();
    let pairs = sky.iter().zip(&trees);
    let known: Vec<f32> = pairs.map(|(s, t)| ramp(*s, [0.5, 0.8]).max(*t)).collect();
    // Fills what is narrow between them.
    let close = |values: &[f32]| {
        let wider = around(values, side, RIM, f32::max);
        around(&wider, side, RIM, f32::min)
    };
    let closed = close(&known);
    let near = around(&trees, side, RIM_REACH, f32::max);
    let wider = around(&trees, side, 2, f32::max);
    let pixels = (0..side * side).map(|i| [wider[i].max(near[i].min(closed[i]))]);
    let soft = blur(pixels.collect(), side, 1.0);
    let sure: Vec<f32> = sky.iter().map(|v| ramp(*v, [0.5, 0.8])).collect();
    let between = close(&sure);
    let pixel = |i: usize| {
        let unsure = ramp(sky[i], UNSURE).min(ramp(between[i], [0.3, 0.7]));
        (soft[i][0] * 1.3).min(1.0).max(unsure)
    };
    (0..side * side).map(pixel).collect()
}

/// The most likely of the three masks for a place or rectangle.
fn decode(
    session: &mut ort::session::Session,
    features: &[Feature],
    corners: [[f64; 2]; 2],
) -> Result<Vec<f32>, String> {
    let error = |e: ort::Error| e.to_string();
    let feature = |i: usize| {
        let (shape, values) = &features[i];
        Tensor::from_array((shape.clone(), values.clone())).map_err(error)
    };
    // The numbers that SAM expects for a place, and for the first and second corner.
    let (points, labels) = match corners[0] == corners[1] {
        true => (&corners[..1], vec![1_i64]),
        false => (&corners[..], vec![2, 3]),
    };
    let count = points.len();
    let points = points.as_flattened().iter();
    let points: Vec<f32> = points.map(|v| (v * INPUT as f64) as f32).collect();
    let no_boxes = Tensor::from_array(([1_usize, 0, 4], Vec::<f32>::new()));
    let output = session
        .run(ort::inputs![
            "input_points" => Tensor::from_array(([1, 1, count, 2], points)).map_err(error)?,
            "input_labels" => Tensor::from_array(([1, 1, count], labels)).map_err(error)?,
            "input_boxes" => no_boxes.map_err(error)?,
            "image_embeddings.0" => feature(0)?,
            "image_embeddings.1" => feature(1)?,
            "image_embeddings.2" => feature(2)?,
        ])
        .map_err(error)?;
    let (_, scores) = numbers(output.get("iou_scores").ok_or("missing result")?)?;
    let (_, masks) = numbers(output.get("pred_masks").ok_or("missing result")?)?;
    is_valid(masks, scores.len() * COARSE * COARSE)?;
    let best = (0..scores.len()).max_by(|a, b| scores[*a].total_cmp(&scores[*b]));
    let start = best.ok_or("missing result")? * COARSE * COARSE;
    Ok(masks[start..start + COARSE * COARSE].to_vec())
}

impl View {
    fn new(
        key: (u64, Values),
        photo: Vec2,
        picture: impl Fn([usize; 2]) -> Result<Vec<u8>, String>,
    ) -> Result<Self, String> {
        let size = Raster::new(photo, MASK_SIZE).size();
        let brightness = |pixel: &[u8]| {
            let [red, green, blue] = [0, 1, 2].map(|i| f32::from(pixel[i]));
            (0.3 * red + 0.6 * green + 0.1 * blue) / 255.0
        };
        Ok(Self {
            photo: key,
            size,
            guide: picture(size)?.chunks_exact(4).map(brightness).collect(),
            subject: None,
            sky: None,
            faces: None,
            features: None,
        })
    }

    /// How likely each pixel belongs to it, from what a network returns: a square with this many
    /// pixels on each side, where positive numbers belong to the mask.
    fn mask(&self, result: &[f32], side: usize) -> Vec<f32> {
        let mask: Vec<f32> = result.iter().map(|v| likely(*v)).collect();
        // The edges are not known more exactly than this.
        let reach = self.size[0].max(self.size[1]) as f32 / side as f32;
        follow(
            &self.guide,
            enlarge(&mask, side, self.size),
            self.size[0],
            reach,
        )
    }

    /// The same for the sky, whose edges are often twigs and leaves, much finer than what the
    /// network knows. So near the edges, the colors decide: is a pixel more like the sky nearby,
    /// or like what stands in front of it? `picture` has the size of the view.
    /// The network sees no sky in trees at all, so the gaps in them are added, and those around
    /// thin things.
    fn sky_mask(&self, result: &[f32], trees: &[f32], picture: &[u8]) -> Vec<f32> {
        let side = SKY_INNER;
        let [width, height] = self.size;
        let coarse: Vec<f32> = result.iter().map(|v| likely(*v)).collect();
        let sky = enlarge(&around(&coarse, side, 1, f32::min), side, self.size);
        let other = enlarge(&around(&coarse, side, 1, f32::max), side, self.size);

        let color = |i: usize| [0, 1, 2].map(|c| f32::from(picture[i * 4 + c]) / 255.0);
        // The colors of what is surely the sky or not, and how much of it there is nearby.
        let reach = width.max(height) as f32 * SKY_REACH;
        let average = |is_sure: &(dyn Fn(usize) -> bool + Sync)| {
            let pixel = |i: usize| match is_sure(i) {
                true => {
                    let [red, green, blue] = color(i);
                    [red, green, blue, 1.0]
                }
                false => [0.0; 4],
            };
            let pixels = (0..width * height).into_par_iter().map(pixel).collect();
            blur(pixels, width, reach)
        };
        let skies = average(&|i| sky[i] > 0.7);
        let others = average(&|i| other[i] < 0.3);
        let rough = self.mask(result, side);
        let pixel = |i: usize| {
            let (a, b) = (skies[i], others[i]);
            let amount = a[3].min(b[3]);
            if amount <= 1e-4 {
                return rough[i];
            }
            let pixel = color(i);
            let (mut along, mut contrast) = (0.0, 0.0);
            for c in 0..3 {
                let (from, to) = (b[c] / b[3], a[c] / a[3]);
                along += (pixel[c] - from) * (to - from);
                contrast += (to - from) * (to - from);
            }
            let by_color = ramp(along / contrast.max(1e-6), [0.25, 0.75]);
            // Clouds may have any color.
            let by_color = by_color.max(ramp(sky[i], [0.8, 0.95]));
            let trust = ramp(amount, [0.0, 0.05]) * ramp(contrast, SKY_CONTRAST);
            rough[i] + (by_color - rough[i]) * trust
        };
        let mut mask: Vec<f32> = (0..width * height).into_par_iter().map(pixel).collect();
        let near = enlarge(&to_search(&coarse, trees), side, self.size);
        let gaps = self.gaps(&sky, &near, picture);
        let pixels = mask.par_iter_mut().zip(gaps);
        pixels.for_each(|(mask, gap)| *mask = mask.max(gap));
        mask
    }

    /// The sky between twigs and leaves: what is as bright as the sky nearby and has its color.
    /// `sky` is where the sky surely is, and `near` where to search.
    fn gaps(&self, sky: &[f32], near: &[f32], picture: &[u8]) -> Vec<f32> {
        let [width, height] = self.size;
        // Red, green and blue, the brightness, and how warm the color is.
        let color = |i: usize| {
            let [r, g, b] = [0, 1, 2].map(|c| f32::from(picture[i * 4 + c]) / 255.0);
            let light = 0.3 * r + 0.6 * g + 0.1 * b;
            ([r, g, b], light, (r - b) / (light + 0.05))
        };
        let pixel = |i: usize| match sky[i] > 0.7 {
            true => {
                let ([r, g, b], light, warm) = color(i);
                [r, g, b, light * light, warm, warm * warm, 1.0]
            }
            false => [0.0; 7],
        };
        let pixels: Vec<[f32; 7]> = (0..width * height).into_par_iter().map(pixel).collect();
        let mut sums = vec![[0.0_f32; 7]; pixels.len()];
        for (reach, part) in SKY_COLORS {
            let blurred = blur(pixels.clone(), width, reach * width.max(height) as f32);
            let pairs = sums.par_iter_mut().zip(blurred);
            pairs.for_each(|(sum, v)| (0..7).for_each(|i| sum[i] += v[i] * part));
        }
        let pixel = |i: usize| {
            let amount = sums[i][6];
            if near[i] <= 0.0 || amount <= 1e-7 {
                return 0.0;
            }
            let [r, g, b, square, sky_warm, warm_square, _] = sums[i].map(|v| v / amount);
            let sky_light = (0.3 * r + 0.6 * g + 0.1 * b).max(0.02);
            // How much the sky varies, as with white clouds.
            let varies = (square - sky_light * sky_light).max(0.0).sqrt();
            let warm_varies = (warm_square - sky_warm * sky_warm).max(0.0).sqrt();

            let (pixel, light, warm) = color(i);
            let least = (sky_light - 1.5 * varies).max(0.5 * sky_light);
            let is_bright = ramp(light / least, [0.45, 0.8]);
            let differs = pixel.iter().zip([r, g, b]);
            let differs =
                differs.map(|(a, b)| (a / (light + 0.05) - b / (sky_light + 0.05)).powi(2));
            let differs = differs.sum::<f32>().sqrt() - varies / sky_light;
            let has_color = 1.0 - ramp(differs, [0.25, 0.5]);
            // Walls are warmer than the sky. But near the horizon, it may glow.
            let glows = 0.25 * ramp(light / sky_light, [0.9, 1.2]);
            let too_warm = warm - sky_warm - (1.5 * warm_varies).min(0.3) - glows;
            is_bright * has_color * (1.0 - ramp(too_warm, [0.1, 0.25])) * near[i]
        };
        (0..width * height).into_par_iter().map(pixel).collect()
    }

    /// The face and the body as masks of their own. Together, they cover all of the skin: where one
    /// of them ends, the other one starts without a seam.
    fn skin(&self, skin: Skin) -> Option<Vec<(Part, Arc<Found>, bool)>> {
        let width = self.size[0];
        // The edges are not known more exactly than this.
        let [face, body] = skin.blocks.map(|block| (1.5 * block).clamp(1.0, 40.0));
        let clear = |v: &f32| ramp(*v, CLEAR);
        let face: Vec<f32> = follow(&self.guide, skin.face, width, face)
            .par_iter()
            .map(clear)
            .collect();
        let body = follow(&self.guide, skin.body, width, body);
        let body: Vec<f32> = (body.par_iter().zip(&face))
            .map(|(body, face)| {
                // Both add up like two strokes of a brush.
                let all = (clear(body) + face).min(1.0);
                if *face < 0.999 {
                    (all - face) / (1.0 - face)
                } else {
                    0.0
                }
            })
            .collect();
        let parts = [(Part::Face, face, true), (Part::Body, body, skin.with_body)];
        let found = parts.into_iter().filter_map(|(part, mask, shown)| {
            let covered = mask.iter().filter(|v| **v > 0.5).count();
            if (covered as f32) < LEAST_SKIN * mask.len() as f32 {
                return None;
            }
            let pixels: Vec<u8> = mask.iter().map(|v| (v * 255.0 + 0.5) as u8).collect();
            Some((part, Arc::new(Found::new(&pixels, self.size)?), shown))
        });
        let found: Vec<_> = found.collect();
        found.iter().any(|(.., shown)| *shown).then_some(found)
    }

    fn has_enough(&self, mask: &[f32]) -> bool {
        let covered = mask.iter().filter(|v| **v > 0.5).count();
        covered as f32 >= LEAST * mask.len() as f32
    }

    fn finish(&self, mask: &[f32]) -> Option<Arc<Found>> {
        if !self.has_enough(mask) {
            return None;
        }
        let pixel = |v: &f32| {
            let t = ((v - CLEAR[0]) / (CLEAR[1] - CLEAR[0])).clamp(0.0, 1.0);
            (t * 255.0 + 0.5) as u8
        };
        let pixels: Vec<u8> = mask.iter().map(pixel).collect();
        Found::new(&pixels, self.size).map(Arc::new)
    }
}

/// Stretches a square to this size, with values in between.
pub fn enlarge(values: &[f32], side: usize, [width, height]: [usize; 2]) -> Vec<f32> {
    let near = |i: usize, size: usize| {
        let at = (i as f32 + 0.5) * side as f32 / size as f32 - 0.5;
        let at = at.clamp(0.0, (side - 1) as f32);
        (at as usize, (at as usize + 1).min(side - 1), at.fract())
    };
    let columns: Vec<_> = (0..width).map(|x| near(x, width)).collect();
    let mut result = vec![0.0; width * height];
    let rows = result.par_chunks_exact_mut(width).enumerate();
    rows.for_each(|(y, row)| {
        let (top, bottom, down) = near(y, height);
        for (value, (left, right, along)) in row.iter_mut().zip(&columns) {
            let mix = |row: usize| {
                let row = &values[row * side..];
                row[*left] * (1.0 - along) + row[*right] * along
            };
            *value = mix(top) * (1.0 - down) + mix(bottom) * down;
        }
    });
    result
}

/// Moves the edges of a mask to those in the photo nearby, with a guided filter (He et al.,
/// 2010).
fn follow(guide: &[f32], mask: Vec<f32>, width: usize, reach: f32) -> Vec<f32> {
    let pairs = guide.par_iter().zip(&mask);
    let products = pairs.map(|(g, m)| [*g, *m, g * m, g * g]).collect();
    let lines: Vec<[f32; 2]> = blur(products, width, reach)
        .into_par_iter()
        .map(|[guide, mask, both, square]| {
            let slope = (both - guide * mask) / ((square - guide * guide).max(0.0) + CONTRAST);
            [slope, mask - slope * guide]
        })
        .collect();
    let lines = blur(lines, width, reach);
    let pixels = lines.par_iter().zip(guide);
    pixels
        .map(|([slope, start], g)| slope * g + start)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layers_for_eyes_do_what_is_needed() {
        let eyes = |dark: f32, tone: [f32; 3]| Eyes {
            irises: vec![0.0, 1.0, 0.0, 0.0],
            whites: vec![0.0; 4],
            below: vec![0.0, 0.0, 1.0, 1.0],
            circles: vec![0.0, 0.0, dark, dark / 2.0],
            tone,
            face_size: Some(0.25),
        };
        let names = |layers: &[EyeLayer]| layers.iter().map(|l| l.name).collect::<Vec<_>>();
        // Bluish circles get warmer. There is no white, so no layer for it.
        let layers = eye_layers(eyes(0.5, [-0.7, -0.5, -0.3]), [2, 2]);
        assert_eq!(names(&layers), ["Dark circles", "Irises"]);
        let values = layers[0].values;
        assert_eq!(values[DARK_CIRCLES], CIRCLES_START);
        // The tools for skin work there with their full strength.
        assert_eq!(
            (layers[0].part, layers[0].opacity),
            (Some(Part::BelowEyes), 100.0)
        );
        assert_eq!(layers[1].opacity, EYES_OPACITY);
        assert!(values[TEMPERATURE] > 0.0 && values[TEMPERATURE] <= MOST_COLOR);
        // If the cheek is redder, the circles do not become red as well.
        let layers = eye_layers(eyes(3.0, [-3.5, -3.0, -3.2]), [2, 2]);
        let values = layers[0].values;
        assert!(values[TEMPERATURE] >= 0.0 && values[TINT] <= 0.0);
        // Nothing to see.
        let layers = eye_layers(eyes(0.03, [0.0; 3]), [2, 2]);
        assert_eq!(names(&layers), ["Irises"]);
    }

    #[test]
    fn edges_follow_the_photo() {
        // The photo has an edge at 330 of 600; the network only knows it roughly.
        let size = [600, 400];
        let guide = (0..size[0] * size[1]).map(|i| if i % 600 < 330 { 0.2 } else { 0.7 });
        let view = View {
            photo: (0, crate::tools::UNEDITED),
            size,
            guide: guide.collect(),
            subject: None,
            sky: None,
            faces: None,
            features: None,
        };
        let side = 40;
        let rough = |i: usize| (22.6 - (i % side) as f32 - 0.5) * 1.5;
        let result: Vec<f32> = (0..side * side).map(rough).collect();
        let found = view.finish(&view.mask(&result, side)).unwrap();
        let mut strokes = crate::brush::Strokes::default();
        strokes.push(crate::brush::Stroke::from_found(found, false));
        let mut raster = Raster::new(Vec2::new(600.0, 400.0), 600);
        raster.update(&strokes);
        let row = &raster.pixels(raster.whole())[200 * 600..201 * 600];
        assert!(row[..300].iter().all(|v| *v == 255));
        assert!(row[390..].iter().all(|v| *v == 0));
        assert!(
            row[326] > row[333].saturating_add(100),
            "{:?}",
            &row[320..340]
        );
        // Nothing at all.
        assert_eq!(
            view.finish(&view.mask(&vec![-9.0; side * side], side)),
            None
        );
    }

    #[test]
    fn the_sky_ends_at_twigs() {
        // Blue sky above dark ground at 300, and a twig of 2 pixels that the network missed.
        let size = [600, 600];
        let is_dark = |x: usize, y: usize| y >= 300 || (y >= 285 && (200..202).contains(&x));
        let picture: Vec<u8> = (0..600 * 600)
            .flat_map(|i| match is_dark(i % 600, i / 600) {
                true => [30, 30, 20, 255],
                false => [90, 140, 220, 255],
            })
            .collect();
        let view = View {
            photo: (0, crate::tools::UNEDITED),
            size,
            guide: picture
                .chunks_exact(4)
                .map(|p| f32::from(p[2]) / 255.0)
                .collect(),
            subject: None,
            sky: None,
            faces: None,
            features: None,
        };
        // It ends 12 pixels too early.
        let edge = 288.0 * SKY_INNER as f32 / 600.0;
        let rough = |i: usize| edge - (i / SKY_INNER) as f32 - 0.5;
        let result: Vec<f32> = (0..SKY_INNER * SKY_INNER).map(rough).collect();
        let trees = vec![0.0; SKY_INNER * SKY_INNER];
        let mask = view.sky_mask(&result, &trees, &picture);
        let at = |x: usize, y: usize| mask[y * 600 + x];
        assert!(at(300, 100) > 0.9 && at(300, 298) > 0.9, "{}", at(300, 298));
        assert!(at(300, 302) < 0.1 && at(300, 500) < 0.1);
        assert!(at(201, 295) < 0.1, "{}", at(201, 295));
    }

    #[test]
    fn the_sky_is_found_in_trees() {
        // A tree from 200 to 400 in front of blue sky and, below 300, of a yellow wall. Of 10
        // columns, 3 are twigs. On the right, there is a blue house.
        let is_twig = |x: usize| (200..400).contains(&x) && x % 10 < 3;
        let picture: Vec<u8> = (0..600 * 600)
            .flat_map(|i| match (i % 600, i / 600) {
                (x, _) if is_twig(x) => [30, 30, 20, 255],
                (_, 300..) => [150, 140, 80, 255],
                _ => [90, 140, 220, 255],
            })
            .collect();
        let view = View {
            photo: (0, crate::tools::UNEDITED),
            size: [600, 600],
            guide: vec![0.5; 600 * 600],
            subject: None,
            sky: None,
            faces: None,
            features: None,
        };
        // The network knows the sky until 185, and the tree from 200.
        let at = |i: usize| {
            (
                i % SKY_INNER * 600 / SKY_INNER,
                i / SKY_INNER * 600 / SKY_INNER,
            )
        };
        let square = |value: &dyn Fn(usize, usize) -> f32| -> Vec<f32> {
            let pixels = (0..SKY_INNER * SKY_INNER).map(at);
            pixels.map(|(x, y)| value(x, y)).collect()
        };
        let sky = square(&|x, y| if x < 185 && y < 300 { 9.0 } else { -9.0 });
        let trees = square(&|x, _| if (200..400).contains(&x) { 0.5 } else { 0.0 });
        let mask = view.sky_mask(&sky, &trees, &picture);
        let at = |x: usize, y: usize| mask[y * 600 + x];
        for x in [100, 192, 206, 306, 386] {
            assert!(at(x, 150) > 0.9, "{x}: {}", at(x, 150));
        }
        for (x, y) in [(301, 150), (306, 450), (500, 150), (100, 450)] {
            assert!(at(x, y) < 0.1, "{x}, {y}: {}", at(x, y));
        }
    }

    #[test]
    fn colors_decide_where_the_network_is_unsure() {
        // Sky until 100, with something thin in it, and then unsure all the way.
        let sky = (0..SKY_INNER * SKY_INNER).map(|i| match i % SKY_INNER {
            48..52 => 0.3,
            0..100 => 0.95,
            _ => 0.3,
        });
        let sky: Vec<f32> = sky.collect();
        let search = to_search(&sky, &vec![0.0; SKY_INNER * SKY_INNER]);
        let row = &search[100 * SKY_INNER..][..SKY_INNER];
        assert_eq!((row[50], row[200]), (1.0, 0.0));
    }

    #[test]
    fn only_sure_masks_become_the_sky() {
        let size = SKY_COARSE * SKY_COARSE;
        let mask = |pixel: fn(usize, usize) -> bool| {
            (0..size).map(move |i| match pixel(i % SKY_COARSE, i / SKY_COARSE) {
                true => 5.0,
                false => -5.0,
            })
        };
        // The first row without the border, the last column of it, and everything.
        let masks = mask(|_, y| y == COARSE_BORDER)
            .chain(mask(|x, _| x == SKY_COARSE - COARSE_BORDER - 1))
            .chain(mask(|_, _| true));
        let masks: Vec<f32> = masks.collect();
        let sky = join_sky(9.0, &[2.0, 2.0, -2.0], &masks).unwrap();
        assert_eq!(sky.len(), SKY_INNER * SKY_INNER);
        for (i, value) in sky.iter().enumerate() {
            let is_sky = i < SKY_INNER || i % SKY_INNER == SKY_INNER - 1;
            assert_eq!(*value > 0.0, is_sky, "{i}");
        }
        assert_eq!(join_sky(-2.0, &[2.0, 2.0, -2.0], &masks), None);
    }

    #[test]
    fn photos_are_mirrored_at_the_edges() {
        let inner = SKY_INPUT - 2 * BORDER;
        let value = |x: usize, y: usize| [(x % 251) as u8, (y % 241) as u8, 0, 255];
        let picture: Vec<u8> = (0..inner * inner)
            .flat_map(|i| value(i % inner, i / inner))
            .collect();
        let input = sky_input(&picture);
        assert_eq!(input.len(), 3 * SKY_INPUT * SKY_INPUT);
        let at = |x: usize, y: usize| {
            let i = y * SKY_INPUT + x;
            [0, 1].map(|c| ((input[c * SKY_INPUT * SKY_INPUT + i] + 1.0) * 127.5).round() as u8)
        };
        let expected = |x: usize, y: usize| [value(x, y)[0], value(x, y)[1]];
        assert_eq!(at(BORDER, BORDER), expected(0, 0));
        assert_eq!(at(0, BORDER + 7), expected(BORDER, 7));
        let last = SKY_INPUT - 1;
        assert_eq!(
            at(last, last),
            expected(inner - 1 - BORDER, inner - 1 - BORDER)
        );
    }

    #[test]
    fn squares_are_enlarged_evenly() {
        let values = [0.0, 1.0, 0.0, 1.0];
        let wide = enlarge(&values, 2, [8, 3]);
        assert_eq!(wide[..8], wide[16..]);
        assert_eq!((wide[0], wide[7]), (0.0, 1.0));
        assert!(wide[..8].is_sorted());
    }

    /// Needs the internet: `cargo test the_mask_networks_are_available -- --ignored`
    #[test]
    #[ignore]
    fn the_mask_networks_are_available() {
        let folder = std::env::temp_dir().join(format!("raw-power-masks-{}", std::process::id()));
        for (name, source) in SUBJECT.iter().chain(&OBJECT).chain(&SKY) {
            crate::network::download(source, &folder.join(name), |_| true).unwrap();
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
