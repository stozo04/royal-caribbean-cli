use serde_json::Value;
use std::{
    fs,
    process::{Command, Output},
};

fn run(args: &[&str], env: Option<&str>) -> Output {
    let sandbox = tempfile::tempdir().unwrap();
    let cwd = sandbox.path();
    fs::write(
        cwd.join(".env"),
        "ROYAL_CARIBBEAN_SAILING_ID=777\nSECRET=canary",
    )
    .unwrap();
    fs::write(cwd.join("config.json"), r#"{"sailing_id":777}"#).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_royal-caribbean-cli"));
    cmd.current_dir(cwd)
        .env("HOME", cwd)
        .env("XDG_DATA_HOME", cwd)
        .env_remove("ROYAL_CARIBBEAN_SAILING_ID")
        .args(args)
        .arg("--json");
    if let Some(id) = env {
        cmd.env("ROYAL_CARIBBEAN_SAILING_ID", id);
    }
    let output = cmd.output().unwrap();
    assert_eq!(fs::read_dir(cwd).unwrap().count(), 2);
    assert!(!String::from_utf8_lossy(&output.stderr).contains("canary"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("canary"));
    output
}

fn success(output: Output) -> Value {
    assert!(output.status.success(), "{:?}", output.stderr);
    assert!(output.stderr.is_empty());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["schema_version"], 1);
    value
}

fn failure(output: Output, expected: i32) {
    assert_eq!(output.status.code(), Some(expected));
    assert!(output.stdout.is_empty());
    let error: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error["error"]["code"], expected);
    assert!(error["error"]["message"].is_string());
}

#[test]
fn credentials_or_implicit_files_cannot_supply_a_sailing() {
    failure(run(&["promotions", "--dry-run"], None), 78);
    failure(run(&["check", "--dry-run"], Some("canary")), 78);
    let env = success(run(&["promos", "--dry-run"], Some("21")));
    assert_eq!(env["target"]["sailing_id"], 21);
    let explicit = success(run(&["promos", "--dry-run", "--sailing", "42"], Some("21")));
    assert_eq!(explicit["target"]["sailing_id"], 42);
    let by_date = success(run(
        &[
            "promos",
            "--dry-run",
            "--ship",
            "Icon",
            "--date",
            "2099-01-02",
        ],
        Some("21"),
    ));
    assert!(by_date["target"].get("sailing_id").is_none());
    assert_eq!(by_date["requests"].as_array().unwrap().len(), 3);
}

#[test]
fn every_dry_run_is_offline_and_describes_only_read_only_methods() {
    for cmd in [
        "ships",
        "sailings",
        "addons",
        "promotions",
        "check",
        "fares",
        "fare-drops",
        "version",
    ] {
        let mut args = vec![cmd, "--dry-run"];
        if cmd == "sailings" {
            args.extend(["--ship", "Icon"]);
        }
        let value = success(run(&args, Some("42")));
        assert_eq!(value["dry_run"], true);
        assert_eq!(value["would_save_baseline"], cmd == "check");
        assert_eq!(value["would_read_baseline"], cmd == "check");
        for req in value["requests"].as_array().unwrap() {
            match req["method"].as_str().unwrap() {
                "POST" => {
                    assert_eq!(req["url"], "https://api.cruisemeter.com/mcp");
                    for method in req["tools"].as_array().unwrap() {
                        assert!(matches!(
                            method.as_str(),
                            Some(
                                "get_sailing"
                                    | "get_sailing_add_ons"
                                    | "get_price_history"
                                    | "get_price_drops"
                            )
                        ));
                    }
                }
                "GET" => assert!(
                    req["url"]
                        .as_str()
                        .unwrap()
                        .starts_with("https://cruisemeter.com/")
                ),
                _ => panic!("unexpected request"),
            }
        }
    }
    let report = success(run(
        &[
            "check",
            "--fares",
            "--no-save",
            "--guests",
            "3",
            "--dry-run",
        ],
        Some("42"),
    ));
    assert_eq!(report["would_save_baseline"], false);
    assert_eq!(
        report["requests"][0]["tools"],
        serde_json::json!(["get_sailing"])
    );
}

#[test]
fn invalid_options_are_usage_errors_with_no_stdout() {
    for args in [
        vec!["addons", "--sailing", "0"],
        vec!["check", "--guests", "1"],
        vec![
            "check",
            "--sailing",
            "1",
            "--ship",
            "Icon",
            "--date",
            "2099-02-07",
        ],
        vec!["fares", "--guests", "5"],
        vec!["fare-drops", "--limit", "26"],
        vec!["fares", "--days", "0"],
        vec!["sailings", "--month", "2099-00", "--ship", "Icon"],
        vec!["promotions", "--ship", "Icon"],
        vec!["promotions", "--url", "https://canary.invalid"],
        vec!["login", "--password", "canary"],
    ] {
        failure(run(&args, None), 64);
    }
}

#[test]
fn version_is_machine_readable() {
    let v = success(run(&["version"], None));
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    assert!(v.get("checked_at").is_none());
}

#[test]
fn dry_run_distinguishes_calendar_occupancy_and_filters() {
    let calendar = success(run(
        &[
            "sailings",
            "--dry-run",
            "--ship",
            "Icon",
            "--month",
            "2099-01",
        ],
        None,
    ));
    assert_eq!(calendar["target"]["ship"], "Icon");
    assert_eq!(calendar["target"]["month"], "2099-01");
    for n in ["1", "4"] {
        let check = success(run(
            &["check", "--fares", "--guests", n, "--dry-run"],
            Some("42"),
        ));
        assert_eq!(check["filters"]["guests"], n.parse::<u8>().unwrap());
    }
    let promos = success(run(
        &["promos", "--dry-run", "--query", "drinks"],
        Some("42"),
    ));
    assert_eq!(promos["filters"]["category"], "packages");
    assert_eq!(promos["filters"]["query"], "drinks");
    assert_eq!(promos["filters"]["available"], true);
}
