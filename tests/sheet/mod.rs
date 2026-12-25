//! Sprite sheets drawn by the tests, and a place for them in the data directory.

use std::fs;
use std::path::Path;

use serde_json::json;

/// Size of a sheet with this many rows, in pixels.
pub fn sheet_size(rows: usize) -> (u32, u32) {
    (8 * 192, rows as u32 * 208)
}

pub fn png(pixels: &[u8], (width, height): (u32, u32)) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(pixels).unwrap();
    writer.finish().unwrap();
    file
}

/// Puts a pet into the data directory.
pub fn install(home: &Path, id: &str, sheet_name: &str, sheet: &[u8]) {
    let folder = home.join("pets").join(id);
    fs::create_dir_all(&folder).unwrap();
    let manifest = json!({"id": id, "spriteVersionNumber": 2, "spritesheetPath": sheet_name});
    fs::write(folder.join("pet.json"), manifest.to_string()).unwrap();
    fs::write(folder.join(sheet_name), sheet).unwrap();
}
