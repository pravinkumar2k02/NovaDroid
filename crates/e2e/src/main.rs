//! End-to-end checks against a real engine.
//!
//! `nova-e2e <portable-root> setup [image-id]`
//!     Downloads the runtime. Only for someone who has already accepted Google's SDK licence.
//! `nova-e2e <portable-root> run --apk <testapp.apk> [--image <id>] [--only a,b,c]`
//!     Boots Android and runs the checks. Writes data\e2e-results.md.
//! `nova-e2e <portable-root> debug <shell command>...`
//!     Boots once, runs each command inside Android, then shuts down.

mod suite;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use nova_core::config::ConfigStore;
use nova_core::paths::PortableLayout;
use nova_core::runtime::{self, InstallProgress, RuntimeInstaller, RuntimeManifest};
use nova_core::{CancellationToken, log};

const DEFAULT_IMAGE: &str = "system-images;android-36;default;x86_64";

pub fn short(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        println!("usage: nova-e2e <portable-root> <setup|run|debug> [options]");
        return ExitCode::from(2);
    }
    // Absolute, so that renaming the folder does not depend on where this was started from.
    let root = std::path::absolute(&args[0]).unwrap_or_else(|_| PathBuf::from(&args[0]));
    let layout = PortableLayout::new(&root);
    if let Err(error) = layout.ensure_directories() {
        println!("cannot use {}: {error}", root.display());
        return ExitCode::from(2);
    }
    log::initialize(&layout.logs_dir());
    log::subscribe(|entry| {
        if entry.level >= log::Level::Warn {
            println!("    [{}] {}: {}", entry.level.name(), entry.category, short(&entry.message, 260));
        }
    });

    let option = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let image = option("--image").unwrap_or_else(|| DEFAULT_IMAGE.into());

    let outcome = match args[1].as_str() {
        "setup" => setup(layout, args.get(2).map_or(DEFAULT_IMAGE, String::as_str)).await,
        "run" => {
            let Some(apk) = option("--apk").map(PathBuf::from).filter(|apk| apk.is_file()) else {
                println!("--apk <path to nova-testapp.apk> is required (build it with scripts\\build-guest.ps1)");
                return ExitCode::from(2);
            };
            let apk = std::path::absolute(&apk).unwrap_or(apk);
            let only = option("--only").map(|list| list.split(',').map(str::to_lowercase).collect());
            suite::run(layout, &image, apk, only).await
        }
        "debug" => suite::debug(layout, &image, &args[2..]).await,
        _ => {
            println!("unknown command");
            return ExitCode::from(2);
        }
    };
    match outcome {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            println!("{}", suite::describe(error.as_ref()));
            ExitCode::from(2)
        }
    }
}

async fn setup(layout: PortableLayout, image_id: &str) -> Result<bool, suite::Failure> {
    let ct = CancellationToken::new();
    let store = ConfigStore::new(&layout);
    let mut manifest = RuntimeManifest::load(&layout)?;
    manifest.add(&runtime::load_cached(&layout));
    if manifest.images.iter().all(|i| i.id != image_id) {
        let installer = RuntimeInstaller::new(layout.clone(), manifest.clone())?;
        let published = installer.fetch_images(&ct).await?;
        runtime::save_cache(&layout, &published)?;
        manifest.add(&published);
        println!("Google lists {} images", published.len());
    }
    if manifest.images.iter().all(|i| i.id != image_id) {
        println!("unknown image {image_id}");
        return Ok(false);
    }

    let missing = manifest.missing(&layout, image_id);
    let names: Vec<&str> = missing.iter().map(|p| p.id.as_str()).collect();
    println!("missing packages: {}", names.join(", "));
    if missing.is_empty() {
        return Ok(true);
    }
    let installer = RuntimeInstaller::new(layout.clone(), manifest)?;
    let licenses = installer.fetch_licenses(&missing, &ct).await?;
    let mut settings = store.load_settings();
    for license in &licenses {
        println!("licence {}: {} characters", license.id, license.text.chars().count());
        runtime::accept(&mut settings, license);
    }
    store.save_settings(&settings)?;

    let last = Arc::new(Mutex::new(String::new()));
    let progress = Arc::new(move |p: InstallProgress| {
        let quarter = if p.total > 0 { p.completed * 4 / p.total * 25 } else { 0 };
        let line = format!("{} {:?} {quarter}%", p.package.id, p.stage);
        let mut last = last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if *last != line {
            println!("  {line}");
            *last = line;
        }
    });
    let started = Instant::now();
    installer.install(&missing, &settings, &licenses, Some(progress), &ct).await?;
    println!("PASS setup in {:.0}s", started.elapsed().as_secs_f64());
    Ok(true)
}
