//! Controls playback on its own thread, so a busy UI or download can't interrupt music.

use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use hush_core::library::Track;
use hush_core::queue::{Queue, Repeat};
use hush_core::Db;
use serde::{Deserialize, Serialize};

use super::output::{Level, Output, OutputError};
use crate::error::{Error, Result};
use crate::library::Library;

const QUEUE_SETTING: &str = "player_queue";
const PLAYBACK_SETTING: &str = "player_playback";
const TICK_PLAYING: Duration = Duration::from_millis(50);
const TICK_PAUSED: Duration = Duration::from_millis(500);
/// Sends the position to the UI at most four times per second.
const POSITION_INTERVAL: Duration = Duration::from_millis(250);
const SAVE_INTERVAL: Duration = Duration::from_secs(5);
/// After this point, Previous restarts the song instead of going back.
const RESTART_AFTER: Duration = Duration::from_secs(3);
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub enum Command {
    /// Replaces the queue and starts playing.
    PlayTracks {
        track_ids: Vec<String>,
        start: usize,
    },
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Seek(Duration),
    /// Moves forward or back by this many milliseconds.
    SeekBy(i64),
    SetVolume(f32),
    SetShuffle(bool),
    SetRepeat(Repeat),
    JumpTo(usize),
    Enqueue {
        track_id: String,
        play_next: bool,
    },
    RemoveAt(usize),
    /// Closes a song's file and removes the song from the queue, so it can be deleted.
    Forget(String, mpsc::Sender<()>),
    /// A song's title or artist changed.
    TrackEdited(String),
    SetUiVisible(bool),
    GetState(mpsc::Sender<PlayerState>),
    /// Saves everything and stops.
    Quit(mpsc::Sender<()>),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerState {
    pub track_id: Option<String>,
    pub playing: bool,
    pub position_ms: u64,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// In the order the songs will play.
    pub queue: Vec<String>,
    pub index: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    State(PlayerState),
    PositionMs(u64),
    /// For Windows media controls.
    NowPlaying {
        track: Option<Track>,
        playing: bool,
        position: Duration,
    },
    /// A different song was loaded, so the previous file is no longer in use.
    SongChanged,
    Error(String),
}

#[derive(Serialize, Deserialize)]
struct SavedPlayback {
    position_ms: u64,
    volume: f32,
}

/// Sends commands to the engine. It can be copied and used from any thread.
#[derive(Clone)]
pub struct PlayerHandle(mpsc::Sender<Command>);

impl PlayerHandle {
    pub fn send(&self, command: Command) -> Result<()> {
        self.0.send(command).map_err(|_| stopped())
    }

    /// Sends a command and waits for the reply.
    pub fn ask<T>(&self, command: impl FnOnce(mpsc::Sender<T>) -> Command) -> Result<T> {
        let (sender, reply) = mpsc::channel();
        self.send(command(sender))?;
        reply.recv_timeout(REPLY_TIMEOUT).map_err(|_| stopped())
    }
}

fn stopped() -> Error {
    Error::msg("The music player stopped responding. Restart Hush.")
}

/// Starts the engine. `output` runs on the engine's thread because audio devices might not be
/// safe to move between threads.
pub fn start<O: Output>(
    library: Arc<Library>,
    output: impl FnOnce() -> O + Send + 'static,
    notify: impl FnMut(Notice) + Send + 'static,
) -> Result<PlayerHandle> {
    let (sender, commands) = mpsc::channel();
    std::thread::Builder::new()
        .name("player".into())
        .spawn(move || Engine::new(library, output(), notify).run(&commands))?;
    Ok(PlayerHandle(sender))
}

struct Engine<O, N> {
    library: Arc<Library>,
    output: O,
    notify: N,
    queue: Queue,
    /// The last queue that was saved.
    saved_queue: Queue,
    playing: bool,
    /// Whether the current song is loaded. After a restart, it isn't loaded until you press play.
    loaded: bool,
    /// The last known position. Also used as the starting point when the song isn't loaded.
    position: Duration,
    volume: f32,
    ui_visible: bool,
    position_sent: Instant,
    playback_saved: Instant,
    playback_changed: bool,
}

impl<O: Output, N: FnMut(Notice)> Engine<O, N> {
    fn new(library: Arc<Library>, mut output: O, notify: N) -> Self {
        let mut queue: Queue = load_setting(&library.db, QUEUE_SETTING).unwrap_or_default();
        let saved: Option<SavedPlayback> = load_setting(&library.db, PLAYBACK_SETTING);
        let saved_queue = queue.clone();
        queue.repair();
        let current_removed = queue.retain(|id| library.db.track(id).is_ok());

        let volume = saved.as_ref().map_or(0.8, |s| clean_volume(s.volume));
        let position = match &saved {
            Some(saved) if !current_removed && !queue.is_empty() => {
                Duration::from_millis(saved.position_ms)
            }
            _ => Duration::ZERO,
        };
        output.set_volume(volume);
        let now = Instant::now();
        Self {
            library,
            output,
            notify,
            queue,
            saved_queue,
            playing: false,
            loaded: false,
            position,
            volume,
            ui_visible: true,
            position_sent: now,
            playback_saved: now,
            playback_changed: false,
        }
    }

    fn run(mut self, commands: &mpsc::Receiver<Command>) {
        self.announce();
        loop {
            let wait = if self.playing {
                TICK_PLAYING
            } else {
                TICK_PAUSED
            };
            match commands.recv_timeout(wait) {
                Ok(Command::Quit(done)) => {
                    self.update_position();
                    self.output.unload();
                    self.save_queue();
                    self.save_playback();
                    let _ = done.send(());
                    return;
                }
                Ok(command) => self.handle(command),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            self.tick();
        }
    }

    /// Changes "repeat one" to "repeat all" when you choose another song.
    fn leave_repeat_one(&mut self) {
        if self.queue.repeat() == Repeat::One {
            self.queue.set_repeat(Repeat::All);
        }
    }

    fn handle(&mut self, command: Command) {
        self.update_position();
        match command {
            Command::PlayTracks { track_ids, start } => {
                let before = self.queue.current().map(str::to_string);
                self.queue.set(track_ids, start);
                if self.queue.current() != before.as_deref() {
                    self.leave_repeat_one();
                }
                self.start_song(Duration::ZERO, true);
            }
            Command::Play => self.set_playing(true),
            Command::Pause => self.set_playing(false),
            Command::Toggle => self.set_playing(!self.playing),
            Command::Next => {
                // Skipping means you want to move on, so the rest of the queue repeats instead.
                self.leave_repeat_one();
                if self.queue.advance(false).is_some() {
                    self.start_song(Duration::ZERO, true);
                } else {
                    self.stop_at_start();
                }
            }
            Command::Previous => {
                // Restarting the song keeps "repeat one". Going to another song doesn't.
                if self.position <= RESTART_AFTER {
                    self.leave_repeat_one();
                    self.queue.go_back();
                }
                self.start_song(Duration::ZERO, true);
            }
            Command::Seek(position) => self.seek(position),
            Command::SeekBy(change_ms) => {
                let change = Duration::from_millis(change_ms.unsigned_abs());
                self.seek(if change_ms < 0 {
                    self.position.saturating_sub(change)
                } else {
                    self.position.saturating_add(change)
                });
            }
            Command::SetVolume(volume) => {
                self.volume = clean_volume(volume);
                self.output.set_volume(self.volume);
                self.playback_changed = true;
            }
            Command::SetShuffle(shuffle) => self.queue.set_shuffle(shuffle),
            Command::SetRepeat(repeat) => self.queue.set_repeat(repeat),
            Command::JumpTo(index) => {
                if self.queue.current_index() != Some(index) {
                    self.leave_repeat_one();
                }
                if self.queue.jump_to(index).is_some() {
                    self.start_song(Duration::ZERO, true);
                }
            }
            Command::Enqueue {
                track_id,
                play_next,
            } => self.queue.add(track_id, play_next),
            Command::RemoveAt(index) => {
                if self.queue.remove_at(index) {
                    self.current_was_removed();
                }
            }
            Command::Forget(track_id, done) => {
                if self.queue.retain(|id| id != track_id) {
                    self.current_was_removed();
                }
                // Reply only after the file is closed.
                let _ = done.send(());
            }
            Command::TrackEdited(track_id) => {
                if self.queue.current() != Some(track_id.as_str()) {
                    return;
                }
            }
            Command::SetUiVisible(visible) => {
                self.ui_visible = visible;
                if !visible {
                    return;
                }
                // The state sent below brings the UI up to date.
            }
            Command::GetState(reply) => {
                let _ = reply.send(self.state());
                return;
            }
            Command::Quit(_) => return, // Handled in `run`.
        }
        self.save_queue();
        self.announce();
    }

    fn tick(&mut self) {
        if self.output.take_device_lost() && self.loaded {
            // `position` still has the last position before the device changed.
            self.loaded = false;
            if self.playing {
                self.start_song(self.position, true);
            }
            self.announce();
        }
        self.update_position();
        if self.playing && self.loaded && self.output.finished() {
            if self.queue.advance(true).is_some() {
                self.start_song(Duration::ZERO, true);
            } else {
                self.stop_at_start();
            }
            self.save_queue();
            self.announce();
        }
        if self.playing {
            self.playback_changed = true;
            if self.ui_visible && self.position_sent.elapsed() >= POSITION_INTERVAL {
                self.position_sent = Instant::now();
                (self.notify)(Notice::PositionMs(millis(self.position)));
            }
        }
        if self.playback_changed && self.playback_saved.elapsed() >= SAVE_INTERVAL {
            self.save_playback();
        }
    }

    fn update_position(&mut self) {
        if self.loaded {
            self.position = self.output.position();
        }
    }

    /// Loads the current song. If its file can't be played, tries the next ones.
    fn start_song(&mut self, position: Duration, play: bool) {
        let mut position = position;
        self.playback_changed = true;
        for _ in 0..self.queue.len() {
            let Some(track_id) = self.queue.current().map(str::to_string) else {
                break;
            };
            match self.load(&track_id, position, play) {
                Ok(()) => {
                    self.loaded = true;
                    self.playing = play;
                    self.position = position;
                    (self.notify)(Notice::SongChanged);
                    return;
                }
                Err(OutputError::Device(message)) => {
                    // Keep the song and position so pressing play tries again.
                    self.unload();
                    self.position = position;
                    (self.notify)(Notice::Error(message));
                    return;
                }
                Err(OutputError::File(message)) => {
                    (self.notify)(Notice::Error(message));
                    position = Duration::ZERO;
                    if !play || self.queue.advance(false).is_none() {
                        break;
                    }
                }
            }
        }
        self.stop_at_start();
    }

    fn load(
        &mut self,
        track_id: &str,
        position: Duration,
        play: bool,
    ) -> std::result::Result<(), OutputError> {
        let (path, level) = self.song_file(track_id)?;
        match self.output.load(&path, level, position, play) {
            // An edit may have renamed the file just before it was opened.
            Err(OutputError::File(message)) => match self.song_file(track_id)? {
                (renamed, level) if renamed != path => {
                    self.output.load(&renamed, level, position, play)
                }
                _ => Err(OutputError::File(message)),
            },
            result => result,
        }
    }

    fn song_file(&self, track_id: &str) -> std::result::Result<(PathBuf, Level), OutputError> {
        self.library
            .track_file(track_id)
            .map(|(track, path)| (path, Level::new(track.loudness, track.peak)))
            .map_err(|e| OutputError::File(e.to_string()))
    }

    fn set_playing(&mut self, playing: bool) {
        if self.queue.current().is_none() {
            return;
        }
        if playing && !self.loaded {
            self.start_song(self.position, true);
        } else {
            self.playing = playing;
            self.output.set_playing(playing);
            self.playback_changed = true;
        }
    }

    fn seek(&mut self, position: Duration) {
        let Some(track) = self.current_track() else {
            return;
        };
        let length = Duration::from_millis(track.duration_ms.max(0) as u64);
        // Stops just before the end, because some MP3s can't seek to their exact length.
        let position = position.min(length.saturating_sub(Duration::from_millis(500)));
        if self.loaded {
            self.start_song(position, self.playing);
        } else {
            self.position = position;
            self.playback_changed = true;
        }
    }

    fn current_was_removed(&mut self) {
        if self.playing && !self.queue.is_empty() {
            self.start_song(Duration::ZERO, true);
        } else {
            self.stop_at_start();
        }
    }

    /// Stops, but keeps the current song selected.
    fn stop_at_start(&mut self) {
        self.unload();
        self.position = Duration::ZERO;
        self.playback_changed = true;
    }

    fn unload(&mut self) {
        self.output.unload();
        self.loaded = false;
        self.playing = false;
        (self.notify)(Notice::SongChanged);
    }

    fn current_track(&self) -> Option<Track> {
        self.queue
            .current()
            .and_then(|id| self.library.db.track(id).ok())
    }

    fn state(&self) -> PlayerState {
        PlayerState {
            track_id: self.queue.current().map(str::to_string),
            playing: self.playing,
            position_ms: millis(self.position),
            volume: self.volume,
            shuffle: self.queue.shuffle(),
            repeat: self.queue.repeat(),
            queue: self.queue.track_ids().map(str::to_string).collect(),
            index: self.queue.current_index(),
        }
    }

    fn announce(&mut self) {
        let state = self.state();
        let now_playing = Notice::NowPlaying {
            track: self.current_track(),
            playing: self.playing,
            position: self.position,
        };
        (self.notify)(Notice::State(state));
        (self.notify)(now_playing);
    }

    fn save_queue(&mut self) {
        if self.queue != self.saved_queue
            && save_setting(&self.library.db, QUEUE_SETTING, &self.queue)
        {
            self.saved_queue = self.queue.clone();
            // Also save the position now, so it can't be restored with the wrong song.
            self.save_playback();
        }
    }

    fn save_playback(&mut self) {
        let playback = SavedPlayback {
            position_ms: millis(self.position),
            volume: self.volume,
        };
        self.playback_saved = Instant::now();
        self.playback_changed = !save_setting(&self.library.db, PLAYBACK_SETTING, &playback);
    }
}

fn clean_volume(volume: f32) -> f32 {
    if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        0.8
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn load_setting<T: for<'de> Deserialize<'de>>(db: &Db, key: &str) -> Option<T> {
    serde_json::from_str(&db.setting(key).ok()??).ok()
}

fn save_setting(db: &Db, key: &str, value: &impl Serialize) -> bool {
    let saved = serde_json::to_string(value)
        .map_err(|e| e.to_string())
        .and_then(|json| db.set_setting(key, &json).map_err(|e| e.to_string()));
    if let Err(error) = &saved {
        crate::log::log!("couldn't save the player: {error}");
    }
    saved.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::tools::Tools;
    use crate::files::LibraryFolder;
    use hush_core::jobs::NewTrack;
    use std::path::Path;
    use std::sync::{Mutex, MutexGuard};

    #[derive(Default)]
    struct Fake {
        loaded: Option<String>,
        playing: bool,
        position: Duration,
        finished: bool,
        device_lost: bool,
        no_device: bool,
    }

    #[derive(Clone, Default)]
    struct FakeOutput(Arc<Mutex<Fake>>);

    impl FakeOutput {
        fn get(&self) -> MutexGuard<'_, Fake> {
            self.0.lock().unwrap()
        }
    }

    impl Output for FakeOutput {
        fn load(
            &mut self,
            path: &Path,
            _: Level,
            position: Duration,
            play: bool,
        ) -> std::result::Result<(), OutputError> {
            let mut fake = self.get();
            if fake.no_device {
                return Err(OutputError::Device("No device".into()));
            }
            if std::fs::read_to_string(path).unwrap() == "bad" {
                return Err(OutputError::File("Bad file".into()));
            }
            let name = path.file_stem().unwrap().to_str().unwrap();
            fake.loaded = Some(name.to_string());
            fake.playing = play;
            fake.position = position;
            fake.finished = false;
            Ok(())
        }
        fn unload(&mut self) {
            let mut fake = self.get();
            fake.loaded = None;
            fake.playing = false;
        }
        fn set_playing(&mut self, playing: bool) {
            self.get().playing = playing;
        }
        fn set_volume(&mut self, _: f32) {}
        fn position(&self) -> Duration {
            self.get().position
        }
        fn finished(&self) -> bool {
            self.get().finished
        }
        fn take_device_lost(&mut self) -> bool {
            std::mem::take(&mut self.get().device_lost)
        }
    }

    type TestEngine = Engine<FakeOutput, Box<dyn FnMut(Notice)>>;

    struct Setup {
        _dir: tempfile::TempDir,
        library: Arc<Library>,
        output: FakeOutput,
        errors: Arc<Mutex<Vec<String>>>,
    }

    impl Setup {
        /// Creates one 60-second song for each ID.
        fn new(ids: &[&str]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let db = Db::open_in_memory().unwrap();
            let folder_path = dir.path().join("Library");
            let folder = LibraryFolder::load(&db, Some(folder_path.clone())).unwrap();
            for id in ids {
                let job = db.enqueue(id).unwrap();
                db.claim_next_job().unwrap();
                let track = NewTrack {
                    id: id.to_string(),
                    title: id.to_string(),
                    artist: String::new(),
                    duration_ms: 60_000,
                    filename: format!("{id}.mp3"),
                    size: 1,
                };
                db.begin_finalizing(&job, &track).unwrap();
                db.finish_job(&job).unwrap();
                std::fs::write(folder_path.join(format!("{id}.mp3")), "good").unwrap();
            }
            let tools = Tools::new(dir.path().to_path_buf(), dir.path());
            let library = Arc::new(Library::new(db, folder, tools, dir.path()));
            Self {
                _dir: dir,
                library,
                output: FakeOutput::default(),
                errors: Arc::default(),
            }
        }

        fn engine(&self) -> TestEngine {
            let errors = self.errors.clone();
            let notify: Box<dyn FnMut(Notice)> = Box::new(move |notice| {
                if let Notice::Error(message) = notice {
                    errors.lock().unwrap().push(message);
                }
            });
            Engine::new(self.library.clone(), self.output.clone(), notify)
        }

        fn file(&self, id: &str) -> PathBuf {
            self.library.folder.get().unwrap().join(format!("{id}.mp3"))
        }

        fn loaded(&self) -> Option<String> {
            self.output.get().loaded.clone()
        }

        fn finish_song(&self, engine: &mut TestEngine) {
            self.output.get().finished = true;
            engine.tick();
        }
    }

    fn play(engine: &mut TestEngine, ids: &[&str], start: usize) {
        engine.handle(Command::PlayTracks {
            track_ids: ids.iter().map(|id| id.to_string()).collect(),
            start,
        });
    }

    #[test]
    fn plays_through_the_queue_and_stops() {
        let s = Setup::new(&["a", "b"]);
        let mut engine = s.engine();
        play(&mut engine, &["a", "b"], 0);
        assert_eq!(s.loaded().as_deref(), Some("a"));
        s.finish_song(&mut engine);
        assert_eq!(s.loaded().as_deref(), Some("b"));
        assert!(engine.playing);
        s.finish_song(&mut engine);
        assert_eq!(s.loaded(), None);
        assert!(!engine.playing);
        // Play starts the last song again.
        engine.handle(Command::Toggle);
        assert_eq!(s.loaded().as_deref(), Some("b"));
    }

    #[test]
    fn skips_missing_and_damaged_songs() {
        let s = Setup::new(&["a", "b", "c"]);
        std::fs::remove_file(s.file("a")).unwrap();
        std::fs::write(s.file("b"), "bad").unwrap();
        let mut engine = s.engine();
        play(&mut engine, &["a", "b", "c"], 0);
        assert_eq!(s.loaded().as_deref(), Some("c"));
        assert_eq!(s.errors.lock().unwrap().len(), 2);

        // If nothing can be played, it must stop instead of trying forever.
        std::fs::remove_file(s.file("c")).unwrap();
        engine.handle(Command::SetRepeat(Repeat::All));
        s.finish_song(&mut engine);
        assert!(!engine.playing);
        assert_eq!(s.loaded(), None);
    }

    #[test]
    fn choosing_another_song_turns_repeat_one_into_repeat_all() {
        let s = Setup::new(&["a", "b"]);
        let mut engine = s.engine();
        play(&mut engine, &["a", "b"], 1);
        engine.handle(Command::SetRepeat(Repeat::One));

        // Restarting the same song keeps it.
        s.output.get().position = Duration::from_secs(10);
        engine.handle(Command::Previous);
        assert_eq!(engine.queue.repeat(), Repeat::One);
        play(&mut engine, &["a", "b"], 1);
        assert_eq!(engine.queue.repeat(), Repeat::One);
        engine.handle(Command::JumpTo(1));
        assert_eq!(engine.queue.repeat(), Repeat::One);

        // Next on the last song goes back to the first, as "repeat all" does.
        engine.handle(Command::Next);
        assert_eq!(engine.queue.repeat(), Repeat::All);
        assert_eq!(s.loaded().as_deref(), Some("a"));

        for change in [
            Command::Previous,
            Command::JumpTo(0),
            Command::PlayTracks {
                track_ids: vec!["a".into(), "b".into()],
                start: 1,
            },
        ] {
            engine.handle(Command::SetRepeat(Repeat::One));
            engine.handle(change);
            assert_eq!(engine.queue.repeat(), Repeat::All);
        }
    }

    #[test]
    fn previous_restarts_the_song_unless_it_just_started() {
        let s = Setup::new(&["a", "b"]);
        let mut engine = s.engine();
        play(&mut engine, &["a", "b"], 1);
        s.output.get().position = Duration::from_secs(10);
        engine.handle(Command::Previous);
        assert_eq!(s.loaded().as_deref(), Some("b"));
        assert_eq!(engine.position, Duration::ZERO);
        engine.handle(Command::Previous);
        assert_eq!(s.loaded().as_deref(), Some("a"));
    }

    #[test]
    fn seeking_stays_within_the_song_and_keeps_it_paused() {
        let s = Setup::new(&["a"]);
        let mut engine = s.engine();
        play(&mut engine, &["a"], 0);
        engine.handle(Command::Pause);
        engine.handle(Command::Seek(Duration::from_secs(30)));
        assert_eq!(s.output.get().position, Duration::from_secs(30));
        assert!(!s.output.get().playing && !engine.playing);
        engine.handle(Command::SeekBy(-40_000));
        assert_eq!(s.output.get().position, Duration::ZERO);
        engine.handle(Command::Seek(Duration::MAX));
        assert_eq!(s.output.get().position, Duration::from_millis(59_500));
    }

    #[test]
    fn continues_after_the_audio_device_changes() {
        let s = Setup::new(&["a"]);
        let mut engine = s.engine();
        play(&mut engine, &["a"], 0);
        s.output.get().position = Duration::from_secs(20);
        engine.tick();

        *s.output.get() = Fake {
            device_lost: true,
            ..Fake::default()
        };
        engine.tick();
        assert_eq!(s.loaded().as_deref(), Some("a"));
        assert_eq!(s.output.get().position, Duration::from_secs(20));
        assert!(engine.playing);

        // With no device, it stops but keeps the song and position.
        *s.output.get() = Fake {
            device_lost: true,
            no_device: true,
            ..Fake::default()
        };
        engine.tick();
        assert!(!engine.playing);
        assert_eq!(*s.errors.lock().unwrap(), ["No device"]);
        s.output.get().no_device = false;
        engine.handle(Command::Play);
        assert_eq!(s.output.get().position, Duration::from_secs(20));
    }

    #[test]
    fn forgetting_a_song_closes_its_file() {
        let s = Setup::new(&["a", "b"]);
        let mut engine = s.engine();
        play(&mut engine, &["a", "b", "a"], 0);
        let (done, reply) = mpsc::channel();
        engine.handle(Command::Forget("a".into(), done));
        reply.try_recv().unwrap();
        assert_eq!(s.loaded().as_deref(), Some("b"));
        assert_eq!(engine.state().queue, ["b"]);

        engine.handle(Command::RemoveAt(0));
        assert_eq!(s.loaded(), None);
        assert_eq!(engine.state().track_id, None);
    }

    #[test]
    fn restores_the_queue_without_starting_to_play() {
        let s = Setup::new(&["a", "b", "c"]);
        let mut engine = s.engine();
        play(&mut engine, &["a", "b", "c"], 1);
        engine.handle(Command::SetRepeat(Repeat::All));
        engine.handle(Command::SetVolume(0.3));
        s.output.get().position = Duration::from_secs(42);
        engine.update_position();
        engine.save_playback();
        s.library.delete("a").unwrap();
        *s.output.get() = Fake::default();

        let mut restored = s.engine();
        let state = restored.state();
        assert_eq!(state.queue, ["b", "c"]);
        assert_eq!(state.track_id.as_deref(), Some("b"));
        assert_eq!((state.position_ms, state.volume), (42_000, 0.3));
        assert_eq!(state.repeat, Repeat::All);
        assert!(!state.playing);
        assert_eq!(s.loaded(), None);

        restored.handle(Command::Play);
        assert_eq!(s.output.get().position, Duration::from_secs(42));
    }

    #[test]
    fn ignores_damaged_saved_data() {
        let s = Setup::new(&["a"]);
        for key in [QUEUE_SETTING, PLAYBACK_SETTING] {
            s.library.db.set_setting(key, "{broken").unwrap();
        }
        let mut engine = s.engine();
        assert!(engine.state().queue.is_empty());
        engine.handle(Command::Toggle);
        engine.handle(Command::Next);
        engine.handle(Command::Previous);
        engine.handle(Command::Seek(Duration::from_secs(1)));
        engine.handle(Command::SetVolume(f32::NAN));
        assert!(!engine.playing);
        assert_eq!(engine.volume, 0.8);
    }

    #[test]
    fn the_player_thread_replies_and_quits() {
        let s = Setup::new(&["a"]);
        let output = s.output.clone();
        let player = start(s.library.clone(), move || output, |_| {}).unwrap();
        player
            .send(Command::PlayTracks {
                track_ids: vec!["a".into()],
                start: 0,
            })
            .unwrap();
        assert!(player.ask(Command::GetState).unwrap().playing);
        player.ask(Command::Quit).unwrap();
        assert!(s.library.db.setting(QUEUE_SETTING).unwrap().is_some());
    }
}
