use beatkeeper::BeatKeeper;
use log::{Logger, ScopedLogger};
use std::rc::Rc;

mod beatkeeper;
mod config;
mod log;
mod offsets;

use offsets::RekordboxOffsets;

fn main() {
    let bootstrap_logger = Rc::new(Logger::new(true));
    let mut config = config::Config::read(ScopedLogger::new(&bootstrap_logger, "Config"));

    let logger = Rc::new(Logger::new(config.get_or_default("app.debug", false)));
    config.logger = ScopedLogger::new(&logger, "Config");
    let applogger = ScopedLogger::new(&logger, "App");

    let offsets =
        match RekordboxOffsets::from_file("./data/offsets", ScopedLogger::new(&logger, "Parser")) {
            Ok(offsets) => offsets,
            Err(e) => {
                applogger.err(&format!("Failed to parse offsets: {e}"));
                return;
            }
        };

    let mut versions: Vec<String> = offsets.keys().cloned().collect();
    versions.sort();
    versions.reverse();
    applogger.info(&format!("Rekordbox versions available: {versions:?}"));

    let selected_version = config
        .get("keeper.rekordbox_version")
        .unwrap_or_else(|| versions[0].clone());
    applogger.info(&format!("Targeting Rekordbox version: {selected_version}"));

    let offset = match offsets.get(&selected_version) {
        Some(offset) => offset,
        None => {
            applogger.err(&format!(
                "Offsets for Rekordbox version {selected_version} not available"
            ));
            return;
        }
    };

    BeatKeeper::start(
        offset.clone(),
        config,
        ScopedLogger::new(&logger, "BeatKeeper"),
    );
}
