use crate::config::Config;
use crate::log::ScopedLogger;
use crate::offsets::{Pointer, RekordboxOffsets};
use std::marker::PhantomData;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use toy_arms::external::error::TAExternalError;
use toy_arms::external::{read, Process};
use winapi::ctypes::c_void;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackInfo {
    pub title: String,
    pub artist: String,
    pub album: String,
}

#[derive(Clone)]
struct DeckSnapshot {
    track: TrackInfo,
    elapsed_seconds: f32,
    volume: Option<f32>,
}

#[derive(PartialEq, Clone)]
struct ReadError {
    pointer: Option<Pointer>,
    address: usize,
    error: TAExternalError,
}

struct Value<T> {
    address: usize,
    handle: *mut c_void,
    _marker: PhantomData<T>,
}

impl<T> Value<T> {
    fn new(handle: *mut c_void, base: usize, offsets: &Pointer) -> Result<Value<T>, ReadError> {
        let mut address = base;

        for offset in &offsets.offsets {
            address = match read::<usize>(handle, address + offset) {
                Ok(value) => value,
                Err(error) => {
                    return Err(ReadError {
                        pointer: Some(offsets.clone()),
                        address: address + offset,
                        error,
                    })
                }
            };
        }
        address += offsets.final_offset;

        Ok(Value::<T> {
            address,
            handle,
            _marker: PhantomData::<T>,
        })
    }

    fn pointers_to_vals(
        handle: *mut c_void,
        base: usize,
        pointers: &[Pointer],
    ) -> Result<Vec<Value<T>>, ReadError> {
        pointers
            .iter()
            .map(|pointer| Value::new(handle, base, pointer))
            .collect()
    }

    fn read(&self) -> Result<T, ReadError> {
        match read::<T>(self.handle, self.address) {
            Ok(value) => Ok(value),
            Err(error) => Err(ReadError {
                pointer: None,
                address: self.address,
                error,
            }),
        }
    }
}

struct PointerChainValue<T> {
    handle: *mut c_void,
    base: usize,
    pointer: Pointer,
    _marker: PhantomData<T>,
}

impl<T> PointerChainValue<T> {
    fn new(handle: *mut c_void, base: usize, pointer: Pointer) -> Self {
        Self {
            handle,
            base,
            pointer,
            _marker: PhantomData::<T>,
        }
    }

    fn pointers_to_vals(
        handle: *mut c_void,
        base: usize,
        pointers: &[Pointer],
    ) -> Vec<PointerChainValue<T>> {
        pointers
            .iter()
            .map(|pointer| PointerChainValue::new(handle, base, pointer.clone()))
            .collect()
    }

    fn read(&self) -> Result<T, ReadError> {
        Value::<T>::new(self.handle, self.base, &self.pointer)?.read()
    }
}

struct Rekordbox {
    sample_positions: Vec<Value<i64>>,
    deck_volumes: Vec<Option<Value<f32>>>,
    track_infos: Vec<PointerChainValue<[u8; 200]>>,
    deckcount: usize,
}

impl Rekordbox {
    fn new(offsets: RekordboxOffsets, decks: usize) -> Result<Self, ReadError> {
        let rekordbox = match Process::from_process_name("rekordbox.exe") {
            Ok(process) => process,
            Err(error) => {
                return Err(ReadError {
                    pointer: None,
                    address: 0,
                    error,
                })
            }
        };

        let handle = rekordbox.process_handle;
        let base = match rekordbox.get_module_base("rekordbox.exe") {
            Ok(base) => base,
            Err(error) => {
                return Err(ReadError {
                    pointer: None,
                    address: 0,
                    error,
                })
            }
        };

        let sample_positions =
            Value::pointers_to_vals(handle, base, &offsets.sample_position[0..decks])?;
        let track_infos =
            PointerChainValue::pointers_to_vals(handle, base, &offsets.track_info[0..decks]);
        let deck_volumes = offsets.deck_volume[0..decks]
            .iter()
            .map(|pointer| {
                if let Some(pointer) = pointer {
                    Ok(Some(Value::new(handle, base, pointer)?))
                } else {
                    Ok(None)
                }
            })
            .collect::<Result<Vec<_>, ReadError>>()?;

        Ok(Self {
            sample_positions,
            deck_volumes,
            track_infos,
            deckcount: decks,
        })
    }

    fn read_snapshot(&self) -> Result<Vec<DeckSnapshot>, ReadError> {
        let mut snapshot = Vec::with_capacity(self.deckcount);
        for deck in 0..self.deckcount {
            let sample_position = self.sample_positions[deck].read()?;
            let track = parse_track_info(self.track_infos[deck].read()?);
            let volume = if let Some(volume_ptr) = &self.deck_volumes[deck] {
                Some(volume_ptr.read()?)
            } else {
                None
            };

            snapshot.push(DeckSnapshot {
                track,
                elapsed_seconds: (sample_position as f32 / 44100.0).max(0.0),
                volume,
            });
        }

        Ok(snapshot)
    }
}

pub struct BeatKeeper {
    logger: ScopedLogger,
    decks: usize,
    interval: Duration,
    last_emit: Instant,
    last_error: Option<ReadError>,
}

