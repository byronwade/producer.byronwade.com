//! The part that sees. Anything that implements `Model` can turn pictures and words into
//! comparable vectors. The built-in one runs two CLIP files with ONNX Runtime.
use crate::{local_path, tokens::Tokens, Result};
use ort::{session::Session, value::Tensor};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// Pictures are SIDE by SIDE, 3 bytes per pixel, red first.
pub const SIDE: usize = 224;
/// Numbers in one vector. Every vector has length 1.
pub const WIDTH: usize = 512;

pub trait Eyes: Send {
    fn look(&mut self, picture: &[u8]) -> Result<Vec<f32>>;
}
pub trait Reader {
    fn read(&mut self, text: &str) -> Result<Vec<f32>>;
}
pub trait Model: Sync {
    /// Changes whenever the vectors would. An index only works with the model that made it.
    fn identity(&self) -> &str;
    /// `threads` is how many processor cores one set may use.
    fn eyes(&self, threads: usize) -> Result<Box<dyn Eyes>>;
    fn reader(&self) -> Result<Box<dyn Reader>>;
}

const VISION: &str = "vision_model_quantized.onnx";
const TEXT: &str = "text_model_quantized.onnx";
const NO_MODEL: &str = "Visual search needs its picture model, which is not installed. Choose the folder that holds it, or set PRODUCER_VISION_MODEL.";
const NO_RUNTIME: &str = "Visual search needs ONNX Runtime, which is not installed. Put onnxruntime.dll beside Studio, or set PRODUCER_ONNXRUNTIME to it.";

pub struct Clip {
    folder: PathBuf,
    runtime: PathBuf,
    identity: String,
}

impl Clip {
    pub fn new(config: &Value) -> Result<Self> {
        let beside = env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf()));
        let folder = match &config["model_folder"] {
            Value::Null => env::var("PRODUCER_VISION_MODEL").ok().map(|f| local_path(&json!(f))).transpose()?,
            chosen => Some(local_path(chosen)?),
        };
        let folder = folder.or_else(|| Some(beside.as_ref()?.join("models").join("vision"))).ok_or(NO_MODEL)?;
        if ![VISION, TEXT, "tokenizer.json"].iter().all(|f| folder.join(f).is_file()) {
            return Err(NO_MODEL.into());
        }
        let runtime = runtime(beside.as_deref()).ok_or(NO_RUNTIME)?;
        let mut hash = Sha256::new();
        for name in [VISION, TEXT, "tokenizer.json"] {
            sample(&folder.join(name), &mut hash).map_err(|e| format!("Cannot read the picture model: {e}"))?;
        }
        let identity = format!("clip-{:.16}", format!("{:x}", hash.finalize()));
        Ok(Self { folder, runtime, identity })
    }

    fn session(&self, name: &str, threads: usize) -> Result<Session> {
        static READY: OnceLock<std::result::Result<(), String>> = OnceLock::new();
        READY.get_or_init(|| {
            ort::init_from(&self.runtime).map_err(|e| format!("ONNX Runtime could not be started: {e}"))?.with_telemetry(false).commit();
            Ok(())
        }).clone()?;
        let load = || {
            Session::builder()?.with_intra_threads(threads)?.with_intra_op_spinning(false)?.commit_from_file(self.folder.join(name))
        };
        load().map_err(|e| format!("The picture model could not be loaded: {e}"))
    }
}

/// Programs and libraries come only from the environment or Studio's own folder, so a
/// job's settings can never load one. Windows keeps an old copy of this library in its
/// system folder, so it is never looked up by name.
fn runtime(beside: Option<&Path>) -> Option<PathBuf> {
    let name = format!("{}onnxruntime{}", env::consts::DLL_PREFIX, env::consts::DLL_SUFFIX);
    if let Some(chosen) = env::var_os("PRODUCER_ONNXRUNTIME") {
        return Some(PathBuf::from(chosen)).filter(|p| p.is_absolute() && p.is_file());
    }
    // The Python that Studio already uses may have it installed.
    let python = env::var_os("PRODUCER_PYTHON").map(PathBuf::from).filter(|p| p.is_absolute());
    let packages = python.iter().flat_map(|p| p.ancestors().skip(1).take(2)).map(|p| p.join("Lib/site-packages/onnxruntime/capi").join(&name));
    beside.map(|b| b.join(&name)).into_iter().chain(packages).find(|p| p.is_file())
}

/// Hash the size and 16 spread-out pieces. Reading 150 MB before every search would be slow.
fn sample(file: &Path, hash: &mut Sha256) -> std::io::Result<()> {
    let mut f = File::open(file)?;
    let size = f.metadata()?.len();
    hash.update(size.to_le_bytes());
    let mut piece = Vec::new();
    for i in 0..16 {
        f.seek(SeekFrom::Start(size / 16 * i))?;
        piece.clear();
        (&mut f).take(16 << 10).read_to_end(&mut piece)?;
        hash.update(&piece);
    }
    Ok(())
}

impl Model for Clip {
    fn identity(&self) -> &str {
        &self.identity
    }
    fn eyes(&self, threads: usize) -> Result<Box<dyn Eyes>> {
        Ok(Box::new(ClipEyes(self.session(VISION, threads)?)))
    }
    fn reader(&self) -> Result<Box<dyn Reader>> {
        Ok(Box::new(ClipReader { session: self.session(TEXT, 2)?, tokens: Tokens::load(&self.folder.join("tokenizer.json"))? }))
    }
}

struct ClipEyes(Session);
struct ClipReader {
    session: Session,
    tokens: Tokens,
}

fn vector(session: &mut Session, input: &'static str, value: ort::session::SessionInputValue, output: &str) -> Result<Vec<f32>> {
    let fail = |e: ort::Error| format!("The picture model stopped: {e}");
    let done = session.run(vec![(input, value)]).map_err(fail)?;
    let (_, v) = done.get(output).ok_or("This is not the picture model Studio expects")?.try_extract_tensor::<f32>().map_err(fail)?;
    let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if v.len() != WIDTH || !length.is_finite() || length < 1e-6 {
        return Err("The picture model gave an unusable answer".into());
    }
    Ok(v.iter().map(|x| x / length).collect())
}

impl Eyes for ClipEyes {
    /// One picture at a time: this model rounds a batch together, so a picture's vector
    /// would otherwise depend on its neighbours.
    fn look(&mut self, picture: &[u8]) -> Result<Vec<f32>> {
        const MEAN: [f32; 3] = [0.481_454_66, 0.457_827_5, 0.408_210_73];
        const SPREAD: [f32; 3] = [0.268_629_54, 0.261_302_6, 0.275_777_1];
        let mut planes = vec![0f32; 3 * SIDE * SIDE];
        for (i, pixel) in picture.chunks_exact(3).enumerate() {
            for c in 0..3 {
                planes[c * SIDE * SIDE + i] = (pixel[c] as f32 / 255. - MEAN[c]) / SPREAD[c];
            }
        }
        let input = Tensor::from_array(([1, 3, SIDE, SIDE], planes)).map_err(|e| e.to_string())?;
        vector(&mut self.0, "pixel_values", input.into(), "image_embeds")
    }
}

impl Reader for ClipReader {
    fn read(&mut self, text: &str) -> Result<Vec<f32>> {
        let ids = self.tokens.encode(text);
        let input = Tensor::from_array(([1, ids.len()], ids)).map_err(|e| e.to_string())?;
        vector(&mut self.session, "input_ids", input.into(), "text_embeds")
    }
}
