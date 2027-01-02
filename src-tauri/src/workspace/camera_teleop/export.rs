//! Convert Studio's private capture spool into streaming SDK frames. Studio owns
//! teleop action semantics and optional review movies. The SDK owns LeRobot.
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    time::Duration,
};
use vulcan_sdk::recording::{self, Cameras, Capture, Episode, Frame, Images, RIG};

const TASK: &str = "Mirror the camera operator";

#[derive(Deserialize)]
#[serde(untagged)]
enum Sizes {
    Operator(usize),
    Robot([usize; RIG.len()]),
}

#[derive(Deserialize)]
struct Header {
    state: BTreeMap<String, f32>,
    #[serde(default)]
    sent: Value,
    speed: Option<f32>,
    elapsed: f64,
    age: f64,
    bytes: Sizes,
    captured_ms: Option<[u64; RIG.len()]>,
    motor_snapshot_ms: Option<u64>,
}

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

impl Header {
    fn read(reader: &mut impl BufRead, line: &mut String) -> io::Result<Option<Self>> {
        line.clear();
        if reader.read_line(line)? == 0 {
            return Ok(None);
        }
        Ok(Some(serde_json::from_str(line)?))
    }

    // A held joint keeps its observed position. Base velocity defaults to zero.
    fn action(&self) -> io::Result<BTreeMap<String, f32>> {
        let mut action = self.state.clone();
        for key in ["x.vel", "y.vel", "theta.vel"] {
            if let Some(value) = action.get_mut(key) {
                *value = 0.;
            }
        }
        let (key, value) = match self.sent["operation"].as_str() {
            Some("servo") => (
                self.sent["joint"]
                    .as_str()
                    .ok_or_else(|| invalid("missing joint"))?,
                self.sent["target"]
                    .as_f64()
                    .ok_or_else(|| invalid("missing target"))? as f32,
            ),
            Some("drive") => {
                let (key, sign) = match self.sent["direction"].as_str() {
                    Some("forward") => ("x.vel", 1.),
                    Some("backward") => ("x.vel", -1.),
                    Some("turn_left") => ("theta.vel", 1.),
                    Some("turn_right") => ("theta.vel", -1.),
                    _ => return Err(invalid("bad direction")),
                };
                (
                    key,
                    sign * self.speed.ok_or_else(|| invalid("missing drive speed"))?,
                )
            }
            _ => return Ok(action),
        };
        *action
            .get_mut(key)
            .ok_or_else(|| invalid("missing action feedback"))? = value;
        Ok(action)
    }

    fn frame(
        self,
        reader: &mut impl Read,
        tracks: &mut Option<super::video::Tracks>,
        robot: bool,
    ) -> io::Result<Frame> {
        let action = self.action()?;
        let mut jpeg = |index: usize, len: usize| -> io::Result<Vec<u8>> {
            if len == 0 || len > if robot { 1_048_576 } else { 90_000 } {
                return Err(invalid("invalid image size"));
            }
            let mut data = vec![0; len];
            reader.read_exact(&mut data)?;
            if tracks
                .as_mut()
                .is_some_and(|v| v.inputs[index].write_all(&data).is_err())
            {
                *tracks = None;
            }
            Ok(data)
        };
        let images = match (robot, self.bytes) {
            (false, Sizes::Operator(len)) => Images::Operator(jpeg(0, len)?),
            (true, Sizes::Robot(sizes)) => {
                let stamps = self
                    .captured_ms
                    .ok_or_else(|| invalid("missing capture clocks"))?;
                let mut views = stamps.map(|captured_ms| Capture {
                    captured_ms,
                    jpeg: Vec::new(),
                });
                for (i, view) in views.iter_mut().enumerate() {
                    view.jpeg = jpeg(i, sizes[i])?;
                }
                Images::Sourccey {
                    views,
                    motor_snapshot_ms: self
                        .motor_snapshot_ms
                        .ok_or_else(|| invalid("missing motor clock"))?,
                }
            }
            _ => return Err(invalid("camera layout changed")),
        };
        Ok(Frame {
            elapsed: Duration::try_from_secs_f64(self.elapsed)
                .map_err(|_| invalid("bad elapsed time"))?,
            feedback_age: Duration::try_from_secs_f64(self.age)
                .map_err(|_| invalid("bad feedback age"))?,
            state: self.state,
            action,
            images,
        })
    }
}

