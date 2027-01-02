//! Looks at pictures from a finished download before it is imported, and holds what seems to show adult content until a
//! person decides. Slayarr has no classifier of its own: the person puts one in ONNX format in the folder
//! `classifier`. Neither exists upstream.
use super::*;
use catalog::option;
use rusqlite::OptionalExtension;
use std::{
    ffi::OsString,
    io::{Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};
use tract_onnx::{
    prelude::{DatumExt, Framework, InferenceModelExt, IntoRunnable, Tensor, tvec},
    tract_hir::infer::Factoid,
};

const FOLDER: &str = "classifier";
/// The names these files have on Hugging Face.
const FILES: [&str; 3] = ["model.onnx", "config.json", "preprocessor_config.json"];
/// Pictures taken from each video, evenly spread.
const PICTURES: u32 = 30;
/// Share of the pictures, in percent, that has to be flagged. Ordinary films have single scenes.
const SHARE: i64 = 20;
const LIMIT: Duration = Duration::from_secs(120);

pub enum Verdict {
    /// The check is off, or found nothing.
    Clear,
    /// The pictures are still being looked at.
    Waiting,
    /// A person has to decide, for this reason.
    Held(String),
}
pub fn on(db: &Connection) -> Result<bool> {
    Ok(option(db, "image_check")? == "1")
}
pub fn share(db: &Connection) -> Result<i64> {
    Ok(option(db, "image_share")?.parse().unwrap_or(SHARE))
}
pub fn installed() -> bool {
    FILES[..2].iter().all(|name| Path::new(FOLDER).join(name).is_file())
}
/// Changes with the file and with the classifier, which makes an old result worthless.
fn stamp(path: &Path) -> Result<String> {
    let mut out = probe::stamp(path)?;
    for name in FILES {
        out.push(' ');
        out.push_str(&probe::stamp(&Path::new(FOLDER).join(name)).unwrap_or_default());
    }
    Ok(out)
}
/// What is known about a file. One that nobody looked at yet is put on the list for that.
fn pictures(db: &Connection, path: &Path) -> Result<Verdict> {
    if !on(db)? {
        return Ok(Verdict::Clear);
    }
    if !installed() {
        return Ok(Verdict::Held(format!("Images could not be checked: there is no model in the folder {FOLDER}")));
    }
    let (name, stamp) = (path.to_string_lossy(), stamp(path)?);
    let known = db
        .prepare_cached("SELECT done,seen,flagged,problem FROM image_checks WHERE path=? AND stamp=?")?
        .query_row(params![name, stamp], |r| Ok((r.get::<_, bool>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?)))
        .optional()?;
    Ok(match known {
        None => {
            db.prepare_cached("INSERT OR REPLACE INTO image_checks(path,stamp) VALUES(?,?)")?.execute(params![name, stamp])?;
            Verdict::Waiting
        }
        Some((false, ..)) => Verdict::Waiting,
        Some((_, _, _, problem)) if !problem.is_empty() => Verdict::Held(format!("Images could not be checked: {problem}")),
        Some((_, seen, flagged, _)) if flagged > 0 && flagged * 100 >= share(db)? * seen => {
            Verdict::Held(format!("Adult content detected ({flagged} of {seen} pictures)"))
        }
        _ => Verdict::Clear,
    })
}
/// What both checks say about a file for these titles: this one, and the one that looks for screenshots.
pub fn verdict(db: &Connection, path: &Path, mids: &[i64]) -> Result<Verdict> {
    Ok(match (pictures(db, path)?, screens::verdict(db, path, mids)?) {
        (Verdict::Waiting, _) | (_, Verdict::Waiting) => Verdict::Waiting,
        (Verdict::Held(one), Verdict::Held(other)) => Verdict::Held(format!("{one}. {other}")),
        (Verdict::Held(why), _) | (_, Verdict::Held(why)) => Verdict::Held(why),
        _ => Verdict::Clear,
    })
}
/// The same, for an import that somebody waits for.
pub fn awaited(db: &Connection, path: &Path, mids: &[i64]) -> Result<Verdict> {
    loop {
        match verdict(db, path, mids)? {
            Verdict::Waiting if running() => std::thread::sleep(Duration::from_millis(500)),
            other => return Ok(other),
        }
    }
}

struct Classifier {
    width: usize,
    height: usize,
    /// How likely a picture of this size, as RGB bytes, shows adult content, from 0 to 1.
    rate: Box<dyn Fn(&[u8]) -> Result<f32>>,
}
/// Whether a class of the classifier stands for adult content.
fn explicit(label: &str) -> bool {
    let label = label.to_lowercase();
    let mut words = label.split(|c: char| !c.is_alphanumeric()).peekable();
    !matches!(words.peek(), Some(&("not" | "non" | "no")))
        && words.any(|w| matches!(w, "nsfw" | "porn" | "porno" | "pornographic" | "pornography" | "hentai" | "explicit" | "unsafe" | "nude" | "nudity" | "sexual"))
}
fn labels(config: &Value) -> Result<Vec<String>> {
    if let Some(all) = config["id2label"].as_object() {
        return (0..all.len()).map(|n| Ok(all.get(&n.to_string()).and_then(Value::as_str).context("The labels in config.json are incomplete")?.to_owned())).collect();
    }
    let list = [&config["label_names"], &config["pretrained_cfg"]["label_names"]].into_iter().find_map(Value::as_array);
    Ok(serde_json::from_value(json!(list.context("config.json has no list of labels (id2label)")?))?)
}
fn colours(settings: [&Value; 2], usual: f32) -> [f32; 3] {
    settings.into_iter().find_map(|v| serde_json::from_value(v.clone()).ok()).unwrap_or([usual; 3])
}
fn read_json(name: &str) -> Result<Value> {
    let text = std::fs::read_to_string(Path::new(FOLDER).join(name)).with_context(|| format!("{name} can't be read"))?;
    serde_json::from_str(&text).with_context(|| format!("{name} is not valid"))
}
fn load() -> Result<Classifier> {
    ensure!(installed(), "Put model.onnx and config.json in the folder {FOLDER} of Slayarr's data first");
    let config = read_json("config.json")?;
    let labels = labels(&config)?;
    let bad: Vec<bool> = labels.iter().map(|l| explicit(l)).collect();
    ensure!(
        bad.contains(&true) && bad.contains(&false),
        "None of the model's labels stands for adult content, or all do: {}",
        labels.join(", ")
    );
    let prepare = if Path::new(FOLDER).join(FILES[2]).is_file() { read_json(FILES[2])? } else { Value::Null };
    let own = &config["pretrained_cfg"];
    let (mut mean, mut deviation) = (colours([&prepare["image_mean"], &own["mean"]], 0.5), colours([&prepare["image_std"], &own["std"]], 0.5));
    if prepare["do_normalize"] == false {
        (mean, deviation) = ([0.0; 3], [1.0; 3]);
    }
    ensure!(deviation.iter().all(|d| *d > 0.0), "image_std must be above zero");
    let scale = if prepare["do_rescale"] == false { 1.0 } else { prepare["rescale_factor"].as_f64().unwrap_or(1.0 / 255.0) as f32 };

    let model = tract_onnx::onnx()
        .with_ignore_output_shapes(true)
        .with_ignore_value_info(true)
        .model_for_path(Path::new(FOLDER).join(FILES[0]))?;
    let fact = model.input_fact(0)?;
    let shape: Vec<Option<usize>> = fact.shape.dims().map(|d| d.concretize().and_then(|d| d.to_i64().ok()).map(|d| d as usize)).collect();
    ensure!(shape.len() == 4, "The model does not take pictures");
    let last = shape[3] == Some(3) && shape[1] != Some(3);
    let size = |given: Option<usize>, side: &str| {
        let size = &prepare["size"];
        let named = [&size[side], &size["shortest_edge"], size].into_iter().find_map(Value::as_u64);
        given.or(named.map(|n| n as usize)).unwrap_or(224)
    };
    let (height, width) = if last { (size(shape[1], "height"), size(shape[2], "width")) } else { (size(shape[2], "height"), size(shape[3], "width")) };
    ensure!((1..=2048).contains(&height) && (1..=2048).contains(&width), "The model takes pictures of an unusual size");
    let shape = if last { [1, height, width, 3] } else { [1, 3, height, width] };
    let plan = model.with_input_fact(0, f32::fact(shape).into())?.into_optimized()?.into_runnable()?;
    let rate = move |pixels: &[u8]| -> Result<f32> {
        ensure!(pixels.len() == height * width * 3, "Unexpected size of a picture");
        let value = |at: usize, colour: usize| (pixels[at * 3 + colour] as f32 * scale - mean[colour]) / deviation[colour];
        let area = height * width;
        let data: Vec<f32> = if last {
            (0..area * 3).map(|n| value(n / 3, n % 3)).collect()
        } else {
            (0..area * 3).map(|n| value(n % area, n / area)).collect()
        };
        let out = plan.run(tvec!(Tensor::from_shape(&shape, &data)?.into()))?;
        let out: Vec<f32> = out.first().context("The model gave no result")?.to_plain_array_view::<f32>()?.iter().copied().collect();
        ensure!(out.len() == bad.len(), "The model has {} results, but config.json has {} labels", out.len(), bad.len());
        ensure!(out.iter().all(|v| v.is_finite()), "The model gave no usable result");
        Ok(chances(&out).iter().zip(&bad).filter(|(_, bad)| **bad).map(|(p, _)| p).sum())
    };
    Ok(Classifier { width, height, rate: Box::new(rate) })
}
/// Some models end with probabilities, others with the numbers before them.
fn chances(out: &[f32]) -> Vec<f32> {
    if out.iter().all(|v| (0.0..=1.0).contains(v)) && (out.iter().sum::<f32>() - 1.0).abs() < 0.001 {
        return out.to_vec();
    }
    let most = out.iter().copied().fold(f32::MIN, f32::max);
    let powers: Vec<f32> = out.iter().map(|v| (v - most).exp()).collect();
    let sum: f32 = powers.iter().sum();
    powers.iter().map(|p| p / sum).collect()
}
/// A strange model must not take the service down with it.
fn guarded<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| bail!("The model can't be used"))
}
/// Whether the classifier works, tried with a grey picture.
pub fn test() -> Result<()> {
    guarded(|| {
        let model = load()?;
        (model.rate)(&vec![128; model.width * model.height * 3]).map(drop)
    })
}
/// What ffmpeg writes with these arguments, up to a size and for a limited time. `input` is what it can read from pipe:0.
pub fn ffmpeg(args: &[OsString], input: Vec<u8>, most: u64, limit: Duration) -> Result<Vec<u8>> {
    let mut child = process("ffmpeg")
        // A playlist hidden in a video file must not make ffmpeg open an address.
        .args(["-loglevel", "error", "-protocol_whitelist", "file,pipe", "-threads", "2"])
        .args(args)
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut to = child.stdin.take().context("No input of ffmpeg")?;
    let mut out = child.stdout.take().context("No output from ffmpeg")?;
    // It may stop reading once it has enough.
    let writer = std::thread::spawn(move || drop(to.write_all(&input)));
    let reader = std::thread::spawn(move || {
        let mut data = vec![];
        out.by_ref().take(most).read_to_end(&mut data).map(|_| data)
    });
    let started = Instant::now();
    while child.try_wait()?.is_none() {
        if started.elapsed() > limit || !running() {
            child.kill()?;
            child.wait()?;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = writer.join();
    Ok(reader.join().map_err(|_| anyhow::anyhow!("Unreadable output from ffmpeg"))??)
}
/// One picture of a video, scaled to what the classifier takes. A file that ends earlier gives none.
fn picture(path: &Path, second: f64, model: &Classifier) -> Result<Option<Vec<u8>>> {
    let mut file = OsString::from("file:");
    file.push(path);
    let size = model.width * model.height * 3;
    let mut args: Vec<OsString> = ["-ss", &format!("{second:.3}"), "-i"].map(OsString::from).into();
    args.push(file);
    // Capital V leaves out cover pictures.
    let scale = format!("scale={}:{}", model.width, model.height);
    args.extend(["-map", "0:V:0", "-frames:v", "1", "-vf", &scale, "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"].map(OsString::from));
    Ok(Some(ffmpeg(&args, vec![], size as u64 + 1, LIMIT)?).filter(|d| d.len() == size))
}
/// How many pictures were looked at, and how many of them were flagged. Nothing when the service stops.
fn examine(db: &Connection, path: &Path, model: &Classifier) -> Result<Option<(u32, u32)>> {
    let probe::Reading::Info(info) = probe::read(db, path)? else { bail!("The video can't be read") };
    let length = info["seconds"].as_f64().filter(|s| *s > 0.0).context("The length of the video is unknown")?;
    let (mut seen, mut flagged) = (0, 0);
    for n in 0..PICTURES {
        if !running() {
            return Ok(None);
        }
        let second = length * (n as f64 + 0.5) / PICTURES as f64;
        if let Some(pixels) = picture(path, second, model)? {
            seen += 1;
            flagged += u32::from((model.rate)(&pixels)? >= 0.5);
        }
    }
    if !running() {
        return Ok(None);
    }
    ensure!(seen * 2 >= PICTURES, "Too few pictures of the video can be read");
    Ok(Some((seen, flagged)))
}
/// Look at every file on the list. The classifier only stays in memory as long as that takes.
fn work(db: &Connection) -> Result<()> {
    let next = || -> Result<Option<(String, String)>> {
        Ok(db.prepare_cached("SELECT path,stamp FROM image_checks WHERE done=0 LIMIT 1")?.query_row([], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    };
    if next()?.is_none() {
        return Ok(());
    }
    for path in db.prepare("SELECT path FROM image_checks")?.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()? {
        if !on(db)? || !Path::new(&path).exists() {
            db.execute("DELETE FROM image_checks WHERE path=?", [path])?;
        }
    }
    let mut model: Option<(String, Classifier)> = None;
    while let Some((file, was)) = next()? {
        let path = Path::new(&file);
        // It changed or went away since. The next import puts it on the list again.
        if stamp(path).ok().as_ref() != Some(&was) {
            db.execute("DELETE FROM image_checks WHERE path=? AND stamp=?", [&file, &was])?;
            continue;
        }
        let version = stamp(Path::new(FOLDER))?;
        let result = guarded(|| {
            if model.as_ref().is_none_or(|(v, _)| *v != version) {
                model = Some((version, load()?));
            }
            examine(db, path, &model.as_ref().context("No model")?.1)
        });
        let (seen, flagged, problem) = match result {
            Ok(None) => return Ok(()),
            Ok(Some((seen, flagged))) => (seen, flagged, String::new()),
            Err(e) => (0, 0, logs::redact(&e.to_string())),
        };
        db.execute("UPDATE image_checks SET done=1,seen=?,flagged=?,problem=? WHERE path=? AND stamp=?", params![seen, flagged, problem, file, was])?;
    }
    Ok(())
}
pub fn start() -> Result<std::thread::JoinHandle<()>> {
    let db = open()?;
    Ok(std::thread::spawn(move || {
        while running() {
            // One after the other, as both keep the processor busy.
            if let Err(e) = work(&db).and_then(|()| screens::work(&db)) {
                logs::trouble(&db, &format!("Checking the pictures of downloads failed. {e}"));
            }
            std::thread::park_timeout(Duration::from_secs(1));
        }
    }))
}

#[test]
fn classes_and_chances() {
    for label in ["nsfw", "NSFW", "porn", "Hentai", "unsafe", "explicit_nudity"] {
        assert!(explicit(label), "{label}");
    }
    for label in ["sfw", "normal", "neutral", "drawings", "sexy", "safe", "not_nsfw", "non-nude"] {
        assert!(!explicit(label), "{label}");
    }
    assert_eq!(labels(&json!({"id2label":{"1":"nsfw","0":"normal"}})).unwrap(), ["normal", "nsfw"]);
    assert_eq!(labels(&json!({"pretrained_cfg":{"label_names":["NSFW","SFW"]}})).unwrap(), ["NSFW", "SFW"]);
    assert!(labels(&json!({"id2label":{"1":"a","2":"b"}})).is_err() && labels(&json!({})).is_err());
    assert_eq!(chances(&[0.25, 0.75]), [0.25, 0.75]);
    let even = chances(&[1000.0, 1000.0]);
    assert!((even[0] - 0.5).abs() < 0.001 && (even[1] - 0.5).abs() < 0.001);
}
