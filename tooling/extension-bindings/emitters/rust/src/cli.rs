//! The command line: `emit`, `verify`, `api`, and `--version`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use serde_json::json;

use crate::diagnostics::{Result, message};
use crate::metadata::EMITTER_VERSION;
use crate::{model, plan, source, target, verification};

pub const USAGE: &str = "usage: runtimeconditions-binding-emitter-rust emit|verify|api --model FILE --package-config FILE (--output DIR | --input DIR)";

const OPTIONS: &[&str] = &["--model", "--package-config", "--output", "--input"];

fn usage() -> crate::diagnostics::Error {
    message(USAGE)
}

fn parse(arguments: &[String]) -> Result<BTreeMap<&str, &str>> {
    let mut values = BTreeMap::new();
    let mut index = 0;
    while index < arguments.len() {
        let name = arguments[index].as_str();
        let Some(option) = OPTIONS.iter().find(|option| **option == name) else {
            return Err(usage());
        };
        let Some(value) = arguments.get(index + 1) else {
            return Err(usage());
        };
        if values.insert(*option, value.as_str()).is_some() {
            return Err(usage());
        }
        index += 2;
    }
    Ok(values)
}

fn allowed(values: &BTreeMap<&str, &str>, names: &[&str]) -> Result<()> {
    if names.iter().all(|name| values.contains_key(name)) && values.len() == names.len() {
        Ok(())
    } else {
        Err(usage())
    }
}

fn execute(arguments: &[String]) -> Result<serde_json::Value> {
    let command = arguments.first().map(String::as_str).unwrap_or("");
    if !matches!(command, "emit" | "verify" | "api") {
        return Err(usage());
    }
    let values = parse(&arguments[1..])?;
    match command {
        "api" => {
            allowed(&values, &["--input"])?;
            Ok(json!({"api": verification::api_surface(Path::new(values["--input"]))?}))
        }
        "emit" => {
            allowed(&values, &["--model", "--package-config", "--output"])?;
            let model = model::load(Path::new(values["--model"]))?;
            let target = target::load(Path::new(values["--package-config"]))?;
            let plan = plan::build(&model, &target)?;
            let files = source::render_package(&plan, &model)?;
            source::write_files(&files, &plan, Path::new(values["--output"]))?;
            Ok(json!({"output": values["--output"]}))
        }
        _ => {
            allowed(&values, &["--model", "--package-config", "--input"])?;
            let model = model::load(Path::new(values["--model"]))?;
            let target = target::load(Path::new(values["--package-config"]))?;
            let plan = plan::build(&model, &target)?;
            let lines = verification::verify(&plan, Path::new(values["--input"]), &model)?;
            Ok(json!({"api": lines, "modelMapping": true}))
        }
    }
}

/// Runs the command line and returns the exit code.
pub fn run(arguments: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    if arguments.len() == 1 && arguments[0] == "--version" {
        return match writeln!(out, "{EMITTER_VERSION}") {
            Ok(()) => 0,
            Err(_) => 1,
        };
    }
    match execute(arguments) {
        Ok(result) => match writeln!(out, "{result}") {
            Ok(()) => 0,
            Err(_) => 1,
        },
        Err(error) => {
            let _ = writeln!(err, "{error}");
            1
        }
    }
}
