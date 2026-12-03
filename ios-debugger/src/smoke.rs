//! iOS runtime log smoke checker (evaluates captured device/simulator logs).

use crate::error::{Error, Result};
use serde::Serialize;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct MarkerCheck {
    pub marker: String,
    pub matched: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SmokeReport {
    pub game: String,
    pub log_file: String,
    pub total_lines: usize,
    pub error_count: usize,
    pub max_errors: usize,
    pub error_samples: Vec<String>,
    pub checks: Vec<MarkerCheck>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl SmokeReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

fn default_markers(game: &str) -> Vec<&'static str> {
    let mut m = vec!["Godot Engine", "gdext_rust_init"];
    if game.eq_ignore_ascii_case("zuma") {
        m.push("zuma");
    }
    m
}

pub fn run_smoke_check(
    game: &str,
    log_file: &Path,
    extra_markers: &[String],
    max_errors: usize,
) -> Result<SmokeReport> {
    if !log_file.is_file() {
        return Err(Error::Input(format!("日志文件不存在: {}", log_file.display())));
    }
    let text = fs::read_to_string(log_file)?;
    let lines: Vec<&str> = text.lines().collect();

    let mut error_samples = Vec::new();
    let mut error_count = 0usize;
    for line in &lines {
        if line.contains("ERROR:") || line.contains("SCRIPT ERROR:") || line.contains("FATAL") {
            error_count += 1;
            if error_samples.len() < 15 {
                error_samples.push((*line).to_string());
            }
        }
    }

    let mut all_markers: Vec<String> = default_markers(game)
        .into_iter()
        .map(String::from)
        .collect();
    for em in extra_markers {
        if !all_markers.iter().any(|x| x == em) {
            all_markers.push(em.clone());
        }
    }

    let mut checks = Vec::new();
    let mut errors = Vec::new();
    for marker in all_markers {
        let matched = lines.iter().any(|l| l.contains(&marker));
        if !matched {
            errors.push(format!("日志未命中必需启动标记: `{marker}`"));
        }
        checks.push(MarkerCheck { marker, matched });
    }

    if error_count > max_errors {
        errors.push(format!(
            "运行日志 ERROR 数 ({error_count}) 超过允许上限 ({max_errors})"
        ));
    }

    Ok(SmokeReport {
        game: game.to_string(),
        log_file: log_file.display().to_string(),
        total_lines: lines.len(),
        error_count,
        max_errors,
        error_samples,
        checks,
        errors,
        warnings: Vec::new(),
    })
}
