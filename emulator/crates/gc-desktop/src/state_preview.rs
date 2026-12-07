use std::fs::File;
use std::io::{self, BufReader};
use std::path::Path;

use chrono::{DateTime, Local};
use eframe::egui::ColorImage;
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_core::{crc32::crc32, savestate};

#[derive(Debug)]
pub struct Preview {
    pub saved_at: String,
    /// When it was saved: the screenshot's time, else the file's.
    pub saved: DateTime<Local>,
    pub image: Option<ColorImage>,
}

fn state_checksum(state: &[u8]) -> u32 {
    // Including the state's trailing CRC produces the same residue for every valid state.
    crc32(&state[..state.len().saturating_sub(4)])
}

pub fn encode(rgba: &[u8], state: &[u8]) -> Result<Vec<u8>, png::EncodingError> {
    let mut data = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut data, SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.add_text_chunk("Saved at".to_owned(), Local::now().to_rfc3339())?;
        encoder.add_text_chunk(
            "State CRC32".to_owned(),
            format!("{:08X}", state_checksum(state)),
        )?;
        encoder.write_header()?.write_image_data(rgba)?;
    }
    Ok(data)
}

pub fn read(path: &Path) -> Result<Option<Preview>, String> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    let modified = metadata
        .modified()
        .map_err(|error| format!("Could not read save date: {error}"))?;
    let saved = DateTime::<Local>::from(modified);
    let saved_at = saved.format("%Y-%m-%d %H:%M:%S %:z").to_string();
    let mut preview = Preview {
        saved_at,
        saved,
        image: None,
    };
    let image_path = path.with_extension("gcs.png");
    let file = match File::open(&image_path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Some(preview)),
        Err(error) => return Err(format!("Could not read {}: {error}", image_path.display())),
    };
    let decode = || -> Result<_, String> {
        let mut reader = png::Decoder::new(BufReader::new(file))
            .read_info()
            .map_err(|error| error.to_string())?;
        let info = reader.info();
        if info.width != SCREEN_WIDTH as u32
            || info.height != SCREEN_HEIGHT as u32
            || info.color_type != png::ColorType::Rgba
            || info.bit_depth != png::BitDepth::Eight
        {
            return Err("Unexpected screenshot format".to_owned());
        }
        let text = |key| {
            info.uncompressed_latin1_text
                .iter()
                .find(|chunk| chunk.keyword == key)
                .map(|chunk| chunk.text.clone())
        };
        let checksum = text("State CRC32").ok_or("Screenshot has no state checksum")?;
        let state = savestate::read_file(path).map_err(|error| error.to_string())?;
        if checksum != format!("{:08X}", state_checksum(&state)) {
            // A state replaced by the CLI or another application has no matching screenshot.
            return Ok(None);
        }
        let timestamp = text("Saved at").ok_or("Screenshot has no save date")?;
        let timestamp = DateTime::parse_from_rfc3339(&timestamp)
            .map_err(|error| format!("Invalid save date: {error}"))?
            .with_timezone(&Local);
        let mut rgba = vec![0; SCREEN_WIDTH * SCREEN_HEIGHT * 4];
        reader
            .next_frame(&mut rgba)
            .map_err(|error| error.to_string())?;
        Ok(Some((timestamp, rgba)))
    };
    if let Some((timestamp, rgba)) =
        decode().map_err(|error| format!("Could not read {}: {error}", image_path.display()))?
    {
        preview.saved_at = timestamp.format("%Y-%m-%d %H:%M:%S %:z").to_string();
        preview.saved = timestamp;
        preview.image = Some(ColorImage::from_rgba_unmultiplied(
            [SCREEN_WIDTH, SCREEN_HEIGHT],
            &rgba,
        ));
    }
    Ok(Some(preview))
}