pub(super) fn export(file: File, root: &Path, video: bool) -> recording::Result<usize> {
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let first = Header::read(&mut reader, &mut line)?.ok_or_else(|| invalid("empty recording"))?;
    let robot = matches!(first.bytes, Sizes::Robot(_));
    let views: &[&str] = if robot { &RIG } else { &["operator"] };
    let mut tracks = video
        .then(|| super::video::Tracks::new(root, views).ok())
        .flatten();
    let episode = Episode {
        robot_type: "sourccey".into(),
        task: TASK.into(),
        fps: 30,
        cameras: if robot {
            Cameras::Sourccey
        } else {
            Cameras::Operator
        },
    };
    let mut pending = Some(Ok(first));
    let frames = std::iter::from_fn(|| {
        let header = pending
            .take()
            .or_else(|| Header::read(&mut reader, &mut line).transpose())?;
        Some(header.and_then(|h| h.frame(&mut reader, &mut tracks, robot)))
    });
    let count = recording::record(root, &episode, frames)?;
    if video {
        let path = root.join("meta/capture_timing.json");
        let mut timing: Value = serde_json::from_slice(&fs::read(&path)?)?;
        timing["review_encoder"] = tracks
            .and_then(|v| v.encode(root, views, count))
            .unwrap_or("jpeg_only")
            .into();
        fs::write(path, serde_json::to_vec(&timing)?)?;
    }
    Ok(count)
}
#[cfg(test)]
mod tests {
    use super::*;
    use arrow::{
        array::{
            Array, BinaryArray, FixedSizeListArray, Float32Array, Int64Array, ListArray,
            StringArray, StructArray,
        },
        record_batch::RecordBatch,
    };
    use serde_json::json;
    const FIRST: &str = "chunk-000/file-000.parquet";
    use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
    use std::io::Seek;
    fn image(robot: bool, color: u8) -> Vec<u8> {
        let (w, h) = if robot { (320, 240) } else { (480, 360) };
        let mut jpeg = vec![];
        jpeg_encoder::Encoder::new(&mut jpeg, 80)
            .encode(
                &vec![color; w * h * 3],
                w as u16,
                h as u16,
                jpeg_encoder::ColorType::Rgb,
            )
            .unwrap();
        jpeg
    }
    fn fixture(robot: bool, rows: u64, offset: u64) -> File {
        let mut spool = tempfile::tempfile().unwrap();
        let jpeg = image(robot, 100);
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

    fn table(path: &Path) -> RecordBatch {
        ParquetRecordBatchReaderBuilder::try_new(File::open(path).unwrap())
            .unwrap()
            .build()
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
    }
    fn column<'a, T: Array + 'static>(batch: &'a RecordBatch, name: &str) -> &'a T {
        batch
            .column_by_name(name)
            .unwrap()
            .as_any()
            .downcast_ref::<T>()
            .unwrap()
    }
    fn jpeg<'a>(batch: &'a RecordBatch, name: &str, row: usize) -> &'a [u8] {
        let image = column::<StructArray>(batch, &format!("observation.images.{name}"));
        image
            .column_by_name("bytes")
            .unwrap()
            .as_any()
            .downcast_ref::<BinaryArray>()
            .unwrap()
            .value(row)
    }
    fn meta(root: &Path, name: &str) -> Value {
        serde_json::from_slice(&fs::read(root.join("meta").join(format!("{name}.json"))).unwrap())
            .unwrap()
    }
    #[test]
    fn synchronized_robot_images_and_timestamps_survive_parquet() {
        let images = (0..5).map(|i| image(true, 40 * i)).collect::<Vec<_>>();
        let sizes = images.iter().map(Vec::len).collect::<Vec<_>>();
        for extra in [0, 11] {
            let mut file = tempfile::tempfile().unwrap();
            for ms in [0, 33, 100] {
                let t = 1000 + ms;
                let row = json!({"state":{"x.vel":0},"sent":{},"age":0.02,"bytes":sizes,
                    "elapsed":ms as f64/1000.0,"motor_snapshot_ms":t+10,
                    "captured_ms":[t,t+5,t+10,t+15,t+20+extra]});
                writeln!(file, "{row}").unwrap();
                for bytes in &images {
                    file.write_all(bytes).unwrap();
                }
            }
            file.rewind().unwrap();
            let dir = tempfile::tempdir().unwrap();
            let root = &dir.path().join("episode");
            let result = export(file, root, false);
            if extra > 0 {
                assert_eq!(result.unwrap_err().to_string(), "unsynchronized capture");
                continue;
            }
            assert_eq!(result.unwrap(), 3);
            let data = table(&root.join("data").join(FIRST));
            for (i, name) in RIG.iter().enumerate() {
                assert_eq!(jpeg(&data, name, 1), images[i]);
                assert_eq!(
                    column::<Int64Array>(&data, &format!("capture_ms.{name}")).value(1),
                    1033 + 5 * i as i64
                );
            }
            let timing = meta(root, "capture_timing");
            assert_eq!(timing["max_skew_ms"].as_f64(), Some(20.));
            assert_eq!(timing["intervals_over_50ms"], 1);
        }
    }

