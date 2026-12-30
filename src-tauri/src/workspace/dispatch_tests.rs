use super::{tools, validate, validate_schema, DEFINITIONS};
use crate::workspace::{app_tools, harness};
use serde_json::{json, Value};
use std::hint::black_box;
use std::time::Instant;

#[test]
fn dispatch_index_matches_catalog_and_rechecks_every_request() {
    for definition in tools(true) {
        let name = definition["name"].as_str().unwrap();
        assert_eq!(DEFINITIONS.get(name), Some(&definition));
    }
    for definition in harness::tools() {
        let name = definition["name"].as_str().unwrap();
        assert!(harness::is_tool(name));
        assert_eq!(harness::is_read(name), definition["annotations"]["readOnlyHint"] == true);
    }
    for definition in app_tools::tools() {
        let name = definition["name"].as_str().unwrap();
        assert!(app_tools::is_tool(name));
        assert_eq!(app_tools::is_read(name), definition["annotations"]["readOnlyHint"] == true);
    }
    assert!(!harness::is_read("unknown") && !app_tools::is_read("unknown"));
    let mut args = json!({"robot_id":"test","direction":"forward","speed":0.2});
    assert!(validate("drive_robot", &args).is_ok());
    args["speed"] = json!(2);
    assert!(validate("drive_robot", &args).is_err());
    assert!(validate("unknown", &args).is_err());
}

// The original registry's two negative lookups and drive schema validation.
// No IPC, permission decisions, transport or physical commands are involved.
fn original(name: &str, args: &Value) {
    assert!(!harness::tools().iter().any(|t| t["name"] == name));
    assert!(!app_tools::tools().iter().any(|t| t["name"] == name));
    let definition = tools(true).into_iter().find(|t| t["name"] == name).unwrap();
    validate_schema(&definition["inputSchema"], args).unwrap();
}

fn indexed(name: &str, args: &Value) {
    assert!(!harness::is_tool(name));
    assert!(!app_tools::is_tool(name));
    validate(name, args).unwrap();
}

#[test]
#[ignore = "manual dispatch benchmark, run with --ignored --nocapture"]
fn benchmark_dispatch_lookup() {
    let args = json!({"robot_id":"bench","direction":"forward","speed":0.2,
        "duration_ms":350,"controller_id":"bench","sequence":42,"link_epoch":"first"});
    let mut timings: [Vec<u128>; 2] = [Vec::with_capacity(10000), Vec::with_capacity(10000)];
    let paths: [fn(&str, &Value); 2] = [original, indexed];
    for i in 0..10100 {
        for index in [i%2, (i+1)%2] {
            let start = Instant::now();
            paths[index](black_box("drive_robot"), black_box(&args));
            let elapsed = start.elapsed().as_nanos();
            if i >= 100 { timings[index].push(elapsed); }
        }
    }
    for (name, mut samples) in ["original", "indexed"].into_iter().zip(timings) {
        samples.sort_unstable();
        println!("{name} n={} p50={}ns p95={}ns p99={}ns",
            samples.len(), samples[4999], samples[9499], samples[9899]);
    }
}
