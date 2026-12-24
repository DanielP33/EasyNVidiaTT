use easy_nvtt::{run, scan, validate, Event, Outcome, Quality, Settings};
use std::{path::PathBuf, sync::atomic::AtomicBool};
fn main() -> std::process::ExitCode {
    let a: Vec<_> = std::env::args_os().skip(1).collect();
    if a.len() < 3 || a.len() > 4 || (a.len() == 4 && a[3] != "--dry-run") {
        eprintln!("Usage: nvtt-cli INPUT OUTPUT PATH_TO_NVTT_EXPORT [--dry-run]");
        return std::process::ExitCode::FAILURE;
    }
    let input = PathBuf::from(&a[0]);
    let output = PathBuf::from(&a[1]);
    let dry = a.len() == 4;
    if let Err(e) = validate(&input, &output) {
        eprintln!("{e}");
        return std::process::ExitCode::FAILURE;
    }
    let (textures, warnings) = match scan(&input) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    for warning in warnings {
        eprintln!("{warning}");
    }
    if textures.is_empty() {
        eprintln!("No valid DDS textures found.");
        return std::process::ExitCode::FAILURE;
    }
    for t in &textures {
        println!(
            "{}  {}  {}x{}",
            t.format.arg(),
            t.name(),
            t.info.width,
            t.info.height
        );
    }
    if dry {
        println!("Dry run: no files written.");
        return std::process::ExitCode::SUCCESS;
    }
    let settings = Settings {
        exporter: PathBuf::from(&a[2]),
        output,
        quality: Quality::Normal,
        mipmaps: true,
        legacy_effects: true,
    };
    let mut failed = false;
    match run(
        &input,
        &textures,
        &settings,
        &AtomicBool::new(false),
        |ev| {
            if let Event::Finished(i, result) = ev {
                if matches!(result, Outcome::Failed(_) | Outcome::Cancelled) {
                    failed = true;
                }
                println!("{}: {:?}", textures[i].name(), result);
            }
        },
    ) {
        Ok(()) if !failed => std::process::ExitCode::SUCCESS,
        Ok(()) => std::process::ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