    #[test]
    fn operator_actions_and_episode_metadata_survive_parquet() {
        let bytes = image(false, 88);
        let mut file = tempfile::tempfile().unwrap();
        for (i, sent) in [
            json!({}),
            json!({"operation":"servo","joint":"left_elbow_flex.pos","target":2.0}),
            json!({"operation":"drive","direction":"forward"}),
            json!({}),
        ]
        .into_iter()
        .enumerate()
        {
            let row = json!({"state":{"left_elbow_flex.pos":1.0,"x.vel":0.0},"sent":sent,"speed":0.1,
                "bytes":bytes.len(),"elapsed":i as f64*0.25,"age":0.02});
            writeln!(file, "{row}").unwrap();
            file.write_all(&bytes).unwrap();
        }
        file.rewind().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = &dir.path().join("episode");
        assert_eq!(export(file, root, false).unwrap(), 4);
        let info = meta(root, "info");
        assert_eq!(info["codebase_version"], "v3.0");
        assert_eq!(info["fps"], 30);
        assert_eq!(info["total_frames"], 4);
        assert_eq!(info["total_episodes"], 1);
        assert_eq!(
            info["features"]["action"]["names"],
            json!(["left_elbow_flex.pos", "x.vel"])
        );
        let timing = meta(root, "capture_timing");
        assert_eq!(timing["measured_fps"].as_f64(), Some(4.));
        assert_eq!(timing["intervals_over_50ms"], 3);
        assert_eq!(timing["max_interval_ms"].as_f64(), Some(250.));
        let data = table(&root.join("data").join(FIRST));
        assert_eq!(jpeg(&data, "operator", 0), bytes);
        let actions = column::<FixedSizeListArray>(&data, "action");
        assert_eq!(
            actions
                .values()
                .as_any()
                .downcast_ref::<Float32Array>()
                .unwrap()
                .values()
                .as_ref(),
            &[1., 0., 2., 0., 1., 0.1, 1., 0.]
        );
        assert_eq!(column::<Float32Array>(&data, "timestamp").value(3), 0.75);
        assert_eq!(
            column::<Float32Array>(&data, "feedback_age_seconds").value(1),
            0.02
        );
        assert_eq!(column::<Int64Array>(&data, "frame_index").value(3), 3);
        let tasks = table(&root.join("meta/tasks.parquet"));
        assert_eq!(column::<StringArray>(&tasks, "task").value(0), TASK);
        assert_eq!(column::<Int64Array>(&tasks, "task_index").value(0), 0);
        let episode = table(&root.join("meta/episodes").join(FIRST));
        assert_eq!(
            column::<Int64Array>(&episode, "dataset_to_index").value(0),
            4
        );
        assert_eq!(
            column::<ListArray>(&episode, "stats/action/count")
                .value(0)
                .as_any()
                .downcast_ref::<Int64Array>()
                .unwrap()
                .value(0),
            4
        );
        assert_eq!(meta(root, "stats")["action"]["max"][0].as_f64(), Some(2.));
    }
    #[test]
    fn reject_clock_regression_and_missing_state() {
        for state in [json!({}), json!({"x.vel":0})] {
            let bytes = image(false, 90);
            let mut file = tempfile::tempfile().unwrap();
            for feedback in [json!({"x.vel":0}), state] {
                let row = json!({"state":feedback,"age":0,"elapsed":0,"bytes":bytes.len()});
                writeln!(file, "{row}").unwrap();
                file.write_all(&bytes).unwrap();
            }
            file.rewind().unwrap();
            let dir = tempfile::tempdir().unwrap();
            assert!(export(file, &dir.path().join("episode"), false).is_err());
        }
    }
    #[test]
    fn truncated_image_does_not_publish_a_partial_episode() {
        let file = fixture(true, 2, 7);
        file.set_len(file.metadata().unwrap().len() - 1).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("episode");
        let error = export(file, &root, true).unwrap_err();
        assert_eq!(
            error.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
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
    #[ignore = "offline input for the optional LeRobot reader check"]
    fn export_lerobot_fixtures() {
        let parent = std::path::PathBuf::from(std::env::var_os("STUDIO_FIXTURE_DIR").unwrap());
        for (name, robot) in [("desktop", false), ("robot", true)] {
            let root = parent.join(name);

            assert_eq!(export(fixture(robot, 33, 7), &root, false).unwrap(), 33);
        }
    }

    #[test]
    fn reject_unmatched_feedback() {
        let dir = tempfile::tempdir().unwrap();
        assert!(export(fixture(true, 1, 53), &dir.path().join("episode"), false).is_err());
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
