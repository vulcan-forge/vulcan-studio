//! Post-session LeRobot writer. Only one row group of compressed images is buffered.
use arrow::{
    array::{
        ArrayRef, BinaryArray, FixedSizeListArray, Float32Array, Int64Array, StringArray,
        StructArray,
    },
    datatypes::{DataType, Field, Float32Type},
    record_batch::RecordBatch,
};
use parquet::{
    arrow::ArrowWriter,
    file::{metadata::KeyValue, properties::WriterProperties},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufRead, BufReader, Cursor, Read, Write},
    path::Path,
    sync::Arc,
};
use zune_jpeg::{
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
    JpegDecoder, JpegScale,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const RIG: [&str; 5] = [
    "front_left",
    "front_bottom",
    "front_right",
    "wrist_left",
    "wrist_right",
];
const FIRST: &str = "chunk-000/file-000.parquet";
const TASK: &str = "Mirror the camera operator";

fn writer(path: &Path, batch: &RecordBatch, metadata: Vec<KeyValue>) -> Result<ArrowWriter<File>> {
    // PyArrow restores the embedded Arrow schema before consulting file metadata.
    // Store the dataset descriptors in both for pandas and Hugging Face readers.
    let fields = metadata
        .iter()
        .filter_map(|k| Some((k.key.clone(), k.value.clone()?)))
        .collect();
    let schema = Arc::new(batch.schema().as_ref().clone().with_metadata(fields));
    let props = WriterProperties::builder()
        .set_dictionary_enabled(false)
        .set_max_row_group_size(32)
        .set_key_value_metadata(Some(metadata))
        .build();
    Ok(ArrowWriter::try_new(
        File::create(path)?,
        schema,
        Some(props),
    )?)
}
fn metadata_table(path: &Path, row: Value, metadata: Vec<KeyValue>) -> Result<()> {
    let mut input = Cursor::new(serde_json::to_vec(&row)?);
    let (schema, _) = arrow::json::reader::infer_json_schema_from_seekable(&mut input, None)?;
    let batch = arrow::json::ReaderBuilder::new(Arc::new(schema))
        .build(input)?
        .next()
        .ok_or("empty metadata")??;
    let mut w = writer(path, &batch, metadata)?;
    w.write(&batch)?;
    w.close()?;
    Ok(())
}

#[derive(Default)]
struct Stats {
    min: f64,
    max: f64,
    mean: f64,
    m2: f64,
    n: u64,
}
impl Stats {
    fn add(&mut self, x: f64) {
        if self.n == 0 {
            self.min = x;
            self.max = x;
        }
        self.min = self.min.min(x);
        self.max = self.max.max(x);
        self.n += 1;
        let diff = x - self.mean;
        self.mean += diff / self.n as f64;
        self.m2 += diff * (x - self.mean);
    }
    fn value(&self, op: &str) -> f64 {
        match op {
            "min" => self.min,
            "max" => self.max,
            "mean" => self.mean,
            _ => (self.m2 / self.n as f64).max(0.).sqrt(),
        }
    }
}

fn pixels(bytes: &[u8], width: usize, height: usize, stats: &mut [Stats]) -> Result<()> {
    let options = DecoderOptions::default()
        .set_max_width(width)
        .set_max_height(height)
        .set_strict_mode(true)
        .jpeg_set_scale(JpegScale::Quarter)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers()?;
    if decoder.dimensions() != Some((width, height)) {
        return Err("Unexpected JPEG dimensions".into());
    }
    let rgb = decoder.decode()?;
    if rgb.len() != width * height * 3 / 16 {
        return Err("Unexpected RGB output".into());
    }
    for pixel in rgb.chunks_exact(3) {
        for (v, s) in pixel.iter().zip(stats.iter_mut()) {
            s.add(*v as f64 / 255.);
        }
    }
    Ok(())
}
fn number(v: &Value) -> Result<f64> {
    Ok(v.as_f64()
        .map(|x| x as f32)
        .filter(|x| x.is_finite())
        .ok_or("invalid number")? as f64)
}
fn vectors(frame: &Value, names: &[String]) -> Result<(Vec<f64>, Vec<f64>)> {
    let state = &frame["state"];
    if names.is_empty() || state.as_object().ok_or("missing state")?.len() != names.len() {
        return Err("feedback changed".into());
    }
    let feedback = names
        .iter()
        .map(|n| number(&state[n]))
        .collect::<Result<Vec<_>>>()?;
    let mut action = feedback.clone();
    for (name, x) in names.iter().zip(&mut action) {
        if matches!(name.as_str(), "x.vel" | "y.vel" | "theta.vel") {
            *x = 0.;
        }
    }
    let sent = &frame["sent"];
    let target = match sent["operation"].as_str() {
        Some("servo") => Some((
            sent["joint"].as_str().ok_or("missing joint")?,
            number(&sent["target"])?,
        )),
        Some("drive") => {
            let (key, sign) = match sent["direction"].as_str() {
                Some("forward") => ("x.vel", 1.),
                Some("backward") => ("x.vel", -1.),
                Some("turn_left") => ("theta.vel", 1.),
                Some("turn_right") => ("theta.vel", -1.),
                _ => return Err("bad direction".into()),
            };
            Some((key, sign * number(&frame["speed"])?))
        }
        _ => None,
    };
    if let Some((key, value)) = target {
        action[names
            .iter()
            .position(|n| n == key)
            .ok_or("missing action feedback")?] = value;
    }
    Ok((feedback, action))
}
fn percentile(values: &mut [f64]) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    values.sort_by(f64::total_cmp);
    let p = (values.len() - 1) as f64 * 0.95;
    let i = p as usize;
    json!(values[i] + (values[p.ceil() as usize] - values[i]) * p.fract())
}
fn stamp(v: &Value) -> Result<i64> {
    Ok(v.as_i64()
        .filter(|x| (0..=1 << 52).contains(x))
        .ok_or("invalid capture clock")?)
}

