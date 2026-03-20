use core::fmt;
use std::{collections::HashMap, fs::File, io::Read};

use crate::log::ScopedLogger;

enum OffsetFormat {
    Modern4,
    Modern5,
    Legacy6,
    Legacy7,
}

impl RekordboxOffsets {
    pub fn from_lines(lines: &[String], logger: &ScopedLogger) -> Result<RekordboxOffsets, String> {
        let rb_version = lines.first().ok_or("No lines left")?.to_string();

        logger.debug("Masterdeck index (ignored)");
        let _ = Pointer::from_string(
            lines.get(1).ok_or("Missing masterdeck index pointer")?,
            logger,
        )?;

        let deck_rows = &lines[2..];
        if deck_rows.is_empty() {
            return Err("Missing deck pointers".to_string());
        }

        let format = if deck_rows.len() % 7 == 0 {
            OffsetFormat::Legacy7
        } else if deck_rows.len() % 6 == 0 {
            OffsetFormat::Legacy6
        } else if deck_rows.len() % 5 == 0 {
            OffsetFormat::Modern5
        } else if deck_rows.len() % 4 == 0 {
            OffsetFormat::Modern4
        } else {
            return Err(format!(
                "Invalid offset format: expected 4/5 (modern) or 6/7 (legacy) lines per deck, got {} deck lines",
                deck_rows.len()
            ));
        };
        let lines_per_deck = match format {
            OffsetFormat::Modern4 => 4,
            OffsetFormat::Modern5 => 5,
            OffsetFormat::Legacy6 => 6,
            OffsetFormat::Legacy7 => 7,
        };

        let mut sample_position = vec![];
        let mut track_info = vec![];
        let mut deck_volume = vec![];

        for chunk in deck_rows.chunks_exact(lines_per_deck) {
            match format {
                OffsetFormat::Modern4 | OffsetFormat::Modern5 => {
                    logger.debug("Current BPM (ignored)");
                    let _ = Pointer::from_string(&chunk[0], logger)?;
                    logger.debug("Sample position");
                    sample_position.push(Pointer::from_string(&chunk[1], logger)?);
                    logger.debug("Track info");
                    track_info.push(Pointer::from_string(&chunk[2], logger)?);
                    logger.debug("ANLZ path (ignored)");
                    let _ = Pointer::from_string(&chunk[3], logger)?;

                    if lines_per_deck == 5 {
                        logger.debug("Deck volume");
                        deck_volume.push(Some(Pointer::from_string(&chunk[4], logger)?));
                    } else {
                        deck_volume.push(None);
                    }
                }
                OffsetFormat::Legacy6 | OffsetFormat::Legacy7 => {
                    logger.debug("Current BPM (legacy, ignored)");
                    let _ = Pointer::from_string(&chunk[0], logger)?;
                    logger.debug("Sample position (legacy)");
                    sample_position.push(Pointer::from_string(&chunk[4], logger)?);
                    logger.debug("Track info (legacy)");
                    track_info.push(Pointer::from_string(&chunk[5], logger)?);

                    if lines_per_deck == 7 {
                        logger.debug("Deck volume (legacy)");
                        deck_volume.push(Some(Pointer::from_string(&chunk[6], logger)?));
                    } else {
                        deck_volume.push(None);
                    }
                }
            }
        }

        Ok(RekordboxOffsets {
            rbversion: rb_version,
            sample_position,
            track_info,
            deck_volume,
        })
    }

    pub fn from_file(
        name: &str,
        logger: ScopedLogger,
    ) -> Result<HashMap<String, RekordboxOffsets>, String> {
        let Ok(mut file) = File::open(name) else {
            return Err(format!("Could not open offset file {name}"));
        };
        let mut contents = String::new();
        if file.read_to_string(&mut contents).is_err() {
            return Err(format!("Could not read offset file {name}"));
        }
        drop(file);

        let mut empty_line_count = 0;

        let mut map = HashMap::new();

        let mut lines = vec![];
        for line in contents.lines() {
            if line.is_empty() {
                empty_line_count += 1;
                if empty_line_count >= 2 && !lines.is_empty() {
                    let offsets = RekordboxOffsets::from_lines(&lines, &logger)?;
                    map.insert(offsets.rbversion.clone(), offsets);
                    lines.clear();
                }
            } else {
                empty_line_count = 0;
                if !line.starts_with('#') {
                    lines.push(line.to_string());
                }
            }
        }

        if !lines.is_empty() {
            let offsets = RekordboxOffsets::from_lines(&lines, &logger)?;
            map.insert(offsets.rbversion.clone(), offsets);
        }

        Ok(map)
    }
}

#[derive(Clone, Debug)]
pub struct RekordboxOffsets {
    pub rbversion: String,
    pub sample_position: Vec<Pointer>,
    pub track_info: Vec<Pointer>,
    pub deck_volume: Vec<Option<Pointer>>,
}

#[derive(PartialEq, Clone, Debug)]
pub struct Pointer {
    pub offsets: Vec<usize>,
    pub final_offset: usize,
}

impl Pointer {
    pub fn new(offests: Vec<usize>, final_offset: usize) -> Pointer {
        Pointer {
            offsets: offests,
            final_offset,
        }
    }

    pub fn from_string(input: &str, logger: &ScopedLogger) -> Result<Self, String> {
        logger.debug(&format!("Parsing pointer: {input}"));
        let split = input
            .split(' ')
            .map(hexparse)
            .collect::<Result<Vec<usize>, String>>()?;
        let last = *split.last().ok_or("Last offset is missing")?;
        Ok(Self::new(split[0..split.len() - 1].to_vec(), last))
    }
}

impl fmt::Display for Pointer {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut res = "[".to_string();
        for offset in &self.offsets {
            res += &format!("{offset:X}, ");
        }
        res += &format!("{:X}]", self.final_offset);

        write!(f, "{res}")
    }
}

fn hexparse(input: &str) -> Result<usize, String> {
    usize::from_str_radix(input, 16).map_err(|_| format!("Failed to parse hex value: {input}"))
}