impl BeatKeeper {
    pub fn start(offsets: RekordboxOffsets, config: Config, logger: ScopedLogger) {
        let keeper_config = config.reduce_to_namespace("keeper");
        let monitor_config = config.reduce_to_namespace("monitor");

        let requested_decks = keeper_config.get_or_default("decks", 2usize).clamp(1, 4);
        let max_decks = offsets
            .sample_position
            .len()
            .min(offsets.track_info.len())
            .min(offsets.deck_volume.len());

        if max_decks == 0 {
            logger.err("No deck offsets available");
            return;
        }

        let decks = requested_decks.min(max_decks);
        if decks != requested_decks {
            logger.warn(&format!(
                "Configured decks ({requested_decks}) exceed available offsets ({max_decks}), using {decks}"
            ));
        }

        let interval_ms = monitor_config.get_or_default("interval_ms", 200u64).max(20);
        let interval = Duration::from_millis(interval_ms);
        let now = Instant::now();

        let mut keeper = Self {
            logger: logger.clone(),
            decks,
            interval,
            last_emit: now.checked_sub(interval).unwrap_or(now),
            last_error: None,
        };

        logger.info(&format!(
            "JSON monitor active: decks={decks}, interval_ms={interval_ms}"
        ));
        keeper.run(offsets);
    }

    fn run(&mut self, offsets: RekordboxOffsets) {
        self.logger.info("Looking for Rekordbox...");

        loop {
            let rb = match Rekordbox::new(offsets.clone(), self.decks) {
                Ok(rb) => {
                    self.last_error = None;
                    self.logger.good("Connected to Rekordbox");
                    rb
                }
                Err(error) => {
                    self.report_error(error);
                    thread::sleep(Duration::from_secs(3));
                    continue;
                }
            };

            loop {
                if self.last_emit.elapsed() < self.interval {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }

                match rb.read_snapshot() {
                    Ok(snapshot) => {
                        self.emit_snapshot(&snapshot);
                        self.last_emit = Instant::now();
                    }
                    Err(error) => {
                        self.report_error(error);
                        self.logger
                            .warn("Connection to Rekordbox lost, reconnecting in 3s...");
                        thread::sleep(Duration::from_secs(3));
                        break;
                    }
                }
            }
        }
    }

    fn emit_snapshot(&self, snapshot: &[DeckSnapshot]) {
        let mut deck_json = String::new();
        for (idx, state) in snapshot.iter().enumerate() {
            if idx > 0 {
                deck_json.push(',');
            }

            let volume = match state.volume {
                Some(value) => format!("{value:.6}"),
                None => "null".to_string(),
            };

            deck_json.push_str(&format!(
                "{{\"deck\":{},\"title\":\"{}\",\"artist\":\"{}\",\"album\":\"{}\",\"elapsed_seconds\":{:.3},\"volume\":{}}}",
                idx + 1,
                escape_json(&state.track.title),
                escape_json(&state.track.artist),
                escape_json(&state.track.album),
                state.elapsed_seconds,
                volume,
            ));
        }

        println!(
            "{{\"type\":\"deck_state\",\"timestamp_ms\":{},\"decks\":[{}]}}",
            now_millis(),
            deck_json
        );
    }

    fn report_error(&mut self, error: ReadError) {
        if self.last_error.as_ref() == Some(&error) {
            return;
        }

        match &error.error {
            TAExternalError::ProcessNotFound | TAExternalError::ModuleNotFound => {
                self.logger.err("Rekordbox process not found");
                self.logger
                    .info("Start Rekordbox and load at least one track");
            }
            TAExternalError::SnapshotFailed(e) => {
                self.logger.err(&format!("Snapshot failed: {e}"));
            }
            TAExternalError::ReadMemoryFailed(e) => {
                self.logger.err(&format!("Read memory failed: {e}"));
                self.logger
                    .info("Check keeper.rekordbox_version and keeper.decks in config");
            }
            TAExternalError::WriteMemoryFailed(e) => {
                self.logger.err(&format!("Write memory failed: {e}"));
            }
        }

        if let Some(pointer) = &error.pointer {
            self.logger.debug(&format!("Pointer: {pointer}"));
        }
        if error.address != 0 {
            self.logger.debug(&format!("Address: {:X}", error.address));
        }

        self.last_error = Some(error);
    }
}

fn parse_track_info(raw: [u8; 200]) -> TrackInfo {
    let bytes = raw
        .into_iter()
        .take_while(|byte| *byte != 0)
        .collect::<Vec<u8>>();
    let text = String::from_utf8(bytes).unwrap_or_default();

    let mut lines = text
        .lines()
        .map(|line| line.split_once(": ").unwrap_or(("", "")).1)
        .map(|line| line.to_string());

    TrackInfo {
        title: lines.next().unwrap_or_default(),
        artist: lines.next().unwrap_or_default(),
        album: lines.next().unwrap_or_default(),
    }
}

fn escape_json(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            _ => escaped.push(character),
        }
    }
    escaped
}

fn now_millis() -> u128 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_millis(),
        Err(_) => 0,
    }
}