pub(super) fn export(file: File, root: &Path, video: bool) -> Result<usize> {
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let first: Value = serde_json::from_str(&line)?;
    let mut names = first["state"]
        .as_object()
        .ok_or("missing feedback")?
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    names.sort();
    let robot = first["bytes"].is_array();
    let views: &[&str] = if robot { &RIG } else { &["operator"] };
    let (width, height) = if robot { (320, 240) } else { (480, 360) };
    let cameras = views
        .iter()
        .map(|v| format!("observation.images.{v}"))
        .collect::<Vec<_>>();
    let meta = root.join("meta");
    fs::create_dir_all(root.join("data/chunk-000"))?;
    fs::create_dir_all(meta.join("episodes/chunk-000"))?;
    let mut videos = video
        .then(|| super::video::Tracks::new(root, views))
        .and_then(|v| v.ok());
    let mut features = json!({});
    let mut schema = json!({});
    let mut stats = BTreeMap::<String, Vec<Stats>>::new();
    let mut images = vec![Vec::<Vec<u8>>::new(); views.len()];
    for camera in &cameras {
        features[camera] =
            json!({"dtype":"image","shape":[height,width,3],"names":["height","width","channels"]});
        schema[camera] = json!({"_type":"Image"});
        stats.insert(camera.clone(), (0..3).map(|_| Stats::default()).collect());
    }
    let mut columns = BTreeMap::<String, Vec<Vec<f64>>>::new();
    let mut gaps = vec![];
    let mut skews = vec![];
    let mut motor_skews = vec![];
    let mut previous = None;
    let mut stamps = [-1; 5];
    let mut count = 0usize;
    let mut output: Option<ArrowWriter<File>> = None;
    loop {
        let frame: Value = serde_json::from_str(&line)?;
        let (state, action) = vectors(&frame, &names)?;
        let elapsed = number(&frame["elapsed"])?;
        if let Some(last) = previous {
            if elapsed <= last {
                return Err("non-monotonic recording".into());
            }
            gaps.push((elapsed - last) * 1000.);
        }
        previous = Some(elapsed);
        let mut add = |key: &str, row: Vec<f64>| {
            let measures = stats
                .entry(key.to_string())
                .or_insert_with(|| (0..row.len()).map(|_| Stats::default()).collect());
            for (s, x) in measures.iter_mut().zip(&row) {
                s.add(*x);
            }
            columns.entry(key.to_string()).or_default().push(row);
        };
        add("observation.state", state);
        add("action", action);
        add("elapsed_seconds", vec![elapsed]);
        add("timestamp", vec![elapsed]);
        add("feedback_age_seconds", vec![number(&frame["age"])?]);
        for key in ["index", "frame_index"] {
            add(key, vec![count as f64]);
        }
        for key in ["task_index", "episode_index"] {
            add(key, vec![0.]);
        }
        if robot {
            for key in ["bytes", "captured_ms"] {
                if frame[key].as_array().map(Vec::len) != Some(5) {
                    return Err("incomplete camera group".into());
                }
            }
            for (i, v) in views.iter().enumerate() {
                let ms = stamp(&frame["captured_ms"][i])?;
                if ms <= stamps[i] {
                    return Err("camera clock regressed".into());
                }
                stamps[i] = ms;
                add(&format!("capture_ms.{v}"), vec![ms as f64]);
            }
            let low = *stamps.iter().min().unwrap();
            let high = *stamps.iter().max().unwrap();
            let motor = stamp(&frame["motor_snapshot_ms"])?;
            let skew = motor - (low + high) / 2;
            if high - low > 30 || skew.abs() > 50 {
                return Err("unsynchronized capture".into());
            }
            skews.push((high - low) as f64);
            motor_skews.push(skew.abs() as f64);
            add("motor_snapshot_ms", vec![motor as f64]);
            add("motor_skew_ms", vec![skew as f64]);
        }
        for (i, camera) in cameras.iter().enumerate() {
            let size = if robot {
                &frame["bytes"][i]
            } else {
                &frame["bytes"]
            };
            let n = size
                .as_u64()
                .filter(|&n| n > 0 && n <= if robot { 1048576 } else { 90000 })
                .ok_or("invalid image size")?;
            let mut data = vec![0; n as usize];
            reader.read_exact(&mut data)?;
            pixels(&data, width, height, stats.get_mut(camera).unwrap())?;
            if videos
                .as_mut()
                .is_some_and(|v| v.inputs[i].write_all(&data).is_err())
            {
                videos = None;
            }
            images[i].push(data);
        }
        count += 1;
        line.clear();
        let end = reader.read_line(&mut line)? == 0;
        if count % 32 == 0 || end {
            let mut arrays: Vec<(String, ArrayRef)> = vec![];
            for (key, rows) in &mut columns {
                let vector = matches!(key.as_str(), "observation.state" | "action");
                let seconds = key.ends_with("_seconds");
                let float = vector || seconds || key == "timestamp";
                let dtype = if float { "float32" } else { "int64" };
                if output.is_none() {
                    let labels = if vector {
                        json!(names)
                    } else if seconds {
                        json!(["seconds"])
                    } else {
                        Value::Null
                    };
                    features[key] = json!({"dtype":dtype,"shape":[rows[0].len()],"names":labels});
                    let scalar = json!({"_type":"Value","dtype":dtype});
                    schema[key] = if vector {
                        json!({"_type":"Sequence","length":names.len(),"feature":scalar})
                    } else {
                        scalar
                    };
                }
                let array: ArrayRef = if vector {
                    Arc::new(
                        FixedSizeListArray::from_iter_primitive::<Float32Type, _, _>(
                            rows.drain(..)
                                .map(|r| Some(r.into_iter().map(|x| Some(x as f32)))),
                            names.len() as i32,
                        ),
                    )
                } else if float {
                    Arc::new(Float32Array::from_iter_values(
                        rows.drain(..).map(|r| r[0] as f32),
                    ))
                } else {
                    Arc::new(Int64Array::from_iter_values(
                        rows.drain(..).map(|r| r[0] as i64),
                    ))
                };
                arrays.push((key.clone(), array));
            }
            for (key, rows) in cameras.iter().zip(&mut images) {
                let bytes = BinaryArray::from_iter_values(rows.iter());
                let paths = StringArray::new_null(rows.len());
                arrays.push((
                    key.clone(),
                    Arc::new(StructArray::from(vec![
                        (
                            Arc::new(Field::new("bytes", DataType::Binary, true)),
                            Arc::new(bytes) as ArrayRef,
                        ),
                        (
                            Arc::new(Field::new("path", DataType::Utf8, true)),
                            Arc::new(paths) as ArrayRef,
                        ),
                    ])),
                ));
                rows.clear();
            }
            let batch = RecordBatch::try_from_iter(arrays)?;
            if output.is_none() {
                output = Some(writer(
                    &root.join("data").join(FIRST),
                    &batch,
                    vec![KeyValue::new(
                        "huggingface".into(),
                        json!({"info":{"features":schema}}).to_string(),
                    )],
                )?);
            }
            output.as_mut().unwrap().write(&batch)?;
        }
        if end {
            break;
        }
    }
    output.unwrap().close()?;
    let pandas = json!({"index_columns":["task"],"column_indexes":[],"columns":[
{"name":"task_index","field_name":"task_index","pandas_type":"int64","numpy_type":"int64","metadata":null},
{"name":"task","field_name":"task","pandas_type":"unicode","numpy_type":"object","metadata":null}]});
    metadata_table(
        &meta.join("tasks.parquet"),
        json!({"task_index":0,"task":TASK}),
        vec![KeyValue::new("pandas".into(), pandas.to_string())],
    )?;
    let mut episode = json!({"episode_index":0,"tasks":[TASK],"length":count,"data/chunk_index":0,"data/file_index":0,
"dataset_from_index":0,"dataset_to_index":count,"meta/episodes/chunk_index":0,"meta/episodes/file_index":0});
    let mut summary = json!({});
    for (key, measures) in stats {
        for op in ["min", "max", "mean", "std", "count"] {
            let result = if op == "count" {
                json!([count])
            } else {
                Value::Array(
                    measures
                        .iter()
                        .map(|s| {
                            let x = s.value(op);
                            if key.starts_with("observation.images.") {
                                json!([[x]])
                            } else {
                                json!(x)
                            }
                        })
                        .collect(),
                )
            };
            episode[format!("stats/{key}/{op}")] = result.clone();
            summary[&key][op] = result;
        }
    }
    metadata_table(&meta.join("episodes").join(FIRST), episode, vec![])?;
    let duration = gaps.iter().sum::<f64>() / 1000.;
    let mut timing = json!({"target_fps":30,"duration_seconds":duration,
"measured_fps":(duration>0.).then(||gaps.len() as f64/duration),
"intervals_over_50ms":gaps.iter().filter(|&&g|g>50.05).count(),
"p95_interval_ms":percentile(&mut gaps),"max_interval_ms":gaps.last()});
    if robot {
        timing["p95_skew_ms"] = percentile(&mut skews);
        timing["max_skew_ms"] = json!(skews.last());
        timing["p95_abs_motor_skew_ms"] = percentile(&mut motor_skews);
        timing["max_abs_motor_skew_ms"] = json!(motor_skews.last());
    }
    if video {
        timing["review_encoder"] = json!(videos
            .and_then(|v| v.encode(root, views, count))
            .unwrap_or("jpeg_only"));
    }
    let info = json!({"codebase_version":"v3.0","robot_type":"sourccey","fps":30,
"total_episodes":1,"total_tasks":1,"total_frames":count,"chunks_size":1000,
"data_files_size_in_mb":100,"video_files_size_in_mb":200,"splits":{"train":"0:1"},
"data_path":"data/chunk-{chunk_index:03d}/file-{file_index:03d}.parquet","video_path":null,"features":features});
    for (name, value) in [
        ("info", info),
        ("stats", summary),
        ("capture_timing", timing),
    ] {
        fs::write(
            meta.join(format!("{name}.json")),
            serde_json::to_vec(&value)?,
        )?;
    }
    Ok(count)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Seek;
    fn fixture(robot: bool, rows: u64, offset: u64) -> File {
        let mut spool = tempfile::tempfile().unwrap();
        let (w, h) = if robot { (320, 240) } else { (480, 360) };
        let mut jpeg = vec![];
        jpeg_encoder::Encoder::new(&mut jpeg, 80)
            .encode(
                &vec![100; w * h * 3],
                w as u16,
                h as u16,
                jpeg_encoder::ColorType::Rgb,
            )
            .unwrap();
        for i in 0..rows {
            let ms = 1000 + i * 33;
            let mut f = json!({"state":{"x.vel":1,"arm":2},"age":0.02,"elapsed":i as f64*0.033,"bytes":jpeg.len(),"sent":{"operation":"drive","direction":"forward"},"speed":0.1});
            if robot {
                f["bytes"] = json!([jpeg.len(), jpeg.len(), jpeg.len(), jpeg.len(), jpeg.len()]);
                f["captured_ms"] = json!([ms, ms + 1, ms + 2, ms + 3, ms + 4]);
                f["motor_snapshot_ms"] = json!(ms + offset);
            }
            writeln!(spool, "{f}").unwrap();
            for _ in 0..if robot { 5 } else { 1 } {
                spool.write_all(&jpeg).unwrap();
            }
        }
        spool.rewind().unwrap();
        spool
    }
    #[test]
    fn native_episode() {
        for robot in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("episode");
            assert_eq!(export(fixture(robot, 33, 7), &root, false).unwrap(), 33);
            let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(
                File::open(root.join("data").join(FIRST)).unwrap(),
            )
            .unwrap();
            assert_eq!(reader.metadata().num_row_groups(), 2);
            assert!(reader.schema().metadata().contains_key("huggingface"));
            let batch = reader.build().unwrap().next().unwrap().unwrap();
            assert_eq!(batch.num_rows(), 33);
            assert_eq!(batch.column_by_name("motor_skew_ms").is_some(), robot);
        }
    }
    #[test]
    fn reject_unmatched_feedback() {
        let dir = tempfile::tempdir().unwrap();
        assert!(export(fixture(true, 1, 53), dir.path(), false).is_err());
    }
    #[test]
    #[ignore = "requires hardware encoder and FFmpeg"]
    fn hardware_episode() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("episode");
        let input = fixture(true, 300, 7);
        let start = std::time::Instant::now();
        export(input, &root, true).unwrap();
        let timing = fs::read_to_string(root.join("meta/capture_timing.json")).unwrap();
        eprintln!("export {:?} {timing}", start.elapsed());
        for view in RIG {
            assert!(root.join(format!("review/{view}.mp4")).exists());
        }
        if let Ok(path) = std::env::var("STUDIO_CHECK_EPISODE") {
            assert!(!Path::new(&path).exists());
            fs::rename(root, path).unwrap();
        }
    }
}
