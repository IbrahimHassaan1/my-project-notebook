//! Decodes an exported `.inkp` page file and prints a summary.
//!
//! Companion to the tablet demo (`apps/web`): draw on the tablet, press
//! **Export .inkp**, then verify the file on the desktop with
//! `cargo run -p ink-storage --example inspect_inkp -- <file.inkp>`.

use std::env;
use std::fs;
use std::process::ExitCode;

use ink_core::ObjectKind;
use ink_storage::decode_page;

fn main() -> ExitCode {
    let Some(path) = env::args().nth(1) else {
        eprintln!("usage: inspect_inkp <file.inkp>");
        return ExitCode::FAILURE;
    };
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("cannot read {path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let page = match decode_page(&bytes) {
        Ok(page) => page,
        Err(error) => {
            eprintln!("cannot decode {path}: {error}");
            return ExitCode::FAILURE;
        }
    };

    let size = bytes.len();
    let title = &page.title;
    let page_id = &page.id;
    let center_x = page.viewport.center.x;
    let center_y = page.viewport.center.y;
    let zoom = page.viewport.zoom;
    let count = page.scene.objects().len();
    println!("file:     {path} ({size} bytes)");
    println!("page:     {title} [{page_id:?}]");
    println!("viewport: center ({center_x:.2}, {center_y:.2}) zoom {zoom:.4}");
    println!("objects:  {count}");
    for object in page.scene.objects() {
        let kind = match &object.kind {
            ObjectKind::Path => String::from("path"),
            ObjectKind::Group { children } => format!("group({})", children.len()),
            ObjectKind::Text { text } => format!("text {:?}", text.text),
        };
        let z = object.z_index;
        let fills = object.style.fills.len();
        let strokes = object.style.strokes.len();
        let name = object.name.as_deref().unwrap_or("-");
        let bounds = if object.world_bounds().is_some() {
            "bounded"
        } else {
            "empty"
        };
        println!("  z={z:<4} {kind:<12} fills={fills} strokes={strokes} {bounds:<7} {name}");
    }
    ExitCode::SUCCESS
}
